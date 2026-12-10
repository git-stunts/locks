//! Offline maintenance: `store --objects` and `gc --offline`, as
//! `objects_json_v` and `cmd_gc` (`lib/188-gc.sh`) do them
//! (`docs/decisions/storage-lifecycle.md`).
//!
//! `gc` runs only with every client stopped, which `--offline` asserts; the
//! tool cannot detect a running client. It never creates a store: a missing
//! one is reported as `store_missing` reports it. On the store's physical
//! directory it refuses self mode and a store holding refs outside
//! `refs/locks/` (usage, exit 2), then any `*.lock` file under the store
//! (`store-write`), before anything is written. One pass of the crate's
//! `commit` loop then reads and validates the root, requires a healthy
//! `doctor` (findings of `parent-expired` only are healthy) and room to
//! repack, measures the objects, and publishes once, over the root it read,
//! a root without the `dirs/` entries whose object no other entry names. A
//! root that moved is refused with nothing pruned. `git gc --prune=now` then
//! runs in a process group of its own; INT or TERM at any step ends it and
//! fails closed. The store is read and checked again and measured, and one
//! `maintained` line reports the counts before and after. Every failure is
//! one error line and exit 2.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use git_locks_core::{
    After, Backend, CommitError, Committed, Gate, ObjectInventory, Pass, Plan, Planner,
    Publication, ReadError, Record, RetryPolicy, SelectedStore, Selection, Snapshot, Source as _,
    SplitMix64, State, Store, SystemClock, WriteError, commit, decode, select_existing_store,
    validate_relations,
};

use crate::claim::{Traced, test_gate, test_gate_until};
use crate::decision::{Decision, Reason, Stream};
use crate::doctor::{self, Access, access};
use crate::environment::{self, Environment};
use crate::text::{display, json_string};
use crate::unix::{Group, GroupSignal, Signal, SignalChannel, SpawnError};

/// Decode `snapshot` and check every relation between its records at
/// `now`, as `validate_snapshot` does: path hashes come from one batch,
/// and any other input from `hash-object --stdin`.
pub(crate) fn validated(store: &Store, snapshot: &Snapshot, now: u64) -> Result<State, ReadError> {
    let state = decode(snapshot)?;
    let paths: Vec<&str> = state
        .entries
        .iter()
        .filter_map(|entry| match &entry.record {
            Record::Lock(lock) => Some(lock.paths()),
            _ => None,
        })
        .flatten()
        .map(String::as_str)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let hashes = store.hash_paths(&paths)?;
    let known: BTreeMap<&str, String> = paths.into_iter().zip(hashes).collect();
    let failure: RefCell<Option<ReadError>> = RefCell::new(None);
    let checked = validate_relations(&state, now, |path| {
        known.get(path).cloned().unwrap_or_else(|| {
            store.hash(path.as_bytes()).unwrap_or_else(|error| {
                failure.borrow_mut().get_or_insert(error);
                String::new()
            })
        })
    });
    if let Some(error) = failure.into_inner() {
        return Err(error);
    }
    checked.map(|()| state)
}

/// `objects_json_v`: the store's object counts and size as the `objects`
/// JSON object. Loose and packed counts and the size come from
/// `count-objects -v`; unreachable is the distinct objects the store holds
/// minus those a ref, a reflog or the index reaches, what a prune horizon
/// of now removes.
pub(crate) fn objects(store: &Store) -> Result<String, Decision> {
    let read = |detail: String| Decision::error(Reason::StoreRead, &detail);
    let output = store
        .object_statistics()
        .map_err(|error| read(format!("count-objects failed: {error}")))?;
    let mut said = output.stdout;
    said.extend_from_slice(&output.stderr);
    let rows = display(said.trim_ascii_end());
    if !output.status.success() {
        return Err(read(format!("count-objects failed: {rows}")));
    }
    let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
    for line in rows.lines() {
        let (key, value) = line.split_once(": ").unwrap_or((line, ""));
        let key = match key {
            "count" | "in-pack" | "size" | "size-pack" | "size-garbage" => key,
            _ => continue,
        };
        let value = crate::grammar::decimal(value.as_bytes())
            .ok_or_else(|| read(format!("count-objects line does not parse: {line}")))?;
        counts.insert(key, value);
    }
    let count = |key: &str| {
        counts
            .get(key)
            .copied()
            .ok_or_else(|| read(format!("count-objects did not report every count: {rows}")))
    };
    let (loose, packed) = (count("count")?, count("in-pack")?);
    let kib = count("size")?
        .saturating_add(count("size-pack")?)
        .saturating_add(count("size-garbage")?);
    let total = count_lines(store, ObjectInventory::All)?;
    let reach = count_lines(store, ObjectInventory::Reachable)?;
    if reach > total {
        return Err(read(format!(
            "the store reaches {reach} objects but holds {total}"
        )));
    }
    Ok(format!(
        "{{\"loose\":{loose},\"packed\":{packed},\"unreachable\":{},\"kib\":{kib}}}",
        total - reach
    ))
}

