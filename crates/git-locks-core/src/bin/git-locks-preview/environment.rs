//! The environment checks `main` in `lib/990-main.sh` makes before store
//! discovery: the test-control opt-in, the two test clocks, and the clocks the
//! clock-relative `--ttl` and `--wait` limits use.

use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use git_locks_core::{Clock, ClockFault, SystemClock, SystemWaitClock, WaitClock};

use crate::decision::{Decision, Reason};
use crate::grammar::{INTEGER_MAX, decimal};

/// The test controls that need `GIT_LOCKS_TEST_HOOKS=1`.
const TEST_CONTROLS: [&str; 6] = [
    "GIT_LOCKS_NOW",
    "GIT_LOCKS_CLOCK",
    "GIT_LOCKS_TRACE",
    "GIT_LOCKS_PAUSE_AFTER_READ",
    "GIT_LOCKS_PAUSE_BEFORE_COMMIT",
    "GIT_LOCKS_DOCTOR_APPEND",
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
    let lease = now
        .as_deref()
        .map(fixed_lease_clock)
        .transpose()?
        .unwrap_or(wait);
    Ok(Clocks { lease, wait })
}

fn fixed_lease_clock(now: &OsStr) -> Result<u64, Decision> {
    decimal(now.as_bytes()).ok_or_else(|| {
        usage("GIT_LOCKS_NOW must be a decimal epoch from 0 through 9223372036854775807")
    })
}

