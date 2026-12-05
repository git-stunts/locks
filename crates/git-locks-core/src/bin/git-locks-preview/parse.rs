//! One parser for every synopsis frozen in `docs/contract.md#synopses`. It
//! turns the whole argument vector into a typed [`Invocation`] or one usage
//! diagnostic before anything reads the environment, a clock or a store.

use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;

use crate::grammar::{
    DEFAULT_TTL, decimal, is_oid, line, name, nonempty_line, path, semaphore_request, ttl, wait,
};
use crate::text::display;

/// A usage error: the `detail` of one `{"event":"error","reason":"usage"}` line.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Usage(pub(crate) String);

impl From<String> for Usage {
    fn from(detail: String) -> Self {
        Self(detail)
    }
}

/// What the argument vector asks for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Invocation {
    /// No command or an unknown one: the whole usage object as an error.
    UsageObject,
    /// `help`, `--help` or `-h`: the whole usage object on stdout.
    FullHelp,
    /// `<command> --help` or `-h`: that command's synopsis on stdout.
    CommandHelp(&'static str),
    /// `version` or `--version`.
    Version,
    /// `schema`.
    Schema,
    /// A command that reads or changes a store.
    Run(Request),
}

/// A claim's options and paths; `with` and `batch` records share it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Claim {
    pub(crate) job: String,
    pub(crate) holder: String,
    pub(crate) ttl: u64,
    pub(crate) parent: Option<String>,
    pub(crate) note: String,
    pub(crate) paths: Vec<String>,
}

/// One `--job` of `release` with the guards that follow it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ReleaseJob {
    pub(crate) job: String,
    pub(crate) record: Option<String>,
    pub(crate) acquisition: Option<String>,
}

/// A `with` invocation: a claim over its paths, its semaphore requests, the
/// admission wait, whether it renews (`--renew`, git-stunts/locks#78) and
/// the wrapped command.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct With {
    pub(crate) claim: Claim,
    pub(crate) wait: u64,
    pub(crate) semaphores: Vec<(String, u64)>,
    pub(crate) renew: bool,
    pub(crate) command: Vec<OsString>,
}

/// The smallest TTL `with --renew` accepts, so the renewal interval
/// (`TTL / 3`) is at least one second.
pub(crate) const RENEW_TTL_MIN: u64 = 3;

/// A `sem` subcommand with its semaphore name.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Semaphore {
    Create {
        name: String,
        capacity: u64,
    },
    Acquire {
        name: String,
        job: String,
        holder: String,
        ttl: u64,
        wait: u64,
    },
    Release {
        name: String,
        guard: ReleaseJob,
    },
    Show {
        name: String,
    },
    List,
    Delete {
        name: String,
    },
}

/// A parsed store command.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Request {
    Claim(Claim),
    /// `batch`: its records come from stdin, parsed by [`crate::batch`].
    Batch,
    Release(Vec<ReleaseJob>),
    Check(Vec<String>),
    List {
        no_init: bool,
    },
    Sweep,
    /// `store`, with `--objects` when `objects` is set.
    Store {
        objects: bool,
    },
    Show {
        job: String,
    },
    Ttl {
        job: String,
    },
    Extend {
        job: String,
        ttl: u64,
        acquisition: Option<String>,
    },
    With(With),
    Doctor,
    Migrate,
    /// `recover --offline --backup <dir>`: the backup directory as given.
    Recover {
        backup: OsString,
    },
    /// `gc --offline`.
    Gc,
    Sem(Semaphore),
}

impl Request {
    /// The command as the contract names it, with a `sem` verb when there is one.
    pub(crate) fn command(&self) -> &'static str {
        match self {
            Self::Claim(_) => "claim",
            Self::Batch => "batch",
            Self::Release(_) => "release",
            Self::Check(_) => "check",
            Self::List { .. } => "list",
            Self::Sweep => "sweep",
            Self::Store { .. } => "store",
            Self::Show { .. } => "show",
            Self::Ttl { .. } => "ttl",
            Self::Extend { .. } => "extend",
            Self::With(_) => "with",
            Self::Doctor => "doctor",
            Self::Migrate => "migrate",
            Self::Recover { .. } => "recover",
            Self::Gc => "gc",
            Self::Sem(Semaphore::Create { .. }) => "sem create",
            Self::Sem(Semaphore::Acquire { .. }) => "sem acquire",
            Self::Sem(Semaphore::Release { .. }) => "sem release",
            Self::Sem(Semaphore::Show { .. }) => "sem show",
            Self::Sem(Semaphore::List) => "sem list",
            Self::Sem(Semaphore::Delete { .. }) => "sem delete",
        }
    }
}

/// Every command of the synopses, in their order.
pub(crate) const COMMANDS: [&str; 19] = [
    "claim", "batch", "release", "check", "list", "sweep", "store", "show", "ttl", "extend",
    "with", "doctor", "migrate", "recover", "gc", "sem", "version", "schema", "help",
];

/// The `sem` subcommands.
const SEM_VERBS: [&str; 6] = ["create", "acquire", "release", "show", "list", "delete"];

