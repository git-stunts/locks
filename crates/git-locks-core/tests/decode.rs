//! The record decoder on raw snapshots built in memory. No test here runs Git:
//! object IDs come from the SHA-1 and SHA-256 implementations below, checked
//! against Git's well-known blob IDs.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use git_locks_core::{
    Entry, LockRecord, ReadError, Record, RecordClass, RecordProblem, Snapshot, State, decode,
};

mod support {
    pub mod rejections;
}
use support::rejections::REJECTIONS;

// ---------------------------------------------------------------- object IDs

#[expect(
    clippy::many_single_char_names,
    reason = "the working variables of FIPS 180-4"
)]
fn sha1(message: &[u8]) -> Vec<u8> {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    for block in padded(message).chunks(64) {
        let mut w = [0u32; 80];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes(word.try_into().expect("4 bytes"));
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (state, value) in h.iter_mut().zip([a, b, c, d, e]) {
            *state = state.wrapping_add(value);
        }
    }
    h.iter().flat_map(|word| word.to_be_bytes()).collect()
}

const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

#[expect(
    clippy::many_single_char_names,
    reason = "the working variables of FIPS 180-4"
)]
fn sha256(message: &[u8]) -> Vec<u8> {
    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];
    for block in padded(message).chunks(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes(word.try_into().expect("4 bytes"));
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for (k, word) in SHA256_K.iter().zip(w) {
            let [a, b, c, d, e, f, g, hh] = v;
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(*k)
                .wrapping_add(word);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
        }
        for (state, value) in h.iter_mut().zip(v) {
            *state = state.wrapping_add(value);
        }
    }
    h.iter().flat_map(|word| word.to_be_bytes()).collect()
}

/// Merkle-Damgard padding; both SHA-1 and SHA-256 use a big-endian bit length.
fn padded(message: &[u8]) -> Vec<u8> {
    let mut data = message.to_vec();
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    let bits = u64::try_from(message.len()).expect("length") * 8;
    data.extend_from_slice(&bits.to_be_bytes());
    data
}

const FORMATS: [&str; 2] = ["sha1", "sha256"];

/// Git's blob object ID: the hash of `blob <size>\0` and the bytes.
fn blob_oid(format: &str, bytes: &[u8]) -> String {
    let mut object = format!("blob {}\0", bytes.len()).into_bytes();
    object.extend_from_slice(bytes);
    let digest = if format == "sha1" {
        sha1(&object)
    } else {
        sha256(&object)
    };
    digest.iter().fold(String::new(), |mut hex, byte| {
        write!(hex, "{byte:02x}").expect("write to a String");
        hex
    })
}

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

/// A raw snapshot of `(entry, record)` rows, as `Store::read_state` returns one.
fn snapshot(format: &str, rows: &[(&str, &[u8])]) -> Snapshot {
    let mut entries = Vec::new();
    let mut blobs = BTreeMap::new();
    for (name, bytes) in rows {
        let oid = blob_oid(format, bytes);
        blobs.insert(oid.clone(), bytes.to_vec());
        entries.push(Entry {
            mode: "100644".into(),
            kind: "blob".into(),
            oid,
            name: name.as_bytes().to_vec(),
        });
    }
    Snapshot {
        root: Some(blob_oid(format, b"the root tree stands in here")),
        entries,
        blobs,
    }
}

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
        let label = format!("case {index}: {entry} {}", String::from_utf8_lossy(record));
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

/// A deterministic generator: xorshift64*, so a failure names its seed.
struct Bytes(u64);

impl Bytes {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(bound).expect("bound")).expect("index")
    }
}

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
