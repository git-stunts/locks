//! The environment checks `main` in `lib/990-main.sh` makes before store
//! discovery: the test-control opt-in, the two test clocks, and the clocks the
//! clock-relative `--ttl` and `--wait` limits use. The store-selection check
//! stops where the Bash reference would need `HOME` for the default store; the
//! store itself is selected by git-stunts/locks#84.

use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileTypeExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use git_locks_core::{Clock, ClockFault, SystemClock, SystemWaitClock, WaitClock};

use crate::decision::{Decision, Reason};
use crate::grammar::{INTEGER_MAX, decimal};

/// The test controls that need `GIT_LOCKS_TEST_HOOKS=1`.
const TEST_CONTROLS: [&str; 5] = [
    "GIT_LOCKS_NOW",
    "GIT_LOCKS_CLOCK",
    "GIT_LOCKS_TRACE",
    "GIT_LOCKS_PAUSE_AFTER_READ",
    "GIT_LOCKS_PAUSE_BEFORE_COMMIT",
];

/// The process environment, or a fixed one in tests.
pub(crate) struct Environment {
    variables: Vec<(OsString, OsString)>,
}

impl Environment {
    /// The environment of this process.
    pub(crate) fn process() -> Self {
        Self {
            variables: std::env::vars_os().collect(),
        }
    }

    /// A fixed environment.
    #[cfg(test)]
    pub(crate) fn fixed(variables: &[(&str, &str)]) -> Self {
        Self {
            variables: variables
                .iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value)))
                .collect(),
        }
    }

    /// Every variable, as child processes inherit them.
    pub(crate) fn variables(&self) -> &[(OsString, OsString)] {
        &self.variables
    }

    /// The value of `name`; the last one when it is set more than once.
    pub(crate) fn get(&self, name: &str) -> Option<OsString> {
        self.variables
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    }

    fn nonempty(&self, name: &str) -> bool {
        self.get(name).is_some_and(|value| !value.is_empty())
    }
}

/// The clocks a command's time limits use, read once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Clocks {
    /// The lease clock: `GIT_LOCKS_NOW` in test mode, else the wait clock.
    pub(crate) lease: u64,
    /// The wait clock: the `GIT_LOCKS_CLOCK` file in test mode, else the system clock.
    pub(crate) wait: u64,
}

fn usage(detail: &str) -> Decision {
    Decision::error(Reason::Usage, detail)
}

/// The test clock file's epoch, as `clock_file_v` reads it.
fn clock_file(file: &OsStr) -> Result<u64, String> {
    let shown = crate::text::display(file.as_bytes());
    let unreadable = || format!("GIT_LOCKS_CLOCK must name a readable regular file: '{shown}'");
    let metadata = std::fs::metadata(file).map_err(|_| unreadable())?;
    if !metadata.is_file() {
        return Err(unreadable());
    }
    let text = std::fs::read(file).map_err(|_| unreadable())?;
    let epoch = text.strip_suffix(b"\n").unwrap_or(&text);
    if text.contains(&0) {
        return Err(malformed_clock());
    }
    decimal(epoch).ok_or_else(malformed_clock)
}

fn malformed_clock() -> String {
    "GIT_LOCKS_CLOCK must hold one decimal epoch from 0 through 9223372036854775807".to_owned()
}

fn system_clock() -> Result<u64, Decision> {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs())
        .filter(|seconds| *seconds <= INTEGER_MAX)
        .ok_or_else(|| {
            Decision::error(
                Reason::Clock,
                "system clock must return a nonnegative signed 64-bit decimal epoch",
            )
        })
}

