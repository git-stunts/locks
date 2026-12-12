# Holmes testimony

Case: pr-547-7aa8dc1-r1
Role: Holmes, sequential triage pass in the front-office context
Manner: plain
Head: 7aa8dc166498c1867a7a2e4e280dc05f882799bd
Base: 0d972c3790107d43e33c7fcbca9e58d2f72552f9
Review basis: FULL

## Reading and execution basis

This pass inspected the sealed worktree at HEAD 7aa8dc166498c1867a7a2e4e280dc05f882799bd, the six-file diff against origin/main, origin/main sources for the same wrapper path, the merge commit 93e40df05b126173d39d0f3c19d146d32209b93b, issue 546, the pull request metadata, and the worktree test transcript under `.test-results`.

Assembly comparison ran `scripts/build.sh` against a `git archive` of the sealed head in scratch space. `bash -n` ran on the committed `bin/git-locks`. The wrapper lifecycle suite was not executed in this case. Direct host suite execution was not used.

The worktree transcript `.test-results/latest.log` ends with `wrapper lifecycle: 97 cases passed; 0 failed`. `.test-results/result.json` records exit_code 0. `.test-results/isolation.json` records command `python3 test/wrapper-lifecycle.py`, image `sha256:a37d660833763d2c8fec39bb187a804a3fd04e4ac947059f1f130b4c33fee69a`, and source archive `1817ec10f1701d8655f901955b38754d97ec81e48fa1949606e030ac8ce70423`. Those files are SOURCE inspection of a transcript. They do not embed the commit ID. Binding that transcript to the sealed head is INFERENCE from worktree identity at inspection.

Prior reviews of earlier heads, including the historical Baker Street READY recorded for 90c3550772680dc35b98d5d272600ecd33a82959, are not current-head evidence.

Watson, Moriarty, recall, and probe triage were not performed.

## Claims

### H-C-1

Proposition: At the sealed head, the Bash wrapper does not assign `W_CALLER_SHELLOPTS` or `caller_shellopts`.
Assessment: SUPPORTED
Basis: SOURCE
Evidence: `lib/000-prelude.sh` lines 48-51 at blob 462d994903c479fcfd79bd96145cefa673c92d6a; `lib/160-with.sh` lines 273-294 and 449-456 at blob e0512842b85320b6a6c59b2dcb1c64181283d79a; `git grep` of HEAD for those names in `bin`, `lib`, `test`, `README.md`, `CHANGELOG.md`, and `docs`.
Reasoning: Prelude capture now injects `:${SHELLOPTS}:` as a positional argument when `$1` is `with`. The only remaining production mentions of `caller_shellopts` are comments that forbid binding that name. Test and documentation mentions remain.
Limits: Source inspection of the sealed tree. Other environment names were not audited.

### H-C-2

Proposition: A wrapped command receives the caller's exported `caller_shellopts` and `W_CALLER_SHELLOPTS` values intact, and absent variables stay absent.
Assessment: SUPPORTED
Basis: SOURCE, INFERENCE, REPORTED
Evidence: H-C-1; `test/wrapper-lifecycle.py` lines 414-458 and 1967-1973 at blob 39dd5d3508e10db4fa49961af5522a6fa911ba19; worktree transcript of 97 passed cases.
Reasoning: Assigning either name in the wrapper or command shell would overwrite an exported application value, which is the defect recorded in issue 546 and in commit 7aa8dc166498c1867a7a2e4e280dc05f882799bd. With those assignments absent, the child inherits the caller's exported values. The lifecycle helper sets distinct sentinels `application lower` and `application upper`, prints `${caller_shellopts-unset}` and `${W_CALLER_SHELLOPTS-unset}`, and compares wrapped stdout to direct Bash. Unset controls require `<unset>:<unset>`.
Limits: This case did not execute the suite. The transcript does not name the commit. Coverage is the helper's exported and unset cases, not every possible application environment.

### H-C-3