/// Every option a `sem` subcommand takes, for naming one given to the wrong verb.
const SEM_OPTIONS: [&str; 7] = [
    "--job",
    "--holder",
    "--ttl",
    "--wait",
    "--capacity",
    "--record",
    "--acquisition",
];

/// The options of a command, or of a `sem` verb, that take a value.
fn value_options(command: &str) -> &'static [&'static str] {
    match command {
        "claim" => &["--job", "--holder", "--ttl", "--parent", "--note"],
        "release" | "sem release" => &["--job", "--record", "--acquisition"],
        "show" | "ttl" => &["--job"],
        "extend" => &["--job", "--ttl", "--acquisition"],
        "with" => &[
            "--job", "--holder", "--ttl", "--wait", "--sem", "--parent", "--note",
        ],
        "sem create" => &["--capacity"],
        "sem acquire" => &["--job", "--holder", "--ttl", "--wait"],
        "recover" => &["--backup"],
        _ => &[],
    }
}

/// The options of a command that take no value.
fn flag_options(command: &str) -> &'static [&'static str] {
    match command {
        "list" => &["--no-init"],
        "store" => &["--objects"],
        "migrate" | "recover" | "gc" => &["--offline"],
        "with" => &["--renew"],
        _ => &[],
    }
}

fn bytes(argument: &OsString) -> &[u8] {
    argument.as_bytes()
}

/// The command, or `sem` with its verb, whose option table applies.
fn scope(command: &str, args: &[OsString]) -> String {
    match (command, args.first().map(bytes)) {
        ("sem", Some(verb)) => format!("sem {}", display(verb)),
        _ => command.to_owned(),
    }
}

/// Explicit help: `--help` or `-h` in an option position before the first `--`,
/// never as another option's value.
fn asks_for_help(command: &str, args: &[OsString]) -> bool {
    let values = value_options(&scope(command, args));
    let mut position = 0;
    while let Some(argument) = args.get(position).map(bytes) {
        match argument {
            b"--" => return false,
            b"--help" | b"-h" => return true,
            _ if values.iter().any(|option| option.as_bytes() == argument) => position += 2,
            _ => position += 1,
        }
    }
    false
}

/// Parse a whole argument vector, without the program name.
pub(crate) fn invocation(args: &[OsString]) -> Result<Invocation, Usage> {
    let Some((first, rest)) = args.split_first() else {
        return Ok(Invocation::UsageObject);
    };
    let first = bytes(first);
    if matches!(first, b"help" | b"--help" | b"-h") {
        return Ok(Invocation::FullHelp);
    }
    let alias = if first == b"--version" {
        &b"version"[..]
    } else {
        first
    };
    let Some(command) = COMMANDS
        .iter()
        .copied()
        .find(|command| command.as_bytes() == alias)
    else {
        return Ok(Invocation::UsageObject);
    };
    if asks_for_help(command, rest) {
        return Ok(Invocation::CommandHelp(command));
    }
    match command {
        "version" => no_arguments(command, rest).map(|()| Invocation::Version),
        "schema" => no_arguments(command, rest).map(|()| Invocation::Schema),
        _ => request(command, rest).map(Invocation::Run),
    }
}

fn request(command: &str, args: &[OsString]) -> Result<Request, Usage> {
    Ok(match command {
        "claim" => Request::Claim(claim(args)?),
        "batch" => no_arguments(command, args).map(|()| Request::Batch)?,
        "release" => Request::Release(release(args)?),
        "check" => Request::Check(check(args)?),
        "list" => Request::List {
            no_init: !flags(command, args)?.is_empty(),
        },
        "sweep" => no_arguments(command, args).map(|()| Request::Sweep)?,
        "store" => Request::Store {
            objects: !flags(command, args)?.is_empty(),
        },
        "show" => Request::Show {
            job: job_only(command, args)?,
        },
        "ttl" => Request::Ttl {
            job: job_only(command, args)?,
        },
        "extend" => extend(args)?,
        "with" => Request::With(with(args)?),
        "doctor" => no_arguments(command, args).map(|()| Request::Doctor)?,
        "migrate" => migrate(args)?,
        "recover" => recover(args)?,
        "gc" => gc(args)?,
        _ => Request::Sem(semaphore(args)?),
    })
}

/// One scanned argument before the first `--`.
enum Item<'a> {
    /// A known option with its value, or `None` for a flag.
    Option(&'static str, Option<&'a [u8]>),
    /// An operand: an argument that does not begin with `-`.
    Operand(&'a [u8]),
}

/// Options and operands up to `--` when `dashdash` is set, and what follows it.
/// An argument that begins with `-` and is not an option of `command` is
/// reported by `unknown`; an option that takes a value consumes the next
/// argument whatever it begins with.
fn scan<'a>(
    command: &str,
    args: &'a [OsString],
    dashdash: bool,
    unknown: &dyn Fn(&[u8]) -> Usage,
) -> Result<(Vec<Item<'a>>, Option<&'a [OsString]>), Usage> {
    let values = value_options(command);
    let flags = flag_options(command);
    let mut items = Vec::new();
    let mut position = 0;
    while let Some(argument) = args.get(position).map(bytes) {
        position += 1;
        if dashdash && argument == b"--" {
            return Ok((items, Some(&args[position..])));
        }
        if let Some(option) = values
            .iter()
            .copied()
            .find(|option| option.as_bytes() == argument)
        {
            let value = args
                .get(position)
                .map(bytes)
                .ok_or_else(|| Usage(format!("{option} needs a value")))?;
            position += 1;
            items.push(Item::Option(option, Some(value)));
        } else if let Some(flag) = flags
            .iter()
            .copied()
            .find(|flag| flag.as_bytes() == argument)
        {
            items.push(Item::Option(flag, None));
        } else if argument.starts_with(b"-") {
            return Err(unknown(argument));
        } else {
            items.push(Item::Operand(argument));
        }
    }
    Ok((items, None))
}

