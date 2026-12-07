//! Fault schedules for a real Git child behind an instrumented pipe.

use super::*;

struct TestRepository(std::path::PathBuf);

impl Drop for TestRepository {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl TestRepository {
    fn new(suffix: &str) -> Self {
        let directory = std::env::temp_dir().join(format!(
            "git-locks-publication-{}-{suffix}",
            std::process::id()
        ));
        std::fs::create_dir(&directory).expect("create test repository directory");
        let repository = Self(directory);
        git_text(
            repository
                .runner()
                .run(&["init", "-q"])
                .expect("run git init"),
        )
        .expect("initialize repository");
        repository
    }

    fn runner(&self) -> Runner {
        let environment: Vec<_> = std::env::vars_os().collect();
        Runner::without_repository(&environment).in_directory(&self.0)
    }
}

#[test]
fn losing_the_commit_acknowledgment_retains_the_claim() {
    let repository = TestRepository::new("lost");
    let git = repository.runner();
    let oid = git_text(
        git.run_with_input(&["hash-object", "-w", "--stdin"], b"candidate".to_vec())
            .expect("write candidate"),
    )
    .expect("candidate object ID");
    let guard = PublicationGuard::acquire(&repository.0, "events").expect("acquire guard");
    let edit = PublicationRefEdit::create("refs/test/basis", &oid);
    let outcome = guard.publish_using(
        &[edit],
        || true,
        |_| {
            let mut filter = Command::new("sh");
            filter.current_dir(&repository.0).args([
                "-c",
                r#"git update-ref --no-deref --stdin | while IFS= read -r line; do
                case "$line" in
                    "commit: ok") ;;
                    *) printf '%s\n' "$line" ;;
                esac
            done"#,
            ]);
            filter.stdout(Stdio::piped());
            filter
        },
    );
    assert_eq!(outcome, PublicationOutcome::Indeterminate);
    assert_eq!(
        git_text(
            git.run(&["rev-parse", "refs/test/basis"])
                .expect("read basis")
        )
        .expect("committed basis"),
        oid
    );
    assert!(matches!(
        PublicationGuard::acquire(&repository.0, "events"),
        Err(GuardAcquireError::Contended)
    ));
}

#[test]
fn orphaned_git_transactions_retain_exclusion_until_their_outcome() {
    assert_orphaned_transaction("before", "prepared\n", "aborted\n", false);
    assert_orphaned_transaction("after", "dispatched\n", "committed\n", true);
}

fn assert_orphaned_transaction(phase: &str, pending: &str, finished: &str, published: bool) {
    let repository = TestRepository::new(phase);
    let git = repository.runner();
    let barrier = repository.0.join("barrier");
    let resume = repository.0.join("resume");
    assert!(
        Command::new("mkfifo")
            .args([&barrier, &resume])
            .status()
            .expect("create fixture barriers")
            .success()
    );
    let mut caller = Command::new(std::env::current_exe().expect("test executable"))
        .args([
            "--ignored",
            "--exact",
            "publication_guard::tests::orphaned_caller_fixture",
        ])
        .env("GIT_LOCKS_TEST_ORPHAN_REPO", &repository.0)
        .env("GIT_LOCKS_TEST_ORPHAN_PHASE", phase)
        .stdout(Stdio::null())
        .spawn()
        .expect("start a publication caller");
    expect_barrier(&barrier, pending);

    caller.kill().expect("interrupt the caller");
    assert!(!caller.wait().expect("join interrupted caller").success());
    let inspected = PublicationGuardRecovery::inspect(&repository.0, "events")
        .expect("inspect orphaned claim")
        .expect("claim survives caller");
    assert!(inspected.revoke().is_err());
    assert!(matches!(
        PublicationGuard::acquire(&repository.0, "events"),
        Err(GuardAcquireError::Contended)
    ));
    assert!(
        !git.run(&["show-ref", "--verify", "--quiet", "refs/test/basis"])
            .expect("inspect unpublished basis")
            .status
            .success()
    );

    writeln!(
        File::options()
            .write(true)
            .open(&resume)
            .expect("open commit barrier"),
        "go"
    )
    .expect("resume orphaned Git child");
    expect_barrier(&barrier, finished);
    assert_eq!(
        git.run(&["show-ref", "--verify", "--quiet", "refs/test/basis"])
            .expect("inspect terminal basis")
            .status
            .success(),
        published
    );
    PublicationGuardRecovery::inspect(&repository.0, "events")
        .expect("inspect terminal claim")
        .expect("terminal claim remains for recovery")
        .revoke()
        .expect("release the exact reconciled claim");
    PublicationGuard::acquire(&repository.0, "events")
        .expect("new owner after publication ends")
        .abort()
        .expect("release new owner");
}

fn expect_barrier(path: &Path, expected: &str) {
    let mut event = String::new();
    BufReader::new(File::open(path).expect("open fixture barrier"))
        .read_line(&mut event)
        .expect("read fixture barrier");
    assert_eq!(event, expected);
}

#[test]
#[ignore = "subprocess fixture for the orphaned-publication test"]
fn orphaned_caller_fixture() {
    let directory =
        std::env::var_os("GIT_LOCKS_TEST_ORPHAN_REPO").expect("repository from fixture supervisor");
    let repository = Path::new(&directory);
    let phase = std::env::var_os("GIT_LOCKS_TEST_ORPHAN_PHASE").expect("interruption phase");
    let environment: Vec<_> = std::env::vars_os().collect();
    let git = Runner::without_repository(&environment).in_directory(repository);
    let oid = git_text(
        git.run_with_input(&["hash-object", "-w", "--stdin"], b"orphan".to_vec())
            .expect("write candidate"),
    )
    .expect("candidate object ID");
    let guard = PublicationGuard::acquire(repository, "events").expect("acquire guard");
    let edit = PublicationRefEdit::create("refs/test/basis", oid);
    let outcome = guard.publish_using(
        &[edit],
        || true,
        |_| {
            let mut proxy = Command::new("sh");
            proxy.current_dir(repository).args([
                "-c",
                r#"set -eu
            mkfifo commands replies
            git update-ref --no-deref --stdin <commands >replies &
            git_pid=$!
            exec 3>commands
            exec 4<replies
            while IFS= read -r line; do
                case "$line" in
                    start|prepare)
                        printf '%s\n' "$line" >&3
                        IFS= read -r reply <&4
                        if [ "$line" = prepare ] && [ "$1" = before ]; then
                            printf '%s\n' prepared >barrier
                            IFS= read -r resume_request <resume
                            exec 3>&-
                            wait "$git_pid"
                            printf '%s\n' aborted >barrier
                            break
                        fi
                        printf '%s\n' "$reply"
                        ;;
                    commit)
                        printf '%s\n' dispatched >barrier
                        IFS= read -r continue <resume
                        printf '%s\n' "$line" >&3
                        exec 3>&-
                        IFS= read -r reply <&4
                        test "$reply" = "commit: ok"
                        wait "$git_pid"
                        printf '%s\n' committed >barrier
                        break
                        ;;
                    *) printf '%s\n' "$line" >&3 ;;
                esac
            done"#,
                "publication-guard-fixture",
            ]);
            proxy.arg(phase);
            proxy.stdout(Stdio::piped());
            proxy
        },
    );
    panic!("fixture supervisor failed to interrupt publication: {outcome:?}");
}
