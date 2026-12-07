//! Real Git transactions exercise ownership during validation and publication.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use git_locks_core::{
    GuardAcquireError, PublicationGuard, PublicationGuardRecovery, PublicationOutcome,
    PublicationRefEdit,
};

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
        let alias = repository.path().join("alias");
        symlink(&linked, &alias).expect("alias linked worktree");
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

#[test]
fn revocation_prevents_a_delayed_owner_from_preparing() {
    let repository = Repository::new("sha1");
    let old = PublicationGuard::acquire(repository.path(), "events").expect("acquire old");
    let recovery = PublicationGuardRecovery::inspect(repository.path(), "events")
        .expect("inspect current claim")
        .expect("claim exists");
    recovery.revoke().expect("revoke an abandoned claim");
    let new = PublicationGuard::acquire(repository.path(), "events").expect("acquire replacement");
    let oid = repository.git(&["rev-parse", "HEAD"]);
    let stale = PublicationRefEdit::create("refs/test/stale", oid.clone());
    assert_eq!(
        old.publish(&[stale], || true),
        PublicationOutcome::NotCommitted
    );
    assert!(
        repository
            .git(&["for-each-ref", "refs/test/stale"])
            .is_empty()
    );
    assert!(matches!(
        PublicationGuard::acquire(repository.path(), "events"),
        Err(GuardAcquireError::Contended)
    ));
    let current = PublicationRefEdit::create("refs/test/current", oid.clone());
    assert_eq!(
        new.publish(&[current], || true),
        PublicationOutcome::Committed
    );
    assert_eq!(repository.git(&["rev-parse", "refs/test/current"]), oid);
}

