//! `git-locks-preview`: the non-default Rust preview of `git locks`.
//!
//! It parses every synopsis of the frozen input contract (`docs/contract.md`)
//! and refuses a malformed invocation with one `usage` error line before it
//! reads the environment's store selection, discovers, creates or reads a
//! store. `help`, `version`, `schema`, `store` (with `--objects`), `claim`,
//! `batch`, `sem` (with `sem acquire --wait`, git-stunts/locks#14),
//! `extend`, `release`, `sweep`, `doctor`, `with` (without a terminal,
//! git-stunts/locks#265), `check`, `list` (including `--no-init`), `show`,
//! `ttl`, `migrate --offline` and `gc --offline` (git-stunts/locks#148),
//! and `recover --offline` (git-stunts/locks#297) run. The preview is built
//! by the guarded toolchain and is not installed by `make install`.

mod batch;
mod bootstrap;
mod claim;
mod decision;
mod doctor;
mod environment;
mod grammar;
mod inspect;
mod lifecycle;
mod maintenance;
mod migrate;
mod parse;
mod recover;
mod sem;
mod supervise;
mod text;
#[path = "../../unix/supervisor.rs"]
mod unix;
mod with;

use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;

use decision::{Decision, Reason};
use environment::{Clocks, Environment};
use git_locks_core::{
    SelectError, SelectedStore, Selection, Store, select_existing_store,
    select_store_with_bootstrap,
};
use grammar::{INTEGER_MAX, past_range};
use parse::{Invocation, Request, Semaphore, Usage};

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    run(&args, &Environment::process(), &mut std::io::stdin()).emit()
}

/// The decision for one invocation. `input` is read only by `batch`.
fn run(args: &[OsString], environment: &Environment, input: &mut dyn std::io::Read) -> Decision {
    let missing = || {
        Decision::error(
            Reason::Failed,
            "the preview was built without the reference texts",
        )
    };
    let invocation = match parse::invocation(args) {
        Ok(invocation) => invocation,
        Err(Usage(detail)) => return Decision::error(Reason::Usage, &detail),
    };
    match invocation {
        Invocation::UsageObject => {
            text::full_usage().map_or_else(missing, |text| Decision::usage_object(&text, false))
        }
        Invocation::FullHelp => {
            text::full_usage().map_or_else(missing, |text| Decision::usage_object(&text, true))
        }
        Invocation::CommandHelp(command) => {
            text::synopsis(command).map_or_else(missing, |text| Decision::usage_object(&text, true))
        }
        Invocation::Version => text::version().map_or_else(missing, |version| {
            Decision::output(format!(
                "{{\"name\":\"git-locks\",\"version\":\"{version}\"}}"
            ))
        }),
        Invocation::Schema => {
            text::schema().map_or_else(missing, |schema| Decision::output(schema.to_owned()))
        }
        Invocation::Run(request) => {
            store_command(&request, environment, input).unwrap_or_else(|refusal| refusal)
        }
    }
}

/// Everything a store command checks before store discovery, in the Bash
/// reference's order, then run the command.
fn store_command(
    request: &Request,
    environment: &Environment,
    input: &mut dyn std::io::Read,
) -> Result<Decision, Decision> {
    let records = if *request == Request::Batch {
        batch::read(input, environment)?
    } else {
        Vec::new()
    };
    let clocks = environment::clocks(environment)?;
    time_limits(request, &records, clocks)
        .map_err(|detail| Decision::error(Reason::Usage, &detail))?;
    match request {
        Request::Store { objects } => store(environment, *objects),
        Request::Migrate => Ok(migrate::run(environment, &selected(environment)?.path)),
        Request::Recover { backup } => Ok(recover::run(environment, backup, clocks.lease)),
        Request::Gc => Ok(maintenance::gc(environment)),
        Request::Claim(one) => Ok(claim::run(
            std::slice::from_ref(one),
            environment,
            selected(environment)?.path,
        )),
        Request::Batch => Ok(claim::run(
            &records,
            environment,
            selected(environment)?.path,
        )),
        Request::Sem(semaphore) => Ok(sem::run(
            semaphore,
            environment,
            selected(environment)?.path,
        )),
        Request::Extend {
            job,
            ttl,
            acquisition,
        } => Ok(lifecycle::run(
            lifecycle::Lifecycle::Extend {
                job,
                ttl: *ttl,
                acquisition: acquisition.as_deref(),
            },
            environment,
            selected(environment)?.path,
        )),
        Request::Release(jobs) => Ok(lifecycle::run(
            lifecycle::Lifecycle::Release(jobs),
            environment,
            selected(environment)?.path,
        )),
        Request::Sweep => Ok(lifecycle::sweep(environment, selected(environment)?.path)),
        Request::Doctor => Ok(doctor::run(environment, &selected(environment)?.path)),
        Request::Check(paths) => Ok(inspect::run(
            inspect::Inspect::Check(paths),
            environment,
            selected(environment)?.path,
        )),
        Request::List { no_init } => {
            let store = if *no_init {
                selected_existing(environment)?
            } else {
                selected(environment)?
            };
            Ok(inspect::run(
                inspect::Inspect::List,
                environment,
                store.path,
            ))
        }
        Request::Show { job } => Ok(inspect::run(
            inspect::Inspect::Show(job),
            environment,
            selected(environment)?.path,
        )),
        Request::Ttl { job } => Ok(inspect::run(
            inspect::Inspect::Ttl(job),
            environment,
            selected(environment)?.path,
        )),
        Request::With(request) => Ok(with::run(request, environment, selected(environment)?.path)),
    }
}