/// Read the lease clock after argument and clock configuration validation.
/// A clock file that becomes unreadable during the command is a clock error.
pub(crate) fn lease_clock(environment: &Environment) -> Result<u64, Decision> {
    if let Some(now) = environment.get("GIT_LOCKS_NOW") {
        return fixed_lease_clock(&now);
    }
    match test_clock(environment) {
        Some(file) => {
            clock_file(file.as_os_str()).map_err(|detail| Decision::error(Reason::Clock, &detail))
        }
        None => system_clock(),
    }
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

/// The monotonic clock of Git budgets, retry pauses, the wait's backstop and
/// `with --renew`'s schedule: under the test clock, the whole seconds the
/// file has moved forwards since the first reading, so a test lets time pass
/// by rewriting the file and a backward step stops nothing; otherwise the
/// process's monotonic clock.
pub(crate) fn monotonic(environment: &Environment) -> Arc<dyn Clock> {
    match test_clock(environment) {
        Some(file) => {
            let base = clock_file(file.as_os_str()).unwrap_or(0);
            Arc::new(FileClock {
                file,
                read: Mutex::new(Elapsed {
                    last: base,
                    seconds: 0,
                }),
                started: Instant::now(),
            })
        }
        None => Arc::new(SystemClock),
    }
}

/// How long the `with` supervisor waits between checks of a renewal that is
/// not yet due, under the test clock: the test moves the file, which wakes
/// nothing, so the supervisor reads it again this often.
const TEST_CLOCK_POLL: Duration = Duration::from_millis(20);

/// How the `with` supervisor waits for its next renewal cycle
/// (git-stunts/locks#78).
pub(crate) struct Pace {
    /// The test clock file, under the test hooks.
    file: Option<PathBuf>,
}

/// The pace of `environment`.
pub(crate) fn pace(environment: &Environment) -> Pace {
    Pace {
        file: test_clock(environment),
    }
}

impl Pace {
    /// How long to wait for a cycle due in `remaining`: all of it on the
    /// process's monotonic clock, or one poll under the test clock.
    pub(crate) fn wait(&self, remaining: Duration) -> Duration {
        match self.file {
            Some(_) => remaining.min(TEST_CLOCK_POLL),
            None => remaining,
        }
    }

    /// Under the test clock, the file reading at which a cycle due at `next`
    /// on `monotonic` falls due: the reading now plus the whole seconds left,
    /// measured after the file is read, so a move of the file between the two
    /// readings never yields a target later than the true one. `None` on the
    /// process's monotonic clock, for an unreadable file, or when the cycle
    /// is already due.
    pub(crate) fn target(&self, monotonic: &dyn Clock, next: Instant) -> Option<u64> {
        let now = clock_file(self.file.as_ref()?.as_os_str()).ok()?;
        let remaining = next.saturating_duration_since(monotonic.now());
        if remaining.is_zero() {
            return None;
        }
        let mut seconds = remaining.as_secs();
        if remaining.subsec_nanos() > 0 {
            seconds = seconds.saturating_add(1);
        }
        Some(now.saturating_add(seconds))
    }

    /// Announce `target` on `<clock>.ready` when the test made it a FIFO, as
    /// [`FileWaitClock`]'s pause announces its target. The announcement waits
    /// for a reader or cancellation. This lets the test wait for the cycle
    /// to end or for the wrapper to read a stepped clock before moving it again.
    pub(crate) fn announce(&self, target: u64) {
        if let Some(file) = &self.file {
            announce_ready(file, target);
        }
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
    /// (the announcement waits for a reader or cancellation), then re-read the file
    /// until it reaches `target`. The test, not the poll interval, decides
    /// when time passes. A `with` wrapper's INT or TERM ends the pause, as
    /// `clock_pause` ends it on `W_SIGNAL`; the caller then sees the signal.
    fn pause(&mut self, from: u64, target: u64) -> Result<(), ClockFault> {
        announce_ready(&self.file, target);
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

fn fifo_writer(path: &Path) -> io::Result<std::fs::File> {
    OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
}

fn fifo_exists(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.file_type().is_fifo())
}

/// Trace an actual readerless open to a fixture that made the adjacent FIFO.
fn announce_waiting_for_reader(ready: &Path, target: u64) {
    let mut waiting = ready.as_os_str().to_owned();
    waiting.push(".waiting");
    let waiting = Path::new(&waiting);
    if fifo_exists(waiting)
        && let Ok(mut pipe) = fifo_writer(waiting)
    {
        let _ = writeln!(pipe, "{target}");
    }
}

fn announce_ready(file: &Path, target: u64) {
    let mut ready = file.as_os_str().to_owned();
    ready.push(".ready");
    let ready = Path::new(&ready);
    if !fifo_exists(ready) {
        return;
    }
    let mut waiting = false;
    let mut pipe = loop {
        if crate::unix::interrupted() {
            return;
        }
        match fifo_writer(ready) {
            Ok(pipe) => break pipe,
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {
                if !waiting {
                    announce_waiting_for_reader(ready, target);
                    waiting = true;
                }
                std::thread::sleep(TEST_CLOCK_POLL);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    };
    // A decimal clock reading and its newline fit in one atomic FIFO write.
    let line = format!("{target}\n");
    while !crate::unix::interrupted() {
        match pipe.write_all(line.as_bytes()) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(TEST_CLOCK_POLL);
            }
            _ => return,
        }
    }
}

/// The test clock file read as a monotonic clock: the whole seconds of every
/// forward move of the file since its first reading, added to the instant of
/// that reading. A backward move adds nothing, and the next forward move
/// counts from the reading after the step, so the clock never goes back and
/// keeps running after a step back. An unreadable clock reads as far in the
/// future, so a budget measured on it ends at once.
struct FileClock {
    file: PathBuf,
    read: Mutex<Elapsed>,
    started: Instant,
}

/// The last reading of a [`FileClock`] and the seconds it has counted.
struct Elapsed {
    last: u64,
    seconds: u64,
}

impl Clock for FileClock {
    fn now(&self) -> Instant {
        let seconds = match clock_file(self.file.as_os_str()) {
            Ok(now) => {
                let mut read = self
                    .read
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                read.seconds = read.seconds.saturating_add(now.saturating_sub(read.last));
                read.last = now;
                read.seconds
            }
            Err(_) => u64::from(u32::MAX),
        };
        self.started
            .checked_add(Duration::from_secs(seconds))
            .unwrap_or(self.started)
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

#[cfg(test)]
mod tests {
    use super::{Clocks, Environment, clocks, monotonic};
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

    /// The monotonic clock under the test clock counts only forward moves:
    /// a backward step stops nothing, and time runs on after it.
    #[test]
    fn the_test_monotonic_clock_never_goes_back_and_runs_on_after_a_step_back() {
        let file = std::env::temp_dir().join(format!(
            "git-locks-preview-monotonic-{}",
            std::process::id()
        ));
        let path = file.to_str().unwrap().to_owned();
        std::fs::write(&file, "1000000\n").unwrap();
        let clock = monotonic(&Environment::fixed(&[
            ("GIT_LOCKS_TEST_HOOKS", "1"),
            ("GIT_LOCKS_CLOCK", &path),
        ]));
        let start = clock.now();
        let mut elapsed = Vec::new();
        for reading in ["1000003", "996400", "996401", "1000000"] {
            std::fs::write(&file, format!("{reading}\n")).unwrap();
            elapsed.push(clock.now().duration_since(start).as_secs());
        }
        std::fs::remove_file(&file).unwrap();
        assert_eq!(elapsed, [3, 3, 4, 3_603]);
    }
}
