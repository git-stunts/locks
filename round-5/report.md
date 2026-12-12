# Current findings

Decision: READY for head `b98b892b1de7531ae1de43d51fc2c7c297e93eb2`.

This examination covers the docs-only changelog fix after the prior READY at `daaf0895699cca03a1f4ee42bb5d22cdd8529768`. The review basis is DELTA_ANCESTOR. The delta names Bash and the Rust preview in the Unreleased #392 entry. It is the Baker Street verdict only.

No finding requires a repair before this scoped decision. Follow-up findings F-1 through F-4 remain open below HIGH severity and do not prevent READY.

## Required repairs

None.

## Follow-up findings

| ID | Severity | Status | Disposition | Finding |
| --- | --- | --- | --- | --- |
| F-1 | LOW | CONFIRMED | FOLLOW_UP | Command help for `extend` does not mention semaphore-slot renewal or slot refusal. |
| F-2 | LOW | CONFIRMED | FOLLOW_UP | A slot created by `sem acquire` for a claimed job has its own acquisition, so guarded extend refuses `superseded` and writes nothing. |
| F-3 | LOW | CONFIRMED | FOLLOW_UP | A leftover slot for a reused job name refuses guarded renewal of the replacement acquisition and writes nothing. |
| F-4 | INFORMATIONAL | CONFIRMED | FOLLOW_UP | The pull request body cites verification for earlier heads. |

_Table 1. Open follow-up findings at the sealed head. None is a required repair for this decision._

F-1: Help text still says extend moves a live lock's expiry to now plus TTL, keeping its paths and family. The usage command table states that guarded renewal updates paths and slots together, and that a superseded or expired slot refuses the whole renewal.

F-2: A slot created by `sem acquire` for a claimed job carries its own acquisition. Guarded extend refuses `superseded` and writes nothing. Issue #392 requires refusal when a slot is superseded.

F-3: Matching remains by job name. A leftover slot for a reused job name refuses guarded renewal of the replacement acquisition and writes nothing. The acceptance cases renew the same `with` acquisition.

F-4: The body cites `79c288e` and `4c65bc1`. This examination covers `b98b892b1de7531ae1de43d51fc2c7c297e93eb2` directly.

Earlier findings from previous heads were checked anew. The last-field expiry rewrite, Rust slot planning, two-semaphore fixture, output-contract `semaphores` fixture, snapshot rewrite, name sort, zero-padded expiry, enumeration failure check, and deterministic refusal order remain repaired at this head. Implementation files are unchanged from `daaf0895699cca03a1f4ee42bb5d22cdd8529768`.

## Checks that passed

The delta from the prior READY head changes only `CHANGELOG.md`. The Unreleased #392 entry now names guarded `extend` in Bash and the Rust preview.

Source inspection supports the revised wording: both implementations renew matching live slots with the job and paths under an acquisition guard, keep slot counts, and report renewed semaphore names.

`git diff --check` on the delta passed.

## Checks that failed or remained unexamined

No examined acceptance check failed.

Suites and the Rust preview were not re-executed in this case. Prior round-4 execution at the identical implementation blobs is reported evidence. Enumeration failure was not injected. Sequential investigator passes were not blind. Watson, Moriarty, recall, and probe triage were not performed. A fresh checker context was unavailable; the decision check used sequential self-check. The fresh blind code pass was not performed. The delta contains no material code revision.

## Evidence

- Holmes testimony: `round-5/holmes.md` on the evidence branch
- Decision check: `round-5/checker.md`
- Blind pass record: `round-5/blind_pass.md`
- Case file: `round-5/case.md`

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
