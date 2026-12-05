//! The decision emitter every preview command uses: a returned [`Decision`]
//! becomes the contract's lines, each on its stream, and the exit status
//! (`schema/git-locks.schema.json`, `x-stream` and `x-exit`).

use std::io::Write as _;
use std::process::ExitCode;

use git_locks_core::{ReadError, RecordClass};

use crate::text::json_string;

/// Where a line goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stream {
    Stdout,
    Stderr,
}

/// The `reason` of an `error` line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    /// Invalid input; exit 2.
    Usage,
    /// The store cannot be read; exit 2.
    StoreRead,
    /// The store cannot be created or written; exit 2.
    StoreWrite,
    /// The clock is unreadable; exit 2.
    Clock,
    /// An operation failed for a reason that is neither input nor the store; exit 1.
    Failed,
}

impl Reason {
    fn name(self) -> &'static str {
        match self {
            Self::Usage => "usage",
            Self::StoreRead => "store-read",
            Self::StoreWrite => "store-write",
            Self::Clock => "clock",
            Self::Failed => "failed",
        }
    }

    fn exit(self) -> u8 {
        if self == Self::Failed { 1 } else { 2 }
    }
}

/// Every line a command prints, in order, and its exit status.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Decision {
    pub(crate) lines: Vec<(Stream, String)>,
    pub(crate) exit: u8,
}

impl Decision {
    /// One line on stdout and exit 0.
    pub(crate) fn output(line: String) -> Self {
        Self {
            lines: vec![(Stream::Stdout, line)],
            exit: 0,
        }
    }

    /// A usage object, `{"event":"usage","usage":...}`: on stdout with exit 0 for
    /// explicit help, on stderr with exit 2 for a missing or unknown command.
    pub(crate) fn usage_object(text: &str, help: bool) -> Self {
        let line = format!("{{\"event\":\"usage\",\"usage\":{}}}", json_string(text));
        if help {
            Self::output(line)
        } else {
            Self {
                lines: vec![(Stream::Stderr, line)],
                exit: 2,
            }
        }
    }

    /// One `error` line on stderr with the reason's exit status.
    pub(crate) fn error(reason: Reason, detail: &str) -> Self {
        let line = format!(
            "{{\"event\":\"error\",\"reason\":\"{}\",\"detail\":{}}}",
            reason.name(),
            json_string(detail)
        );
        Self {
            lines: vec![(Stream::Stderr, line)],
            exit: reason.exit(),
        }
    }

    /// A store-read decision with the reference CLI's record and relation details.
    pub(crate) fn reference_store_read(error: &ReadError) -> Self {
        let detail = match error {
            ReadError::Record(record) if record.problem.class() == RecordClass::Malformed => {
                record.to_string()
            }
            ReadError::Relation(violation) => violation.to_string(),
            _ => error.to_string(),
        };
        Self::error(Reason::StoreRead, &detail)
    }

    /// A command whose port has not merged yet: a stable usage error that
    /// touches no store.
    pub(crate) fn not_available(command: &str) -> Self {
        Self::error(
            Reason::Usage,
            &format!("{command} is not available in this preview; use bin/git-locks"),
        )
    }

    /// The reason and detail of a decision that is exactly one error line.
    #[cfg(test)]
    pub(crate) fn only_error(&self) -> Option<(Reason, String)> {
        let [(Stream::Stderr, line)] = self.lines.as_slice() else {
            return None;
        };
        [
            Reason::Usage,
            Reason::StoreRead,
            Reason::StoreWrite,
            Reason::Clock,
            Reason::Failed,
        ]
        .into_iter()
        .find_map(|reason| {
            let prefix = format!(
                "{{\"event\":\"error\",\"reason\":\"{}\",\"detail\":\"",
                reason.name()
            );
            line.strip_prefix(&prefix)?
                .strip_suffix("\"}")
                .map(|detail| (reason, detail.to_owned()))
        })
    }

    /// Write every line to its stream and return the exit status. A line that
    /// cannot be written, such as to a closed pipe, does not stop the others.
    pub(crate) fn emit(self) -> ExitCode {
        let stdout = std::io::stdout();
        let stderr = std::io::stderr();
        for (stream, line) in self.lines {
            let _ = match stream {
                Stream::Stdout => writeln!(stdout.lock(), "{line}"),
                Stream::Stderr => writeln!(stderr.lock(), "{line}"),
            };
        }
        let _ = stdout.lock().flush();
        ExitCode::from(self.exit)
    }
}

#[cfg(test)]
mod tests {
    use super::{Decision, Reason, Stream};

    #[test]
    fn errors_carry_their_reason_stream_and_exit() {
        let usage = Decision::error(Reason::Usage, "--ttl \"x\"");
        assert_eq!(usage.exit, 2);
        assert_eq!(
            usage.lines,
            [(
                Stream::Stderr,
                r#"{"event":"error","reason":"usage","detail":"--ttl \"x\""}"#.to_owned()
            )]
        );
        assert_eq!(Decision::error(Reason::StoreRead, "x").exit, 2);
        assert_eq!(Decision::error(Reason::Clock, "x").exit, 2);
        assert_eq!(Decision::error(Reason::Failed, "x").exit, 1);
        let unavailable = Decision::not_available("sem create");
        assert_eq!(
            unavailable.only_error().map(|(reason, _)| reason),
            Some(Reason::Usage)
        );
    }

    #[test]
    fn usage_objects_go_to_stdout_only_for_help() {
        let help = Decision::usage_object("usage: git locks sweep", true);
        assert_eq!((help.exit, help.lines[0].0), (0, Stream::Stdout));
        assert_eq!(
            help.lines[0].1,
            r#"{"event":"usage","usage":"usage: git locks sweep"}"#
        );
        let error = Decision::usage_object("a\nb", false);
        assert_eq!((error.exit, error.lines[0].0), (2, Stream::Stderr));
        assert_eq!(error.lines[0].1, r#"{"event":"usage","usage":"a\nb"}"#);
    }
}
