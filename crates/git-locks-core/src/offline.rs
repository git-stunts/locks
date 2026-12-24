//! The specific Git operations the offline CLI needs beyond reading and publishing state.

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::{Command, ExitStatus, Output};

use crate::Store;
use crate::git::Runner;

/// Which object inventory to count.
#[derive(Clone, Copy, Debug)]
pub enum ObjectInventory {
    /// All distinct objects the store holds, including unreachable objects.
    All,
    /// Objects reachable from refs, reflogs and the index.
    Reachable,
}

impl Store {
    fn offline_runner(&self) -> Runner {
        Runner::new(&self.git_dir, &self.environment)
    }

    /// Run Git's verbose loose and packed object statistics.
    ///
    /// # Errors
    /// Returns an I/O error if Git cannot run or its output cannot be read.
    pub fn object_statistics(&self) -> io::Result<Output> {
        self.offline_runner().run(&["count-objects", "-v"])
    }

    /// Count the newlines in Git's object listing without buffering its stdout.
    /// Return the count, Git's exit status, and its diagnostic bytes.
    ///
    /// # Errors
    /// Returns an I/O error if Git cannot run or its output cannot be read.
    pub fn count_inventory(
        &self,
        inventory: ObjectInventory,
    ) -> io::Result<(u64, ExitStatus, Vec<u8>)> {
        let args: &[&str] = match inventory {
            ObjectInventory::All => &[
                "cat-file",
                "--batch-all-objects",
                "--batch-check=%(objectname)",
            ],
            ObjectInventory::Reachable => &[
                "rev-list",
                "--objects",
                "--all",
                "--reflog",
                "--indexed-objects",
            ],
        };
        self.offline_runner().count_output_lines(args)
    }

    /// Count the objects reachable from the published state tree alone.
    ///
    /// # Errors
    /// Returns an I/O error if Git cannot run or its output cannot be read.
    pub fn count_root_inventory(&self, root: &str) -> io::Result<(u64, ExitStatus, Vec<u8>)> {
        self.offline_runner().count_output_lines(&[
            "rev-list",
            "--objects",
            "--end-of-options",
            root,
            "--",
        ])
    }

    /// Resolve Git's common and object directories using the maintenance environment.
    ///
    /// # Errors
    /// Returns an I/O error if Git cannot run or its output cannot be read.
    pub fn maintenance_directories(&self) -> io::Result<Output> {
        self.offline_runner().run(&[
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
            "--git-path",
            "objects",
        ])
    }

    /// List the names of every ref in the store.
    ///
    /// # Errors
    /// Returns an I/O error if Git cannot run or its output cannot be read.
    pub fn ref_names(&self) -> io::Result<Output> {
        self.offline_runner()
            .run(&["for-each-ref", "--format=%(refname)"])
    }

    /// List each lock ref beside its object ID, including legacy per-entry refs.
    ///
    /// # Errors
    /// Returns an I/O error if Git cannot run or its output cannot be read.
    pub fn lock_refs(&self) -> io::Result<Output> {
        self.offline_runner().run(&[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/locks/",
        ])
    }

    /// Whether Git can inspect the state ref and establishes it is not symbolic.
    #[must_use]
    pub fn state_ref_is_direct_or_absent(&self) -> bool {
        self.offline_runner()
            .run(&["symbolic-ref", "--quiet", "--no-recurse", crate::STATE_REF])
            .is_ok_and(|output| {
                output.status.code() == Some(1)
                    && output.stdout.is_empty()
                    && output.stderr.is_empty()
            })
    }

    /// Check whether Git can read `oid` from the store.
    #[must_use]
    pub fn has_object(&self, oid: &str) -> bool {
        self.offline_runner()
            .run(&["cat-file", "-e", oid])
            .is_ok_and(|output| output.status.success())
    }

    /// List every leaf of the tree `oid` through Git.
    ///
    /// # Errors
    /// Returns an I/O error if Git cannot run or its output cannot be read.
    pub fn tree_entries(&self, oid: &str) -> io::Result<Output> {
        self.offline_runner().run(&["ls-tree", "-r", oid])
    }

    /// Hash the file at `path` in the store's object format without writing an object.
    ///
    /// # Errors
    /// Returns an I/O error if Git cannot run or its output cannot be read.
    pub fn hash_file(&self, path: &Path) -> io::Result<Output> {
        self.offline_runner().run(&[
            OsStr::new("hash-object"),
            OsStr::new("--no-filters"),
            OsStr::new("--"),
            path.as_os_str(),
        ])
    }

    /// Hash paths named relative to `directory` as Git blobs without writing
    /// any objects. The store path must be absolute.
    ///
    /// # Errors
    /// Returns an I/O error if Git cannot run or cannot accept the paths, or
    /// if its output cannot be read.
    pub fn hash_files_in(&self, directory: &Path, files: &[&[u8]]) -> io::Result<Output> {
        self.offline_runner()
            .in_directory(directory)
            .hash_file_names(files)
    }

    /// Prepare the isolated prune process so the caller can attach it to a
    /// supervised process group and set up its output capture.
    #[must_use]
    pub fn gc_command(&self) -> Command {
        self.offline_runner().gc_command()
    }
}
