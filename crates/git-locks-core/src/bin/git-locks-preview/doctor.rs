//! `doctor`: a read-only check of one snapshot, printed as `cmd_doctor`
//! (`lib/175-doctor.sh`) prints it.
//!
//! It reads one root, the lease clock and the store's hook configuration,
//! reports each structural finding the crate's [`diagnose`] returns (every
//! invariant evaluated by the predicates the writers use) as one `finding`
//! line, then one `doctor` line with the basis (entries and records read, the
//! clock), the checks, the hook policy, the operational observations and the
//! verdict. Operational observations (git-stunts/locks#75) are Git lock files
//! at the authority's locations, store directories the caller could not
//! create files in, and executable hooks; they change neither `healthy` nor
//! the exit status. The exit status is 1 with a finding and 0 without; a store
//! that cannot be read is a `store-read` error, exit 2, never healthy.
//! Nothing is written, repaired, opened or removed, and no hook is run.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use git_locks_core::{DOCTOR_CHECKS, Finding, HookPolicy, ReadError, Snapshot, Store, diagnose};

use crate::claim::Traced;
use crate::decision::{Decision, Reason, Stream};
use crate::environment::{self, Environment};
use crate::text::{display, json_string};

/// The hooks a store writer's Git commands could run.
const HOOKS: [&str; 2] = ["reference-transaction", "post-index-change"];

/// Run `doctor` against `store`.
pub(crate) fn run(environment: &Environment, path: &Path) -> Decision {
    diagnosis(environment, path).unwrap_or_else(|refusal| refusal)
}

fn read_error(error: &ReadError) -> Decision {
    Decision::error(Reason::StoreRead, &error.to_string())
}

/// `recover_healthy` (`lib/187-recover.sh`): `doctor` on the store as it is
/// now reports no finding, or only `parent-expired` findings. A store
/// `doctor` cannot read is not healthy.
pub(crate) fn healthy(environment: &Environment, path: &Path) -> bool {
    diagnosis(environment, path).is_ok_and(|decision| {
        decision.exit == 0
            || decision.lines.iter().all(|(_, line)| {
                !line.starts_with("{\"event\":\"finding\",")
                    || line.starts_with("{\"event\":\"finding\",\"check\":\"parent-expired\",")
            })
    })
}

fn diagnosis(environment: &Environment, path: &Path) -> Result<Decision, Decision> {
    let store = Store::with_environment(path, environment.variables().iter().cloned());
    let source = Traced::new(&store, environment);
    let snapshot = source
        .read_diagnostic_state()
        .map_err(|error| read_error(&error))?;
    report(environment, path, &store, &snapshot).map(|(decision, _)| decision)
}

/// `doctor`'s lines and exit status for `snapshot`, a read of `store` at
/// `path`: what `cmd_doctor` prints for the snapshot its caller loaded, as
/// `migrate` runs it on a legacy store. Return the lease clock with the
/// report so the caller can validate the same snapshot at the same epoch.
pub(crate) fn report(
    environment: &Environment,
    path: &Path,
    store: &Store,
    snapshot: &Snapshot,
) -> Result<(Decision, u64), Decision> {
    let hooks = store.hook_policy().map_err(|error| read_error(&error))?;
    let directory = PathBuf::from(OsStr::from_bytes(&hooks.directory));
    let files: Vec<(&str, PathBuf)> = HOOKS
        .iter()
        .map(|hook| (*hook, directory.join(hook)))
        .filter(|(_, file)| std::fs::metadata(file).is_ok_and(|meta| meta.is_file()))
        .collect();
    let paths: Vec<&Path> = files.iter().map(|(_, file)| file.as_path()).collect();
    let runnable = access(Access::Execute, &paths)?;
    let executables: Vec<&str> = files
        .iter()
        .zip(runnable)
        .filter_map(|((hook, _), runnable)| runnable.then_some(*hook))
        .collect();
    let now = environment::clocks(environment)?.lease;
    let findings = diagnose(snapshot, now, |paths| store.hash_paths(paths))
        .map_err(|error| read_error(&error))?;
    let operational = operational(path, &hooks, &executables)?;
    let mut lines: Vec<(Stream, String)> = findings
        .iter()
        .map(|finding| (Stream::Stdout, finding_line(finding)))
        .collect();
    lines.push((
        Stream::Stdout,
        summary(
            path,
            snapshot,
            now,
            &findings,
            &hooks,
            &executables,
            &operational,
        ),
    ));
    Ok((
        Decision {
            lines,
            exit: u8::from(!findings.is_empty()),
        },
        now,
    ))
}

fn finding_line(finding: &Finding) -> String {
    format!(
        "{{\"event\":\"finding\",\"check\":{},\"subject\":{},\"detail\":{}}}",
        json_string(finding.check),
        json_string(&finding.subject),
        json_string(&finding.detail)
    )
}

