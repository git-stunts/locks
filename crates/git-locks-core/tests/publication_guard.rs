//! Real Git transactions exercise ownership during validation and publication.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use git_locks_core::{GuardAcquireError, PublicationGuard, PublicationOutcome, PublicationRefEdit};

struct Repository(PathBuf);

impl Repository {
    fn new(format: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let repository = Self(
            std::env::temp_dir().join(format!("publication-{}-{sequence}", std::process::id())),
        );
        fs::create_dir(&repository.0).expect("create test repository");
        repository.git(&["init", "-q", &format!("--object-format={format}")]);
        repository.git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-qm",
            "fixture",
        ]);
        repository.git(&["worktree", "add", "-q", "--detach", "linked"]);
        repository
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(&self.0)
            .args(args)
            .output()
            .expect("run Git");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("read Git output")
            .trim_end()
            .to_owned()
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn linked_worktrees_share_exclusion_during_authoritative_validation() {
    for format in ["sha1", "sha256"] {
        let repository = Repository::new(format);
        let linked = repository.path().join("linked");
        let alias = linked.join("..").join("linked");
        let producer = PublicationGuard::acquire(repository.path(), "events").expect("producer");
        let oid = repository.git(&["rev-parse", "HEAD"]);
        let edit = PublicationRefEdit::create("refs/test/basis", oid.clone());

        let outcome = producer.publish(&[edit], || {
            assert!(matches!(
                PublicationGuard::acquire(&alias, "events"),
                Err(GuardAcquireError::Contended)
            ));
            let unrelated = PublicationGuard::acquire(&linked, "other").expect("unrelated guard");
            unrelated.abort().expect("release unrelated guard");
            true
        });

        assert_eq!(outcome, PublicationOutcome::Committed);
        assert_eq!(repository.git(&["rev-parse", "refs/test/basis"]), oid);
        let contender = PublicationGuard::acquire(&linked, "events").expect("after commit");
        contender.abort().expect("release acquired guard");
    }
}

#[test]
fn declined_validation_establishes_non_publication() {
    let repository = Repository::new("sha1");
    let producer = PublicationGuard::acquire(repository.path(), "events").expect("producer");
    let oid = repository.git(&["rev-parse", "HEAD"]);
    let edit = PublicationRefEdit::create("refs/test/basis", oid);

    assert_eq!(
        producer.publish(&[edit], || false),
        PublicationOutcome::NotCommitted
    );
    assert!(
        repository
            .git(&["for-each-ref", "refs/test/basis"])
            .is_empty()
    );
    PublicationGuard::acquire(repository.path(), "events")
        .expect("after refusal")
        .abort()
        .expect("release acquired guard");
}
