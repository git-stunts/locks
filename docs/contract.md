# Public input contract

This document states which invocations git-locks accepts: the command synopses, the grammar of job, parent and semaphore names and of option values, the diagnostic each rejection produces, and the policy for changing any of it. Both implementations target it: the Bash reference in `bin/git-locks` and the Rust preview that replaces it. Where the Bash reference behaves differently on purpose, the difference is a row of the [register](#deliberate-differences-from-the-bash-reference), not a rule of the contract.

The output side of the contract, every line's fields, stream and exit status, is [`schema/git-locks.schema.json`](../schema/git-locks.schema.json) and is frozen by [#74](https://github.com/git-stunts/locks/issues/74). The [version and upgrade policy](#version-and-upgrade-policy) below covers both halves. Acquisition identifier text is decided in [acquisition identifiers](decisions/acquisition-identifiers.md) and weighted semaphore admission in [weighted multi-semaphore admission](decisions/weighted-semaphore-admission.md); this document refers to those decisions and does not restate them.

A command may report several `duplicate` refusal lines. Their order is unspecified and can differ between implementations.

## Fixture catalogue

Every rule below cites fixtures by ID, such as `F-claim-no-paths`. The fixtures are in [`test/input-contract.json`](../test/input-contract.json); [`test/input-contract.py`](../test/input-contract.py) runs each one against `bin/git-locks` in a fresh scratch store with the lease clock fixed by `GIT_LOCKS_NOW`, and `make test` runs it. No fixture waits: every `--wait` in the catalogue is 0 or is refused before admission. `--wait` limits use the wait clock, which `GIT_LOCKS_NOW` does not set, so `F-with-wait-past-range` uses a value past the range at any clock later than the epoch. A fixture states the contract's outcome: success, one usage error line, the whole usage object, or help, plus whether the store may be created. Where the Bash reference departs, the fixture names the register rows that permit each departing value, and the test checks the Bash outcome those rows describe.

The test fails when:

- a fixture's outcome departs from the contract and no register row permits the departure;
- a register row is cited by a fixture whose Bash outcome now meets the contract, so the row is stale;
- a register row is in the catalogue but not in this document, or the other way round, or no fixture uses it;
- this document cites a fixture that does not exist, or the catalogue holds a fixture this document does not cite;
- a rule row in [Key grammar](#key-grammar) or [Argument diagnostics](#argument-diagnostics) cites no fixture;
- the synopses below differ from those `sub_usage_text` defines.

The test also edits one parity fixture and one registered fixture in memory and checks that each edited copy fails with a message that starts with the fixture's ID.

For a registered fixture the Bash run checks the Bash outcome and that this outcome departs from the contract; the contract outcome of that fixture is executed by an implementation that meets it, the Rust preview ([#68](https://github.com/git-stunts/locks/issues/68)). For a fixture without a register row, the Bash run checks the contract outcome itself. With `LOCKS_TEST_CANDIDATE` naming another executable ([testing](testing.md#candidate-executable)), the test requires the contract outcome of every fixture from it, except that a success fixture may get the Rust preview's "not available in this preview" usage error, with no store effect, while that command's port is pending.

## Synopses

Each line is a synopsis from [`sub_usage_text`](../lib/000-prelude.sh), without its `usage: ` prefix, as it appears in the full usage and in each command’s help (see D5 for `version` and `schema`, and D7 for Rust’s `with` help). `sub_usage_text` is the single source; [`test/help-synopses.py`](../test/help-synopses.py) checks that the full help, the script header and [usage](usage.md#command-reference) agree with it.

```text
git locks claim --job <id> --holder <name> [--ttl <seconds>] [--parent <id>] [--note <text>] <path>...
git locks batch < records
git locks release --job <id> [--record <oid>] [--acquisition <id>] [--job <id>...]
git locks check <path>...
git locks list [--no-init]
git locks sweep
git locks store [--objects]
git locks show --job <id>
git locks ttl --job <id>
git locks extend --job <id> --ttl <seconds> [--acquisition <id>]
git locks with --job <id> --holder <name> [--existing-store <path>] [--ttl <seconds>] [--wait <seconds>] [--sem <name[*count]>]... [--parent <id>] [--note <text>] [<path>...] -- <command>...
git locks doctor
git locks migrate --offline
git locks recover --offline --backup <dir>
git locks gc --offline
git locks sem create <name> --capacity <n> | acquire <name> --job <id> --holder <name> [--ttl <s>] [--wait <s>] | release <name> --job <id> [--record <oid>] [--acquisition <id>] | show <name> | list | delete <name>
git locks version
git locks schema
git locks help
```

A valid invocation of each synopsis is accepted:

| Command | Fixtures |
| --- | --- |
| `claim` | `F-claim`, `F-claim-parent` |
| `batch` | `F-batch` |
| `release` | `F-release`, `F-release-stale-guards`, `F-release-several-jobs` |
| `check` | `F-check` |
| `list` | `F-list`, `F-list-no-init` |
| `sweep`, `store` | `F-sweep`, `F-store`, `F-store-objects` |
| `show`, `ttl`, `extend` | `F-show`, `F-ttl`, `F-extend` |
| `with` | `F-with` |
| `doctor`, `migrate`, `recover`, `gc` | `F-doctor`, `F-migrate`, `F-recover`, `F-gc` |
| `sem` | `F-sem-create`, `F-sem-acquire`, `F-sem-release`, `F-sem-show`, `F-sem-list`, `F-sem-delete` |
| `version`, `schema`, `help` | `F-version`, `F-version-alias`, `F-schema`, `F-help` |

`--version` is accepted as an alias of `version` (`F-version-alias`). It is not a synopsis of its own.

The released Bash implementation supports `with --existing-store <path>`. The Rust preview rejects that option. Bash requires an absolute, UTF-8 path on one line (`F-with-existing-store-relative`, `F-with-existing-store-missing`, `F-with-existing-store-empty`, `F-with-existing-store-help-value`, `F-with-existing-store-delimiter-value`). The path must identify the standalone bare repository already open as the process's current directory. Discovery or initialization does not run in this mode. The store must use Git's `files` ref storage format. Its active metadata directories must reside in that repository without symbolic links or alternate object stores. The process-level cases in [`test/with-existing-store.py`](../test/with-existing-store.py) verify admission and cleanup when the pathname is removed or replaced, including a replacement between Git's prepare and its commit or abort. Those cases run on Linux, where Git receives `/proc/self/cwd` as its working-directory name; on macOS the guarantee does not hold: a `/.vol/<device>/<inode>` prefix narrows the race and is untested.

## Key grammar

Job IDs, parent IDs and semaphore names share one grammar. A name is stored as one entry name in the tree of `refs/locks/state` (`jobs/<job>`, `sem/<name>/meta`, `sem/<name>/slots/<job>`; see the [state protocol](state-protocol.md)), not as a ref name. Git's ref-name rules therefore do not apply: `a..b`, `a.lock` and `a.` are ordinary names. The per-ref failures reported for those names in [#57](https://github.com/git-stunts/locks/issues/57) belong to the layout before the single state root; #57 keeps the regression evidence under the current layout, including on a store with `core.ignorecase=true`.

| Rule | Result | Fixtures |
| --- | --- | --- |
| A name matches `[A-Za-z0-9][A-Za-z0-9._-]*`: an ASCII letter or digit, then any number of ASCII letters, digits, `.`, `_` and `-`. | Accepted, stored, and printed back byte for byte. | `F-job-dotdot`, `F-job-dot-lock`, `F-job-trailing-dot`, `F-parent-dotdot`, `F-sem-name-dot-lock`, `F-sem-name-dotdot` |
| Dots have no special meaning: `a..b`, `a.lock` and `a.` are valid job, parent and semaphore names. | Accepted. | `F-job-dotdot`, `F-job-dot-lock`, `F-job-trailing-dot`, `F-parent-dotdot`, `F-sem-name-dot-lock`, `F-sem-name-dotdot` |
| The grammar has no length limit. A name is bounded only by the operating system's limit on one argument. | A 256-byte name is accepted and printed back. | `F-job-256-bytes` |
| Names are case-distinct. `Build` and `build` are two keys on every filesystem; nothing folds case. | Both are held at once and listed separately. | `F-job-case-distinct` |
| A name that is empty, starts with `.`, `_` or `-`, or contains any other byte (a space, `/`, a non-ASCII character) is invalid. An explicitly supplied empty value is an empty name, never an absent option: `--parent ''` is invalid, and only leaving `--parent` out means no parent. The Bash reference reads `--parent ''` as no parent (D8). | Usage error, exit 2, naming the value or its option; no store is created or changed. | `F-job-empty`, `F-job-leading-dot`, `F-job-space`, `F-job-slash`, `F-job-non-ascii`, `F-parent-slash`, `F-parent-empty`, `F-with-parent-empty`, `F-sem-name-leading-dot`, `F-with-sem-name-invalid` |
| Job names and semaphore names are separate namespaces, and a semaphore and a path with the same name are separate resources ([usage](usage.md#semaphores)). | A job and a semaphore may share a name. | `F-job-and-semaphore-same-name` |
| `--sem` takes `NAME` or `NAME*COUNT`. `NAME` is a semaphore name; COUNT is decimal digits with a value from 1 through 4,294,967,295. `NAME*1` is the same request as `NAME`. | Accepted; COUNT slots, stored as one weighted slot when COUNT is 2 or more. | `F-sem-count-weighted`, `F-sem-count-one`, `F-sem-count-max` |
| COUNT may have leading zeros, which are decimal, as for every other decimal input: `pool*02` requests two slots. | Accepted as the canonical value. Whether a stored `count` may keep leading zeros is part of the stored record format, which #74 freezes. | `F-sem-count-leading-zero` |
| COUNT that is 0, above 4,294,967,295, empty, not decimal, or followed by another `*`, and a `--sem` with no name before `*`. | Usage error, exit 2, before store discovery. | `F-sem-count-zero`, `F-sem-count-over-max`, `F-sem-count-empty`, `F-sem-count-text`, `F-sem-count-two-stars`, `F-sem-name-missing` |
| `--sem` is repeatable for distinct names. All named semaphores, all counts and all paths are admitted in one publication, or none. | Accepted. | `F-sem-repeated-distinct`, `F-with` |
| The same name twice, with or without a count. | Usage error, exit 2, before store discovery. | `F-sem-duplicate`, `F-sem-duplicate-count` |
| `--ttl`, `--wait` and `--capacity` take decimal digits only, at most 9,223,372,036,854,775,807; leading zeros are decimal, never octal. TTL and capacity are positive; wait may be zero. The limit for `--ttl` and `--wait` also depends on the clock: the current time plus the value must not exceed 9,223,372,036,854,775,807 ([numeric boundaries](time.md)). | `--ttl 010` is ten seconds; `0`, text, values past 9,223,372,036,854,775,807, and a TTL whose expiry would pass that value are usage errors. | `F-claim-ttl-leading-zero`, `F-claim-ttl-zero`, `F-claim-ttl-text`, `F-claim-ttl-overflow`, `F-claim-ttl-max-at-clock`, `F-claim-ttl-past-expiry-range`, `F-with-wait-text`, `F-with` |
| `with --renew` takes no value and selects guarded renewal of every member for that invocation ([reservation lifecycle](decisions/reservation-lifecycle.md#opt-in-renewal-with---renew)). It needs a TTL of at least 3 seconds. The Rust preview lists the flag in `with --help` and `with -h`. The shared synopsis above follows the Bash reference (D7). | Accepted with a TTL of 3 or more; a smaller TTL is a usage error naming `--ttl`, exit 2, before store discovery. | `F-with-renew`, `F-with-renew-short-ttl` |
| `--holder` is one nonempty line of valid UTF-8; `--note` is one line of valid UTF-8 and may be empty. Neither is normalized. | A holder that is empty or has a line break is a usage error. | `F-claim-holder-empty`, `F-claim-holder-two-lines`, `F-claim` |
| `--acquisition` follows the [acquisition identifier decision](decisions/acquisition-identifiers.md): nonempty, valid UTF-8, one line, compared byte for byte. `--record` is a 40- or 64-digit lowercase hexadecimal object ID. A well-formed guard that does not match is a stale guard, not a usage error. | Malformed guards are usage errors; stale guards report `superseded`. | `F-release-acquisition-empty`, `F-extend-acquisition-empty`, `F-release-record-not-oid`, `F-release-stale-guards` |
| Path operands follow [paths and stores](usage.md#paths-and-stores): lexical, repo-relative, glob characters literal, a trailing `/` names a prefix. An operand that begins with `-` is a path only after `--`. | Accepted after `--`; `src/` is kept as a prefix. A path that is absolute or has a `..` segment is a usage error. | `F-claim-dashdash-path`, `F-claim-prefix-path`, `F-check-dashdash`, `F-with-path-dotdot`, `F-with-path-absolute` |
| An option that takes a value consumes the next argument as that value, whatever it begins with: `--holder -bot` names the holder `-bot`, `--note -h` is the note `-h`, and `--ttl -5` is a TTL value that the grammar refuses. | The value is checked by its own rule above. | `F-claim-holder-dash`, `F-claim-note-dash-h`, `F-claim-ttl-negative` |

Narrowing this grammar later, for example adding a length limit, is a breaking change under the [version policy](#version-and-upgrade-policy), and names already stored must stay readable and releasable.

## Argument diagnostics

An argument error is any invocation of a known command that does not fit its synopsis or the grammar above. Its diagnostic is exactly one line on stderr, `{"event":"error","reason":"usage","detail":"..."}`, nothing on stdout, and exit 2. The `detail` names the offending argument (the option such as `--ttl`, the placeholder such as `<path>`, or the quoted value) and says what is wrong with it.

The serialized JSON line, excluding its final newline, is shorter than 512 bytes plus the JSON-escaped byte length of any quoted argument value, excluding the quotes around that value. Count the bytes as they appear within the JSON string. An invalid UTF-8 byte contributes the three UTF-8 bytes of U+FFFD, and a control byte represented as `\u00XX` contributes six bytes. See `F-job-escaped-diagnostic`. Consumers match `event`, `reason` and the exit status. The detail text is for people, and a release may reword it.

Arguments are checked before the store is discovered, created, read or changed, so an argument error has no effect on the filesystem. When an invocation has several problems, the diagnostic reports one of them; which one is not part of the contract.

| Rule | Result | Fixtures |
| --- | --- | --- |
| An option that takes a value is the last argument. | Usage error naming the option. | `F-claim-missing-value`, `F-claim-parent-missing-value`, `F-release-missing-value`, `F-show-missing-value`, `F-ttl-missing-value`, `F-extend-missing-value`, `F-with-missing-value`, `F-recover-backup-no-value`, `F-sem-create-missing-value`, `F-sem-acquire-missing-value`, `F-sem-release-missing-value` |
| An argument before `--` that begins with `-` and is not an option of this command's synopsis is an unknown option. That includes an option another command accepts. | Usage error naming the option. | `F-claim-unknown-option`, `F-batch-unknown-option`, `F-release-unknown-option`, `F-check-unknown-option`, `F-list-unknown-option`, `F-sweep-unknown-option`, `F-store-unknown-option`, `F-show-unknown-option`, `F-ttl-unknown-option`, `F-extend-unknown-option`, `F-with-unknown-option`, `F-doctor-unknown-option`, `F-migrate-unknown-option`, `F-recover-unknown-option`, `F-gc-unknown-option`, `F-sem-create-unknown-option`, `F-sem-acquire-unknown-option`, `F-sem-release-unknown-option`, `F-sem-show-unknown-option`, `F-sem-list-unknown-option`, `F-sem-delete-unknown-option`, `F-version-unknown-option`, `F-schema-unknown-option`, `F-sem-create-foreign-option`, `F-sem-release-foreign-option`, `F-sem-show-foreign-option`, `F-show-foreign-option`, `F-ttl-foreign-option` |
| A required option is absent: `--job` and `--holder` where the synopsis requires them, `--ttl` for `extend`, `--capacity` for `sem create`, `--offline` for `migrate`, `recover` and `gc`, and `--backup` for `recover`. A guard option of `release` comes after the `--job` it applies to. | Usage error naming the missing option. | `F-claim-no-holder`, `F-release-no-job`, `F-release-guard-before-job`, `F-show-no-job`, `F-ttl-no-job`, `F-extend-no-ttl`, `F-extend-no-job`, `F-with-no-holder`, `F-sem-acquire-no-holder`, `F-sem-release-no-job`, `F-sem-create-no-capacity`, `F-migrate-no-offline`, `F-recover-no-offline`, `F-recover-no-backup`, `F-gc-no-offline` |
| A required operand is absent: `claim` and `check` with no path, `with` with neither a path nor a `--sem`, a `sem` subcommand with no semaphore name, `batch` with no records on stdin. | Usage error naming the operand. | `F-claim-no-paths`, `F-check-no-paths`, `F-with-no-resources`, `F-sem-create-no-name`, `F-sem-acquire-no-name`, `F-sem-show-no-name`, `F-sem-delete-no-name`, `F-batch-empty-input` |
| A command whose synopsis has no operand gets one. | Usage error naming the operand. | `F-batch-operand`, `F-list-operand`, `F-sweep-operand`, `F-doctor-operand`, `F-version-operand`, `F-schema-operand`, `F-sem-show-operand`, `F-sem-list-operand`, `F-sem-delete-operand` |
| `sem` without a subcommand, or with one that is not `create`, `acquire`, `release`, `show`, `list` or `delete`. This is an argument error of the known command `sem`, not an unknown command. | Usage error naming `sem` or the subcommand. | `F-sem-no-subcommand`, `F-sem-unknown-subcommand` |
| An option value outside the grammar, including the release-only guards `--record` and `--acquisition` given to `sem acquire`, a TTL or wait whose deadline would pass the integer range at the current clock, and an invalid path operand. | Usage error naming the option or value. | `F-with-ttl-past-expiry-range`, `F-with-wait-past-range`, `F-with-path-dotdot`, `F-claim-ttl-zero`, `F-claim-holder-two-lines`, `F-release-record-not-oid`, `F-release-acquisition-empty`, `F-sem-acquire-release-guard`, `F-job-leading-dot` |
| `with` needs `--` followed by at least one word of the command. Everything after the first `--` belongs to the wrapped command, including `--help`. | Usage error naming `--` or `<command>`; after `--`, `--help` is passed to the command. | `F-with-no-dashdash`, `F-with-empty-command`, `F-with-help-after-dashdash` |
| In `claim` and `check`, `--` ends the options; every later argument is a path. | The operand after `--` is a path, and `--` itself is not. | `F-claim-dashdash-path`, `F-check-dashdash` |
| An option that takes one value and is given twice keeps the last value. `release` is the exception: each `--job` adds a job, and each guard applies to the `--job` before it. | Accepted. | `F-claim-repeated-option`, `F-release-several-jobs` |
| `recover` accepts exactly one `--backup` option. | A second `--backup` is a usage error naming `--backup`. | `F-recover-backup-twice` |
| Repeating `--no-init` for `list` or `--offline` for `migrate` has the same effect as giving it once. | Accepted. The Bash reference refuses both repetitions (D9). | `F-list-repeated-no-init`, `F-migrate-repeated-offline` |
| Explicit help: `git locks help`, `git locks --help` and `git locks -h` print the full usage object on stdout and exit 0; `help` ignores operands, `--help` included, because asking for help never fails. `git locks <command> --help` or `-h`, in an option position anywhere before `--` (not as another option's value), prints that command's synopsis as a usage object on stdout and exits 0, whatever else is on the line; that includes `version` and `schema`. Help never touches a store. | A usage object on stdout, exit 0. | `F-help`, `F-help-operands`, `F-help-help`, `F-help-long`, `F-help-short`, `F-claim-help`, `F-claim-help-short`, `F-claim-help-after-options`, `F-sem-help`, `F-version-help`, `F-schema-help` |
| The whole usage object as an error is reserved for a missing or unknown top-level command. | The usage object on stderr, exit 2, no store. | `F-no-command`, `F-unknown-command` |

An option another command lists is still unknown to a command whose synopsis omits it: `show` and `ttl` refuse `--ttl`, which `extend` lists (`F-show-foreign-option`, `F-ttl-foreign-option`, fixed by [#193](https://github.com/git-stunts/locks/issues/193)), and the `sem` verbs refuse the options of their siblings (fixed by [#188](https://github.com/git-stunts/locks/issues/188)).

## Version and upgrade policy

The public contract is this document, the output schema, the exit statuses, the streams, and the stored record formats a supported client reads. git-locks follows [Semantic Versioning](https://semver.org/). Before 1.0, a breaking change raises the minor version; from 1.0 on, it raises the major version. Every other change raises the minor or patch version.

| Change | Class |
| --- | --- |
| A new optional flag on an existing command. | Additive. |
| A new command or `sem` subcommand. | Additive. |
| Accepting input that was a usage error, such as widening the name grammar or a numeric range. | Additive. |
| A new event emitted only by a new command or a new flag. | Additive. |
| A new event that an existing invocation can emit in place of an old one, or as an extra line. | Breaking. |
| A new field on an existing event, whether it is optional, appears only for new input (as `count` on `acquired` in 0.9.0), or is always present. | Additive. Consumers ignore fields they do not know. |
| Removing an event, or no longer emitting it from an invocation that emitted it. | Breaking. |
| Removing or renaming a field, a flag or a command, or changing a field's type or meaning. | Breaking. |
| Narrowing the name grammar or a numeric range, or refusing an option that used to be accepted. | Breaking. Names already stored stay readable and releasable. |
| Changing an exit status, a stream, an event's `reason` value, or the order of lines a consumer can rely on. | Breaking. |
| A stored record format that a supported older client cannot read. | Breaking, with an upgrade order in the release notes, as for `git-locks-slot/2` ([decision](decisions/weighted-semaphore-admission.md#upgrade-order-for-clients-sharing-a-store)). |
| Rewording a `detail` text or the usage text, or changing a diagnostic for an invocation with several problems. | Not a contract change. |
| Adding, changing or removing a row of the deliberate-difference register. | Not a contract change for the implementation that meets the contract; for the Bash reference it is the change the row describes, classified by the rows above. |

A consumer pins a version in three ways. `git locks version` reports the running version. `git locks schema` prints the output schema the running binary was built with; the same document is `schema/git-locks.schema.json` at that release's tag `vX.Y.Z`. A consumer that validates output validates it against the schema of the version it runs, because the schema's line definitions are closed and an older schema rejects a newer field. This document and its catalogue at the same tag state the input contract of that version.

A release states a breaking change in three places: a `CHANGELOG.md` entry that starts with **Breaking:** and names the affected input or output, the old and new behavior, and what a caller must do; a `BREAKING CHANGE:` footer on the commit that makes it; and the version number, raised as above. A change to this contract updates this document, the catalogue and, for output, the schema in the same pull request.

## Deliberate differences from the Bash reference

Each row is a place where the Bash reference intentionally does not meet the contract, with its reason. The Rust preview meets the contract; [#153](https://github.com/git-stunts/locks/issues/153) treats these rows as the authoritative list of intended differences for parity. A defect found while cataloguing is a bug issue, not a row. A row whose Bash behavior is later fixed is removed in the same pull request, and the test fails until it is.

| ID | Bash reference | Contract | Reason | Resolution |
| --- | --- | --- | --- | --- |
| D1 | Most argument errors print the whole usage object, about 5.8 KB, on stderr with exit 2, instead of one error line: the line is a `usage` event with no `reason`, not an `error` with reason `usage`. Most value errors (a bad `--ttl`, an invalid name, a malformed guard) already print one line. | One `error` line with reason `usage` that names the argument. | GL-007 replaces the Bash argument handlers with a contract implemented in Rust, not a rewrite of the reference ([disposition](planning/disposition.md), [#68](https://github.com/git-stunts/locks/issues/68)). The exit status and stream already agree, so a script that checks only those sees no difference; one that reads `event` or `reason` does. | Permanent. The Rust preview implements one-line diagnostics in #68. |
| D3 | `migrate` refuses every argument list other than `--offline` with one fixed line that names `--offline`, not the argument it did not expect. | The line names the unknown option. | Same reason as D1: the Bash argument handlers are not rewritten, and the line already has the contract's shape and exit status. | Permanent. |
| D4 | `check` reads every operand as a path, including `--` and operands that begin with `-`, so `check --bogus` reports a free path and `check -- x` also reports a path named `--`. As for any check, it resolves the store first, creating it when it does not exist. | `check` has no options: an operand before `--` that begins with `-` is an unknown option, and `--` ends the options. | Changing the Bash reference would refuse paths that scripts can check today, a breaking change for a reference that is only kept as the fallback. The Rust cutover ([#155](https://github.com/git-stunts/locks/issues/155)) states this difference as breaking. | Permanent in the Bash reference. |
| D5 | `version --help`, `version -h`, `schema --help` and `schema -h` treat the help option as an extra operand and print the whole usage object on stderr with exit 2. | Each prints its own synopsis on stdout and exits 0. | `main` answers `version` and `schema` before it looks for `--help`; as for D1, the Bash argument handlers are not rewritten. | Permanent. |
| D6 | `main` scans every argument before `--` for `--help` and `-h` before any command parses its options, so an option value of `-h` or `--help`, as in `claim --note -h`, prints the command's help with exit 0 and claims nothing. | An option's value is never help: `--note -h` is the note `-h`. | Same reason as D1: the help scan precedes the Bash argument handlers, which are not rewritten. | Permanent. |
| D7 | `with --renew` is an unknown option: the whole usage object on stderr, exit 2, before anything is claimed or run. The output-contract value `with-failed` reason `renewal` therefore never comes from the Bash reference. | `--renew` renews every member and stops the command when it loses one ([reservation lifecycle](decisions/reservation-lifecycle.md#opt-in-renewal-with---renew)); a TTL below 3 is a usage error naming `--ttl`. The command’s own help lists `--renew`. | The decision implements renewal only in the Rust preview's supervisor ([#78](https://github.com/git-stunts/locks/issues/78)) and rules out a second Bash supervision project; refusing the flag keeps a Bash client from starting an unrenewed command that asked for renewal. | Permanent. |
| D8 | `claim --parent ''` and `with --parent ''` read the empty value as no parent: they exit 0 and claim without a `parent`, as if `--parent` were left out ([#211](https://github.com/git-stunts/locks/issues/211)). | An explicitly supplied empty identifier is an invalid name, not an absent one: a usage error, exit 2, before the store is discovered, created or changed. | The owner ruled that the contract and the Rust preview keep refusing the empty name, and that the Bash reference keeps its historical behavior for the rest of its supported lifecycle, because refusing it there narrows accepted input, which is breaking under the [version policy](#version-and-upgrade-policy). The fixtures witness the Bash behavior without making it part of the contract. | Transitional: accepted for the Bash-to-Rust transition only. The installed CLI starts refusing `--parent ''` at the Rust cutover ([#155](https://github.com/git-stunts/locks/issues/155)), a breaking change stated in the [Rust cutover migration guide](rust-cutover-migration.md#an-empty---parent-is-a-usage-error). |
| D9 | `list --no-init --no-init` exits 2 with the whole usage object. `migrate --offline --offline` exits 2 with a usage error naming `--offline`. Both leave the store unchanged. | Each repetition has the effect of a single flag. | The contract follows the preview's argument parsing and preserves the Bash reference's released behavior ([#212](https://github.com/git-stunts/locks/issues/212)). | Permanent in the Bash reference. |
| X20 | `gc --offline` refuses a healthy store whose directory name ends in `.lock`. | Maintain that store while refusing a real Git lock inside it. | The store directory itself is not a Git lock. See [offline maintenance](#offline-maintenance-of-a-store-whose-name-ends-in-lock) and `F-gc-store-dot-lock`. | Permanent in the Bash fallback. |
| X43 | `with` can run a Bash builtin or imported function directly. | Launch an executable. | The caller chooses the shell when shell command resolution is required. See [commands supplied to with](#commands-supplied-to-with) and `F-with-shell-builtin`. | Permanent in the Bash fallback. |

### Terminal ownership when ps is unavailable

[X46](https://github.com/git-stunts/locks/issues/285) records two permanent
differences for the Bash fallback. Rust checks process groups and the
controlling terminal directly. It does not invoke `ps` to decide whether to
launch or transfer foreground ownership.

- If `ps` runs and returns an unexpected error, Bash reports `with-failed`
  with reason `launch`, exits 125, and releases the reservation without
  starting the command. Rust starts the command when its own process-group
  and terminal checks permit launch. The command's status and normal
  reservation lifecycle apply.
- If `ps` cannot execute or cannot be found, Bash uses the background launch
  path and leaves the foreground terminal group in place. Rust hands the
  terminal to the command when the invocation is eligible for foreground
  handoff, even when `ps` is unavailable.

The Linux parity runner checks the launch outcome and foreground process group
using separate cases in [the wrapper lifecycle suite](../test/wrapper-lifecycle.py).
Both cases check that the reservation is released. The runner records these
as deliberate differences only after the applicable implementation's
assertions and its wrapper suite pass.

### Doctor diagnostics

The [difference register](https://github.com/git-stunts/locks/issues/169) permits these two read-only diagnostic differences during the cutover ([#268](https://github.com/git-stunts/locks/issues/268)). The paired fixtures in [`preview_doctor.rs`](../crates/git-locks-core/tests/preview_doctor.rs) check each implementation's report and confirm that `doctor` leaves the store root and objects untouched.

#### Successful Git hook configuration

When `git config --path --get core.hooksPath` succeeds and writes to both streams, Bash includes the stderr diagnostic in `hooks.configured_path` because it captures the streams together. Rust reads the configured value from stdout and keeps diagnostics out of the path.

#### Cycles through undecodable records

If a parent chain can return to a decodable job only through an undecodable record, Bash can emit a secondary `family-cycle` finding. Rust follows decoded records when checking for cycles and suppresses that secondary finding. Both report `record-decodes` for the invalid record, report `healthy: false`, and exit 1. Both report fully decodable cycles.

### Missing temporary directory during semaphore reads

The [difference register](https://github.com/git-stunts/locks/issues/169) permits one operational diagnostic detail to differ for `sem` on a store with records when `TMPDIR` names a missing directory ([#238](https://github.com/git-stunts/locks/issues/238)). Both implementations write one `error` line with reason `store-read` to stderr, exit 2, and leave the store unchanged. Bash reports its `mktemp` capture failure after `cat-file --batch exited 2: cannot prepare text capture:`. Rust reports its filesystem error after `operational failure: cannot prepare record capture in TMPDIR:`. The detail identifies the failed operation in each implementation and can include platform-specific text. `semaphore_commands_on_an_existing_store_with_a_missing_tmpdir` in `crates/git-locks-core/tests/preview_sem.rs` checks both complete lines for all six verbs.

### Missing temporary directory during batch input

When `TMPDIR` names a missing directory, `batch` exits 2 with one `error`
record with reason `usage` on stderr and empty stdout. Both implementations
refuse before reading the batch or writing store objects. Bash reports the
input capture error from `mktemp`. The Rust preview names the directory
that failed the preflight check. The shared `test/nul-streams.py` fixture
verifies the stable error fields, root, and object inventory on an
initialized empty store ([#353](https://github.com/git-stunts/locks/issues/353)).

### Offline maintenance of a store whose name ends in `.lock`

X20 is a permanent difference in the Bash fallback. Bash `gc --offline`
refuses a selected store directory whose name ends in `.lock`. The Rust
implementation permits maintenance of that directory when it is a healthy
store. A Git lock file inside the store still blocks maintenance and is left
in place. The paired `gc_accepts_a_store_named_lock_and_refuses_a_lock_inside_it`
fixture checks the fallback refusal, the Rust maintenance result, and the
actual Git lock case.

### Commands supplied to `with`

X43 is a permanent difference in the Bash fallback. Bash recognizes its
builtins and imported functions as commands. The Rust supervisor starts an
executable, looked up on `PATH` or named by a path. A builtin or imported
function without a matching executable therefore exits 127 in Rust. Both
implementations release the reservation. The
`shell_builtins_and_exported_functions_need_an_explicit_shell_in_the_preview`
fixture covers both implementations and an explicit Bash invocation.

### Backward clock samples between admission replans

The [difference register](https://github.com/git-stunts/locks/issues/169) permits this clock behavior during the cutover. For `with --wait` and `sem acquire --wait`, the [Bash reference](../lib/160-with.sh) checks each replan's waiting-clock sample against the sample at the start of that pass. In a pass that starts at 101 with a deadline of 110, Bash permits replans at 104 and 102. The Rust preview rejects the sample at 102 with a `clock` error and exit 2 before another replan, following the [reservation lifecycle decision](decisions/reservation-lifecycle.md#clocks). The Bash behavior stays supported during the cutover ([#251](https://github.com/git-stunts/locks/issues/251)). `backwards_sample_between_replans_is_a_registered_difference` in `crates/git-locks-core/tests/wait.rs` checks both outcomes.
