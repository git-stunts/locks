//! The value grammar of `docs/contract.md#key-grammar`: decimal integers, job,
//! parent and semaphore names, one-line text, object IDs, `--sem` requests and
//! path operands. Each check returns the canonical value or the diagnostic
//! detail that names the offending value.

use crate::text::display;

/// The largest decimal input, the signed 64-bit maximum.
pub(crate) const INTEGER_MAX: u64 = 9_223_372_036_854_775_807;

/// The largest `--sem` slot count.
pub(crate) const SLOT_COUNT_MAX: u64 = 4_294_967_295;

/// The TTL of a claim, `with` or `sem acquire` that names none.
pub(crate) const DEFAULT_TTL: u64 = 14_400;

/// The name grammar, `[A-Za-z0-9][A-Za-z0-9._-]*`, quoted in diagnostics.
const NAME_GRAMMAR: &str = "[A-Za-z0-9][A-Za-z0-9._-]*";

/// Decimal digits only, leading zeros decimal, at most [`INTEGER_MAX`].
pub(crate) fn decimal(text: &[u8]) -> Option<u64> {
    if text.is_empty() || !text.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let digits = match text.iter().position(|byte| *byte != b'0') {
        Some(first) => &text[first..],
        None => return Some(0),
    };
    if digits.len() > 19 {
        return None;
    }
    let value = std::str::from_utf8(digits).ok()?.parse::<u64>().ok()?;
    (value <= INTEGER_MAX).then_some(value)
}

/// A job, parent or semaphore name.
pub(crate) fn is_name(text: &[u8]) -> bool {
    text.first().is_some_and(u8::is_ascii_alphanumeric)
        && text
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(byte))
}

/// A checked name, or the detail naming it: `job id '<value>' must match ...`.
pub(crate) fn name(role: &str, text: &[u8]) -> Result<String, String> {
    if is_name(text) {
        Ok(display(text))
    } else {
        Err(format!(
            "{role} '{}' must match {NAME_GRAMMAR}",
            display(text)
        ))
    }
}

/// One line of valid UTF-8: no line feed or carriage return.
pub(crate) fn line(text: &[u8]) -> Option<String> {
    if text.contains(&b'\n') || text.contains(&b'\r') {
        return None;
    }
    std::str::from_utf8(text).ok().map(str::to_owned)
}

/// One nonempty line of valid UTF-8, as `--holder` and `--acquisition` take.
pub(crate) fn nonempty_line(text: &[u8]) -> Option<String> {
    line(text).filter(|value| !value.is_empty())
}

/// A 40- or 64-digit lowercase hexadecimal object ID.
pub(crate) fn is_oid(text: &[u8]) -> bool {
    matches!(text.len(), 40 | 64)
        && text
            .iter()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// A positive TTL in seconds, or the detail naming `--ttl`.
pub(crate) fn ttl(option: &str, text: &[u8]) -> Result<u64, String> {
    decimal(text).filter(|value| *value > 0).ok_or_else(|| {
        format!(
            "{option} '{}' must be a decimal number of seconds from 1 through {INTEGER_MAX}",
            display(text)
        )
    })
}

/// A wait in seconds, zero allowed, or the detail naming `--wait`.
pub(crate) fn wait(text: &[u8]) -> Result<u64, String> {
    decimal(text).ok_or_else(|| {
        format!(
            "--wait '{}' must be a decimal number of seconds from 0 through {INTEGER_MAX}",
            display(text)
        )
    })
}

/// A `--sem` request: `NAME` or `NAME*COUNT`, as a name and a slot count.
pub(crate) fn semaphore_request(text: &[u8]) -> Result<(String, u64), String> {
    let (name_part, count_part) = match text.iter().position(|byte| *byte == b'*') {
        Some(star) => (&text[..star], Some(&text[star + 1..])),
        None => (text, None),
    };
    let semaphore = name("semaphore name", name_part)?;
    let count = match count_part {
        None => 1,
        Some(count) => decimal(count)
            .filter(|value| (1..=SLOT_COUNT_MAX).contains(value))
            .ok_or_else(|| {
                format!(
                    "--sem '{}': the semaphore slot count must be from 1 through {SLOT_COUNT_MAX}",
                    display(text)
                )
            })?,
    };
    Ok((semaphore, count))
}

/// A path operand in its lexical, repo-relative form, as `normalize_path`
/// produces it: `./`, empty and `.` segments are dropped, a trailing `/` is
/// kept as a prefix, glob characters are literal, and an absolute path or a
/// `..` segment is refused. Every refusal names `<path>` and quotes the value,
/// except an operand with no segment left, which is `an empty path` as in
/// the reference.
pub(crate) fn path(text: &[u8]) -> Result<String, String> {
    let refuse = |why: &str| format!("<path> '{}'{why}", display(text));
    let Ok(value) = std::str::from_utf8(text) else {
        return Err(refuse(" must be valid UTF-8"));
    };
    if value.starts_with('/') {
        return Err(refuse(": paths are repo-relative"));
    }
    if value.contains('\n') {
        return Err(refuse(" has a newline, which is not supported"));
    }
    let mut parts = Vec::new();
    for part in value.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err(refuse(": no .. components")),
            _ => parts.push(part),
        }
    }
    if parts.is_empty() {
        return Err("an empty path".to_owned());
    }
    let prefix = if value.ends_with('/') { "/" } else { "" };
    Ok(format!("{}{prefix}", parts.join("/")))
}

