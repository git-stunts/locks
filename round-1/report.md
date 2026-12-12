# Current findings

Decision: READY for head `7aa8dc166498c1867a7a2e4e280dc05f882799bd`.

This examination is a FULL review of PR #547 at the sealed head against origin/main `0d972c3790107d43e33c7fcbca9e58d2f72552f9`. This is the Baker Street verdict for merge readiness of the sealed current head. Merge authorization is excluded.

The Bash wrapper carries the caller option snapshot as a positional argument. The prelude injects `:${SHELLOPTS}:` into `with` argv. `cmd_with` seeds the command array with that snapshot. The command shell restores `nounset` and `pipefail` from `$1` when `SHELLOPTS` is exported, then shifts the snapshot away. The wrapper does not bind a variable named `caller_shellopts` or assign `W_CALLER_SHELLOPTS`.

## Required repairs

None remain open.

## Follow-up findings

| ID | Severity | Status | Disposition | Finding |
| --- | --- | --- | --- | --- |
| F-1 | LOW | CONFIRMED | FOLLOW_UP | The pull request body cites receipts and reviews for earlier heads. |

_Table 1. Open follow-up findings at the sealed head. None is a required repair for this decision._

F-1: The body cites `90c3550772680dc35b98d5d272600ecd33a82959` and `725c8d5a1fd56d86df1740adf726f166f05e983e`. This examination covers `7aa8dc166498c1867a7a2e4e280dc05f882799bd` directly.

## Checks that passed

The wrapper does not assign `caller_shellopts` or `W_CALLER_SHELLOPTS`. Exported application values of those names therefore survive, and absent variables stay absent.

The snapshot travels as a positional argument through prelude injection, command-array seeding, supervisor handoff, restoration from `$1`, and the following `shift`. The wrapped command receives its original arguments after that shift.

When `SHELLOPTS` is exported, restoration of caller `nounset` and `pipefail` still uses the captured option list. Lookup and launch diagnostics name `$2`, the command, while `$1` remains the snapshot.

Launcher diagnostic logic matches origin/main after accounting for that `$2` lookup. The merge of origin/main kept main's diagnostic strings and missing-interpreter classification.

The committed `bin/git-locks` matches the assembled library sources. `bash -n` on the committed executable exited 0. `git merge-tree --write-tree origin/main HEAD` succeeded. `git diff --check origin/main...HEAD` passed.

The lifecycle helper sets distinct exported sentinels and compares wrapped stdout to direct Bash, including unset controls. A worktree transcript records `wrapper lifecycle: 97 cases passed; 0 failed`. That transcript does not embed the commit ID.

## Checks that failed or remained unexamined

Suites were not executed in this case. Sequential investigator passes were not blind. Watson, Moriarty, recall, and probe triage were not performed. A fresh checker context was unavailable; the decision check used sequential self-check. The fresh blind code pass was not performed.

Observed merge-gate items remain separate from this verdict. At examination, `lint-and-test` for this head was incomplete. A passing fast-tier receipt for this head was not observed. The Footprint comment last named `278b9790a499d810f6c8023fb0cb79b0e626197b`. Review threads were resolved at inspection. Those items keep the pull request from being merge-ready until they clear. They do not change the Baker Street READY verdict.

## Evidence

- Holmes testimony, archived with this round
- Decision check, archived with this round
- Case file, archived with this round

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
