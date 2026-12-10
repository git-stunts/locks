//! Text the preview shares with the Bash reference: the full usage, each
//! command's synopsis, the version and the one-line schema. All of it is read
//! from the built `bin/git-locks`, so `sub_usage_text` in `lib/000-prelude.sh`
//! and `schema/git-locks.schema.json` stay the single sources for shared text.
//! The preview's `with` synopsis also names its Rust-only renewal option.

use std::borrow::Cow;
use std::fmt::Write as _;

/// The built Bash reference, embedded when the preview is compiled.
const REFERENCE: &str = include_str!("../../../../../bin/git-locks");

/// The body of the first `<<'EOF'` here-document after `function`, without its
/// final newline, as a Bash command substitution of it prints it.
fn heredoc(function: &str) -> Option<&'static str> {
    let opener = "<<'EOF'\n";
    let after_function = &REFERENCE[REFERENCE.find(function)?..];
    let body = &after_function[after_function.find(opener)? + opener.len()..];
    Some(&body[..body.find("\nEOF\n")?])
}

const BASH_STORE_ARG: &str = " [--existing-store <path>]";
const BASH_STORE_DESCRIPTION: &str =
    " --existing-store binds to the named bare repository at the current directory.";

/// Shared usage with the Bash-only store binding omitted.
pub(crate) fn full_usage() -> Option<String> {
    Some(
        heredoc("\nusage_text() {\n")?
            .replace(BASH_STORE_ARG, "")
            .replace(BASH_STORE_DESCRIPTION, ""),
    )
}

/// The public output schema on one line, as `git locks schema` prints it.
pub(crate) fn schema() -> Option<&'static str> {
    heredoc("\ncmd_schema() {")
}

/// The release version, as `git locks version` prints it.
pub(crate) fn version() -> Option<&'static str> {
    let marker = "\nVERSION='";
    let rest = &REFERENCE[REFERENCE.find(marker)? + marker.len()..];
    Some(&rest[..rest.find('\'')?])
}

/// One command's synopsis, augmented with renewal help for the preview's `with`.
pub(crate) fn synopsis(command: &str) -> Option<Cow<'static, str>> {
    let marker = format!("\n    {command}) printf '");
    let rest = &REFERENCE[REFERENCE.find(&marker)? + marker.len()..];
    let text = &rest[..rest.find("\\n' ;;\n")?];
    text.starts_with(&format!("usage: git locks {command}"))
        .then(|| {
            if command == "with" {
                Cow::Owned(text.replace(BASH_STORE_ARG, "").replacen(
                    " [--sem ",
                    " [--renew] [--sem ",
                    1,
                ))
            } else {
                Cow::Borrowed(text)
            }
        })
}

/// Bytes as text for a diagnostic: valid UTF-8 is kept, and each byte that is
/// not part of a valid scalar becomes U+FFFD, as `utf8_display` does.
pub(crate) fn display(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut rest = bytes;
    while !rest.is_empty() {
        match std::str::from_utf8(rest) {
            Ok(text) => {
                out.push_str(text);
                break;
            }
            Err(error) => {
                let (valid, invalid) = rest.split_at(error.valid_up_to());
                out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                out.push('\u{FFFD}');
                rest = &invalid[1..];
            }
        }
    }
    out
}

/// A JSON string literal for `text`, escaped as `json_str` escapes it: quote and
/// backslash, `\n`, `\r` and `\t`, and every other C-locale control character
/// (U+0001 to U+001F and U+007F) as `\u00XX`.
pub(crate) fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0}'..='\u{1f}' | '\u{7f}' => {
                let _ = write!(out, "\\u{:04x}", u32::from(character));
            }
            _ => out.push(character),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::{display, full_usage, json_string, schema, synopsis, version};

    #[test]
    fn every_reference_text_is_found() {
        let usage = full_usage().expect("usage_text");
        assert!(
            usage.starts_with("usage: git locks claim --job <id>"),
            "{usage}"
        );
        assert!(usage.ends_with("2 usage or a store error"), "{usage}");
        let schema = schema().expect("schema");
        assert!(schema.starts_with("{\"$schema\":") && !schema.contains('\n'));
        assert!(version().is_some_and(|v| v.split('.').count() == 3));
        for command in [
            "claim", "batch", "release", "check", "list", "sweep", "store", "show", "ttl",
            "extend", "with", "doctor", "migrate", "sem", "version", "schema", "help",
        ] {
            let text = synopsis(command).expect(command);
            let shared = if command == "with" {
                text.replacen(" [--renew]", "", 1).into()
            } else {
                text
            };
            assert!(
                usage.contains(shared.trim_start_matches("usage: ")),
                "{command}"
            );
        }
        assert_eq!(synopsis("bogus"), None);
    }

    #[test]
    fn display_replaces_each_invalid_byte() {
        assert_eq!(display(b"caf\xc3\xa9"), "café");
        assert_eq!(display(b"a\xe2\x82b"), "a\u{FFFD}\u{FFFD}b");
        assert_eq!(display(b"\xff"), "\u{FFFD}");
    }

    #[test]
    fn json_string_escapes_as_bash_does() {
        assert_eq!(
            json_string("a\"b\\c\nd\re\tf\u{1}\u{7f}é"),
            "\"a\\\"b\\\\c\\nd\\re\\tf\\u0001\\u007fé\""
        );
    }
}
