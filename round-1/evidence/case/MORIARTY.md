# Moriarty falsification

Role: Moriarty.
Manner: plain.
Reviewed head: `60970ed3d8113d70b59e1ac2cf109724333449d1`.
Basis: source inspection and guarded probes against the current head. Sequential pass; sibling testimony was not used as authority. Historical probes of `86ef96f7e071055b5aa4577df77acda0faf493fb` are retained separately and are not current-head evidence.

## Execution basis

Probes ran from a clean detached worktree of the current head through `python3 scripts/docker-run.py`. The worker has no checkout mount. Docker 29.8.2, linux aarch64. Network was not required for the guarded suites. The original pull request worktree was not modified. The machine instructions name no host git-locks store, so no host Docker lock was taken.

## Attempts

M-A-1. Hypothesis: the merged verifier still checks the opened descriptor before reading retained evidence.
Attacked contract: `docs/testing.md` retained-evidence reads; `test/evidence-verifier.py`.
Method: `python3 scripts/docker-run.py python3 test/evidence-verifier.py`.
Oracle: the suite exits 0.
Outcome: CONFIRMED_FINDING.
Result: exit 1. `AssertionError: []` at the descriptor-type check, which expected `not a regular file: data/schema`.
Artifacts: `evidence-verifier.stdout.txt`, `evidence-verifier.stderr.txt`, `evidence-verifier.exit.txt`.
Limits: this observes the maintained test, not a concurrent replacement race.

M-A-2. Hypothesis: a symlink manifest or directory alias is accepted by the shared verifier.
Attacked contract: descriptor-checked reads must not follow symlinks.
Method: guarded `python3 -c` probe calling `scripts/evidence_integrity.py` `verify`.
Oracle: main rejects a symlink manifest as `not a regular file` and a directory alias as `not a directory in path`.
Outcome: CONFIRMED_FINDING.
Result: regular fixture passed. Symlink manifest returned count 1 and no failures. Directory-alias file target returned count 1 and no failures. A listed symlink was still rejected as `not a regular file`.
Artifacts: `symlink-probe.py`, `symlink-probe.stdout.txt`, `symlink-probe.exit.txt`.
Limits: the probe used a temporary fixture, not a concurrent attacker.

M-A-3. Hypothesis: guarded Python lint is silent.
Attacked contract: `make lint` / `lint-container` must pass with zero output from ruff.
Method: `python3 scripts/docker-run.py make lint-container`.
Oracle: exit 0.
Outcome: NOT_REPRODUCED.
Result: exit 0. Later lint stages completed, including test-clock lint, host shell lint, and shard coverage checks.
Artifacts: `lint-container.stdout.txt`, `lint-container.exit.txt`.
Limits: this is the local guarded target. Hosted CI lint was pending.

M-A-4. Hypothesis: the signed-input harness rejects the documented negative cases and accepts the staged download path.
Attacked contract: signed candidate admission.
Method: `python3 scripts/docker-run.py python3 test/release-verify.py`.
Oracle: suite exit 0.
Outcome: NOT_REPRODUCED for a harness failure.
Result: exit 0, 25 tests OK.
Artifacts: `release-verify.stdout.txt`, `release-verify.exit.txt`.
Limits: Cosign is a shim. Native x86-64 execution is not covered. Passing this suite does not restore descriptor-checked reads.

M-A-5. Hypothesis: parity reporting mis-attributes harness suites as candidate coverage.
Attacked contract: release harness suites stay out of the shared candidate matrix.
Method: `python3 scripts/docker-run.py python3 test/parity-results.py`.
Oracle: suite exit 0.
Outcome: NOT_REPRODUCED.
Result: exit 0.
Artifacts: `parity-results.stdout.txt`, `parity-results.exit.txt`.
Limits: this checks reporting classification, not a live signed matrix.

M-A-6. Hypothesis: committed retained evidence fails ordinary hash verification after the module split.
Attacked contract: retained targets still verify by digest.
Method: `python3 scripts/docker-run.py python3 test/observation/verify-evidence.py`.
Oracle: exit 0 and one Verified line per target.
Outcome: NOT_REPRODUCED.
Result: exit 0. Six retained targets verified.
Artifacts: `../holmes/verify-evidence-cli.stdout.txt`.
Limits: matching digests do not establish descriptor-checked reads.

## Findings

M-F-1. Descriptor-checked evidence reads from main are absent after the merge. A symlink manifest and a directory alias can verify. The fast-tier evidence-verifier suite fails.
Conditional impact: merging this head would replace main's retained-evidence reader with a path-based reader, so a later consumer or signed publication check could accept evidence that main refuses.
Basis: EXECUTED, SOURCE.

M-F-2. The historical B023 lint failure is not reproduced on the current head.
Basis: EXECUTED.

## Stateful coverage

| Row | Status | Attempts | Notes |
| --- | --- | --- | --- |
| Polling or retry loops | INAPPLICABLE | none | Signed admission does not poll. Schedule repeats are outside the identity decision under review. |
| Saved positive evidence | EXERCISED | M-A-4 | Publication tests mutate retained verification files after a valid record and require refusal. |
| Identity, switch, or readiness decisions | EXERCISED | M-A-4, M-A-1 | Candidate identity is checked before startup. Architecture refusal retains identity. Evidence identity reads no longer use the descriptor contract. |
| CLI and recovery commands | EXERCISED | M-A-4 | Launcher argument and destination checks are covered by the harness. No generated recovery command is part of this change. |
| Repository conventions | EXERCISED | M-A-3, M-A-1 | Lint and evidence-verifier were run in the guarded worker. |

## Untried vectors

Real Cosign against a live Sigstore root was not run. Native x86-64 signed fixture execution was not run. Concurrent replacement between `lstat` and `read_bytes` was not raced; the maintained descriptor test and the symlink probe already establish the missing check.

## Faulty probes

None retracted.
