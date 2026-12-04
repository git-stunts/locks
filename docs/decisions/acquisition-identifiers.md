---
schema: "git-locks-decision/1"
id: "acquisition-identifiers"
status: "accepted"
task: "GL-006"
issue: "https://github.com/git-stunts/locks/issues/74"
created: "2026-10-05"
baseline_commit: "6735e52007ab86a37feda8b43b1d43742fdb5f94"
decision_issue: "https://github.com/git-stunts/locks/issues/143"
reviewed: "2026-12-03"
review_commit: "15d5aa9ef072fc8986902d9f9931fc8fd3e6da53"
evidence_commit: "fccf5b62584c9cab4960862a30edf3d8d8373bee"
decided_by: "James Ross"
decided: "on merge"
---

# Acquisition identifiers

## Status

Accepted by James Ross on merge of the pull request that sets this status (git-stunts/locks#143). He decides because the contract fixes a public identifier guarantee, and only he merges decision records, so the merge is the acceptance and its date is the decision date. Until that merge the record on `main` is the earlier proposal, and git-stunts/locks#74 and git-stunts/locks#73 stay blocked on it.

The review for git-stunts/locks#143 recommended accepting the opaque, exact-byte contract. Every row of the required-behavior table cites a passing test, path release, renewal and semaphore release already behave as the contract requires, and weighted semaphore admission in 0.9.0 changes none of its rules. Accepting it changes no runtime behavior. One known gap was outside the table: `sem acquire` accepted `--acquisition` and `--record` without enforcing them, so a stale guard on an acquire still refreshed the slot. git-stunts/locks#130 closed it after acceptance: `sem acquire` now refuses both release-only guards with a usage error, exit 2, and no mutation (`test/sem-acquire-guards.py`). Rejecting it would have needed a replacement grammar, a stored-identity migration, and an issue that owns the migration.

## Decision

Keep acquisition identifiers opaque. The byte rule is exact: an identifier is nonempty, valid UTF-8, and one line, so it contains no carriage return (U+000D), line feed (U+000A), or NUL (U+0000). Two identifiers are equal only when their bytes are equal; readers compare the complete identifier byte for byte, without Unicode normalization. Do not require the current generator's numeric pattern.

An acquisition identifies one reservation lifetime. A record object ID identifies one stored version of that reservation. Renewal can change the record object ID while the acquisition stays the same. A record object ID is therefore neither a reservation lifetime nor a fencing token, and an acquisition is not a fencing token either. Callers must retain the returned acquisition value and pass it unchanged when they need an ownership guard.

A release whose acquisition guard is well formed but differs from the acquisition of an existing job or slot reports `nothing` with reason `superseded` and exits 0. It is a stale guard, not a malformed one. A well-formed guard on an absent job or slot gives the same result as the release without a guard (see the table).

This decision does not complete issue #74 or GL-007.

## Why

The current public validators accept opaque identifiers. Stored lock and semaphore records use the same text rule. Offline migration preserves existing record objects. It does not replace acquisition identifiers with newly generated values. A new generator-pattern restriction could reject a store that the current validator accepts. No migration rule or user requirement justifies that compatibility change.

The current generator combines time, process ID, and random values. That format describes its implementation, not the caller's validation contract. A syntactically valid value can still be stale. Pattern validation cannot establish ownership.

These values are not passwords, authenticated principals, or fencing tokens. The tool coordinates cooperating callers with access to one authority. This decision does not claim cryptographic randomness, collision impossibility, or protection from a writer that ignores the protocol.

## Required behavior

| Input or state | Required result | Tests |
| --- | --- | --- |
| Supplied empty identifier, invalid UTF-8, carriage return, or line feed | Usage error; exit 2; no mutation. | `test/release-guards.py` `exercise`: empty, LF, CR, embedded LF and CR, and invalid UTF-8 guards for path, semaphore, and multi-job release. `test/renewal.py` `invalid guard` cases and `test/acquisition-identity.py` `renewal_guards`: the same values for `extend`. `test/utf8-json.py` `refuse acquisition` cases: invalid UTF-8 sequences for release. |
| NUL in a stored record | Reject the record through the byte-validating decoder. Process arguments cannot contain NUL. | `test/acquisition-identity.py` `stored_acquisition` with a NUL in the acquisition field of a lock and a slot record: every ordinary command and `doctor` return `store-read`, exit 2, with the root unchanged. `test/nul-streams.py` `stored NUL` cases cover the other fields. The process-argument half is an operating-system property and has no test. |
| Valid identifier that differs from an existing reservation | Release reports `nothing` with `superseded`, exit 0. Renewal refuses with `superseded`, exit 1. | `test/release-guards.py` `stale-acquisition` cases (path and semaphore) and `guard_pair` `stale-acquisition` (both reservation kinds, both option orders). `test/acquisition-identity.py` `exercise`: a suffixed identifier and the NFC form of a combining-character identifier are both `superseded`. `test/test.sh` check "release --acquisition of a superseded acquisition releases nothing". `test/renewal.py` `live acquisition guard` and `retry rechecks superseded`; `test/acquisition-identity.py` `exercise` for renewal against opaque, Unicode and glob-shaped stored identities. |
| Valid guard for an absent job or slot | Preserve the command's existing absence result. Absence does not establish that the guard was once valid. | `test/release-guards.py` `absent_guard` (path and semaphore): the guarded and unguarded results are identical and carry no `superseded` reason. `test/acquisition-identity.py` `renewal_guards`: guarded and unguarded `extend` of an absent job return the same result. |
| Matching acquisition guard | Continue the command's other checks. A match alone does not permit an expired renewal. | `test/release-guards.py` `matching` cases and `guard_pair` `matching`. `test/renewal.py` `live acquisition guard`, `expired guarded`, and `retry rechecks expired`. |
| Both `--record` and `--acquisition` supplied | Require each value to match its own field. Option order must not remove a guard. | `test/release-guards.py` `guard_pair`: matching, stale record, stale acquisition, and a record ID passed as an acquisition, in both option orders, for path and semaphore release. `test/test.sh` check "a matching record cannot override a stale semaphore acquisition". |
| Guard omitted | Preserve the documented unguarded operation. Do not imply that it proves caller ownership. | `test/release-guards.py` `omitted` cases (path, semaphore, multi-job). `test/test.sh` check "extend keeps the acquisition id" (unguarded renewal). `test/renewal.py` `expired unguarded`. |
| Invalid acquisition in stored authority | Ordinary operations fail closed. Doctor reports the invalid record. | `test/acquisition-identity.py` `stored_acquisition` with an empty, carriage-return, or invalid UTF-8 acquisition in a lock and a slot record: ordinary commands, guarded release included, return `store-read`, exit 2, with the root unchanged; `doctor` exits 1 with a `record-decodes` or `sem-record` finding. `test/test.sh` malformed-record corpus: empty, missing, and duplicate `acquisition` fields. |

Every row has a test. Each citation names a test that exists at the `evidence_commit` in frontmatter. That commit stays reachable from `main` only if the pull request is merged with a merge commit, not squashed or rebased. The `stored_acquisition`, `renewal_guards`, `absent_guard`, invalid UTF-8 release, glob-character, and path `guard_pair` cases were added in the review for git-stunts/locks#143 and do not exist at `review_commit`.

Glob characters are literal on both sides of every guard comparison. Path release (`lib/110-release.sh`) puts the supplied guard on the pattern side of its comparison. Semaphore release (`lib/170-semaphores.sh`, line 236: `"${want_acquisition}" != "${own_acq}"`) and renewal (`lib/140-extend.sh`, line 39) put the stored acquisition on the pattern side. `test/release-guards.py` `exercise` passes the guards `*`, `[0-9]*` and `?*` to path and semaphore release; each must be `superseded`. For path release these guards sit on the pattern side; for semaphore release they sit on the literal side, so they would catch only a comparison that also moved the guard to the pattern side. `test/acquisition-identity.py` `exercise` stores the identities `*` and `?*`; the guard `<identity>-other` must be `superseded` by path and semaphore release and refused as `superseded` by `extend`. These stored-glob cases are the tests that would catch an unquoted stored value in semaphore release and renewal.

“Unknown” means a well-formed value that does not match the current acquisition. It is not a separate syntax error. For example, `stale-owner` is well formed. It cannot release a reservation whose acquisition differs.

Path re-claim creates a new acquisition. Path renewal preserves the acquisition. A live semaphore refresh by its holder preserves the acquisition. Re-acquisition after expiry creates a new one. Family record changes preserve the parent's acquisition. A record guard can therefore become stale while its acquisition guard still matches.

### Wrapper and weighted semaphore admission

One `git locks with` invocation generates one acquisition and writes it into every reservation it publishes: its job record when the invocation names paths, and one slot record for each semaphore it acquires, of which there can be several since 0.9.0 ([multi-semaphore admission](../multi-semaphore-admission-proposal.md), PR #126). `test/wrapper-lifecycle.py` `atomic_wait` checks that a path claim and a slot published by one wrapper share it. Here "one reservation lifetime" means the wrapper's lifetime, and each of those records carries the same identifier. A guard still compares against the acquisition field of the one record the command names, so the rows above apply per record.

A weighted slot stores its weight in a separate `count` field. The weight is not part of the identifier, and a live refresh by the holder preserves both the acquisition and the count (`test/test.sh` check "standalone refresh preserves weight and guarded release frees it"). Weighted admission therefore changes no rule in this decision: it adds no identifier syntax, no new comparison, and no new stale or absent result.

## Alternatives

| Option | Consequence |
| --- | --- |
| Require the current numeric generator pattern | Couples readers to one implementation and rejects previously accepted identities without a migration plan. Reject this option. |
| Introduce a versioned identifier grammar | Can support future semantics, but requires a format decision, compatibility rules, and migration evidence. Defer this option. |
| Keep opaque identifiers with explicit text validation | Matches current readers and migration. Selected. |

## Evidence and limits

The source baseline is the `baseline_commit` in frontmatter. These references describe static source inspection at that revision.

- [`valid_holder`](../../lib/030-time-refs-records.sh) checks a nonempty UTF-8 line without carriage return or line feed.
- [`validate_record`](../../lib/055-record-validation.sh) applies that rule to lock and semaphore acquisition fields.
- [`new_acquisition` and family rewrites](../../lib/080-families.sh) separate generated identity from later record versions.
- [Path release](../../lib/110-release.sh), [renewal](../../lib/140-extend.sh), and [semaphore operations](../../lib/170-semaphores.sh) define matching, stale, expiry, and absence results.
- [Offline migration](../../lib/185-migrate.sh) copies existing object references into the new state tree.
- [Release regressions](../../test/release-guards.py) cover malformed, stale, matching, omitted, and combined guards.
- [State coherence tests](../../test/state-coherence.py) check migration without object-identity changes.

[PR #123](https://github.com/git-stunts/locks/pull/123) corrected semaphore guard aliasing at this baseline. Its full guarded suite passed, including 31 release-guard cases. The four RED failures represented three distinct failure scenarios. This evidence does not prove that every historical deployment uses the current generator pattern. The guarded `test/acquisition-identity.py` run passed four synthetic compatibility cases on 2026-10-05. It tested path locks and semaphore slots with nonnumeric ASCII and Unicode identifiers. Each case preserved the complete root through offline migration, preserved identity through a record rewrite, rejected stale guards, and released with the matching acquisition. The Unicode fixtures include a combining character. The tests also require rejection of its distinct NFC-normalized representation. They do not establish the contents of real historical stores.

The review for git-stunts/locks#143 rechecked the record against `main` at the `review_commit` in frontmatter, after weighted semaphore admission (PR #126, 0.9.0), and added the new tests at the `evidence_commit`. CI's required `lint-and-test` check runs the whole suite, including `test/release-guards.py` (48 checks) and `test/acquisition-identity.py` (8 compatibility cases and 9 stored-authority and renewal cases). The stored glob-identity cases and the removal of two duplicate `guard_pair` runs were added after local Docker runs stopped, so CI is their only run.

To show the new cases detect regressions, the review ran them against uncommitted scratch builds with one rule weakened at a time:

- Path release validated `--acquisition` only for emptiness, CR and LF: the invalid UTF-8 cases for path and multi-job release failed. Semaphore release calls the same `valid_holder` check from its own option parser; that call site was not weakened, and its case passed.
- Record validation accepted any present acquisition field: `stored_acquisition` failed at its first case, an empty acquisition in a lock record, because `check` read the damaged record as held. The script stops at its first failure, so the carriage-return case and the slot-record cases were not observed failing. The invalid UTF-8 and NUL stored cases cannot detect this weakening, because both are rejected before record validation runs: `capture_text` in `lib/050-the-snapshot.sh` refuses a blob containing NUL while the snapshot reads it, and `parse_record` marks a record that is not valid UTF-8 as invalid. Those cases guard the byte-level readers rather than the acquisition field rule.
- Path release removed the quotes from its guard operand (`"${have_acq}" != ${acqs[${i}]}`). Semaphore release swapped its operands and removed the quotes, giving `"${own_acq}" != ${want_acquisition}`, so the supplied guard became the pattern. That build is therefore a different comparison from the current code, not an unquoted copy of it. All six glob-character guard cases (`*`, `[0-9]*`, `?*` for each kind) failed against it.

The `absent_guard`, path `guard_pair`, `renewal_guards`, and stored glob-identity cases were not run against a weakened build. In particular, no build that left the stored acquisition unquoted on the pattern side of semaphore release or renewal was tried, so the stored glob-identity cases have not been shown failing.

## Implementation boundary

GL-007 must align the output schema, command reference, and event tables with this decision after acceptance. It must express the text constraints without imposing the numeric generator pattern. It must retain the nonnumeric stored-identity tests through migration, renewal, and guarded release for both reservation types. It must add any missing cases required by schema or event-contract changes. It must preserve exact identity bytes and the independent record/acquisition comparisons introduced by PR #123. It must distinguish malformed input, absent authority, stale identity, expired renewal, and damaged stored records.

Done for the output schema by git-stunts/locks#74: `$defs/acquisition` in [`schema/git-locks.schema.json`](../../schema/git-locks.schema.json) states the text rule (nonempty, one line, no carriage return, line feed or NUL) and no generator pattern, and `$defs/record` says a record object ID is neither a lifetime nor a fencing token. [`test/output-contract.py`](../../test/output-contract.py) runs malformed, stale, absent, expired and matching guards against `bin/git-locks` and checks the line, stream and exit status of each, and checks that the schema rejects the malformed identifiers and accepts opaque ones.

Changing the generator can remain compatible if readers continue to treat identities as opaque. Any future restriction on accepted stored identities requires a separate compatibility decision and migration plan.