/// `count_lines_v`: the number of lines Git prints; `store-read` with Git's
/// own diagnostic when it fails.
fn count_lines(store: &Store, inventory: ObjectInventory) -> Result<u64, Decision> {
    let command = match inventory {
        ObjectInventory::All => "cat-file",
        ObjectInventory::Reachable => "rev-list",
    };
    let failed = |detail: &str| {
        Decision::error(
            Reason::StoreRead,
            &format!("git {command} failed while counting objects: {detail}"),
        )
    };
    let (lines, status, stderr) = store
        .count_inventory(inventory)
        .map_err(|error| failed(&error.to_string()))?;
    if !status.success() {
        return Err(failed(&display(stderr.trim_ascii_end())));
    }
    Ok(lines)
}

/// `store_missing`: a selected store that does not exist, reported with
/// exit 1 once its nearest existing ancestor is a searchable directory and
/// no missing component's name is too long. Nothing is created.
pub(crate) fn missing(path: &Path) -> Decision {
    let read = |detail: String| Decision::error(Reason::StoreRead, &detail);
    let present = |path: &Path| fs::symlink_metadata(path).is_ok();
    match fs::metadata(path) {
        Ok(_) => return read("selected store appeared during inventory lookup".to_owned()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return read(format!(
                "cannot search the selected store path: {}: {error}",
                path.display()
            ));
        }
    }
    let mut ancestor = path.to_path_buf();
    let mut components: Vec<OsString> = Vec::new();
    while !present(&ancestor) {
        let Some(name) = ancestor.file_name() else {
            break;
        };
        components.push(name.to_os_string());
        ancestor = ancestor
            .parent()
            .map_or_else(|| PathBuf::from("/"), Path::to_path_buf);
    }
    if ancestor == path {
        return read("selected store appeared during inventory lookup".to_owned());
    }
    match access(Access::Search, &[ancestor.as_path()]) {
        Ok(answers) if answers == [true] => {}
        Ok(_) => {
            return read(format!(
                "cannot search the selected store path: {}",
                ancestor.display()
            ));
        }
        Err(refusal) => return refusal,
    }
    for component in components {
        let probe = ancestor.join(component);
        if let Err(error) = fs::metadata(&probe)
            && error.kind() == std::io::ErrorKind::InvalidFilename
            && !present(&probe)
        {
            return read(format!(
                "cannot search the selected store path: {}: {error}",
                probe.display()
            ));
        }
    }
    Decision {
        lines: vec![(
            Stream::Stderr,
            format!(
                "{{\"event\":\"store-missing\",\"store\":{}}}",
                json_string(&display(path.as_os_str().as_bytes()))
            ),
        )],
        exit: 1,
    }
}

