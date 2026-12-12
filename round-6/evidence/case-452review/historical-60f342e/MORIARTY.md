# Moriarty falsification

Role: Moriarty.
Manner: plain.
Reviewed head: `60f342eb279b1b07be08be139e7dbf3f0f88b82b`.
Status: historical. The pull request head later advanced.
Basis: guarded probes on a detached worktree of this head, slot 7. This pass is sequential and saw the frozen Watson first deposition. It did not use Holmes testimony.

Execution used `python3 scripts/docker-run.py` from the detached probe worktree. The checkout was not bind-mounted. The first evidence-verifier attempt used the default worker and exited 2 with `git-locks Docker worker is busy`. That setup refusal is preserved separately and is not a product result.

## Attempts

M-A-1. Hypothesis: the restored reader still accepts a symlink manifest or a directory alias.
Attacked contract: descriptor-checked retained-evidence reads.
Method: guarded `python3 test/evidence-verifier.py`, then a guarded probe of symlink manifests, directory aliases, listed symlinks, FIFOs, and directories.
Oracle: the maintained suite exits 0; a symlink manifest fails as `not a regular file`; a directory alias fails as `not a directory in path`.
Outcome: NOT_REPRODUCED for acceptance of those invalid entries.
Evidence: evidence-verifier exit 0, `evidence verifier: 53 checks passed`. Probe: symlink manifest `not a regular file: alias.json`; directory alias `not a directory in path: alias-dir/schema`; listed symlink, FIFO, and directory refused as `not a regular file: data/schema`; `read_regular` of a symlink raised `NotRegularFile`.
Limits: nested probe leftovers produced extra `not listed` failures from fixture residue. Those extra lines do not show acceptance of an invalid entry.
Witness: `python3 scripts/docker-run.py python3 test/evidence-verifier.py`.
Untested boundary: a race that replaces a file between `lstat` and open.

M-A-2. Hypothesis: restoring descriptor reads leaves the signed ARM retention check unable to verify its receipt.
Attacked contract: the maintained signed-identity retention check, and complete-tier release verification.
Method: guarded `python3 test/release-verify.py`.
Oracle: exit 0 and 25 tests OK, as on ancestor `60970ed3`.
Outcome: CONFIRMED_FINDING.
Evidence: exit 1. `FAIL: test_arm_worker_retains_signed_identity_on_refusal`, line 634, `AssertionError: Lists differ: ['not a directory in path: receipt.json'] != []`. Ran 25 tests in 1.910s.
Limits: this run used the sealed head. CI shard 4 later reported the same failure; that CI log is REPORTED corroboration of the same assertion, not a second independent mechanism.

M-A-3. Hypothesis: the ARM failure is caused by the worker artifact alias being a symlink that `read_regular` refuses.
Attacked contract: verification of a legitimate receipt under `/work/artifacts`.
Method: guarded path probe that records path components and calls `verify()` on unresolved and resolved roots.
Oracle: if the alias is a symlink, unresolved verification fails and resolved verification succeeds; a `/tmp` receipt verifies either way.
Outcome: CONFIRMED_FINDING for unresolved direct verification. The CLI path is a control, recorded in M-A-4.
Evidence: `/work/artifacts` `is_symlink` true, realpath `/evidence/artifacts`. Unresolved verify `[0, ["not a directory in path: receipt.json"]]`. Resolved verify `[1, []]`. `/tmp` verify `[1, []]` unresolved and resolved.
Limits: the probe used a minimal hash manifest.

M-A-4. Hypothesis: CLI verification of the same unresolved worker path also fails.
Attacked contract: operator verification through `test/observation/verify-evidence.py`.
Method: guarded CLI `--root` of a receipt under `/work/artifacts`.
Oracle: exit 0 and a Verified line if the CLI resolves the root.
Outcome: NOT_REPRODUCED for CLI failure.
Evidence: return code 0, stdout `Verified 1 paths in .`.
Witness: the CLI command in the probe.
Untested boundary: a caller that invokes `verify()` directly with an unresolved worker path.

M-A-5. Hypothesis: ordinary retained targets fail after the restoration.
Attacked contract: retained-evidence hash verification.
Method: guarded `python3 test/observation/verify-evidence.py`.
Oracle: exit 0 and one Verified line per retained target.
Outcome: NOT_REPRODUCED.
Evidence: six targets verified.
Witness: that CLI command.
Untested boundary: uncommitted retained evidence was not altered.

M-A-6. Hypothesis: guarded lint is no longer silent.
Attacked contract: repository Python lint.
Method: guarded `make lint-container`.
Oracle: exit 0.
Outcome: NOT_REPRODUCED after the contaminated first run was set aside.
Evidence: the first lint run failed because an untracked probe file was included in the source archive. After that file was removed, lint exited 0.
Limits: the contaminated run is a faulty probe, not a product finding.

M-A-7. Hypothesis: parity reporting fails after the restoration.
Attacked contract: parity reporting and consecutive evidence export.
Method: guarded `python3 test/parity-results.py`.
Oracle: exit 0 and the suite's success line.
Outcome: NOT_REPRODUCED.
Evidence: `parity reporting and consecutive evidence export checks passed`.
Witness: that command.
Untested boundary: native x86-64 signed parity.

## Findings

M-F-1. Direct verification of a legitimate receipt under `/work/artifacts` fails because that directory is a symlink and the restored reader refuses to follow it. The maintained ARM retention assertion fails for that reason. CLI verification of the same location succeeds after resolution.
Status: CONFIRMED. Severity: MODERATE. The suite failure is a meaningful bounded impairment. It is not HIGH: the refusal rejects valid evidence, CLI verification still succeeds, and ordinary retained-evidence checks pass.

M-F-2. The earlier descriptor-check regression was not reproduced. Symlink manifests and directory aliases fail closed.

## Coverage matrix

| Row | Status | Attempts | Property | Outcome | Untested |
| --- | --- | --- | --- | --- | --- |
| Polling or retry loops | INAPPLICABLE | none | Signed admission does not poll. | N/A | none |
| Saved positive evidence | EXERCISED | M-A-2, M-A-3 | A valid signed receipt can be verified after the retention checks. | CONFIRMED_FINDING for direct verification under `/work/artifacts` | Native successful signed publication on x86-64 |
| Identity, switch, or readiness decisions | EXERCISED | M-A-1, M-A-2 | Descriptor identity checks reject symlink manifests and directory aliases; signed receipt identity can be verified. | Descriptor checks hold; direct signed-receipt verification fails on the artifacts symlink | Concurrent replacement between inspection and read |
| CLI and recovery commands | EXERCISED | M-A-4, M-A-5 | CLI verification resolves the root. | CLI verification of the `/work/artifacts` fixture succeeded | No generated recovery command is part of this change |
| Repository conventions | EXERCISED | M-A-1, M-A-2, M-A-6 | Guarded lint, evidence-verifier, and release-verify. | Lint and evidence-verifier passed; release-verify failed | Complete hosted CI at the time of these probes; later CI shard 4 reproduced the suite failure |

## Limits

Native Linux x86-64 execution was not attempted. The fresh blind pass was not performed in this role.