/// Check the test controls and read the clocks, as `main` does before it
/// resolves the store: every refusal is a `usage` error, exit 2.
pub(crate) fn clocks(environment: &Environment) -> Result<Clocks, Decision> {
    let hooks = environment
        .get("GIT_LOCKS_TEST_HOOKS")
        .is_some_and(|value| value == "1");
    if !hooks
        && TEST_CONTROLS
            .iter()
            .any(|name| environment.get(name).is_some())
    {
        return Err(usage(
            "test controls require GIT_LOCKS_TEST_HOOKS=1; unset them for normal use",
        ));
    }
    let now = environment.get("GIT_LOCKS_NOW");
    let wait = match environment.get("GIT_LOCKS_CLOCK") {
        Some(file) => {
            if now.is_some() {
                return Err(usage(
                    "GIT_LOCKS_CLOCK and GIT_LOCKS_NOW are mutually exclusive; set one test clock",
                ));
            }
            clock_file(&file).map_err(|detail| usage(&detail))?
        }
        None => system_clock()?,
    };
    let lease = match now {
        Some(now) => decimal(now.as_bytes()).ok_or_else(|| {
            usage("GIT_LOCKS_NOW must be a decimal epoch from 0 through 9223372036854775807")
        })?,
        None => wait,
    };
    Ok(Clocks { lease, wait })
}

/// The test clock file: `GIT_LOCKS_CLOCK` under `GIT_LOCKS_TEST_HOOKS=1`.
fn test_clock(environment: &Environment) -> Option<PathBuf> {
    environment
        .get("GIT_LOCKS_TEST_HOOKS")
        .filter(|value| value == "1")
        .and_then(|_| environment.get("GIT_LOCKS_CLOCK"))
        .map(PathBuf::from)
}

/// The waiting clock: the test clock file, or the system clock.
pub(crate) fn wait_clock(environment: &Environment) -> Box<dyn WaitClock> {
    match test_clock(environment) {
        Some(file) => Box::new(FileWaitClock { file }),
        None => Box::new(SystemWaitClock),
    }
}

/// The monotonic clock of Git budgets, retry pauses and the wait's backstop:
/// under the test clock, its whole seconds since the first reading (never
/// earlier), so a test lets time pass by rewriting the file; otherwise the
/// process's monotonic clock.
pub(crate) fn monotonic(environment: &Environment) -> Arc<dyn Clock> {
    match test_clock(environment) {
        Some(file) => {
            let base = clock_file(file.as_os_str()).unwrap_or(0);
            Arc::new(FileClock {
                file,
                base,
                started: Instant::now(),
            })
        }
        None => Arc::new(SystemClock),
    }
}

/// The test clock file read as a waiting clock, as `system_now_v` and
/// `clock_pause` read it.
struct FileWaitClock {
    file: PathBuf,
}

impl WaitClock for FileWaitClock {
    fn sample(&mut self) -> Result<u64, ClockFault> {
        clock_file(self.file.as_os_str()).map_err(ClockFault::Unreadable)
    }

