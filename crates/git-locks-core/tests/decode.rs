//! The record decoder on raw snapshots built in memory. No test here runs Git:
//! object IDs come from the SHA-1 and SHA-256 implementations in
//! `support/objects.rs`, checked here against Git's well-known blob IDs.

use git_locks_core::{
    LockRecord, ReadError, Record, RecordClass, RecordProblem, Snapshot, State, decode,
};

mod support {
    pub mod objects;
    pub mod random;
    pub mod rejections;
}
use support::objects::{FORMATS, blob_oid, snapshot};
use support::random::Bytes;
use support::rejections::REJECTIONS;

// ---------------------------------------------------------------- object IDs

#[test]
fn object_ids_match_git_for_the_empty_blob_in_both_formats() {
    assert_eq!(
        blob_oid("sha1", b""),
        "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"
    );
    assert_eq!(
        blob_oid("sha256", b""),
        "473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813"
    );
    // `printf 'hello\n' | git hash-object --stdin` in each format.
    assert_eq!(
        blob_oid("sha1", b"hello\n"),
        "ce013625030ba8dba906f756967f9e9ca394464a"
    );
    assert_eq!(
        blob_oid("sha256", b"hello\n"),
        "2cf8d83d9ee29543b34a87727421fdecb7e3f3a183d337639025de576db9ebb4"
    );
}

// ---------------------------------------------------------------- fixtures

fn lock_text(job: &str, extra: &str, paths: &str) -> Vec<u8> {
    format!(
        "schema: git-locks/1\njob: {job}\nholder: alice\nclaimed: 1000000\nexpires: 1003600\n{extra}family: 0\nacquisition: 1000000-00042-0000100002\npaths:\n{paths}"
    )
    .into_bytes()
}

const META: &str = "schema: git-locks-sem/1\nsemaphore: gpu\ncapacity: 2\ncreated: 1000000";
const SLOT: &str = "schema: git-locks-slot/1\nsemaphore: gpu\njob: trainer\nholder: carol\nclaimed: 1000000\nexpires: 1003600\nacquisition: 1000000-00042-0000100003";
const WEIGHTED: &str = "schema: git-locks-slot/2\nsemaphore: db\njob: bulk\nholder: erin\nclaimed: 1000000\nexpires: 1003600\nacquisition: a-7\ncount: 3";

fn decode_one(name: &str, record: &[u8]) -> Result<State, ReadError> {
    decode(&snapshot("sha1", &[(name, record)]))
}

fn lock_of(state: &State, entry: &str) -> LockRecord {
    let found = state
        .entries
        .iter()
        .find(|row| row.name == entry.as_bytes())
        .unwrap_or_else(|| panic!("no entry {entry}"));
    match &found.record {
        Record::Lock(record) => record.clone(),
        other => panic!("{entry} is not a lock: {other:?}"),
    }
}

// ---------------------------------------------------------------- golden

