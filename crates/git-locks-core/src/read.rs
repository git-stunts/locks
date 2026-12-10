//! The state read: one root ref, one recursive tree read, one `cat-file --batch`.
//!
//! Follows `snapshot` in `lib/050-the-snapshot.sh` and steps 1 and 2 of
//! `docs/state-protocol.md`: refuse symbolic authority, legacy per-entry refs,
//! a non-tree root and unreadable objects, then read every entry and blob
//! through one immutable root object ID.

use std::collections::{BTreeMap, BTreeSet};
use std::process::Output;

use crate::batch::{self, valid_oid};
use crate::git::Runner;
use crate::{Entry, ReadError, STATE_REF, Snapshot};

#[derive(Clone, Copy)]
enum Bytes {
    Text,
    Recovery,
}

const NAMESPACE: &str = "refs/locks/";

fn text(output: &[u8]) -> String {
    String::from_utf8_lossy(output).trim_end().to_owned()
}

fn run(git: &Runner, args: &[&str]) -> Result<Output, ReadError> {
    git.run(args)
        .map_err(|error| ReadError::Operational(format!("cannot run git {}: {error}", args[0])))
}

/// The root's object ID, or `None` when the store has no root, and every
/// legacy per-entry ref (entry name and object ID) when `legacy` allows them,
/// as `snapshot` reads them under `SNAP_LEGACY_ALLOWED`. `selected` says store
/// selection already recognized the path as a repository.
fn root(
    git: &Runner,
    selected: bool,
    legacy: bool,
) -> Result<(Option<String>, Vec<Entry>), ReadError> {
    // Direct reads first verify that Git recognizes the repository. An
    // unrecognized path at this stage is an operational error.
    if !selected {
        let recognized = run(git, &["rev-parse", "--git-dir"])?;
        if !recognized.status.success() {
            return Err(ReadError::Operational(format!(
                "the store is not a Git repository: {}",
                text(&recognized.stderr)
            )));
        }
    }
    let listing = run(
        git,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname) %(symref)",
            NAMESPACE,
        ],
    )?;
    // A failed enumeration is a state authority error. Git can fail here if
    // packed-refs is malformed or the repository disappeared after selection.
    if !listing.status.success() {
        return Err(ReadError::Authority(format!(
            "cannot enumerate state refs: {}",
            text(&listing.stderr)
        )));
    }
    // Git warns about, and omits, a broken ref under the namespace.
    if !listing.stderr.is_empty() {
        return Err(ReadError::Authority(format!(
            "unreadable state ref: {}",
            text(&listing.stderr)
        )));
    }
    // Enumeration omits dangling and cyclic symbolic refs. Inspect the root
    // itself without following it before treating an omitted root as absent.
    let symbolic = run(git, &["symbolic-ref", "--quiet", "--no-recurse", STATE_REF])?;
    match symbolic.status.code() {
        Some(0) => {
            return Err(ReadError::Authority(
                "state authority must use a direct ref, not a symbolic ref".into(),
            ));
        }
        Some(1) if symbolic.stdout.is_empty() && symbolic.stderr.is_empty() => {}
        _ => {
            return Err(ReadError::Authority(format!(
                "cannot inspect state root: {}{}",
                text(&symbolic.stdout),
                text(&symbolic.stderr)
            )));
        }
    }
    let rows = String::from_utf8(listing.stdout)
        .map_err(|_| ReadError::Authority("a ref name under refs/locks/ is not UTF-8".into()))?;
    let mut found = None;
    let mut entries = Vec::new();
    for row in rows.lines().filter(|row| !row.is_empty()) {
        let fields: Vec<&str> = row.split(' ').collect();
        let [name, oid, symref] = fields.as_slice() else {
            return Err(ReadError::Operational(format!(
                "for-each-ref line does not parse: {row}"
            )));
        };
        if !valid_oid(oid) {
            return Err(ReadError::Operational(format!(
                "for-each-ref line does not parse: {row}"
            )));
        }
        if !symref.is_empty() {
            return Err(ReadError::Authority(
                "state authority must use direct refs, not symbolic refs".into(),
            ));
        }
        if *name != STATE_REF {
            if !legacy {
                return Err(ReadError::Authority(format!(
                    "legacy per-entry ref {name}; migrate the store before use"
                )));
            }
            let entry = name.strip_prefix(NAMESPACE).unwrap_or(name);
            entries.push(Entry {
                mode: "100644".into(),
                kind: "blob".into(),
                oid: (*oid).to_owned(),
                name: entry.as_bytes().to_vec(),
            });
            continue;
        }
        if found.replace((*oid).to_owned()).is_some() {
            return Err(ReadError::Authority("duplicate state root".into()));
        }
    }
    if found.is_some() && !entries.is_empty() {
        return Err(ReadError::Authority(
            "state root and legacy refs coexist; restore the store before use".into(),
        ));
    }
    // Importing an invalid name would publish a root that every later read refuses.
    if let Some(entry) = entries.iter().find(|entry| !valid_name(&entry.name)) {
        return Err(ReadError::UnsupportedFormat(format!(
            "invalid legacy state entry name {}",
            String::from_utf8_lossy(&entry.name)
        )));
    }
    Ok((found, entries))
}

/// The entry name rule of the Bash `snapshot`: `^[A-Za-z0-9][A-Za-z0-9._/-]*$`
/// with no `.` or `..` component and no empty component.
pub fn valid_name(name: &[u8]) -> bool {
    let Some(first) = name.first() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && name
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'/' | b'-'))
        && name
            .split(|byte| *byte == b'/')
            .all(|part| !matches!(part, b"" | b"." | b".."))
}

