//! The backup proof for offline recovery. A verified copy is bound to the
//! sorted paths, kinds, permissions, lengths, and content IDs of its input.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use git_locks_core::Store;

use crate::environment::Environment;
use crate::maintenance::{shell_quoted, space};
use crate::text::display;

#[derive(Debug)]
pub(super) struct BackupPaths {
    pub(super) directory: PathBuf,
    pub(super) receipt: PathBuf,
}

#[derive(Debug)]
pub(super) struct Proof {
    pub(super) files: usize,
    pub(super) bytes: u64,
    pub(super) digest: String,
}

/// Why the copy did not yield a usable backup, with the location the Bash
/// recovery refusal describes.
pub(super) struct Failure {
    pub(super) subject: String,
    pub(super) detail: String,
}

impl BackupPaths {
    /// Make a new copy and independently enumerate and hash both trees. A
    /// failed copy stays at its destination for the operator to inspect.
    pub(super) fn make(
        &self,
        environment: &Environment,
        store: &Store,
        physical: &Path,
    ) -> Result<Proof, Failure> {
        let failure = |path: &Path, detail: String| Failure {
            subject: display(path.as_os_str().as_bytes()),
            detail,
        };
        let before = manifest(store, physical).map_err(|_| {
            failure(
                physical,
                "the store holds a special file or cannot be read; nothing was copied".to_owned(),
            )
        })?;
        let parent = self.directory.parent().ok_or_else(|| {
            failure(
                &self.directory,
                "the backup has no parent directory".to_owned(),
            )
        })?;
        let (need, available) = space(environment, physical, parent).map_err(|(need, free)| {
            failure(&self.directory, format!("cannot measure the store (du: '{need}') or the free space (df: '{free}'); nothing was copied"))
        })?;
        if need > available {
            return Err(failure(
                &self.directory,
                format!(
                    "the backup needs {need} KiB and its filesystem has {available} KiB free; nothing was copied"
                ),
            ));
        }
        copy(environment, physical, &self.directory).map_err(|detail| {
            failure(
                &self.directory,
                format!(
                    "the copy failed and is left for inspection; the store is untouched: {detail}"
                ),
            )
        })?;
        if !fs::symlink_metadata(&self.directory).is_ok_and(|metadata| metadata.is_dir())
            || !manifest(store, &self.directory).is_ok_and(|after| after == before)
        {
            return Err(failure(&self.directory, "the copy differs from the store and is left for inspection; the store is untouched".to_owned()));
        }
        let digest = store.hash(&before.rows).map_err(|error| {
            failure(
                &self.directory,
                format!("cannot hash the backup manifest: {error}"),
            )
        })?;
        Ok(Proof {
            files: before.files,
            bytes: before.bytes,
            digest,
        })
    }
}

fn copy(environment: &Environment, source: &Path, destination: &Path) -> Result<(), String> {
    let command = Command::new("cp")
        .env_clear()
        .envs(environment.variables().iter().cloned())
        .env("LC_ALL", "C")
        .args(["-PRp", "--"])
        .arg(source)
        .arg(destination)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| error.to_string())?;
    if command.status.success() {
        Ok(())
    } else {
        let mut said = command.stdout;
        said.extend_from_slice(&command.stderr);
        Err(display(said.trim_ascii_end()))
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Manifest {
    rows: Vec<u8>,
    files: usize,
    bytes: u64,
}

#[derive(Debug)]
enum Node {
    Directory(u32),
    File { mode: u32, bytes: u64 },
    Link(PathBuf),
}

fn entries(root: &Path) -> io::Result<BTreeMap<Vec<u8>, Node>> {
    let mut entries = BTreeMap::new();
    let mut pending = vec![PathBuf::from(".")];
    while let Some(relative) = pending.pop() {
        let name = relative.as_os_str().as_bytes();
        if name.contains(&b'\n') {
            return Err(io::Error::other("a backup path contains a newline"));
        }
        let absolute = root.join(&relative);
        let metadata = fs::symlink_metadata(&absolute)?;
        let mode = metadata.mode() & 0o7777;
        let node = if metadata.is_symlink() {
            Node::Link(fs::read_link(&absolute)?)
        } else if metadata.is_dir() {
            for child in fs::read_dir(&absolute)? {
                pending.push(relative.join(child?.file_name()));
            }
            Node::Directory(mode)
        } else if metadata.is_file() {
            Node::File {
                mode,
                bytes: metadata.size(),
            }
        } else {
            return Err(io::Error::other(
                "a backup entry is not a directory, regular file or symbolic link",
            ));
        };
        entries.insert(name.to_vec(), node);
    }
    Ok(entries)
}

fn manifest(store: &Store, directory: &Path) -> io::Result<Manifest> {
    let entries = entries(directory)?;
    let files: Vec<&[u8]> = entries
        .iter()
        .filter_map(|(path, node)| matches!(node, Node::File { .. }).then_some(path.as_slice()))
        .collect();
    let hashes = file_hashes(store, directory, &files)?;
    let mut hashes = hashes.lines();
    let mut manifest = Manifest {
        rows: Vec::new(),
        files: files.len(),
        bytes: 0,
    };
    for (path, node) in entries {
        match node {
            Node::Directory(mode) => write!(manifest.rows, "d {mode:o} ")?,
            Node::Link(target) => write!(
                manifest.rows,
                "l {} ",
                shell_quoted(target.as_os_str().as_bytes())
            )?,
            Node::File { mode, bytes } => {
                let hash = hashes
                    .next()
                    .ok_or_else(|| io::Error::other("missing backup file hash"))?;
                manifest.bytes = manifest
                    .bytes
                    .checked_add(bytes)
                    .ok_or_else(|| io::Error::other("backup size overflow"))?;
                write!(manifest.rows, "f {mode:o} {bytes} {hash} ")?;
            }
        }
        manifest.rows.extend_from_slice(&path);
        manifest.rows.push(b'\n');
    }
    if hashes.next().is_some() {
        return Err(io::Error::other("too many backup file hashes"));
    }
    writeln!(manifest.rows, "{} {}", manifest.files, manifest.bytes)?;
    Ok(manifest)
}

fn file_hashes(store: &Store, directory: &Path, files: &[&[u8]]) -> io::Result<String> {
    if files.is_empty() {
        return Ok(String::new());
    }
    let mut child = store
        .git_command(&["hash-object", "--no-filters", "--stdin-paths"])
        .current_dir(directory)
        .stdin(Stdio::piped())
        .spawn()?;
    let input = child.stdin.take();
    let (output, sent) = std::thread::scope(|scope| {
        let sender = scope.spawn(|| {
            let mut input = input.ok_or_else(|| io::Error::other("missing hash-object stdin"))?;
            for name in files {
                input.write_all(name)?;
                input.write_all(b"\n")?;
            }
            Ok::<_, io::Error>(())
        });
        let output = child.wait_with_output();
        (output, sender.join())
    });
    sent.map_err(|_| io::Error::other("backup hash input worker failed"))??;
    let output = output?;
    if !output.status.success() || !output.stderr.is_empty() {
        return Err(io::Error::other("Git could not hash a backup file"));
    }
    let hashes = String::from_utf8(output.stdout).map_err(io::Error::other)?;
    if !hashes.lines().all(|hash| {
        matches!(hash.len(), 40 | 64)
            && hash
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    }) {
        return Err(io::Error::other("Git returned an invalid backup file hash"));
    }
    Ok(hashes)
}
