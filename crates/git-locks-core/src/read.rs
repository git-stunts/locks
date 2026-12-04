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

const NAMESPACE: &str = "refs/locks/";

fn text(output: &[u8]) -> String {
    String::from_utf8_lossy(output).trim_end().to_owned()
}

fn run(git: &Runner, args: &[&str]) -> Result<Output, ReadError> {
    git.run(args)
        .map_err(|error| ReadError::Operational(format!("cannot run git {}: {error}", args[0])))
}

/// The root's object ID, or `None` when the store has no root.
fn root(git: &Runner) -> Result<Option<String>, ReadError> {
    let listing = run(
        git,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname) %(symref)",
            NAMESPACE,
        ],
    )?;
    if !listing.status.success() {
        return Err(ReadError::Operational(format!(
            "for-each-ref failed: {}",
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
        .map_err(|_| ReadError::Operational("for-each-ref output is not UTF-8".into()))?;
    let mut found = None;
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
            return Err(ReadError::Authority(format!(
                "legacy per-entry ref {name}; migrate the store before use"
            )));
        }
        if found.replace((*oid).to_owned()).is_some() {
            return Err(ReadError::Authority("duplicate state root".into()));
        }
    }
    Ok(found)
}

/// Parse `ls-tree -r -z` output: `<mode> SP <type> SP <oid> TAB <name> NUL`.
fn entries(listing: &[u8]) -> Result<Vec<Entry>, ReadError> {
    let mut entries = Vec::new();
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
        if *kind != "blob" {
            return Err(ReadError::UnsupportedFormat(format!(
                "state entry {} is a {kind}, not a blob",
                text(&row[tab + 1..])
            )));
        }
        entries.push(Entry {
            mode: (*mode).to_owned(),
            kind: (*kind).to_owned(),
            oid: (*oid).to_owned(),
            name: row[tab + 1..].to_vec(),
        });
    }
    Ok(entries)
}

pub fn read_state(git: &Runner) -> Result<Snapshot, ReadError> {
    let Some(root) = root(git)? else {
        return Ok(Snapshot::default());
    };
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
    Ok(Snapshot {
        root: Some(root),
        entries,
        blobs,
    })
}