#[test]
fn golden_store_with_locks_a_family_and_two_semaphores_decodes_in_both_formats() {
    let solo = lock_text("solo", "note: one lock\n", "solo.md");
    let parent = lock_text("parent", "", "src/");
    let child = lock_text("child", "parent: parent\n", "docs/child.md");
    let db_meta = META
        .replace("gpu", "db")
        .replace("capacity: 2", "capacity: 4");
    for format in FORMATS {
        let rows: Vec<(&str, &[u8])> = vec![
            ("dirs/0123abcd", b"opaque directory generation"),
            ("jobs/child", &child),
            ("jobs/parent", &parent),
            ("jobs/solo", &solo),
            ("paths/aa11", &solo),
            ("paths/bb22", &parent),
            ("paths/cc33", &child),
            ("sem/db/gen", b"7"),
            ("sem/db/meta", db_meta.as_bytes()),
            ("sem/db/slots/bulk", WEIGHTED.as_bytes()),
            ("sem/gpu/meta", META.as_bytes()),
            ("sem/gpu/slots/trainer", SLOT.as_bytes()),
        ];
        let raw = snapshot(format, &rows);
        let state = decode(&raw).unwrap_or_else(|error| panic!("{format}: {error}"));
        assert_eq!(state.root, raw.root, "{format}");
        assert_eq!(state.entries.len(), rows.len(), "{format}");
        for ((name, bytes), entry) in rows.iter().zip(&state.entries) {
            assert_eq!(entry.name, name.as_bytes(), "{format}");
            assert_eq!(entry.record.raw().bytes(), *bytes, "{format} {name}");
            assert_eq!(
                entry.record.raw().oid(),
                blob_oid(format, bytes),
                "{format} {name}"
            );
        }
        let solo_lock = lock_of(&state, "jobs/solo");
        assert_eq!(solo_lock.note(), Some("one lock"));
        assert_eq!(solo_lock.parent(), None);
        assert_eq!(solo_lock.paths(), ["solo.md"]);
        assert_eq!(lock_of(&state, "paths/aa11"), solo_lock);
        let child_lock = lock_of(&state, "jobs/child");
        assert_eq!(child_lock.parent(), Some("parent"));
        assert_eq!(child_lock.holder(), "alice");
        assert_eq!(child_lock.claimed(), 1_000_000);
        assert_eq!(child_lock.expires(), 1_003_600);
        assert_eq!(child_lock.family(), 0);
        assert_eq!(lock_of(&state, "jobs/parent").paths(), ["src/"]);
        assert!(matches!(&state.entries[0].record, Record::Opaque(_)));
        assert!(matches!(&state.entries[7].record, Record::Opaque(_)));
        let Record::SemaphoreMeta(meta) = &state.entries[8].record else {
            panic!("sem/db/meta");
        };
        assert_eq!(
            (meta.semaphore(), meta.capacity(), meta.created()),
            ("db", 4, 1_000_000)
        );
        let Record::Slot(bulk) = &state.entries[9].record else {
            panic!("sem/db/slots/bulk");
        };
        assert_eq!((bulk.count(), bulk.weight()), (Some(3), 3));
        assert_eq!(bulk.acquisition().as_str(), "a-7");
        let Record::Slot(trainer) = &state.entries[11].record else {
            panic!("sem/gpu/slots/trainer");
        };
        assert_eq!(
            (trainer.semaphore(), trainer.job(), trainer.holder()),
            ("gpu", "trainer", "carol")
        );
        assert_eq!((trainer.count(), trainer.weight()), (None, 1));
    }
}

#[test]
fn store_without_root_decodes_empty() {
    let state = decode(&Snapshot::default()).expect("empty snapshot");
    assert_eq!(state, State::default());
}

// ---------------------------------------------------------------- edges

#[test]
fn leading_zero_expiry_decodes_to_42_and_keeps_its_stored_bytes_and_object_id() {
    let text = "schema: git-locks/1\njob: zeros\nholder: alice\nclaimed: 0000\nexpires: 0042\nfamily: 007\nacquisition: a-1\npaths:\nzeros.md";
    for format in FORMATS {
        let raw = snapshot(format, &[("jobs/zeros", text.as_bytes())]);
        let state = decode(&raw).expect("leading zeros are decimal");
        let lock = lock_of(&state, "jobs/zeros");
        assert_eq!((lock.claimed(), lock.expires(), lock.family()), (0, 42, 7));
        assert_eq!(
            lock.raw().bytes(),
            text.as_bytes(),
            "{format}: stored bytes kept"
        );
        assert_eq!(lock.raw().bytes(), raw.blobs[lock.raw().oid()], "{format}");
        assert_eq!(
            blob_oid(format, lock.raw().bytes()),
            lock.raw().oid(),
            "{format}: hashing the raw bytes reproduces the object ID"
        );
        assert_eq!(lock.raw().oid(), raw.entries[0].oid, "{format}");
    }
}

#[test]
fn numbers_reach_the_signed_64_bit_limit_and_no_further() {
    let at = |value: &str| {
        decode_one(
            "jobs/n",
            format!("schema: git-locks/1\njob: n\nholder: h\nclaimed: 0\nexpires: {value}\nacquisition: a\npaths:\np").as_bytes(),
        )
    };
    for (value, expected) in [
        ("9223372036854775807", Some(9_223_372_036_854_775_807)),
        ("0009223372036854775807", Some(9_223_372_036_854_775_807)),
        ("0", Some(0)),
        ("000", Some(0)),
        ("9223372036854775808", None),
        ("18446744073709551616", None),
        ("+1", None),
        ("-1", None),
        (" 1", None),
        ("1 ", None),
        ("٣", None),
    ] {
        match (at(value), expected) {
            (Ok(state), Some(number)) => {
                assert_eq!(lock_of(&state, "jobs/n").expires(), number, "{value}");
            }
            (Err(ReadError::Record(error)), None) => {
                assert_eq!(
                    error.problem,
                    RecordProblem::InvalidNumber("expires"),
                    "{value}"
                );
            }
            (result, _) => panic!("{value}: {result:?}"),
        }
    }
}

#[test]
fn lock_without_family_decodes_with_family_zero() {
    let text = "schema: git-locks/1\njob: old\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\nold.md";
    let state = decode_one("jobs/old", text.as_bytes()).expect("family may be absent");
    assert_eq!(lock_of(&state, "jobs/old").family(), 0);
}