/// `printf %q` of `text` in the C locale: `$'…'` quoting when a byte is a
/// control character or not ASCII, otherwise a backslash before each byte
/// the shell would read specially.
pub(crate) fn shell_quoted(text: &[u8]) -> String {
    if text.is_empty() {
        return "''".to_owned();
    }
    if text
        .iter()
        .any(|byte| byte.is_ascii_control() || !byte.is_ascii())
    {
        let mut out = String::from("$'");
        for byte in text {
            match byte {
                0x07 => out.push_str("\\a"),
                0x08 => out.push_str("\\b"),
                0x09 => out.push_str("\\t"),
                0x0a => out.push_str("\\n"),
                0x0b => out.push_str("\\v"),
                0x0c => out.push_str("\\f"),
                0x0d => out.push_str("\\r"),
                0x1b => out.push_str("\\E"),
                b'\\' => out.push_str("\\\\"),
                b'\'' => out.push_str("\\'"),
                byte if byte.is_ascii_control() || !byte.is_ascii() => {
                    let _ = write!(out, "\\{byte:03o}");
                }
                byte => out.push(char::from(*byte)),
            }
        }
        out.push('\'');
        return out;
    }
    let mut out = String::new();
    for (index, byte) in text.iter().enumerate() {
        let special = b" \t\n'\"\\|&;()<>!{}*[?]^$`,".contains(byte)
            || (index == 0 && matches!(byte, b'~' | b'#'));
        if special {
            out.push('\\');
        }
        out.push(char::from(*byte));
    }
    out
}

