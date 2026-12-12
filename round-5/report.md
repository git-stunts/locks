# Current findings

Reviewed head: `dde46345b01596020f065241e6e3113d93272ba5`.
Decision: READY.

This examination covers the delta from `60f342eb279b1b07be08be139e7dbf3f0f88b82b` to `dde46345b01596020f065241e6e3113d93272ba5`. The delta moves the signed ARM fixture temporary directory from `/work/artifacts` to `/evidence/artifacts`. The prior READY for `60f342eb279b1b07be08be139e7dbf3f0f88b82b`, if any, is superseded.

No finding requires a repair before this scoped decision. Follow-up finding F-3 remains open below HIGH severity and does not prevent READY.

## Required repairs

None.

## Verified earlier repairs

F-1 remains withdrawn. `scripts/evidence_integrity.py` still opens path components without following symlinks and reads the inspected descriptor. Guarded `python3 test/evidence-verifier.py` exited 0 with 53 checks passed.

F-2 remains withdrawn. Guarded `make lint-python` exited 0. CI `suite (lint-container)` succeeded on this head.

F-4 is withdrawn after verified repair. The prior required repair was that direct verification of a receipt created under the `/work/artifacts` symlink refused a valid receipt and failed `test_arm_worker_retains_signed_identity_on_refusal`. This head creates that fixture under `/evidence/artifacts`. The focused ARM test reported OK. Guarded `python3 test/release-verify.py` exited 0 with 25 tests OK. Direct verification under `/evidence/artifacts` succeeds. A directory alias inside that tree is still refused as `not a directory in path: receipt.json`. Direct verification through the `/work/artifacts` symlink still refuses, which is the directory-symlink contract. CLI verification of that path succeeds because the CLI resolves the root. Production signed-parity callers resolve the output directory or verify the host staging copy.

## Follow-up findings

| ID | Severity | Status | Disposition | Finding |
| --- | --- | --- | --- | --- |
| F-3 | LOW | CONFIRMED | FOLLOW_UP | The pull request body cites verification receipts for earlier heads and does not report verification of this head. |

_Table 1. Open follow-up findings at the sealed head. None is a required repair for this decision._

F-3: The body names earlier commits and states that required CI gates the merge. Update the body when the next head is prepared.

## Checks that passed

| Check | Result |
| --- | --- |
| Guarded evidence-verifier | Passed, 53 checks |
| Guarded Python lint | Passed |
| Guarded release-verify | 25 tests OK |
| Focused ARM refusal test | OK |
| Artifacts-path probe | Symlink refusal preserved; real artifacts path verified; directory alias refused; CLI verification of the unresolved root succeeded |
| CI lint-container | Succeeded |
| CI test-shard-4 | Succeeded |

_Table 2. Checks observed for this examination._

## Checks that failed or remained unexamined

No examined acceptance check failed.

Native Linux x86-64 CLI parity remains pending and is retained explicitly in the pull request body. Real Cosign was not invoked in this round. Complete hosted CI was still in progress when last inspected; required CI remains the merge gate. Watson, Moriarty, recall, and probe triage were not performed. The decision check used sequential self-check. The fresh blind code pass was not performed because no fresh context was available. Round 3 exceeds the default round budget of 2; the prior case had no open CRITICAL or HIGH finding, and this reassessment was explicitly authorized.

## Evidence

- Holmes testimony: `round-3/holmes-triage.md` on the evidence branch
- Decision check: `round-3/checker-triage.md`
- Blind pass record: `round-3/blind_pass-triage.md`
- Case file: `round-3/case-triage.md`

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change. This review does not merge the pull request.