/// Select, create when missing and validate the caller's store, as
/// `resolve_store` does.
fn selected(environment: &Environment) -> Result<SelectedStore, Decision> {
    let cwd = std::env::current_dir()
        .map_err(|_| Decision::error(Reason::StoreRead, "cannot resolve the working directory"))?;
    let bootstrap = bootstrap::Initialize::default();
    let result = select_store_with_bootstrap(environment.variables(), &cwd, &bootstrap);
    if let Some(signal) = bootstrap.received() {
        return Err(Decision {
            lines: Vec::new(),
            exit: signal.status(),
        });
    }
    result.map_err(|error| selection_refusal(&error))
}

/// Select and validate the inventory store without creating it.
fn selected_existing(environment: &Environment) -> Result<SelectedStore, Decision> {
    let cwd = std::env::current_dir()
        .map_err(|_| Decision::error(Reason::StoreRead, "cannot resolve the working directory"))?;
    match select_existing_store(environment.variables(), &cwd)
        .map_err(|error| selection_refusal(&error))?
    {
        Selection::Store(store) => Ok(store),
        Selection::Missing(path) => Err(maintenance::missing(&path)),
    }
}

/// The error line of a failed selection.
pub(crate) fn selection_refusal(error: &SelectError) -> Decision {
    let reason = match error {
        SelectError::Usage(_) => Reason::Usage,
        SelectError::Read(_) => Reason::StoreRead,
        SelectError::Write(_) => Reason::StoreWrite,
    };
    Decision::error(reason, &text::display(error.detail()))
}

/// `store`: select, create when missing and validate the store, then report
/// it with the selector that chose it and whether it is the subject's own Git
/// directory; with `--objects`, its object counts and size as well.
fn store(environment: &Environment, objects: bool) -> Result<Decision, Decision> {
    let selected = selected(environment)?;
    let counts = if objects {
        // Opt-in: counting reads every object, which in self mode is the
        // whole project.
        let store =
            Store::with_environment(&selected.path, environment.variables().iter().cloned());
        format!(",\"objects\":{}", maintenance::objects(&store)?)
    } else {
        String::new()
    };
    Ok(Decision::output(format!(
        "{{\"store\":{},\"source\":\"{}\",\"self\":{}{counts}}}",
        text::json_string(&text::display(selected.path.as_os_str().as_bytes())),
        selected.source.as_str(),
        selected.is_self
    )))
}