Proposition: The option snapshot is carried as a positional argument through prelude injection, `cmd_with` command-array seeding, supervisor handoff, and command-shell restoration from `$1`, followed by `shift`.
Assessment: SUPPORTED
Basis: SOURCE
Evidence: `lib/000-prelude.sh` lines 48-51; `lib/990-main.sh` lines 41-95; `lib/160-with.sh` lines 93-95, 152, 219-222, 273-294, 306-308, 441-456; matching assembled `bin/git-locks`.
Reasoning: When the first argument is `with`, the prelude rewrites argv to `with`, the snapshot, then the original remaining arguments. `main` takes the command name, then passes the snapshot as `cmd_with`'s first argument. `cmd_with` seeds `command=("$1")` and shifts. The supervisor is started with `"${command[@]}"`, so the snapshot remains the first element of that tail. The command shell stores `$1` as the input descriptor and `$2` as the work directory, shifts twice, then reads the snapshot from `$1`. Restoration uses `$1` only when `SHELLOPTS` is exported. `shift` then removes the snapshot before `"$@"` runs the command.
Limits: Source inspection of the public CLI path. A direct call of `cmd_with` without prelude injection is not a supported interface.

### H-C-4

Proposition: After the snapshot is removed, the wrapped command receives its original arguments, and a missing command after `--` is refused.
Assessment: SUPPORTED
Basis: SOURCE, INFERENCE
Evidence: `lib/160-with.sh` lines 93-152 and 455-456; `lib/990-main.sh` lines 63-68.
Reasoning: Public arguments after the snapshot are parsed as before. Arguments after `--` are appended to the command array. `((${#command[@]} > 1))` requires the snapshot plus at least one command word. Lookup and launch diagnostics name `$2`, which is the command after the snapshot remains `$1`. The final `shift` leaves the original command argv.
Limits: Argument preservation is established from the argv path. Empty-string arguments were not separately exercised in this case.

### H-C-5

Proposition: When `SHELLOPTS` is exported, the command shell restores caller `nounset` and `pipefail` from the snapshot; when it is unexported, restoration is skipped and command defaults remain.
Assessment: SUPPORTED
Basis: SOURCE, REPORTED
Evidence: `lib/160-with.sh` lines 449-455; lifecycle cases for the four exported nounset/pipefail combinations and the unexported default case; worktree transcript PASS lines for those cases.
Reasoning: The restoration predicate is unchanged except that it reads `$1` instead of `caller_shellopts`. The snapshot format remains `:${SHELLOPTS}:`, so `*:nounset:*` and `*:pipefail:*` still match the captured option list.
Limits: Monitor and terminal handoff remain covered by existing lifecycle cases in the transcript. This case did not re-run those cases.

### H-C-6

Proposition: The merge of origin/main keeps main's launcher diagnostics, with lookup adjusted only so `$2` names the command while `$1` remains the snapshot.
Assessment: SUPPORTED
Basis: SOURCE
Evidence: `seal/diagnostics-compare.txt`; `lib/160-with.sh` lines 302-447 at the sealed head; origin/main `lib/160-with.sh` lines 301-448.
Reasoning: The diagnostic region from lookup through reason reporting has the same length on HEAD and origin/main. After mapping `"$1"` and `"$2"` to a common command placeholder, the regions are equal. Diagnostic strings, missing-interpreter classification, Text file busy matching, and status mapping are therefore the main versions. The tip commit changed lookup from `$1` to `$2` because the snapshot is no longer shifted away before lookup.
Limits: Equality is a source comparison. Diagnostic cases in the transcript passed, including long missing path, symlink loop, missing interpreter, and Text file busy.

### H-C-7

Proposition: The committed `bin/git-locks` matches the assembled library sources at the sealed head.
Assessment: SUPPORTED
Basis: EXECUTED
Evidence: `seal/assembly-compare.txt`; assembled SHA-256 `8e184359567905eb839aed6e7d5035cad879922c359b32911af7aac58146e9f0`, identical to committed `bin/git-locks`.
Reasoning: `scripts/build.sh` wrote an assembled executable from a scratch export of HEAD. `cmp` found no difference. `bash -n` on the committed executable exited 0.
Limits: Assembly identity does not establish runtime behavior.

### H-C-8

Proposition: `git merge-tree --write-tree origin/main HEAD` succeeds, and `git diff --check origin/main...HEAD` reports no whitespace errors.
Assessment: SUPPORTED
Basis: EXECUTED
Evidence: `seal/merge-tree.txt` exit 0; `seal/diff-check-pr.txt` exit 0.
Reasoning: The sealed head already contains origin/main 0d972c3790107d43e33c7fcbca9e58d2f72552f9 as merge-base.
Limits: A clean merge-tree does not establish GitHub merge-gate completion.

### H-C-9