fn unknown_option(command: &str) -> impl Fn(&[u8]) -> Usage + '_ {
    move |option| Usage(format!("{command}: unknown option '{}'", display(option)))
}

fn extra_operand(command: &str, operand: &[u8]) -> Usage {
    Usage(format!(
        "{command}: unexpected operand '{}'",
        display(operand)
    ))
}

/// The flags of a command with no operands and no value options.
fn flags(command: &str, args: &[OsString]) -> Result<Vec<&'static str>, Usage> {
    let (items, _) = scan(command, args, false, &unknown_option(command))?;
    items
        .into_iter()
        .map(|item| match item {
            Item::Option(flag, _) => Ok(flag),
            Item::Operand(operand) => Err(extra_operand(command, operand)),
        })
        .collect()
}

fn no_arguments(command: &str, args: &[OsString]) -> Result<(), Usage> {
    flags(command, args).map(|_| ())
}

/// The last value of each value option, the flags given, and the operands,
/// in order.
struct Options<'a> {
    values: Vec<(&'static str, &'a [u8])>,
    flags: Vec<&'static str>,
    operands: Vec<&'a [u8]>,
}

impl<'a> Options<'a> {
    fn new(items: Vec<Item<'a>>) -> Self {
        let mut options = Self {
            values: Vec::new(),
            flags: Vec::new(),
            operands: Vec::new(),
        };
        for item in items {
            match item {
                Item::Option(option, Some(value)) => options.values.push((option, value)),
                Item::Option(flag, None) => options.flags.push(flag),
                Item::Operand(operand) => options.operands.push(operand),
            }
        }
        options
    }

    /// Whether `flag` was given, once or more.
    fn flag(&self, flag: &str) -> bool {
        self.flags.contains(&flag)
    }

    /// The last value given to `option`: a repeated single-value option keeps it.
    fn last(&self, option: &str) -> Option<&'a [u8]> {
        self.values
            .iter()
            .rev()
            .find(|(name, _)| *name == option)
            .map(|(_, value)| *value)
    }

    fn required(&self, command: &str, option: &str, placeholder: &str) -> Result<&'a [u8], Usage> {
        self.last(option)
            .ok_or_else(|| Usage(format!("{command} needs {option} {placeholder}")))
    }

    fn no_operands(&self, command: &str) -> Result<(), Usage> {
        self.operands
            .first()
            .map_or(Ok(()), |operand| Err(extra_operand(command, operand)))
    }
}

/// A `--job` value: nonempty and in the name grammar.
fn job(text: &[u8]) -> Result<String, Usage> {
    if text.is_empty() {
        return Err(Usage("--job must not be empty".to_owned()));
    }
    Ok(name("job id", text)?)
}

fn holder(text: &[u8]) -> Result<String, Usage> {
    nonempty_line(text)
        .ok_or_else(|| Usage("--holder must be one nonempty line of valid UTF-8".to_owned()))
}

fn note(text: Option<&[u8]>) -> Result<String, Usage> {
    text.map_or(Ok(String::new()), |text| {
        line(text).ok_or_else(|| Usage("--note must be one line of valid UTF-8".to_owned()))
    })
}

fn acquisition(text: &[u8]) -> Result<String, Usage> {
    nonempty_line(text)
        .ok_or_else(|| Usage("--acquisition must be one nonempty line of valid UTF-8".to_owned()))
}

fn record(text: &[u8]) -> Result<String, Usage> {
    if is_oid(text) {
        Ok(display(text))
    } else {
        Err(Usage(format!(
            "--record '{}' must be a 40- or 64-digit lowercase hexadecimal object id",
            display(text)
        )))
    }
}

fn paths(command: &str, operands: &[&[u8]]) -> Result<Vec<String>, Usage> {
    if operands.is_empty() {
        return Err(Usage(format!("{command} needs at least one <path>")));
    }
    operands
        .iter()
        .map(|operand| path(operand).map_err(Usage))
        .collect()
}

/// The options `claim` and `with` share, checked in the order the Bash
/// reference checks them; `paths` are the already-normalized operands.
fn claim_options(command: &str, options: &Options<'_>, paths: Vec<String>) -> Result<Claim, Usage> {
    let job_text = options.required(command, "--job", "<id>")?;
    let holder_text = options.required(command, "--holder", "<name>")?;
    let job = job(job_text)?;
    let holder = holder(holder_text)?;
    let ttl = options
        .last("--ttl")
        .map_or(Ok(DEFAULT_TTL), |text| ttl("--ttl", text))?;
    let note = note(options.last("--note"))?;
    let parent = options
        .last("--parent")
        .map(|text| name("parent id", text))
        .transpose()?;
    Ok(Claim {
        job,
        holder,
        ttl,
        parent,
        note,
        paths,
    })
}

