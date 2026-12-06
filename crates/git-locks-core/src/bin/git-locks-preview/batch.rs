//! The records `batch` reads on stdin, parsed and checked as `cmd_batch` in
//! `lib/100-batch.sh` does: blank-line separated `job:`, `holder:`, `ttl:`,
//! `parent:`, `note:` and `paths:` lines, then one path per line.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::decision::{Decision, Reason};
use crate::doctor::{Access, access};
use crate::environment::Environment;
use crate::grammar::{DEFAULT_TTL, decimal, is_name, line, nonempty_line, path};
use crate::parse::{Claim, Usage};
use crate::text::display;

/// Read and validate the batch before discovering a store or writing objects.
pub(crate) fn read(
    input: &mut dyn Read,
    environment: &Environment,
) -> Result<Vec<Claim>, Decision> {
    let temporary = environment
        .get("TMPDIR")
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    input_directory(&temporary)?;
    let mut bytes = Vec::new();
    input.read_to_end(&mut bytes).map_err(|error| {
        Decision::error(Reason::Usage, &format!("batch: cannot read stdin: {error}"))
    })?;
    records(&bytes).map_err(|Usage(detail)| Decision::error(Reason::Usage, &detail))
}

fn input_directory(path: &Path) -> Result<(), Decision> {
    if path.is_dir() && access(Access::Create, &[path]).is_ok_and(|answers| answers == [true]) {
        return Ok(());
    }
    Err(Decision::error(
        Reason::Usage,
        &format!(
            "batch: cannot prepare input diagnostics: TMPDIR is not a writable, searchable directory: {}",
            path.display()
        ),
    ))
}

/// The fields of one record as read, before they are checked.
#[derive(Default)]
struct Fields<'a> {
    job: &'a [u8],
    holder: &'a [u8],
    ttl: &'a [u8],
    parent: &'a [u8],
    note: &'a [u8],
    paths: Vec<&'a [u8]>,
    in_paths: bool,
}

impl Fields<'_> {
    fn is_empty(&self) -> bool {
        [self.job, self.holder, self.ttl, self.parent, self.note]
            .iter()
            .all(|field| field.is_empty())
            && self.paths.is_empty()
    }

    fn claim(&self) -> Result<Claim, Usage> {
        let fail = |detail: &str| Usage(format!("batch: {detail}"));
        if self.job.is_empty() || self.holder.is_empty() || self.paths.is_empty() {
            return Err(fail(
                "every record needs job:, holder: and at least one path under paths:",
            ));
        }
        if !is_name(self.job) {
            return Err(fail(&format!(
                "job id '{}' must match [A-Za-z0-9][A-Za-z0-9._-]*",
                display(self.job)
            )));
        }
        let ttl = if self.ttl.is_empty() {
            DEFAULT_TTL
        } else {
            decimal(self.ttl)
                .filter(|value| *value > 0)
                .ok_or_else(|| fail("ttl is a positive number of seconds"))?
        };
        let holder = nonempty_line(self.holder)
            .ok_or_else(|| fail("holder must be one valid UTF-8 line"))?;
        let note = line(self.note).ok_or_else(|| fail("note must be one valid UTF-8 line"))?;
        let parent = if self.parent.is_empty() {
            None
        } else if is_name(self.parent) {
            Some(display(self.parent))
        } else {
            return Err(fail(&format!(
                "parent id '{}' must match [A-Za-z0-9][A-Za-z0-9._-]*",
                display(self.parent)
            )));
        };
        let paths = self
            .paths
            .iter()
            .map(|text| path(text).map_err(Usage))
            .collect::<Result<_, _>>()?;
        Ok(Claim {
            job: display(self.job),
            holder,
            ttl,
            parent,
            note,
            paths,
        })
    }
}

/// Every record of a `batch` input, or the usage error that refuses it.
pub(crate) fn records(input: &[u8]) -> Result<Vec<Claim>, Usage> {
    if input.contains(&0) {
        return Err(Usage("batch: input contains a NUL byte".to_owned()));
    }
    let mut claims = Vec::new();
    let mut fields = Fields::default();
    let body = input.strip_suffix(b"\n").unwrap_or(input);
    for text in body.split(|byte| *byte == b'\n') {
        if std::str::from_utf8(text).is_err() {
            return Err(Usage("batch: input must be valid UTF-8".to_owned()));
        }
        if text.is_empty() {
            if !fields.is_empty() {
                claims.push(fields.claim()?);
            }
            fields = Fields::default();
            continue;
        }
        if fields.in_paths {
            fields.paths.push(text);
            continue;
        }
        let (key, value) = match text.iter().position(|byte| *byte == b':') {
            Some(colon) => (&text[..colon], &text[colon + 1..]),
            None => (text, text),
        };
        let value = value.strip_prefix(b" ").unwrap_or(value);
        match key {
            b"job" => fields.job = value,
            b"holder" => fields.holder = value,
            b"ttl" => fields.ttl = value,
            b"parent" => fields.parent = value,
            b"note" => fields.note = value,
            b"paths" => fields.in_paths = true,
            _ => return Err(Usage(format!("batch: unknown line '{}'", display(text)))),
        }
    }
    if !fields.is_empty() {
        claims.push(fields.claim()?);
    }
    if claims.is_empty() {
        return Err(Usage("batch: no records on stdin".to_owned()));
    }
    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::records;

    #[test]
    fn records_parse_as_the_reference_does() {
        let claims = records(
            b"job: b1\nholder: h\nttl: 300\npaths:\nx\nsrc/\n\n\njob:b2\nholder: h\npaths\ny",
        )
        .unwrap();
        assert_eq!(claims.len(), 2);
        assert_eq!((claims[0].job.as_str(), claims[0].ttl), ("b1", 300));
        assert_eq!(claims[0].paths, ["x", "src/"]);
        assert_eq!(
            (
                claims[1].job.as_str(),
                claims[1].ttl,
                claims[1].paths.as_slice()
            ),
            ("b2", 14_400, &["y".to_owned()][..])
        );
    }

    #[test]
    fn malformed_input_is_a_usage_error() {
        for (input, names) in [
            (&b""[..], "records"),
            (b"\n\n", "records"),
            (b"job: j\nholder: h\n", "paths:"),
            (b"job: j\nholder: h\nttl: 0\npaths:\nx\n", "ttl"),
            (b"job: .j\nholder: h\npaths:\nx\n", ".j"),
            (b"job: j\nholder: h\nparent: a/b\npaths:\nx\n", "a/b"),
            (b"job: j\nholder: h\nbogus: 1\npaths:\nx\n", "bogus"),
            (b"job: j\nholder: h\npaths:\n../x\n", ".."),
            (b"job: j\nholder: h\x00\npaths:\nx\n", "NUL"),
            (b"job: j\nholder: \xff\npaths:\nx\n", "UTF-8"),
        ] {
            let detail = records(input).unwrap_err().0;
            assert!(detail.contains(names), "{input:?}: {detail}");
        }
    }
}