/// The `doctor` line.
fn summary(
    path: &Path,
    snapshot: &Snapshot,
    now: u64,
    findings: &[Finding],
    hooks: &HookPolicy,
    executables: &[&str],
    operational: &[String],
) -> String {
    let checks: Vec<String> = DOCTOR_CHECKS
        .iter()
        .map(|check| json_string(check))
        .collect();
    let configured = hooks.configured.as_ref().map_or_else(
        || "null".to_owned(),
        |configured| json_string(&display(configured)),
    );
    let executables: Vec<String> = executables.iter().map(|hook| json_string(hook)).collect();
    format!(
        "{{\"event\":\"doctor\",\"store\":{},\"basis\":{{\"refs\":{},\"records\":{},\"now\":{now}}},\"checks\":[{}],\"findings\":{},\"healthy\":{},\"hooks\":{{\"disabled\":true,\"fsmonitor_disabled\":true,\"configured_path\":{configured},\"directory\":{},\"executables\":[{}]}},\"operational\":[{}]}}",
        json_string(&display(path.as_os_str().as_bytes())),
        snapshot.entries.len(),
        snapshot.blobs.len(),
        checks.join(","),
        findings.len(),
        findings.is_empty(),
        json_string(&display(&hooks.directory)),
        executables.join(","),
        operational.join(",")
    )
}

/// One operational observation object.
fn observation(check: &str, subject: &str, detail: &str, basis: &str) -> String {
    format!(
        "{{\"check\":\"{check}\",\"subject\":{},\"detail\":{},\"basis\":\"{basis}\"}}",
        json_string(subject),
        json_string(detail)
    )
}

/// `doctor_operational`: lock files present at the authority's locations,
/// store directories the caller lacks write or search permission on, and
/// executable hooks. File metadata only: nothing is opened or written.
fn operational(
    store: &Path,
    hooks: &HookPolicy,
    executables: &[&str],
) -> Result<Vec<String>, Decision> {
    let mut found = Vec::new();
    // Git takes these lock files with O_CREAT|O_EXCL, so any entry there, a
    // dangling link included, stops a writer.
    for relative in ["refs/locks/state.lock", "packed-refs.lock"] {
        if std::fs::symlink_metadata(store.join(relative)).is_ok() {
            found.push(observation(
                "lock-file",
                relative,
                "a Git lock file is present: a writer may be updating the store now, or one stopped without finishing; while it exists, writers that need it fail. doctor does not judge its owner or its age",
                "observed",
            ));
        }
    }
    // Writers create files in these directories and in existing object fan-out directories.
    let mut directories: Vec<(String, PathBuf)> = [".", "objects", "refs", "refs/locks"]
        .into_iter()
        .map(|relative| {
            let path = if relative == "." {
                store.to_path_buf()
            } else {
                store.join(relative)
            };
            (relative.to_owned(), path)
        })
        .filter(|(_, path)| std::fs::metadata(path).is_ok_and(|meta| meta.is_dir()))
        .collect();
    if let Ok(entries) = std::fs::read_dir(store.join("objects")) {
        let mut fan_out = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let path = entry.path();
            if name.len() == 2 && name.bytes().all(|byte| byte.is_ascii_hexdigit()) && path.is_dir()
            {
                fan_out.push((format!("objects/{name}"), path));
            }
        }
        fan_out.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        directories.extend(fan_out);
    }
    let paths: Vec<&Path> = directories.iter().map(|(_, path)| path.as_path()).collect();
    let allowed = access(Access::Create, &paths)?;
    for ((relative, _), allowed) in directories.iter().zip(allowed) {
        if !allowed {
            found.push(observation(
                "access",
                relative,
                "the caller lacks write or search permission on this directory, so writers that create files in it would fail; inferred from permission checks, not a guarantee: ACLs, mounts and network filesystems can decide differently",
                "inferred",
            ));
        }
    }
    let directory = display(&hooks.directory);
    for hook in executables {
        found.push(observation(
            "hook-executable",
            hook,
            &format!(
                "an executable {hook} hook in {directory}: git-locks disables hooks for its own store operations and never runs it, but other Git commands that write this store may"
            ),
            "observed",
        ));
    }
    Ok(found)
}

/// What [`access`] asks of each path.
#[derive(Clone, Copy)]
pub(crate) enum Access {
    /// Write and search permission on a directory: `[[ -w p && -x p ]]`.
    Create,
    /// Execute permission on a file: `[[ -x p ]]`.
    Execute,
    /// A directory with search permission: `[[ -d p && -x p ]]`, as
    /// `store_missing` checks the nearest existing ancestor.
    Search,
}

/// Whether the caller has `kind` access to each of `paths`, decided with the
/// effective user and group IDs as Bash's `-w` and `-x` tests decide it. The
/// crate allows unsafe code only in the `with` supervisor's Unix boundary
/// (`unix.rs`), so the shell's `test` answers, for every path
/// in one process; an empty list runs nothing.
pub(crate) fn access(kind: Access, paths: &[&Path]) -> Result<Vec<bool>, Decision> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let test = match kind {
        Access::Create => r#"[ -w "$p" ] && [ -x "$p" ]"#,
        Access::Execute => r#"[ -x "$p" ]"#,
        Access::Search => r#"[ -d "$p" ] && [ -x "$p" ]"#,
    };
    let script = format!("for p do if {test}; then echo 1; else echo 0; fi; done");
    let failed = |detail: String| {
        Decision::error(
            Reason::StoreRead,
            &format!("cannot inspect store permissions: {detail}"),
        )
    };
    let output = Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .arg("sh")
        .args(paths)
        .output()
        .map_err(|error| failed(error.to_string()))?;
    let answers: Vec<bool> = output
        .stdout
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| line == b"1")
        .collect();
    if !output.status.success() || answers.len() != paths.len() {
        return Err(failed(
            String::from_utf8_lossy(&output.stderr)
                .trim_end()
                .to_owned(),
        ));
    }
    Ok(answers)
}