fn claim(args: &[OsString]) -> Result<Claim, Usage> {
    let (items, rest) = scan("claim", args, true, &unknown_option("claim"))?;
    let mut options = Options::new(items);
    options
        .operands
        .extend(rest.unwrap_or_default().iter().map(bytes));
    let job_and_holder = claim_options("claim", &options, Vec::new())?;
    let paths = paths("claim", &options.operands)?;
    Ok(Claim {
        paths,
        ..job_and_holder
    })
}

fn check(args: &[OsString]) -> Result<Vec<String>, Usage> {
    let (items, rest) = scan("check", args, true, &unknown_option("check"))?;
    let mut options = Options::new(items);
    options
        .operands
        .extend(rest.unwrap_or_default().iter().map(bytes));
    paths("check", &options.operands)
}

fn job_only(command: &str, args: &[OsString]) -> Result<String, Usage> {
    let (items, _) = scan(command, args, false, &unknown_option(command))?;
    let options = Options::new(items);
    options.no_operands(command)?;
    job(options.required(command, "--job", "<id>")?)
}

fn extend(args: &[OsString]) -> Result<Request, Usage> {
    let (items, _) = scan("extend", args, false, &unknown_option("extend"))?;
    let options = Options::new(items);
    options.no_operands("extend")?;
    let job_text = options.required("extend", "--job", "<id>")?;
    let ttl_text = options.required("extend", "--ttl", "<seconds>")?;
    Ok(Request::Extend {
        job: job(job_text)?,
        ttl: ttl("--ttl", ttl_text)?,
        acquisition: options.last("--acquisition").map(acquisition).transpose()?,
    })
}

fn migrate(args: &[OsString]) -> Result<Request, Usage> {
    if flags("migrate", args)?.is_empty() {
        // `migrate_args`' line, which names the missing option.
        return Err(Usage(
            "migration requires stopped writers: git locks migrate --offline".to_owned(),
        ));
    }
    Ok(Request::Migrate)
}

/// `gc_args`: every argument but `--offline` is refused by name, in order,
/// then a missing `--offline`.
fn gc(args: &[OsString]) -> Result<Request, Usage> {
    if let Some(other) = args.iter().find(|arg| bytes(arg) != b"--offline") {
        return Err(Usage(format!(
            "gc: unknown argument {}; usage: git locks gc --offline",
            display(bytes(other))
        )));
    }
    if args.is_empty() {
        return Err(Usage(
            "maintenance requires stopped clients: git locks gc --offline".to_owned(),
        ));
    }
    Ok(Request::Gc)
}

/// `recover_args`: `--backup` takes the next argument, which must not be
/// empty, and may be given once; every other argument but `--offline` is
/// refused by name, in order. Then a missing `--offline`, then a missing
/// `--backup`.
fn recover(args: &[OsString]) -> Result<Request, Usage> {
    const SYNOPSIS: &str = "git locks recover --offline --backup <dir>";
    let mut offline = false;
    let mut backup: Option<OsString> = None;
    let mut position = 0;
    while let Some(argument) = args.get(position) {
        match bytes(argument) {
            b"--offline" => offline = true,
            b"--backup" => {
                let value = args
                    .get(position + 1)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| Usage("recover: --backup needs a directory".to_owned()))?;
                if backup.replace(value.clone()).is_some() {
                    return Err(Usage("recover: --backup given twice".to_owned()));
                }
                position += 1;
            }
            other => {
                return Err(Usage(format!(
                    "recover: unknown argument {}; usage: {SYNOPSIS}",
                    display(other)
                )));
            }
        }
        position += 1;
    }
    if !offline {
        return Err(Usage(format!(
            "recovery requires stopped clients: {SYNOPSIS}"
        )));
    }
    let backup = backup.ok_or_else(|| {
        Usage(
            "recover needs --backup <dir>: a new directory outside the store for its copy"
                .to_owned(),
        )
    })?;
    Ok(Request::Recover { backup })
}

/// `release`: each `--job` adds a job, and each guard applies to the `--job` before it.
fn release(args: &[OsString]) -> Result<Vec<ReleaseJob>, Usage> {
    let (items, _) = scan("release", args, false, &unknown_option("release"))?;
    let mut jobs: Vec<ReleaseJob> = Vec::new();
    for item in items {
        match item {
            Item::Operand(operand) => return Err(extra_operand("release", operand)),
            Item::Option("--job", Some(value)) => {
                jobs.push(ReleaseJob {
                    job: job(value)?,
                    ..ReleaseJob::default()
                });
            }
            Item::Option(guard, Some(value)) => {
                let Some(last) = jobs.last_mut() else {
                    return Err(Usage(format!("{guard} must follow the --job it guards")));
                };
                if guard == "--record" {
                    last.record = Some(record(value)?);
                } else {
                    last.acquisition = Some(acquisition(value)?);
                }
            }
            Item::Option(_, None) => {}
        }
    }
    if jobs.is_empty() {
        return Err(Usage("release needs --job <id>".to_owned()));
    }
    Ok(jobs)
}