#[test]
fn acquisitions_compare_byte_for_byte_without_normalization() {
    let with = |acquisition: &str| {
        let text = format!(
            "schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: {acquisition}\npaths:\np"
        );
        lock_of(
            &decode_one("jobs/j", text.as_bytes()).expect(acquisition),
            "jobs/j",
        )
        .acquisition()
        .clone()
    };
    assert_eq!(with("Run-1"), with("Run-1"));
    assert_ne!(with("Run-1"), with("run-1"), "case is significant");
    assert_ne!(
        with("Run-1"),
        with("Run-1 "),
        "a trailing space is significant"
    );
    assert_eq!(with("Run-1 ").as_str(), "Run-1 ");
    assert_eq!(with(" Run-1").as_str(), " Run-1", "a leading space is kept");
    // U+00E9 against e and U+0301: canonically equivalent, different bytes.
    assert_ne!(
        with("caf\u{e9}"),
        with("cafe\u{301}"),
        "no Unicode normalization"
    );
}

#[test]
fn unicode_holders_glob_characters_and_trailing_slashes_are_stored_exactly() {
    let text = "schema: git-locks/1\njob: u\nholder: J\u{f6}rg \u{1f512}\nclaimed: 1\nexpires: 2\nacquisition: \u{e9}t\u{e9}\nnote: \u{2603} note: with colon\npaths:\nsrc/*.md\ndocs/[ab]?.txt\nna\u{ef}ve/\u{1f512}.md\ndir/\na b";
    let lock = lock_of(
        &decode_one("jobs/u", text.as_bytes()).expect("unicode"),
        "jobs/u",
    );
    assert_eq!(lock.holder(), "J\u{f6}rg \u{1f512}");
    assert_eq!(lock.note(), Some("\u{2603} note: with colon"));
    assert_eq!(
        lock.paths(),
        [
            "src/*.md",
            "docs/[ab]?.txt",
            "na\u{ef}ve/\u{1f512}.md",
            "dir/",
            "a b"
        ]
    );
}

#[test]
fn case_distinct_job_keys_are_distinct_entries() {
    let upper = lock_text("Build", "", "a");
    let lower = lock_text("build", "", "b");
    let state = decode(&snapshot(
        "sha256",
        &[("jobs/Build", &upper), ("jobs/build", &lower)],
    ))
    .expect("case-distinct jobs");
    assert_eq!(lock_of(&state, "jobs/Build").job(), "Build");
    assert_eq!(lock_of(&state, "jobs/build").job(), "build");
    let crossed = decode_one("jobs/build", &upper);
    assert!(
        matches!(&crossed, Err(ReadError::Record(error)) if error.problem == RecordProblem::DifferentJob),
        "{crossed:?}"
    );
}

#[test]
fn header_lines_after_paths_are_paths_and_unknown_keys_are_ignored() {
    let text = "schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\nfuture: kept\nparent: \npaths:\nschema: x\npaths:\nz";
    let lock = lock_of(
        &decode_one("jobs/j", text.as_bytes()).expect("parsed"),
        "jobs/j",
    );
    assert_eq!(lock.paths(), ["schema: x", "paths:", "z"]);
    assert_eq!(lock.parent(), None, "an empty parent is no parent");
}

#[test]
fn opaque_entries_are_never_decoded() {
    for name in ["dirs/abc", "sem/gpu/gen", "sem/gen"] {
        let state = decode_one(name, b"\xff\xfe not a record").expect(name);
        assert!(
            matches!(&state.entries[0].record, Record::Opaque(raw) if raw.bytes() == b"\xff\xfe not a record")
        );
    }
}

#[test]
fn nul_in_a_record_is_an_unsupported_format() {
    for name in ["jobs/j", "dirs/abc"] {
        let mut text = lock_text("j", "", "p");
        text.insert(10, 0);
        let result = decode_one(name, &text);
        assert!(
            matches!(&result, Err(ReadError::UnsupportedFormat(_))),
            "{name}: {result:?}"
        );
        assert_eq!(result.unwrap_err().reason(), "store-read");
    }
}

#[test]
fn an_entry_whose_blob_is_missing_is_corrupt() {
    let mut raw = snapshot("sha1", &[("jobs/j", &lock_text("j", "", "p"))]);
    raw.blobs.clear();
    assert!(matches!(decode(&raw), Err(ReadError::Corrupt(_))));
}

// ---------------------------------------------------------------- rejections