/// Every `*.lock` under `directory`, as `find` lists them: depth first, in
/// directory order, without following links. The first, relative to the
/// store and quoted, is enough for `gc`.
fn first_lock(store: &Path, directory: &Path) -> Result<Option<String>, ()> {
    for entry in fs::read_dir(directory).map_err(|_| ())? {
        let entry = entry.map_err(|_| ())?;
        let path = entry.path();
        if entry.file_name().as_bytes().ends_with(b".lock") {
            let relative = path.strip_prefix(store).unwrap_or(&path);
            return Ok(Some(shell_quoted(relative.as_os_str().as_bytes())));
        }
        if entry.file_type().map_err(|_| ())?.is_dir()
            && let Some(found) = first_lock(store, &path)?
        {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// `space_kib_v`: the KiB `du -sk` reports for `measured` and the KiB `df
/// -Pk` reports free where `target` lives; on failure, what each printed.
pub(crate) fn space(
    environment: &Environment,
    measured: &Path,
    target: &Path,
) -> Result<(u64, u64), (String, String)> {
    let run = |program: &str, flag: &str, path: &Path| -> String {
        Command::new(program)
            .env_clear()
            .envs(environment.variables().iter().cloned())
            .env("LC_ALL", "C")
            .args([flag, "--"])
            .arg(path)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| display(&output.stdout))
            .unwrap_or_default()
    };
    let need = run("du", "-sk", measured);
    let need = need
        .split(|character: char| character.is_ascii_whitespace())
        .next()
        .unwrap_or_default()
        .to_owned();
    let free = run("df", "-Pk", target);
    let free = free
        .trim_end_matches('\n')
        .rsplit('\n')
        .next()
        .and_then(|line| line.split_ascii_whitespace().nth(3))
        .unwrap_or_default()
        .to_owned();
    match (
        crate::grammar::decimal(need.as_bytes()),
        crate::grammar::decimal(free.as_bytes()),
    ) {
        (Some(need), Some(free)) => Ok((need, free)),
        _ => Err((need, free)),
    }
}

/// The subject's common Git directory, resolved physically, as
/// `recover_self` reads it; `None` outside a repository.
pub(crate) fn subject(environment: &Environment) -> Option<PathBuf> {
    let output = Command::new("git")
        .env_clear()
        .envs(environment.variables().iter().cloned())
        .env("LC_ALL", "C")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let common = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
    fs::canonicalize(std::ffi::OsStr::from_bytes(common)).ok()
}

fn cancellation_detail(observation: &str) -> String {
    format!(
        "maintenance was cancelled by a signal; {observation}the store keeps its published root and may still hold unreachable objects: run git locks doctor, then git locks gc --offline again"
    )
}

fn cancelled() -> Decision {
    Decision::error(Reason::StoreWrite, &cancellation_detail(""))
}

/// Run `gc --offline` for the caller's store.
pub(crate) fn gc(environment: &Environment) -> Decision {
    maintain(environment).unwrap_or_else(|refusal| refusal)
}

fn maintain(environment: &Environment) -> Result<Decision, Decision> {
    let cwd = std::env::current_dir()
        .map_err(|_| Decision::error(Reason::StoreRead, "cannot resolve the working directory"))?;
    let selected = match select_existing_store(environment.variables(), &cwd)
        .map_err(|error| crate::selection_refusal(&error))?
    {
        Selection::Store(selected) => selected,
        Selection::Missing(path) => return Err(missing(&path)),
    };
    let channel = SignalChannel::install().map_err(|error| {
        Decision::error(
            Reason::StoreWrite,
            &format!("cannot install the signal handlers: {error}"),
        )
    })?;
    let stop = || {
        if channel.received().is_some() {
            Err(cancelled())
        } else {
            Ok(())
        }
    };
    let physical = physical(environment, &selected)?;
    let store = Store::with_environment(&physical, environment.variables().iter().cloned());
    foreign_refs(&store)?;
    no_lock_files(&physical)?;
    ps_group_members(std::process::id(), true).map_err(|_| {
        Decision::error(
            Reason::StoreWrite,
            "cannot inspect GC process groups with ps; nothing was written",
        )
    })?;
    stop()?;
    let source = Traced::new(&store, environment);
    let mut planner = Maintenance {
        environment,
        physical: &physical,
        store: &store,
        channel: &channel,
        root: None,
        before: String::new(),
        retired: 0,
    };
    let backend = Cancellable {
        backend: git_locks_core::GitCli::for_offline_maintenance(&store),
        channel: &channel,
    };
    let once = RetryPolicy {
        attempts: 1,
        min: Duration::ZERO,
        max: Duration::ZERO,
        total: Duration::ZERO,
    };
    let outcome = commit(
        &source,
        &backend,
        &SystemClock,
        once,
        SplitMix64::new(0),
        &mut planner,
    );
    stop()?;
    let next = published(outcome, planner.root.clone())?;
    let pruned = prune(environment, &store, &channel);
    finish_prune(pruned, stop)?;
    let verified = (|| {
        let snapshot = source
            .read_state()
            .map_err(|error| Decision::error(Reason::StoreRead, &error.to_string()))?;
        stop()?;
        let now = environment::clocks(environment)?.lease;
        validated(&store, &snapshot, now)
            .map_err(|error| Decision::error(Reason::StoreRead, &error.to_string()))?;
        stop()?;
        source.note_validated_snapshot(&snapshot);
        if snapshot.root != next {
            return Err(Decision::error(
                Reason::StoreWrite,
                "the root moved during maintenance: a client is running; run git locks doctor",
            ));
        }
        if !doctor::healthy(environment, &physical) {
            return Err(Decision::error(
                Reason::StoreRead,
                "after maintenance git locks doctor reports findings: run git locks doctor",
            ));
        }
        stop()?;
        objects(&store)
    })();
    // An interrupted Git read may report a failure before we observe the signal.
    stop()?;
    let after = verified?;
    let root = next.map_or_else(|| "null".to_owned(), |root| format!("\"{root}\""));
    Ok(Decision::output(format!(
        "{{\"event\":\"maintained\",\"store\":{},\"root\":{root},\"retired\":{},\"before\":{},\"after\":{after}}}",
        json_string(&display(physical.as_os_str().as_bytes())),
        planner.retired,
        planner.before
    )))
}

/// `store_physical` and the self-mode refusal: the store's physical
/// directory, which every later read, scan and write uses, so moving a link
/// that selected the store cannot make `gc` check one store and prune
/// another. The subject's own Git directory is refused under any name.
fn physical(environment: &Environment, selected: &SelectedStore) -> Result<PathBuf, Decision> {
    let physical = fs::canonicalize(selected.path()).map_err(|_| {
        Decision::error(
            Reason::StoreRead,
            &format!(
                "cannot resolve the store directory: {}",
                selected.path().display()
            ),
        )
    })?;
    if selected.is_self() || subject(environment).is_some_and(|common| common == physical) {
        return Err(Decision::error(
            Reason::Usage,
            "gc refuses self mode: the store is the project's own Git directory, whose other refs and objects it must not prune; maintain a dedicated store",
        ));
    }
    Ok(physical)
}

/// A lock file is a writer that is running or was killed; `recover`, not
/// maintenance, decides about it.
fn no_lock_files(physical: &Path) -> Result<(), Decision> {
    match first_lock(physical, physical) {
        Err(()) => Err(Decision::error(
            Reason::StoreRead,
            "cannot search the store for lock files",
        )),
        Ok(Some(first)) => Err(Decision::error(
            Reason::StoreWrite,
            &format!(
                "a lock file remains in the store ({first}): a client is running or was killed; with every client stopped, run git locks recover --offline --backup <dir>"
            ),
        )),
        Ok(None) => Ok(()),
    }
}

/// The root after the one publication: the published one, or `read` when
/// nothing needed retiring.
fn published(
    outcome: Result<Committed<()>, CommitError<Decision>>,
    read: Option<String>,
) -> Result<Option<String>, Decision> {
    match outcome {
        Ok(Committed::Published { root, .. }) => Ok(Some(root)),
        Ok(Committed::Refused(())) => Ok(read),
        Err(CommitError::Read(error)) => {
            Err(Decision::error(Reason::StoreRead, &error.to_string()))
        }
        Err(CommitError::Plan(refusal)) => Err(refusal),
        Err(CommitError::Write(detail)) => Err(Decision::error(
            Reason::StoreWrite,
            &format!("could not publish the maintained root; nothing was pruned: {detail}"),
        )),
        Err(CommitError::Transaction(detail)) => Err(Decision::error(
            Reason::StoreWrite,
            &format!(
                "the root moved before maintenance published: a client is running; nothing was pruned: {detail}"
            ),
        )),
    }
}

/// A store the tool creates holds no ref outside `refs/locks/`. Another ref
/// means another repository's history (such as a project's bare repository
/// selected from outside it), whose objects `gc` must not prune.
fn foreign_refs(store: &Store) -> Result<(), Decision> {
    let output = store.ref_names().map_err(|error| {
        Decision::error(Reason::StoreRead, &format!("for-each-ref failed: {error}"))
    })?;
    if !output.status.success() {
        let mut said = output.stdout;
        said.extend_from_slice(&output.stderr);
        return Err(Decision::error(
            Reason::StoreRead,
            &format!("for-each-ref failed: {}", display(said.trim_ascii_end())),
        ));
    }
    let refs = display(&output.stdout);
    if let Some(other) = refs
        .lines()
        .find(|name| !name.is_empty() && !name.starts_with("refs/locks/"))
    {
        return Err(Decision::error(
            Reason::Usage,
            &format!(
                "gc maintains only a dedicated lock store, and this store holds {other}, outside refs/locks/: its other refs and objects are not the tool's to prune"
            ),
        ));
    }
    Ok(())
}

enum GcGroup {
    Settled,
    Pending,
}

fn gc_ps(inspect_threads: bool) -> Command {
    let mut ps = Command::new("ps");
    // A Linux thread-group leader can be a zombie while a worker still runs.
    if inspect_threads && cfg!(target_os = "linux") {
        ps.arg("-L");
    }
    ps
}

/// POSIX ps supplies group membership on hosts without pgrep.
fn ps_group_members(leader: u32, live_only: bool) -> std::io::Result<Vec<u32>> {
    let output = gc_ps(live_only)
        .args(["-A", "-o", "pid=", "-o", "stat=", "-o", "pgid="])
        .output()?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err(std::io::Error::other("cannot read GC group membership"));
    }
    let mut members = Vec::new();
    for row in std::str::from_utf8(&output.stdout)
        .map_err(std::io::Error::other)?
        .lines()
    {
        let mut fields = row.split_whitespace();
        let pid = fields.next().and_then(|field| field.parse::<u32>().ok());
        let state = fields.next();
        let process_group = fields.next().and_then(|field| field.parse::<u32>().ok());
        let (Some(pid), Some(state), Some(process_group), None) =
            (pid, state, process_group, fields.next())
        else {
            return Err(std::io::Error::other("cannot read GC group membership"));
        };
        if process_group == leader && (!live_only || !state.starts_with('Z')) {
            members.push(pid);
        }
    }
    members.sort_unstable();
    Ok(members)
}

/// Keep the Git leader unreaped while inspecting its group. This reserves
/// the group ID until the last broadcast, even when only zombies remain.
fn observe_gc_group(group: Group, leader: u32, send_term: bool) -> std::io::Result<GcGroup> {
    let id = leader.to_string();
    let members = || {
        let output = match Command::new("pgrep").args(["-g", &id, ".*"]).output() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return ps_group_members(leader, false);
            }
            result => result?,
        };
        match output.status.code() {
            Some(0) => {
                let mut pids = std::str::from_utf8(&output.stdout)
                    .map_err(std::io::Error::other)?
                    .split_whitespace()
                    .map(str::parse::<u32>)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(std::io::Error::other)?;
                if pids.is_empty() {
                    return Err(std::io::Error::other("pgrep reported no process IDs"));
                }
                pids.sort_unstable();
                Ok(pids)
            }
            Some(1) => ps_group_members(leader, false),
            _ => Err(std::io::Error::other("cannot read GC group membership")),
        }
    };

    let current = members()?;
    if current.is_empty() {
        return Ok(GcGroup::Settled);
    }
    // A group snapshot cannot identify every recipient of a broadcast.
    if send_term {
        group.signal(GroupSignal::Forward(Signal::Terminate))?;
    }
    let list = current
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let ps = gc_ps(true)
        .args(["-p", &list, "-o", "pgid=", "-o", "stat="])
        .output()?;
    let mut running = false;
    if ps.status.success() {
        let states = std::str::from_utf8(&ps.stdout).map_err(std::io::Error::other)?;
        if states.trim().is_empty() {
            return Err(std::io::Error::other("ps reported no process states"));
        }
        for row in states.lines() {
            let mut fields = row.split_whitespace();
            let process_group = fields.next().and_then(|value| value.parse::<u32>().ok());
            let state = fields.next();
            let (Some(process_group), Some(state)) = (process_group, state) else {
                return Err(std::io::Error::other("cannot read GC group state"));
            };
            running |= process_group == leader && !state.starts_with('Z');
        }
    }
    if running {
        std::thread::sleep(Duration::from_millis(20));
    } else if current == members()? {
        return if ps.status.success() {
            Ok(GcGroup::Settled)
        } else {
            Err(std::io::Error::other("cannot read GC group state"))
        };
    }
    Ok(GcGroup::Pending)
}