/// The clock-relative limits: a TTL's expiry and a wait's deadline must not
/// pass [`INTEGER_MAX`] at the current lease and wait clocks.
fn time_limits(request: &Request, records: &[parse::Claim], clocks: Clocks) -> Result<(), String> {
    let expiry = |ttl: u64| {
        if ttl > INTEGER_MAX - clocks.lease {
            Err(past_range("--ttl", "expiry", clocks.lease))
        } else {
            Ok(())
        }
    };
    let deadline = |wait: u64| {
        if wait > INTEGER_MAX - clocks.wait {
            Err(past_range("--wait", "deadline", clocks.wait))
        } else {
            Ok(())
        }
    };
    match request {
        Request::Claim(claim) => expiry(claim.ttl),
        Request::Batch => records.iter().try_for_each(|claim| expiry(claim.ttl)),
        Request::Extend { ttl, .. } => expiry(*ttl),
        Request::With(with) => expiry(with.claim.ttl).and_then(|()| deadline(with.wait)),
        Request::Sem(Semaphore::Acquire { ttl, wait, .. }) => {
            expiry(*ttl).and_then(|()| deadline(*wait))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::run;
    use crate::decision::{Reason, Stream};
    use crate::environment::Environment;

    fn decide(args: &[&str], variables: &[(&str, &str)], input: &str) -> crate::decision::Decision {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        run(&args, &Environment::fixed(variables), &mut input.as_bytes())
    }

    const TEST_CLOCK: [(&str, &str); 3] = [
        ("GIT_LOCKS_TEST_HOOKS", "1"),
        ("GIT_LOCKS_NOW", "1000000"),
        ("GIT_LOCKS_STORE", "/nonexistent/store"),
    ];

    /// Refusals only: `claim` and `batch` past their limits discover a store
    /// from the working directory, so the largest TTL that passes is run in a
    /// fixture repository by `tests/preview_claim.rs`.
    #[test]
    fn clock_relative_limits_use_the_lease_clock() {
        for args in [
            &[
                "claim",
                "--job",
                "j",
                "--holder",
                "h",
                "--ttl",
                "9223372036853775808",
                "p",
            ][..],
            &[
                "with",
                "--job",
                "j",
                "--holder",
                "h",
                "--ttl",
                "9223372036853775808",
                "p",
                "--",
                "true",
            ],
            &["extend", "--job", "j", "--ttl", "9223372036853775808"],
            &[
                "sem",
                "acquire",
                "s",
                "--job",
                "j",
                "--holder",
                "h",
                "--ttl",
                "9223372036853775808",
            ],
        ] {
            let (reason, detail) = decide(args, &TEST_CLOCK, "").only_error().unwrap();
            assert_eq!(reason, Reason::Usage);
            assert!(
                detail.starts_with("--ttl exceeds the available expiry range"),
                "{args:?}: {detail}"
            );
        }
        let batch = decide(
            &["batch"],
            &TEST_CLOCK,
            "job: j\nholder: h\nttl: 9223372036853775808\npaths:\nx\n",
        );
        assert!(
            batch.only_error().unwrap().1.contains("--ttl exceeds"),
            "{batch:?}"
        );
    }

    #[test]
    fn wait_limits_use_the_wait_clock() {
        for args in [
            &[
                "with",
                "--job",
                "j",
                "--holder",
                "h",
                "--wait",
                "9223372036854775807",
                "p",
                "--",
                "true",
            ][..],
            &[
                "sem",
                "acquire",
                "s",
                "--job",
                "j",
                "--holder",
                "h",
                "--wait",
                "9223372036854775807",
            ],
        ] {
            let (_, detail) = decide(args, &TEST_CLOCK, "").only_error().unwrap();
            assert!(
                detail.starts_with("--wait exceeds the available deadline range"),
                "{args:?}: {detail}"
            );
        }
    }

    #[test]
    fn batch_reads_its_records_first() {
        let (_, detail) = decide(&["batch"], &[], "").only_error().unwrap();
        assert_eq!(detail, "batch: no records on stdin");
        // Records come before the environment: a valid record reaches the
        // test-control check, which refuses a clock without the opt-in.
        let (reason, detail) = decide(
            &["batch"],
            &[("GIT_LOCKS_NOW", "1")],
            "job: b1\nholder: h\npaths:\nx\n",
        )
        .only_error()
        .unwrap();
        assert_eq!(reason, Reason::Usage);
        assert!(detail.contains("GIT_LOCKS_TEST_HOOKS=1"), "{detail}");
    }

    #[test]
    fn batch_refuses_a_file_as_tmpdir_before_parsing_input() {
        let tmpdir = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        let (reason, detail) = decide(&["batch"], &[("TMPDIR", tmpdir)], "")
            .only_error()
            .unwrap();
        assert_eq!(reason, Reason::Usage);
        assert!(
            detail.starts_with("batch: cannot prepare input diagnostics:"),
            "{detail}"
        );
    }

    #[test]
    fn help_version_and_schema_ignore_the_environment() {
        let hostile = [("GIT_LOCKS_NOW", "abc")];
        for args in [
            &["help"][..],
            &["version"],
            &["schema"],
            &["claim", "--help"],
        ] {
            let decision = decide(args, &hostile, "");
            assert_eq!(decision.exit, 0, "{args:?}");
            assert!(
                matches!(decision.lines.as_slice(), [(Stream::Stdout, _)]),
                "{args:?}"
            );
        }
    }
}