    /// Announce `target` on `<clock>.ready` when the test made it a FIFO
    /// (the write blocks until the test reads it), then re-read the file
    /// until it reaches `target`. The test, not the poll interval, decides
    /// when time passes. A `with` wrapper's INT or TERM ends the pause, as
    /// `clock_pause` ends it on `W_SIGNAL`; the caller then sees the signal.
    fn pause(&mut self, from: u64, target: u64) -> Result<(), ClockFault> {
        let mut ready = self.file.clone().into_os_string();
        ready.push(".ready");
        let fifo = std::fs::metadata(&ready).is_ok_and(|metadata| metadata.file_type().is_fifo());
        if fifo && let Ok(mut pipe) = OpenOptions::new().write(true).open(&ready) {
            let _ = writeln!(pipe, "{target}");
        }
        while !crate::unix::interrupted() {
            let now = self.sample()?;
            if now < from {
                return Err(ClockFault::Backwards);
            }
            if now >= target {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}

/// The test clock file read as a monotonic clock: whole seconds past its
/// first reading, added to the instant of that reading. A clock moved
/// backwards reads as the first reading; an unreadable clock reads as far in
/// the future, so a budget measured on it ends at once.
struct FileClock {
    file: PathBuf,
    base: u64,
    started: Instant,
}

impl Clock for FileClock {
    fn now(&self) -> Instant {
        let seconds = clock_file(self.file.as_os_str())
            .map_or(u64::from(u32::MAX), |now| now.saturating_sub(self.base));
        self.started
            .checked_add(Duration::from_secs(seconds))
            .unwrap_or(self.started)
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// Refuse, as `resolve_store` does, when the default store would be selected
/// and neither `GIT_LOCKS_HOME` nor `HOME` names where it lives. Git runs only
/// in that case, to read `locks.store`; nothing is created or written.
pub(crate) fn store_home(environment: &Environment) -> Result<(), Decision> {
    if ["GIT_LOCKS_STORE", "GIT_LOCKS_HOME", "HOME"]
        .iter()
        .any(|name| environment.nonempty(name))
    {
        return Ok(());
    }
    let read = Command::new("git")
        .args(["config", "--get", "locks.store"])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| {
            Decision::error(
                Reason::StoreRead,
                &format!("cannot read locks.store: {error}"),
            )
        })?;
    let mut said = read.stdout.clone();
    said.extend_from_slice(&read.stderr);
    let selector = read.stdout.strip_suffix(b"\n").unwrap_or(&read.stdout);
    match read.status.code() {
        Some(0) if !selector.is_empty() => Ok(()),
        Some(0 | 1) if read.stderr.is_empty() => Err(Decision::error(
            Reason::StoreRead,
            "default store requires HOME or GIT_LOCKS_HOME; alternatively select a store with GIT_LOCKS_STORE or locks.store",
        )),
        _ => Err(Decision::error(
            Reason::StoreRead,
            &format!(
                "cannot read locks.store: {}",
                crate::text::display(&said).trim_end()
            ),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{Clocks, Environment, clocks};
    use crate::decision::Reason;

    fn refusal(variables: &[(&str, &str)]) -> (Reason, String) {
        let decision = clocks(&Environment::fixed(variables)).unwrap_err();
        decision.only_error().expect("one error line")
    }

    #[test]
    fn test_controls_need_the_opt_in() {
        for control in [
            "GIT_LOCKS_NOW",
            "GIT_LOCKS_CLOCK",
            "GIT_LOCKS_TRACE",
            "GIT_LOCKS_PAUSE_AFTER_READ",
        ] {
            let (reason, detail) = refusal(&[(control, "")]);
            assert_eq!(reason, Reason::Usage);
            assert!(detail.contains("GIT_LOCKS_TEST_HOOKS=1"), "{detail}");
        }
        let (_, detail) = refusal(&[("GIT_LOCKS_TEST_HOOKS", "yes"), ("GIT_LOCKS_NOW", "5")]);
        assert!(detail.contains("GIT_LOCKS_TEST_HOOKS=1"), "{detail}");
    }

    #[test]
    fn the_lease_clock_is_validated() {
        let hooks = ("GIT_LOCKS_TEST_HOOKS", "1");
        for bad in ["abc", "", "-1", "9223372036854775808"] {
            let (reason, detail) = refusal(&[hooks, ("GIT_LOCKS_NOW", bad)]);
            assert_eq!(reason, Reason::Usage);
            assert!(detail.starts_with("GIT_LOCKS_NOW must be"), "{detail}");
        }
        let fixed = clocks(&Environment::fixed(&[hooks, ("GIT_LOCKS_NOW", "01000000")])).unwrap();
        assert_eq!(fixed.lease, 1_000_000);
        let (_, detail) = refusal(&[
            hooks,
            ("GIT_LOCKS_NOW", "1"),
            ("GIT_LOCKS_CLOCK", "/nonexistent"),
        ]);
        assert!(detail.contains("mutually exclusive"), "{detail}");
        let (_, detail) = refusal(&[hooks, ("GIT_LOCKS_CLOCK", "/nonexistent/clock")]);
        assert!(detail.contains("readable regular file"), "{detail}");
    }

    #[test]
    fn the_clock_file_drives_both_clocks() {
        let file =
            std::env::temp_dir().join(format!("git-locks-preview-clock-{}", std::process::id()));
        std::fs::write(&file, "0042\n").unwrap();
        let path = file.to_str().unwrap().to_owned();
        let read = clocks(&Environment::fixed(&[
            ("GIT_LOCKS_TEST_HOOKS", "1"),
            ("GIT_LOCKS_CLOCK", &path),
        ]));
        std::fs::write(&file, "42\n\n").unwrap();
        let (_, malformed) = refusal(&[("GIT_LOCKS_TEST_HOOKS", "1"), ("GIT_LOCKS_CLOCK", &path)]);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(
            read.unwrap(),
            Clocks {
                lease: 42,
                wait: 42
            }
        );
        assert!(malformed.contains("one decimal epoch"), "{malformed}");
    }
}