/// Parse `ls-tree -r -z` output: `<mode> SP <type> SP <oid> TAB <name> NUL`,
/// refusing every entry the Bash `snapshot` refuses during its read.
fn entries(listing: &[u8]) -> Result<Vec<Entry>, ReadError> {
    let mut entries = Vec::new();
    let mut names = BTreeSet::new();
    for row in listing
        .split(|byte| *byte == 0)
        .filter(|row| !row.is_empty())
    {
        let malformed = || ReadError::Corrupt(format!("ls-tree row does not parse: {}", text(row)));
        let tab = row
            .iter()
            .position(|byte| *byte == b'\t')
            .ok_or_else(malformed)?;
        let meta = std::str::from_utf8(&row[..tab]).map_err(|_| malformed())?;
        let fields: Vec<&str> = meta.split(' ').collect();
        let [mode, kind, oid] = fields.as_slice() else {
            return Err(malformed());
        };
        if !valid_oid(oid) {
            return Err(malformed());
        }
        let name = &row[tab + 1..];
        if *mode != "100644" || *kind != "blob" {
            return Err(ReadError::UnsupportedFormat(format!(
                "state entry {} is a {mode} {kind}, not an ordinary record blob",
                text(name)
            )));
        }
        if !valid_name(name) {
            return Err(ReadError::UnsupportedFormat(format!(
                "invalid state entry name {}",
                text(name)
            )));
        }
        if !names.insert(name) {
            return Err(ReadError::Corrupt(format!(
                "duplicate state entry {}",
                text(name)
            )));
        }
        entries.push(Entry {
            mode: (*mode).to_owned(),
            kind: (*kind).to_owned(),
            oid: (*oid).to_owned(),
            name: name.to_vec(),
        });
    }
    Ok(entries)
}

pub fn read_state(git: &Runner, selected: bool) -> Result<Snapshot, ReadError> {
    match root(git, selected, false)? {
        (Some(root), _) => tree(git, root, Bytes::Text),
        (None, _) => Ok(Snapshot::default()),
    }
}

/// The entries and blobs of the tree `root`.
fn tree(git: &Runner, root: String, bytes: Bytes) -> Result<Snapshot, ReadError> {
    let kind = run(git, &["cat-file", "-t", &root])?;
    if !kind.status.success() {
        return Err(ReadError::Corrupt(format!(
            "cannot read state root {root}: {}",
            text(&kind.stderr)
        )));
    }
    if text(&kind.stdout) != "tree" {
        return Err(ReadError::UnsupportedFormat(format!(
            "state root {root} is not a tree"
        )));
    }
    let listing = run(git, &["ls-tree", "-r", "-z", &root])?;
    if !listing.status.success() {
        return Err(ReadError::Corrupt(format!(
            "cannot read state tree {root}: {}",
            text(&listing.stderr)
        )));
    }
    let entries = entries(&listing.stdout)?;
    if entries.iter().any(|entry| entry.oid.len() != root.len()) {
        return Err(ReadError::Corrupt(
            "state entries and root use different object formats".into(),
        ));
    }
    let blobs = blobs(git, &entries, bytes)?;
    Ok(Snapshot {
        root: Some(root),
        entries,
        blobs,
    })
}

/// A store's state as `migrate` reads it: its root, as [`read_state`] reads
/// it, or, with no root, every legacy per-entry ref under `refs/locks/` as an
/// entry named by the ref without that prefix, with no root. A root beside
/// legacy refs is refused, and so is a legacy name outside the entry rule.
pub fn read_legacy_state(git: &Runner, selected: bool) -> Result<Snapshot, ReadError> {
    let (root, entries) = root(git, selected, true)?;
    if let Some(root) = root {
        return tree(git, root, Bytes::Text);
    }
    let blobs = blobs(git, &entries, Bytes::Text)?;
    Ok(Snapshot {
        root: None,
        entries,
        blobs,
    })
}

/// The offline read: preserve every byte so the recovery classifier can name
/// an unreadable record without relaxing an ordinary reader's checks.
pub fn read_recovery_state(git: &Runner, selected: bool) -> Result<Snapshot, ReadError> {
    let (root, entries) = root(git, selected, true)?;
    if let Some(root) = root {
        return tree(git, root, Bytes::Recovery);
    }
    let blobs = blobs(git, &entries, Bytes::Recovery)?;
    Ok(Snapshot {
        root: None,
        entries,
        blobs,
    })
}

/// The bytes of every distinct blob `entries` name, from one `cat-file
/// --batch`, refusing a non-blob, a short read and a NUL byte.
fn blobs(
    git: &Runner,
    entries: &[Entry],
    policy: Bytes,
) -> Result<BTreeMap<String, Vec<u8>>, ReadError> {
    let requested: Vec<String> = entries
        .iter()
        .map(|entry| entry.oid.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut blobs = BTreeMap::default();
    if !requested.is_empty() {
        let mut input = requested.join("\n").into_bytes();
        input.push(b'\n');
        let output = git
            .run_with_input(&["cat-file", "--batch"], input)
            .map_err(|error| ReadError::Operational(format!("cannot run git cat-file: {error}")))?;
        if !output.status.success() {
            return Err(ReadError::Corrupt(format!(
                "cat-file --batch failed: {}",
                text(&output.stderr)
            )));
        }
        blobs = batch::parse(&output.stdout, &requested)?;
    }
    // The Bash reader cannot hold a NUL byte in a record and refuses it.
    if matches!(policy, Bytes::Text)
        && let Some(oid) = blobs
            .iter()
            .find_map(|(oid, bytes)| bytes.contains(&0).then_some(oid))
    {
        return Err(ReadError::UnsupportedFormat(format!(
            "record {oid} contains a NUL byte"
        )));
    }
    Ok(blobs)
}