#[test]
fn revocation_cannot_cross_a_prepared_publication() {
    let repository = Repository::new("sha256");
    repository.git(&["config", "--local", "core.filesRefLockTimeout", "-1"]);
    let owner = PublicationGuard::acquire(repository.path(), "events").expect("acquire owner");
    let record = repository.git(&[
        "for-each-ref",
        "--format=%(refname) %(objectname)",
        "refs/git-locks-publication/",
    ]);
    let (claim, token) = record.split_once(' ').expect("one claim ref");
    let oid = repository.git(&["rev-parse", "HEAD"]);
    let mut child = Command::new("git")
        .current_dir(repository.path())
        .args(["update-ref", "--no-deref", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start prepared publisher");
    let mut input = child.stdin.take().expect("transaction input");
    writeln!(
        input,
        "start\nverify {claim} {token}\ncreate refs/test/basis {oid}\nprepare"
    )
    .expect("prepare publication");
    let mut output = BufReader::new(child.stdout.take().expect("transaction output"));
    for expected in ["start: ok\n", "prepare: ok\n"] {
        let mut line = String::new();
        output
            .read_line(&mut line)
            .expect("read transaction barrier");
        assert_eq!(line, expected);
    }

    let recovery = PublicationGuardRecovery::inspect(repository.path(), "events")
        .expect("inspect held claim")
        .expect("claim exists");
    assert!(recovery.revoke().is_err());
    assert!(matches!(
        PublicationGuard::acquire(repository.path(), "events"),
        Err(GuardAcquireError::Contended)
    ));
    assert!(
        repository
            .git(&["for-each-ref", "refs/test/basis"])
            .is_empty()
    );

    writeln!(input, "commit").expect("commit publication");
    drop(input);
    let mut line = String::new();
    output
        .read_line(&mut line)
        .expect("read commit acknowledgment");
    assert_eq!(line, "commit: ok\n");
    assert!(child.wait().expect("join Git").success());
    assert_eq!(repository.git(&["rev-parse", "refs/test/basis"]), oid);
    owner.abort().expect("release intact claim");
}

#[test]
fn resource_names_are_local_to_the_repository() {
    let left = Repository::new("sha1");
    let right = Repository::new("sha1");
    let owner = PublicationGuard::acquire(left.path(), "events").expect("left owner");
    let independent = PublicationGuard::acquire(right.path(), "events").expect("right owner");
    independent.abort().expect("release right owner");
    owner.abort().expect("release left owner");
}

#[test]
fn refuses_a_repository_with_an_unsupported_ref_backend() {
    let repository = Repository::new("sha1");
    repository.git(&["config", "--local", "extensions.refStorage", "unsupported"]);
    assert!(matches!(
        PublicationGuard::acquire(repository.path(), "events"),
        Err(GuardAcquireError::Unsupported)
    ));
}

#[test]
fn edits_cannot_mutate_the_admission_or_lease_namespaces() {
    let repository = Repository::new("sha1");
    let oid = repository.git(&["rev-parse", "HEAD"]);
    for name in ["refs/locks/state", "refs/GIT-LOCKS-PUBLICATION/fake"] {
        let owner = PublicationGuard::acquire(repository.path(), "events").expect("acquire");
        let edit = PublicationRefEdit::create(name, oid.clone());
        assert_eq!(
            owner.publish(&[edit], || true),
            PublicationOutcome::NotCommitted
        );
        assert!(repository.git(&["for-each-ref", name]).is_empty());
    }
}

#[test]
fn a_git_directory_with_a_trailing_newline_preserves_its_identity() {
    let repository = Repository::new("sha1");
    repository.git(&["init", "-q", "--bare", "bare.git"]);
    repository.git(&["init", "-q", "--bare", "bare.git\n"]);

    let newline = PublicationGuard::acquire(&repository.path().join("bare.git\n"), "events")
        .expect("newline");
    let adjacent =
        PublicationGuard::acquire(&repository.path().join("bare.git"), "events").expect("adjacent");

    adjacent.abort().expect("release adjacent owner");
    newline.abort().expect("release newline owner");
}

#[test]
fn a_repository_guard_refuses_worktree_private_edits() {
    let repository = Repository::new("sha1");
    let linked = repository.path().join("linked");
    let oid = repository.git(&["rev-parse", "HEAD"]);

    for name in [
        "refs/worktree/basis",
        "refs/bisect/test",
        "refs/rewritten/test",
    ] {
        let owner = PublicationGuard::acquire(&linked, "events").expect("acquire");
        let edit = PublicationRefEdit::create(name, oid.clone());
        assert_eq!(
            owner.publish(&[edit], || true),
            PublicationOutcome::NotCommitted
        );
        assert!(repository.git(&["for-each-ref", name]).is_empty());
    }
}

#[test]
fn existing_lease_commands_accept_a_repository_with_an_active_publication_claim() {
    let repository = Repository::new("sha1");
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin/git-locks");
    let locks = |args: &[&str]| {
        Command::new(&bin)
            .current_dir(repository.path())
            .env("GIT_LOCKS_STORE", "self")
            .env("GIT_LOCKS_TEST_HOOKS", "1")
            .env("GIT_LOCKS_NOW", "1000000")
            .args(args)
            .output()
            .expect("run the installed-reference implementation")
    };
    let claim = locks(&["claim", "--job", "test", "--holder", "test", "docs"]);
    assert!(
        claim.status.success(),
        "{}",
        String::from_utf8_lossy(&claim.stderr)
    );
    let guard = PublicationGuard::acquire(repository.path(), "events").expect("publication guard");
    let lease = locks(&["list"]);
    assert!(
        lease.status.success(),
        "{}",
        String::from_utf8_lossy(&lease.stderr)
    );
    assert!(String::from_utf8_lossy(&lease.stdout).contains("\"job\":\"test\""));
    guard.abort().expect("release publication guard");
}

#[test]
fn recovery_ignores_git_revision_lookup_aliases() {
    let repository = Repository::new("sha1");
    let guard = PublicationGuard::acquire(repository.path(), "events").expect("publication guard");
    let name = repository.git(&[
        "for-each-ref",
        "--format=%(refname)",
        "refs/git-locks-publication/",
    ]);
    guard.abort().expect("release publication guard");
    let oid = repository.git(&["rev-parse", "HEAD"]);
    repository.git(&["update-ref", &format!("refs/{name}"), &oid]);

    assert!(
        PublicationGuardRecovery::inspect(repository.path(), "events")
            .expect("inspect exact ref")
            .is_none()
    );
}
