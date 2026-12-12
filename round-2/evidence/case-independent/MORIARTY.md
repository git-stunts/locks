# Moriarty falsification

Role: Moriarty.
Manner: plain.
Reviewed head: `dde46345b01596020f065241e6e3113d93272ba5`.
Basis: guarded probes on a detached worktree of this head, slot 7. This pass is sequential and saw the frozen Watson first deposition. It did not use Holmes testimony.

Execution used `python3 scripts/docker-run.py` from the detached probe worktree. The checkout was not bind-mounted. Probe scripts were copied into the probe worktree only for the run, then removed.

## Attempts

M-A-1. Hypothesis: the fixture-path change weakens refusal of symlink manifests or directory aliases.
Attacked contract: descriptor-checked retained-evidence reads.
Method: guarded `python3 test/evidence-verifier.py`, a guarded symlink and directory-alias probe, and two further guarded probes of parent-directory aliases, listed FIFOs, and listed symlinks.
Oracle: the maintained suite exits 0; invalid entries fail closed.
Outcome: NOT_REPRODUCED for acceptance of those invalid entries.
Evidence: evidence-verifier exit 0, `evidence verifier: 53 checks passed`. Symlink manifest `not a regular file: alias.json`. Directory alias `not a directory in path: alias-dir/schema`. Parent-symlink file target and manifest both returned exit 1 with `not a directory in path: alias-dir/schema`. Listed FIFO returned `not a regular file: data/schema`. Listed symlink returned `not a regular file: data/schema`.
Limits: nested probe leftovers produced extra `not listed` failures from fixture residue.
Witness: `python3 scripts/docker-run.py python3 test/evidence-verifier.py`.
Untested boundary: a race that replaces a file between inspection and open.

M-A-2. Hypothesis: the ARM retention check still cannot verify its receipt after the fixture-path change.
Attacked contract: the maintained signed-identity retention check.
Method: guarded `python3 test/release-verify.py`.
Oracle: exit 0 and 25 tests OK.
Outcome: NOT_REPRODUCED.
Evidence: exit 0. Ran 25 tests in 2.284s. `OK`.
Witness: that command.
Untested boundary: native x86-64 signed execution.

M-A-3. Hypothesis: unresolved direct verification under `/work/artifacts` now succeeds, which would mean the reader started following the worker alias.
Attacked contract: no-follow reads of directory symlink components.
Method: guarded path probe and a guarded receipt-schema probe under `/work/artifacts`.
Oracle: unresolved verification still refuses a directory symlink component; resolved verification succeeds.
Outcome: NOT_REPRODUCED for following the alias. Unresolved verification still fails closed.
Evidence: `/work/artifacts` remains a symlink to `/evidence/artifacts`. Unresolved verify `[0, ["not a directory in path: receipt.json"]]`. Resolved verify `[1, []]`. The receipt-schema probe recorded unresolved `[0, ["not a directory in path: receipt.json"]]` and resolved `[3, []]`.
Limits: this remaining refusal is the restored contract applied to the worker alias. After the fixture-path change, the maintained ARM check no longer depends on that unresolved call.

M-A-4. Hypothesis: CLI verification of a receipt under `/work/artifacts` fails.
Attacked contract: operator verification through `test/observation/verify-evidence.py`.
Method: guarded CLI `--root` of a receipt under `/work/artifacts`.
Oracle: exit 0 and a Verified line.
Outcome: NOT_REPRODUCED.
Evidence: return code 0, stdout `Verified 1 paths in .`.
Witness: the CLI command in the probe.
Untested boundary: a caller that invokes `verify()` directly with an unresolved worker path.

M-A-5. Hypothesis: ordinary retained targets fail on this head.
Attacked contract: retained-evidence hash verification.
Method: guarded `python3 test/observation/verify-evidence.py`.
Oracle: exit 0 and one Verified line per retained target.
Outcome: NOT_REPRODUCED.
Evidence: six targets verified.
Witness: that CLI command.
Untested boundary: uncommitted retained evidence was not altered.

M-A-6. Hypothesis: guarded lint is no longer silent.
Attacked contract: repository Python lint.
Method: guarded `make lint-container` after probe files were removed.
Oracle: exit 0.
Outcome: NOT_REPRODUCED.
Evidence: exit 0.
Witness: that command.
Untested boundary: none beyond the local guarded lint target. CI lint-container also passed.

M-A-7. Hypothesis: parity reporting fails on this head.
Attacked contract: parity reporting and consecutive evidence export.
Method: guarded `python3 test/parity-results.py`.
Oracle: exit 0 and the suite's success line.
Outcome: NOT_REPRODUCED.
Evidence: `parity reporting and consecutive evidence export checks passed`.
Witness: that command.
Untested boundary: native x86-64 signed parity.

M-A-8. Hypothesis: the fast tier fails on a clean checkout of this head.
Attacked contract: fast-tier feedback, including the evidence-verifier suite.
Method: `make check-fast` equivalent through the guarded runner on a clean detached checkout of this commit.
Oracle: exit 0 and a receipt naming this commit.
Outcome: NOT_REPRODUCED.
Evidence: exit 0. Receipt commit `dde46345b01596020f065241e6e3113d93272ba5`. Summary `test-tier: 30 suites in 73.1 s, 0 failed, 25 skipped`.
Witness: the check-fast command recorded with that receipt.
Untested boundary: complete-tier suites skipped by the fast tier, including `test/release-verify.py`, which was run separately in M-A-2.

## Findings

M-F-1. The earlier ARM retention failure was not reproduced on this head. The maintained suite passes, and symlink refusal still holds.

M-F-2. Direct verification of a valid receipt under unresolved `/work/artifacts` still refuses the directory symlink. CLI verification of the same location succeeds. This is the restored no-follow behavior. It is not an open suite failure on this head.

## Coverage matrix

| Row | Status | Attempts | Property | Outcome | Untested |
| --- | --- | --- | --- | --- | --- |
| Polling or retry loops | INAPPLICABLE | none | Signed admission does not poll. | N/A | none |
| Saved positive evidence | EXERCISED | M-A-2, M-A-3 | A valid signed receipt can be verified after the retention checks. | ARM retention check passed; unresolved `/work/artifacts` library verification still refuses the alias | Native successful signed publication on x86-64 |
| Identity, switch, or readiness decisions | EXERCISED | M-A-1, M-A-2 | Descriptor identity checks reject symlink manifests and directory aliases; signed receipt identity can be verified. | Descriptor checks hold; ARM retention verification passed on the real artifacts directory | Concurrent replacement between inspection and read |
| CLI and recovery commands | EXERCISED | M-A-4, M-A-5 | CLI verification resolves the root. | CLI verification of the `/work/artifacts` fixture succeeded | No generated recovery command is part of this change |
| Repository conventions | EXERCISED | M-A-1, M-A-2, M-A-6, M-A-8 | Guarded lint, evidence-verifier, release-verify, and fast tier. | Those checks passed | Complete hosted CI at assessment time |

## Limits

Native Linux x86-64 execution was not attempted. The fresh blind pass was not performed in this role.