fn with(args: &[OsString]) -> Result<With, Usage> {
    let (items, rest) = scan("with", args, true, &unknown_option("with"))?;
    let options = Options::new(items);
    options.required("with", "--job", "<id>")?;
    options.required("with", "--holder", "<name>")?;
    let Some(command) = rest else {
        return Err(Usage(
            "with needs -- followed by the <command> to run".to_owned(),
        ));
    };
    if command.is_empty() {
        return Err(Usage("with needs a <command> after --".to_owned()));
    }
    let sem_values: Vec<&[u8]> = options
        .values
        .iter()
        .filter(|(option, _)| *option == "--sem")
        .map(|(_, value)| *value)
        .collect();
    if options.operands.is_empty() && sem_values.is_empty() {
        return Err(Usage("with needs at least one <path> or --sem".to_owned()));
    }
    let wait = options.last("--wait").map_or(Ok(0), wait)?;
    let mut semaphores: Vec<(String, u64)> = Vec::new();
    for value in sem_values {
        let (semaphore, count) = semaphore_request(value)?;
        if semaphores.iter().any(|(seen, _)| *seen == semaphore) {
            return Err(Usage(format!("duplicate semaphore name '{semaphore}'")));
        }
        semaphores.push((semaphore, count));
    }
    let normalized = options
        .operands
        .iter()
        .map(|operand| path(operand).map_err(Usage))
        .collect::<Result<_, _>>()?;
    let claim = claim_options("with", &options, normalized)?;
    let renew = options.flag("--renew");
    if renew && claim.ttl < RENEW_TTL_MIN {
        return Err(Usage(format!(
            "--ttl {} is too short for --renew, which needs at least {RENEW_TTL_MIN} seconds",
            claim.ttl
        )));
    }
    Ok(With {
        claim,
        wait,
        semaphores,
        renew,
        command: command.to_vec(),
    })
}

/// The diagnostic for an option a `sem` verb does not take.
fn sem_unknown(scope: &str) -> impl Fn(&[u8]) -> Usage + '_ {
    move |option| {
        let shown = display(option);
        if scope == "sem acquire" && matches!(option, b"--record" | b"--acquisition") {
            Usage(format!(
                "{shown} is a release guard; sem acquire does not accept it"
            ))
        } else if SEM_OPTIONS.iter().any(|known| known.as_bytes() == option) {
            Usage(format!("{scope} does not accept {shown}"))
        } else {
            Usage(format!("{scope}: unknown option '{shown}'"))
        }
    }
}

fn semaphore(args: &[OsString]) -> Result<Semaphore, Usage> {
    let Some((verb, rest)) = args.split_first() else {
        return Err(Usage(format!(
            "sem needs a subcommand: {}",
            SEM_VERBS.join(", ")
        )));
    };
    let Some(verb) = SEM_VERBS
        .iter()
        .copied()
        .find(|known| known.as_bytes() == bytes(verb))
    else {
        return Err(Usage(format!(
            "unknown sem subcommand '{}'",
            display(bytes(verb))
        )));
    };
    let scope = format!("sem {verb}");
    if verb == "list" {
        let (items, _) = scan(&scope, rest, false, &sem_unknown(&scope))?;
        Options::new(items).no_operands(&scope)?;
        return Ok(Semaphore::List);
    }
    let Some((first, rest)) = rest.split_first() else {
        return Err(Usage(format!("{scope} needs a <name>")));
    };
    let first = bytes(first);
    if first.starts_with(b"-") {
        return Err(Usage(format!(
            "{scope} needs a <name> before any option, not '{}'",
            display(first)
        )));
    }
    let semaphore = name("semaphore name", first)?;
    let (items, _) = scan(&scope, rest, false, &sem_unknown(&scope))?;
    let options = Options::new(items);
    options.no_operands(&scope)?;
    semaphore_verb(verb, &scope, semaphore, &options)
}