/// The detail for a time limit that the clock makes unreachable.
pub(crate) fn past_range(option: &str, kind: &str, now: u64) -> String {
    format!(
        "{option} exceeds the available {kind} range ({} seconds at this clock)",
        INTEGER_MAX.saturating_sub(now)
    )
}

#[cfg(test)]
mod tests {
    use super::{INTEGER_MAX, decimal, is_name, is_oid, line, path, semaphore_request, ttl, wait};

    #[test]
    fn decimals_are_decimal_and_bounded() {
        assert_eq!(decimal(b"010"), Some(10));
        assert_eq!(decimal(b"0"), Some(0));
        assert_eq!(decimal(b"000"), Some(0));
        assert_eq!(decimal(b"9223372036854775807"), Some(INTEGER_MAX));
        assert_eq!(decimal(b"09223372036854775807"), Some(INTEGER_MAX));
        assert_eq!(decimal(b"9223372036854775808"), None);
        assert_eq!(decimal(b"99999999999999999999"), None);
        for refused in [&b""[..], b"-5", b"+5", b"5s", b"abc", b" 5", b"\xd9\xa5"] {
            assert_eq!(decimal(refused), None, "{refused:?}");
        }
        assert!(ttl("--ttl", b"0").is_err());
        assert_eq!(ttl("--ttl", b"010"), Ok(10));
        assert_eq!(wait(b"0"), Ok(0));
    }

    #[test]
    fn names_follow_the_grammar() {
        for accepted in [&b"a..b"[..], b"a.lock", b"a.", b"Build", b"0", b"a_b-c"] {
            assert!(is_name(accepted), "{accepted:?}");
        }
        for refused in [
            &b""[..],
            b".a",
            b"_a",
            b"-a",
            b"a b",
            b"a/b",
            "é".as_bytes(),
        ] {
            assert!(!is_name(refused), "{refused:?}");
        }
        assert!(is_name(&[b'x'; 4096]));
    }

    #[test]
    fn lines_and_oids() {
        assert_eq!(line("héloïse".as_bytes()), Some("héloïse".to_owned()));
        assert_eq!(line(b""), Some(String::new()));
        assert_eq!(line(b"a\nb"), None);
        assert_eq!(line(b"a\rb"), None);
        assert_eq!(line(b"\xff"), None);
        assert!(is_oid(&[b'0'; 40]) && is_oid(&[b'f'; 64]));
        assert!(!is_oid(&[b'0'; 41]) && !is_oid(&[b'A'; 40]) && !is_oid(b"abc"));
    }

    #[test]
    fn semaphore_requests() {
        assert_eq!(semaphore_request(b"pool"), Ok(("pool".to_owned(), 1)));
        assert_eq!(semaphore_request(b"pool*1"), Ok(("pool".to_owned(), 1)));
        assert_eq!(semaphore_request(b"pool*02"), Ok(("pool".to_owned(), 2)));
        assert_eq!(
            semaphore_request(b"big*4294967295"),
            Ok(("big".to_owned(), 4_294_967_295))
        );
        for refused in [
            &b"pool*0"[..],
            b"pool*4294967296",
            b"pool*",
            b"pool*x",
            b"pool*1*2",
        ] {
            assert!(
                semaphore_request(refused).unwrap_err().contains("count"),
                "{refused:?}"
            );
        }
        assert!(
            semaphore_request(b"*2")
                .unwrap_err()
                .contains("semaphore name ''")
        );
        assert!(semaphore_request(b".a").unwrap_err().contains(".a"));
    }

    #[test]
    fn paths_are_lexical() {
        assert_eq!(path(b"./a//b/./c"), Ok("a/b/c".to_owned()));
        assert_eq!(path(b"src/"), Ok("src/".to_owned()));
        assert_eq!(path(b"src//"), Ok("src/".to_owned()));
        assert_eq!(path(b"*.md"), Ok("*.md".to_owned()));
        assert_eq!(path(b"a/?/[x]"), Ok("a/?/[x]".to_owned()));
        assert_eq!(path(b"-p"), Ok("-p".to_owned()));
        assert_eq!(
            path(b"/x"),
            Err("<path> '/x': paths are repo-relative".to_owned())
        );
        assert_eq!(
            path(b"../x"),
            Err("<path> '../x': no .. components".to_owned())
        );
        assert_eq!(
            path(b"a/../b"),
            Err("<path> 'a/../b': no .. components".to_owned())
        );
        assert_eq!(path(b"."), Err("an empty path".to_owned()));
        assert_eq!(path(b""), Err("an empty path".to_owned()));
        assert_eq!(
            path(b"a\nb"),
            Err("<path> 'a\nb' has a newline, which is not supported".to_owned())
        );
        assert_eq!(
            path(b"\xff"),
            Err("<path> '\u{FFFD}' must be valid UTF-8".to_owned())
        );
        for empty in [&b""[..], b"./", b".//./"] {
            assert_eq!(path(empty), Err("an empty path".to_owned()), "{empty:?}");
        }
        assert_eq!(
            path(b"/"),
            Err("<path> '/': paths are repo-relative".to_owned())
        );
        assert_eq!(
            path(b"//"),
            Err("<path> '//': paths are repo-relative".to_owned())
        );
    }
}