Proposition: The merge commit 93e40df bound the snapshot to a shell variable named `caller_shellopts`; the sealed head removes that bind and restores from `$1`.
Assessment: SUPPORTED
Basis: SOURCE
Evidence: `seal/merge-160-with.sh` lines 292-294 and 452-453; `seal/tip.diff`; commit message of 7aa8dc166498c1867a7a2e4e280dc05f882799bd.
Reasoning: At 93e40df the command shell assigned `caller_shellopts="$1"` and shifted, then looked up `$1`. That assignment would overwrite an exported application variable of the same name. The sealed head keeps `$1` as the snapshot through lookup and restoration, then shifts.
Limits: The intermediate merge state is historical. The decision applies to the sealed head.

### H-C-10

Proposition: Issue 546 requires exact wrapped-process output for distinct exported sentinels, coverage of exported and unexported caller `SHELLOPTS`, preservation of nounset, pipefail, monitor and terminal handoff, and a regenerated assembled CLI.
Assessment: SUPPORTED
Basis: SOURCE
Evidence: issue 546 acceptance text; lifecycle helper and registered cases; H-C-7.
Reasoning: The helper asserts exact stdout against direct Bash, including application values, noglob, pipeline status, and unset expansion. Monitor cases remain registered. The assembled CLI matches.
Limits: Independent approval on the current head is a merge-review requirement recorded separately from this source claim.

### H-C-11

Proposition: The pull request body cites receipts and reviews for earlier heads, including 90c3550772680dc35b98d5d272600ecd33a82959 and 725c8d5a1fd56d86df1740adf726f166f05e983e, and does not cite a receipt for 7aa8dc166498c1867a7a2e4e280dc05f882799bd.
Assessment: SUPPORTED
Basis: SOURCE
Evidence: `seal/pr-body.txt`, body SHA-256 38ee0518b7bd94eb662e37d1c425ad5fe59128fb13b031f361e9944dca868257.
Reasoning: The body is a historical record of earlier heads. A reader who treats those citations as current-head evidence would use the wrong commit.
Limits: The body does not claim those receipts belong to the current head by SHA mismatch inside a single sentence; the cited SHAs are earlier heads.

### H-C-12

Proposition: At inspection, required CI for the sealed head was incomplete, no local `.test-results/check-fast/` receipt directory was present, and the Footprint comment last named 278b9790a499d810f6c8023fb0cb79b0e626197b.
Assessment: SUPPORTED
Basis: SOURCE
Evidence: `seal/pr-checks.txt`; worktree listing of `.test-results`; Footprint comment https://github.com/git-stunts/locks/pull/547#issuecomment-7576266031.
Reasoning: `changes` had passed. Remaining CI jobs were pending or queued. `mergeStateStatus` was BLOCKED and `mergeable` was MERGEABLE. Review threads numbered 0.
Limits: CI and Footprint can change after inspection. These are merge-gate observations, not product defects in the wrapper path.

## Findings

### H-F-1

Related claims: H-C-11
Status: CONFIRMED
Basis: SOURCE
Evidence: `seal/pr-body.txt`
Impact: A maintainer reading the pull request body for current-head verification → uses receipts and reviews for earlier heads → may treat stale evidence as current.
Severity: LOW. The body names the earlier SHAs, so the mismatch is visible. Merge review still requires current-head evidence.
Prevalence: Present on the sealed pull request body at inspection.
Origin: PRE_EXISTING relative to the sealed head's merge, because the body already cited earlier heads before this examination.
Intentionality: UNKNOWN
Disclosure: DISCLOSED to readers of the pull request body, with earlier SHAs named.
Disposition: FOLLOW_UP
Decision relevance: Does not violate the wrapper contract. Does not prevent scoped READY.
Next check: Update the body to cite current-head receipts after they exist.

No other product defect was established in the examined wrapper path.

## Coverage limits

- Suites were not executed in this case.
- The worktree lifecycle transcript is not self-identifying by commit.
- Complete-tier CI for the sealed head was incomplete at inspection.
- A passing fast-tier receipt for the sealed head was not observed.
- The Footprint comment was not current for the sealed head at inspection.
- Fresh investigator contexts were unavailable.
- Sequential inspection saw the request's merge notes.
- Stateful polling loops of the wrapper were not re-exercised; the changed behavior is argv identity and option restoration.
- Rust preview environment handling was not in the changed file set.

## Next checks

Obtain a passing fast-tier receipt for the sealed head. Refresh the Footprint comment for that head. Wait for complete-tier `lint-and-test` on the current head and base. Reassess if the head advances.