fn semaphore_verb(
    verb: &str,
    scope: &str,
    name: String,
    options: &Options<'_>,
) -> Result<Semaphore, Usage> {
    Ok(match verb {
        "create" => {
            let text = options.required(scope, "--capacity", "<n>")?;
            let capacity = decimal(text).filter(|value| *value > 0).ok_or_else(|| {
                Usage(format!(
                    "--capacity '{}' must be a decimal integer from 1 through {}",
                    display(text),
                    crate::grammar::INTEGER_MAX
                ))
            })?;
            Semaphore::Create { name, capacity }
        }
        "acquire" => {
            let job_text = options.required(scope, "--job", "<id>")?;
            let holder_text = options.required(scope, "--holder", "<name>")?;
            Semaphore::Acquire {
                name,
                job: job(job_text)?,
                ttl: options
                    .last("--ttl")
                    .map_or(Ok(DEFAULT_TTL), |text| ttl("--ttl", text))?,
                holder: holder(holder_text)?,
                wait: options.last("--wait").map_or(Ok(0), wait)?,
            }
        }
        "release" => Semaphore::Release {
            name,
            guard: ReleaseJob {
                job: job(options.required(scope, "--job", "<id>")?)?,
                record: options.last("--record").map(record).transpose()?,
                acquisition: options.last("--acquisition").map(acquisition).transpose()?,
            },
        },
        "show" => Semaphore::Show { name },
        _ => Semaphore::Delete { name },
    })
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    use super::{Claim, Invocation, ReleaseJob, Request, Semaphore, Usage, invocation};

    fn parse(args: &[&str]) -> Result<Invocation, Usage> {
        invocation(&args.iter().map(OsString::from).collect::<Vec<_>>())
    }

    fn run(args: &[&str]) -> Request {
        match parse(args) {
            Ok(Invocation::Run(request)) => request,
            other => panic!("{args:?}: {other:?}"),
        }
    }

    fn refused(args: &[&str], names: &str) {
        match parse(args) {
            Err(Usage(detail)) => assert!(detail.contains(names), "{args:?}: {detail}"),
            other => panic!("{args:?}: {other:?}"),
        }
    }

    #[test]
    fn help_is_an_option_position_before_dashdash() {
        for args in [
            &["help"][..],
            &["help", "extra"],
            &["help", "--help"],
            &["--help"],
            &["-h"],
        ] {
            assert_eq!(parse(args), Ok(Invocation::FullHelp), "{args:?}");
        }
        assert_eq!(parse(&[]), Ok(Invocation::UsageObject));
        assert_eq!(parse(&["bogus"]), Ok(Invocation::UsageObject));
        assert_eq!(
            parse(&["claim", "--bogus", "--help"]),
            Ok(Invocation::CommandHelp("claim"))
        );
        assert_eq!(
            parse(&["claim", "--job", "j", "-h"]),
            Ok(Invocation::CommandHelp("claim"))
        );
        assert_eq!(
            parse(&["version", "--help"]),
            Ok(Invocation::CommandHelp("version"))
        );
        assert_eq!(
            parse(&["--version", "-h"]),
            Ok(Invocation::CommandHelp("version"))
        );
        assert_eq!(
            parse(&["schema", "-h"]),
            Ok(Invocation::CommandHelp("schema"))
        );
        assert_eq!(
            parse(&["sem", "--help"]),
            Ok(Invocation::CommandHelp("sem"))
        );
        assert_eq!(
            parse(&["sem", "create", "--help"]),
            Ok(Invocation::CommandHelp("sem"))
        );
        assert_eq!(parse(&["version"]), Ok(Invocation::Version));
        assert_eq!(parse(&["--version"]), Ok(Invocation::Version));
        assert_eq!(parse(&["schema"]), Ok(Invocation::Schema));
    }

    #[test]
    fn an_option_value_is_never_help() {
        let Request::Claim(claim) =
            run(&["claim", "--job", "j", "--holder", "h", "--note", "-h", "p"])
        else {
            panic!()
        };
        assert_eq!(claim.note, "-h");
        let Request::Claim(claim) = run(&["claim", "--job", "j", "--holder", "-bot", "p"]) else {
            panic!()
        };
        assert_eq!(claim.holder, "-bot");
        refused(
            &[
                "claim", "--job", "j", "--holder", "h", "--ttl", "--help", "p",
            ],
            "--ttl",
        );
        refused(&["sem", "create", "s", "--capacity", "-h"], "--capacity");
    }

    #[test]
    fn help_after_dashdash_belongs_to_the_wrapped_command() {
        let Request::With(with) = run(&[
            "with", "--job", "w", "--holder", "h", "p", "--", "sh", "--help",
        ]) else {
            panic!()
        };
        assert_eq!(
            with.command,
            [OsString::from("sh"), OsString::from("--help")]
        );
        let Request::Check(paths) = run(&["check", "--", "--help"]) else {
            panic!()
        };
        assert_eq!(paths, ["--help"]);
    }

    #[test]
    fn claim_values_are_normalized() {
        let request = run(&[
            "claim",
            "--job",
            "a",
            "--job",
            "b",
            "--holder",
            "héloïse",
            "--ttl",
            "010",
            "--parent",
            "p",
            "*.md",
            "a/?",
            "src/",
            "./x//y",
            "--",
            "-p",
            "--",
        ]);
        assert_eq!(
            request,
            Request::Claim(Claim {
                job: "b".into(),
                holder: "héloïse".into(),
                ttl: 10,
                parent: Some("p".into()),
                note: String::new(),
                paths: ["*.md", "a/?", "src/", "x/y", "-p", "--"]
                    .map(String::from)
                    .to_vec(),
            })
        );
        let Request::Claim(claim) = run(&["claim", "--job", "j", "--holder", "h", "p"]) else {
            panic!()
        };
        assert_eq!(claim.ttl, 14_400);
    }

    #[test]
    fn release_guards_follow_their_job() {
        let oid = "0".repeat(40);
        let request = run(&[
            "release",
            "--job",
            "j",
            "--record",
            &oid,
            "--job",
            "k",
            "--acquisition",
            "a",
        ]);
        assert_eq!(
            request,
            Request::Release(vec![
                ReleaseJob {
                    job: "j".into(),
                    record: Some(oid.clone()),
                    acquisition: None
                },
                ReleaseJob {
                    job: "k".into(),
                    record: None,
                    acquisition: Some("a".into())
                },
            ])
        );
        refused(&["release", "--record", &oid, "--job", "j"], "--record");
        refused(
            &["release", "--acquisition", "a", "--job", "j"],
            "--acquisition",
        );
    }

    #[test]
    fn with_and_sem_values() {
        let Request::With(with) = run(&[
            "with", "--job", "w", "--holder", "h", "--wait", "0", "--sem", "s*02", "--sem", "t",
            "--", "true",
        ]) else {
            panic!()
        };
        assert_eq!(
            (with.wait, with.semaphores),
            (0, vec![("s".into(), 2), ("t".into(), 1)])
        );
        assert!(with.claim.paths.is_empty());
        assert!(!with.renew, "renewal is opt-in");
        let Request::With(renewing) = run(&[
            "with", "--renew", "--job", "w", "--holder", "h", "--ttl", "3", "p", "--renew", "--",
            "true", "--renew",
        ]) else {
            panic!()
        };
        assert!(renewing.renew);
        assert_eq!(renewing.claim.ttl, 3);
        assert_eq!(renewing.command, ["true", "--renew"]);
        assert_eq!(
            run(&[
                "sem", "acquire", "a..b", "--job", "j", "--holder", "h", "--wait", "0"
            ]),
            Request::Sem(Semaphore::Acquire {
                name: "a..b".into(),
                job: "j".into(),
                holder: "h".into(),
                ttl: 14_400,
                wait: 0
            })
        );
        assert_eq!(run(&["sem", "list"]), Request::Sem(Semaphore::List));
        assert_eq!(
            run(&["list", "--no-init", "--no-init"]),
            Request::List { no_init: true }
        );
        assert_eq!(run(&["migrate", "--offline"]), Request::Migrate);
        assert_eq!(
            run(&["store", "--objects"]),
            Request::Store { objects: true }
        );
        assert_eq!(run(&["store"]), Request::Store { objects: false });
        assert_eq!(run(&["gc", "--offline", "--offline"]), Request::Gc);
        assert_eq!(
            run(&["recover", "--backup", "--offline", "--offline"]),
            Request::Recover {
                backup: "--offline".into()
            }
        );
    }

    /// `gc` and `recover` refuse with the reference's lines, in its order.
    #[test]
    fn maintenance_refusals_are_the_reference_lines() {
        for (args, detail) in [
            (
                &["gc"][..],
                "maintenance requires stopped clients: git locks gc --offline",
            ),
            (
                &["gc", "--now", "--offline"],
                "gc: unknown argument --now; usage: git locks gc --offline",
            ),
            (
                &["migrate"],
                "migration requires stopped writers: git locks migrate --offline",
            ),
            (
                &["recover", "--backup", "b"],
                "recovery requires stopped clients: git locks recover --offline --backup <dir>",
            ),
            (
                &["recover", "--offline"],
                "recover needs --backup <dir>: a new directory outside the store for its copy",
            ),
            (
                &["recover", "--offline", "--backup", ""],
                "recover: --backup needs a directory",
            ),
            (
                &["recover", "--backup", "a", "--backup", "b"],
                "recover: --backup given twice",
            ),
            (
                &["recover", "x", "--offline"],
                "recover: unknown argument x; usage: git locks recover --offline --backup <dir>",
            ),
        ] {
            let args: Vec<OsString> = args.iter().map(OsString::from).collect();
            assert_eq!(invocation(&args), Err(Usage(detail.to_owned())), "{args:?}");
        }
    }

    /// Refused argument vectors, each with text the detail must contain.
    const REFUSED: &[(&[&str], &str)] = &[
        (&["claim", "--job", "j", "--holder", "h"], "<path>"),
        (&["claim", "--job", "j", "p"], "--holder"),
        (&["claim", "--job"], "--job"),
        (
            &["claim", "--job", "j", "--holder", "h", "--ttl", "abc", "p"],
            "--ttl",
        ),
        (
            &["claim", "--job", "j", "--holder", "h", "--ttl", "0", "p"],
            "--ttl",
        ),
        (
            &[
                "claim",
                "--job",
                "j",
                "--holder",
                "h",
                "--ttl",
                "9223372036854775808",
                "p",
            ],
            "--ttl",
        ),
        (&["claim", "--job", "j", "--holder", "a\nb", "p"], "holder"),
        (&["claim", "--job", "j", "--holder", "", "p"], "--holder"),
        (&["claim", "--job", "", "--holder", "h", "p"], "--job"),
        (&["claim", "--job", ".a", "--holder", "h", "p"], ".a"),
        (
            &["claim", "--job", "c", "--holder", "h", "--parent", "", "q"],
            "parent id ''",
        ),
        (&["claim", "--job", "j", "--holder", "h", "-"], "'-'"),
        (
            &["release", "--job", "j", "--acquisition", ""],
            "--acquisition",
        ),
        (&["release", "--job", "j", "extra"], "extra"),
        (&["check"], "<path>"),
        (&["check", "--bogus"], "--bogus"),
        (&["show", "--job", "j", "--ttl", "5"], "--ttl"),
        (&["ttl"], "--job"),
        (&["extend", "--job", "j"], "--ttl"),
        (&["extend", "--ttl", "5"], "--job"),
        (
            &["extend", "--job", "j", "--ttl", "5", "--acquisition", ""],
            "--acquisition",
        ),
        (&["with", "--job", "j", "--holder", "h", "p"], "--"),
        (
            &["with", "--job", "j", "--holder", "h", "p", "--"],
            "<command>",
        ),
        (
            &["with", "--job", "j", "--holder", "h", "--", "true"],
            "--sem",
        ),
        (&["with", "--job", "j", "--holder", "h", "--sem"], "--sem"),
        (
            &[
                "with", "--job", "w", "--holder", "h", "--sem", "a", "--sem", "a*2", "--", "true",
            ],
            "semaphore name 'a'",
        ),
        (
            &["with", "--job", "j", "--holder", "h", "../x", "--", "true"],
            "..",
        ),
        (
            &[
                "with", "--job", "j", "--holder", "h", "--wait", "abc", "p", "--", "true",
            ],
            "--wait",
        ),
        (
            &[
                "with", "--renew", "--job", "j", "--holder", "h", "--ttl", "2", "p", "--", "true",
            ],
            "--ttl",
        ),
        (
            &["claim", "--renew", "--job", "j", "--holder", "h", "p"],
            "--renew",
        ),
        (&["sem"], "sem"),
        (&["sem", "bogus"], "bogus"),
        (&["sem", "create"], "<name>"),
        (&["sem", "create", "--capacity", "1"], "<name>"),
        (&["sem", "create", "s"], "--capacity"),
        (&["sem", "create", "s", "--capacity", "0"], "--capacity"),
        (&["sem", "create", "s", "--bogus", "1"], "--bogus"),
        (
            &["sem", "create", "s", "--capacity", "1", "--ttl", "5"],
            "--ttl",
        ),
        (
            &[
                "sem",
                "acquire",
                "s",
                "--job",
                "j",
                "--holder",
                "h",
                "--acquisition",
                "x",
            ],
            "--acquisition",
        ),
        (
            &[
                "sem", "acquire", "s", "--job", "j", "--holder", "h", "--record", "x",
            ],
            "release guard",
        ),
        (
            &["sem", "release", "s", "--job", "j", "--holder", "h"],
            "--holder",
        ),
        (&["sem", "release", "s"], "--job"),
        (&["sem", "show", "s", "extra"], "extra"),
        (&["sem", "list", "extra"], "extra"),
        (&["sem", "delete", ".x"], ".x"),
        (&["list", "extra"], "extra"),
        (&["batch", "--bogus"], "--bogus"),
        (&["migrate"], "--offline"),
        (&["migrate", "--bogus"], "--bogus"),
        (&["version", "extra"], "extra"),
        (&["schema", "--bogus"], "--bogus"),
        (&["sweep", "--", "x"], "--"),
    ];

    #[test]
    fn argument_errors_name_the_argument() {
        for (args, names) in REFUSED {
            refused(args, names);
        }
    }

    /// A deterministic generator (xorshift64*), so a failure reproduces.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn below(&mut self, bound: usize) -> usize {
            usize::try_from(self.next() % u64::try_from(bound).unwrap()).unwrap()
        }
    }

    const WORDS: [&str; 49] = [
        "recover",
        "gc",
        "--backup",
        "--objects",
        "claim",
        "batch",
        "release",
        "check",
        "list",
        "sweep",
        "store",
        "show",
        "ttl",
        "extend",
        "with",
        "doctor",
        "migrate",
        "sem",
        "version",
        "schema",
        "help",
        "create",
        "acquire",
        "delete",
        "--job",
        "--holder",
        "--ttl",
        "--wait",
        "--sem",
        "--parent",
        "--note",
        "--record",
        "--acquisition",
        "--capacity",
        "--no-init",
        "--offline",
        "--renew",
        "--help",
        "-h",
        "--",
        "--version",
        "j",
        "p/",
        "../x",
        "0",
        "010",
        "9223372036854775808",
        "s*2",
        "",
    ];

    /// Generated argument vectors from the grammar's words and from random bytes
    /// never panic, and every refusal is one line short enough for the contract.
    #[test]
    fn the_parser_is_total() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        for _ in 0..50_000 {
            let length = random.below(9);
            let args: Vec<OsString> = (0..length)
                .map(|_| {
                    if random.below(4) == 0 {
                        let size = random.below(6);
                        OsString::from_vec(
                            (0..size)
                                .map(|_| u8::try_from(random.below(256)).unwrap())
                                .collect(),
                        )
                    } else {
                        OsString::from(WORDS[random.below(WORDS.len())])
                    }
                })
                .collect();
            if let Err(Usage(detail)) = invocation(&args) {
                let quoted = args.iter().map(|arg| arg.len()).max().unwrap_or(0);
                let rendered = crate::text::json_string(&detail);
                assert!(
                    !rendered.contains('\n') && rendered.len() < 400 + quoted * 6,
                    "{args:?}: {detail}"
                );
            }
        }
    }
}