fn settle_gc_group(group: Group, leader: u32) -> std::io::Result<GcGroup> {
    for observation in 0..50 {
        if let GcGroup::Settled = observe_gc_group(group, leader, observation == 0)? {
            return Ok(GcGroup::Settled);
        }
    }
    Ok(GcGroup::Pending)
}

/// After the final group broadcast, inspect only. Keep the direct child
/// waitable until every remaining member has exited or observation fails.
fn force_gc_group(group: Group, leader: u32) -> std::io::Result<()> {
    group.signal(GroupSignal::Kill)?;
    while !ps_group_members(leader, true)?.is_empty() {
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

enum PruneOutcome {
    Finished,
    Cancelled(Decision),
    Forced(String),
}

fn forced_handoff(group: Group, child: &mut std::process::Child, reason: &str) -> PruneOutcome {
    let mut detail = format!("{reason}; requested SIGKILL");
    if force_gc_group(group, child.id()).is_err() {
        detail.push_str("; could not confirm GC group exit");
    }
    let _ = child.wait();
    PruneOutcome::Forced(detail)
}

fn finish_prune(
    result: Result<PruneOutcome, Decision>,
    stop: impl FnOnce() -> Result<(), Decision>,
) -> Result<(), Decision> {
    match result {
        Ok(PruneOutcome::Cancelled(detail)) => Err(detail),
        Ok(PruneOutcome::Forced(detail)) => {
            let detail = if stop().is_err() {
                cancellation_detail(&format!("{detail}; "))
            } else {
                detail
            };
            Err(Decision::error(Reason::StoreWrite, &detail))
        }
        other => {
            stop()?;
            other.map(|_| ())
        }
    }
}

/// `gc_run`: `git gc --prune=now` with no kept or largest pack, in a process
/// group of its own, so INT or TERM ends it before maintenance fails closed.
fn prune(
    environment: &Environment,
    store: &Store,
    channel: &SignalChannel,
) -> Result<PruneOutcome, Decision> {
    let failed = |detail: &str| Decision::error(Reason::StoreWrite, detail);
    let scratch =
        Scratch::create(environment).map_err(|()| failed("cannot create a temporary file"))?;
    let (Ok(stdout), Ok(stderr)) = (scratch.file.try_clone(), scratch.file.try_clone()) else {
        return Err(failed("cannot create a temporary file"));
    };
    let mut command = store.gc_command();
    command.stdout(stdout).stderr(stderr);
    // No terminal handoff and no launch gate: `git gc` runs in the
    // background of maintenance. A signal during the launch cancels it.
    let (mut child, group) =
        Group::spawn(&mut command, None, channel, None).map_err(|error| match error {
            SpawnError::Cancelled => cancelled(),
            SpawnError::Exec(error) | SpawnError::Gate(error) => failed(&format!(
                "git gc exited 127; the store keeps its published root: {error}"
            )),
        })?;
    // Keep Git waitable through both observations. The one-time test gate
    // orders an independent exit and TERM between the first pair.
    let mut exited = group.leader_exited();
    test_gate(environment, "GIT_LOCKS_PAUSE_BEFORE_GC_WAIT");
    let mut handoff_started = false;
    let status = loop {
        if channel.received().is_some() {
            let mut observation = String::from(match settle_gc_group(group, child.id()) {
                Ok(GcGroup::Settled) => "",
                Ok(GcGroup::Pending) => "GC group did not exit after TERM; requested SIGKILL; ",
                Err(_) => "could not inspect the remaining GC group; requested SIGKILL; ",
            });
            if !observation.is_empty() && force_gc_group(group, child.id()).is_err() {
                observation.push_str("could not confirm GC group exit; ");
            }
            let _ = child.wait();
            return Ok(PruneOutcome::Cancelled(failed(&cancellation_detail(
                &observation,
            ))));
        }
        match exited {
            Ok(true) => {
                if !handoff_started {
                    test_gate(environment, "GIT_LOCKS_PAUSE_AT_GC_HANDOFF");
                    handoff_started = true;
                }
                // No live group member can outlast the reserved identity,
                // including when cancellation races the final wait.
                match observe_gc_group(group, child.id(), false) {
                    Ok(GcGroup::Settled) => {}
                    Ok(GcGroup::Pending) => continue,
                    Err(_) => {
                        return Ok(forced_handoff(
                            group,
                            &mut child,
                            "cannot inspect the remaining GC group",
                        ));
                    }
                }
                break child
                    .wait()
                    .map_err(|error| failed(&format!("cannot wait for git gc: {error}")))?;
            }
            Ok(false) => {}
            Err(error) => {
                return Ok(forced_handoff(
                    group,
                    &mut child,
                    &format!("cannot wait for git gc: {error}"),
                ));
            }
        }
        // A CHLD or a signal wakes the wait; the bound only guards a lost
        // wake-up.
        let _ = channel.wait(Some(Duration::from_secs(1)));
        exited = group.leader_exited();
    };
    let detail = scratch.read();
    let code = status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .unwrap_or(1);
    if code != 0 {
        return Err(failed(&format!(
            "git gc exited {code}; the store keeps its published root: {}",
            detail.trim_end_matches('\n')
        )));
    }
    Ok(PruneOutcome::Finished)
}

/// A private file for `git gc`'s output, removed when dropped.
struct Scratch {
    path: PathBuf,
    file: fs::File,
}

impl Scratch {
    fn create(environment: &Environment) -> Result<Self, ()> {
        let parent = environment
            .get("TMPDIR")
            .filter(|value| !value.is_empty())
            .map_or_else(std::env::temp_dir, PathBuf::from);
        for attempt in 0..100_u32 {
            let path = parent.join(format!("git-locks-gc.{}.{attempt}", std::process::id()));
            match fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => return Ok(Self { path, file }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(()),
            }
        }
        Err(())
    }

    fn read(&self) -> String {
        let mut bytes = Vec::new();
        let _ = fs::File::open(&self.path).and_then(|mut file| file.read_to_end(&mut bytes));
        display(&bytes)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// The publication backend, refusing to publish once INT or TERM arrived:
/// a signal at the commit gate ends maintenance with nothing published.
struct Cancellable<'c> {
    backend: git_locks_core::GitCli,
    channel: &'c SignalChannel,
}

impl Backend for Cancellable<'_> {
    fn write_blob(&self, bytes: &[u8], deadline: Option<Instant>) -> Result<String, WriteError> {
        self.backend.write_blob(bytes, deadline)
    }

    fn publish(
        &self,
        expected: Option<&str>,
        edits: &[git_locks_core::Edit],
        deadline: Option<Instant>,
    ) -> Publication {
        if self.channel.received().is_some() {
            return Publication::Failed(cancellation_detail(""));
        }
        self.backend.publish(expected, edits, deadline)
    }
}

/// `gc`'s one pass against the root it read and validated: a healthy
/// `doctor`, room to repack, the counts before, and the `dirs/` entries to
/// retire.
struct Maintenance<'m> {
    environment: &'m Environment,
    physical: &'m Path,
    store: &'m Store,
    channel: &'m SignalChannel,
    /// The root the pass read.
    root: Option<String>,
    /// The `objects` JSON before maintenance.
    before: String,
    retired: usize,
}

impl Planner for Maintenance<'_> {
    type Value = ();
    type Error = Decision;

    fn now(&mut self) -> Result<u64, Decision> {
        Ok(environment::clocks(self.environment)?.lease)
    }

    fn plan(
        &mut self,
        state: &State,
        _now: u64,
        _hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<()>, Decision> {
        if self.channel.received().is_some() {
            return Err(cancelled());
        }
        if !doctor::healthy(self.environment, self.physical) {
            return Err(Decision::error(
                Reason::StoreRead,
                "git locks doctor reports findings; maintenance runs only on a healthy store: run git locks doctor",
            ));
        }
        let (need, free) = space(
            self.environment,
            &self.physical.join("objects"),
            &self.physical.join(""),
        )
        .map_err(|(need, free)| {
            Decision::error(
                Reason::StoreWrite,
                &format!(
                    "cannot measure the objects (du: '{need}') or the free space (df: '{free}'); nothing was written"
                ),
            )
        })?;
        if need > free {
            return Err(Decision::error(
                Reason::StoreWrite,
                &format!(
                    "repacking needs up to {need} KiB and the store's filesystem has {free} KiB free; nothing was written"
                ),
            ));
        }
        self.before = objects(self.store)?;
        self.root.clone_from(&state.root);
        // A directory token is not authority: the root's compare-and-swap
        // orders every publication, and a claim that finds no token creates
        // one. A token whose object another entry names frees nothing.
        let dirs = |name: &[u8]| name.starts_with(b"dirs/");
        let named: BTreeSet<&str> = state
            .entries
            .iter()
            .filter(|entry| !dirs(&entry.name))
            .map(|entry| entry.record.raw().oid())
            .collect();
        let mut plan = Plan::new(state.root.clone());
        self.retired = 0;
        for entry in &state.entries {
            let oid = entry.record.raw().oid();
            if dirs(&entry.name) && !named.contains(oid) {
                plan.set(&entry.name, Some(oid), After::Delete)
                    .map_err(|conflict| {
                        Decision::error(Reason::StoreWrite, &format!("{conflict:?}"))
                    })?;
                self.retired += 1;
            }
        }
        if self.retired == 0 {
            return Ok(Pass::Refused(()));
        }
        Ok(Pass::Publish {
            plan,
            blobs: BTreeMap::new(),
            value: (),
        })
    }

    fn gate(&mut self, gate: Gate) {
        let name = match gate {
            Gate::AfterRead => "GIT_LOCKS_PAUSE_AFTER_READ",
            Gate::BeforeCommit => "GIT_LOCKS_PAUSE_BEFORE_COMMIT",
        };
        let channel = self.channel;
        test_gate_until(self.environment, name, &|| channel.received().is_some());
    }
}

#[cfg(test)]
mod cancellation_ordering {
    use super::*;

    #[test]
    fn pending_signal_precedes_an_ordinary_prune_error() {
        let failed = Decision::error(Reason::StoreWrite, "git gc exited 1");
        assert_eq!(
            finish_prune(Err(failed), || Err(cancelled())),
            Err(cancelled())
        );
    }
}