#[test]
fn every_bash_rejection_is_refused_with_a_typed_error_and_the_bash_message() {
    for (index, (entry, record, bash, class)) in REJECTIONS.iter().enumerate() {
        let oid = blob_oid("sha1", record);
        let label = format!("case {index}: {entry} {}", record.escape_ascii());
        match decode_one(entry, record) {
            Err(ReadError::Record(error)) => {
                assert_eq!(error.entry, entry.as_bytes(), "{label}");
                assert_eq!(error.oid, oid, "{label}");
                assert_eq!(error.problem.class(), *class, "{label}");
                let detail = format!("refs/locks/{entry}: {}", bash.replace("OID", &oid));
                assert_eq!(error.to_string(), detail, "{label}");
                assert_eq!(ReadError::Record(error).reason(), "store-read", "{label}");
            }
            other => panic!("{label}: {other:?}"),
        }
    }
}

#[test]
fn invalid_utf8_records_are_malformed() {
    for bytes in [
        &b"schema: git-locks/1\njob: j\nholder: \xff\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np"[..],
        b"schema: git-locks/1\njob: j\nholder: \xc0\xaf\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np",
        b"schema: git-locks/1\njob: j\nholder: \xed\xa0\x80\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\np",
        b"schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2\nacquisition: a\npaths:\n\xf4\x90\x80\x80",
    ] {
        match decode_one("jobs/j", bytes) {
            Err(ReadError::Record(error)) => {
                assert_eq!(error.problem, RecordProblem::InvalidUtf8, "{bytes:?}");
                assert_eq!(error.problem.class(), RecordClass::Malformed);
                assert!(error.to_string().ends_with(": record is not valid UTF-8"));
            }
            other => panic!("{bytes:?}: {other:?}"),
        }
    }
}

#[test]
fn the_first_refused_entry_in_snapshot_order_is_reported() {
    let good = lock_text("a", "", "p");
    let raw = snapshot(
        "sha1",
        &[("jobs/a", &good), ("jobs/b", &good), ("zzz", b"x")],
    );
    match decode(&raw) {
        Err(ReadError::Record(error)) => {
            assert_eq!(error.entry, b"jobs/b");
            assert_eq!(error.problem, RecordProblem::DifferentJob);
        }
        other => panic!("{other:?}"),
    }
}

// ---------------------------------------------------------------- property

#[test]
fn arbitrary_bytes_either_decode_with_their_bytes_intact_or_are_refused() {
    const ALPHABET: &[u8] = b"schema: git-locks/12\nsem-slot/paths:job hold acquisition count 0123456789\r\0\xff\xc3\xa9/.";
    let seeds: Vec<Vec<u8>> = vec![
        lock_text("j", "parent: p\nnote: n\n", "a\nb/"),
        META.replace("gpu", "s").into_bytes(),
        SLOT.replace("gpu", "s")
            .replace("trainer", "j")
            .into_bytes(),
        WEIGHTED
            .replace("db", "s")
            .replace("bulk", "j")
            .into_bytes(),
    ];
    let names = [
        "jobs/j",
        "paths/x",
        "sem/s/meta",
        "sem/s/slots/j",
        "dirs/d",
        "sem/s/gen",
    ];
    let mut random = Bytes(0x9E37_79B9_7F4A_7C15);
    let mut decoded = 0;
    for round in 0..20_000 {
        let bytes: Vec<u8> = if round % 2 == 0 {
            // Mutate a valid record: flip, insert or delete a few bytes.
            let mut bytes = seeds[random.below(seeds.len())].clone();
            for _ in 0..=random.below(3) {
                let at = random.below(bytes.len() + 1);
                let byte = ALPHABET[random.below(ALPHABET.len())];
                match random.below(3) {
                    0 if at < bytes.len() => bytes[at] = byte,
                    1 if at < bytes.len() => {
                        bytes.remove(at);
                    }
                    _ => bytes.insert(at, byte),
                }
            }
            bytes
        } else {
            (0..random.below(120))
                .map(|_| ALPHABET[random.below(ALPHABET.len())])
                .collect()
        };
        let name = names[random.below(names.len())];
        let raw = snapshot("sha256", &[(name, &bytes)]);
        match decode(&raw) {
            Ok(state) => {
                if !matches!(state.entries[0].record, Record::Opaque(_)) {
                    decoded += 1;
                }
                assert_eq!(
                    state.entries[0].record.raw().bytes(),
                    bytes,
                    "round {round}"
                );
                assert_eq!(
                    state.entries[0].record.raw().oid(),
                    raw.entries[0].oid,
                    "round {round}"
                );
            }
            Err(error) => assert_eq!(error.reason(), "store-read", "round {round}"),
        }
    }
    assert!(
        decoded > 100,
        "the generator must reach valid typed records too: {decoded}"
    );
}
