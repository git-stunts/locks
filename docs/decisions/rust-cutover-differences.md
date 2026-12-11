# Rust cutover differences

Recorded December 7, 2026, under the owner's delegation to resolve the
cutover decisions. The audit baseline is `1da82d293641d33938d8beeaaa19b96388d2c9da`.
The [decision inventory](https://github.com/git-stunts/locks/issues/285#issuecomment-7428165090),
[public contract](../contract.md#deliberate-differences-from-the-bash-reference)
and [cutover task](https://github.com/git-stunts/locks/issues/155) provide the
original cases and acceptance criteria.

An accepted difference still needs a contract entry and a witness. The
table records the policy choice and names missing evidence separately.
Observations from a Linux worker apply to the Linux matrix. The exact
candidate verdict and native macOS cases belong to [#153](https://github.com/git-stunts/locks/issues/153).

## Existing register and verified repairs

| Inventory | Disposition |
| --- | --- |
| X1–X7 and X34 | Retain existing D1 and D3–D9 with their current register lifetimes. D8 applies only during the transition. The permanent rows describe the supported fallback for as long as it exists. |
| X8–X14 | Resolved. Keep the merged argument-order, empty-path, multi-path, process-count, name, foreground and option checks. |
| X15–X19 | Keep the repairs in #304, #309, #312, #239 and #298. The invalid legacy name, sweep cascade and maintenance paths have guarded evidence. |
| X27 and X32 | Resolved by #348 and #367. The preview reports one parse trace per record and preserves the agreed per-job sweep publication behavior. |
| X35 and X38 | Resolved by #298. Git GC startup failure reports `store-write` with CLI exit 2. The two implementations use one offline GC publication attempt. |
| X40–X41 and X51 | Treat launch status and directory/permission text, and the injected structured launch failure, as aligned once [#324](https://github.com/git-stunts/locks/pull/324) lands with its exact witnesses. Real failure before `exec` has a separate defect, #289. |
| Diagnostic addendum | #311 aligned explicitly empty Rust identifiers with the shared grammar. The Bash absent-parent exception remains D8. |

## Accepted behavior

| Inventory | Decision and evidence still needed |
| --- | --- |
| X20 | Permit offline maintenance on a healthy selected store whose directory name ends in `.lock`. The paired maintenance fixture distinguishes that name from a real state ref lock, which Rust refuses and retains. [Contract entry](../contract.md#offline-maintenance-of-a-store-whose-name-ends-in-lock). |
| X21–X23 | Allow wording and first-detected violation to differ on invalid input when the normative event, reason, status and state effect agree. The detail must still identify the relevant argument, violation or operation. Pin representative absolute path, invalid-root and absent-store cases before closure. |
| X24–X25 | Permit ordering differences among findings within a phase and among duplicate refusals. Each underlying item still needs a matching witness. The focused mixed-claim fixture in #391 pins directly held paths and covering-prefix cases separately from duplicate ordering. |
| X26 and hook diagnostics | Keep both implementations failing closed on undecodable records. Accept that Rust suppresses the secondary cycle that requires traversal through an undecodable record. On successful hook configuration lookup, Rust derives its structured path from stdout and leaves stderr outside the path. Pair both behaviors in #268. |
| X28–X29, X54 | Preserve the documented test-hook and internal implementation differences. A hook's changed ordering must preserve the modeled safety property. Any observable difference in authority, output or exit status needs its own row. |
| X30–X31 | Permit fewer unreachable objects for a refused command and different spacing between publication retries. Keep the same authority on refusal, the agreed attempt count and the final transaction outcome. |
| X36–X37, X39 | Preserve cancellation checkpoints that stop the whole Git GC group and an uncertain result when migration loses contact with a transaction. The operator must be able to distinguish cancellation, definite failure and possible publication. Retain the paired recovery witness and pin the cancellation and uncertain-result boundaries. |
| X42 | Accept changes to launcher wording where the guarded comparison agrees on the exit status and release outcome. Keep [#306](https://github.com/git-stunts/locks/issues/306) for the Bash fallback diagnostic format. Its separate acceptance still requires the intended Bash prefix and real execution semantics. |
| X43 | The Rust supervisor runs an executable with its supplied arguments. The paired wrapper fixture covers a shell builtin, an imported function and the same function started through explicit Bash. [Migration note](../rust-cutover-migration.md#bash-builtins-and-exported-functions-need-an-explicit-shell-x43). |
| X44–X45 | Keep the bounded grace after an EPERM liveness check and stop propagation when there is no controlling terminal. Run the EPERM branch witness in #276. Rust's existing stop/resume check pins its side of X45. |
| X46 | Accept the two Bash fallback cases when `ps` errors or cannot run. Rust checks process groups directly and keeps its normal launch and handoff rules. The [Linux matrix PR](https://github.com/git-stunts/locks/pull/324) carries the contract, migration note and separate guarded launch and foreground witnesses. |
| X47–X48 | Accept one `fg` for the background-then-foreground path and conditional terminal restoration. Keep the command's input gate and foreground identity assertions. The #288 native observations and restoration tests provide the baseline. |
| X50 | Preserve the caller's environment through the Rust executable launch. Pin the exported monitor option in the child as well as terminal ownership. Bash's inherited `nounset` and `pipefail` remain the separate #259 fallback issue. |
| X52 | Preserve the narrow pre-exec Ctrl-Z behavior. A signal during the handoff must not strand launch before `exec`. The dedicated preview test pins that interval. |
| Recovery addendum | Accept refusal wording and ordering, test-hook timing, and distinct new opaque generation values. Both implementations must agree on stable refusal fields and resulting authority, and both must replace the old generation when required. [#329 recovery evidence](https://github.com/git-stunts/locks/actions/runs/47506351138/artifacts/15927360839) records 79 cases per implementation and 24 paired comparisons. |

## Landed repairs and remaining evidence

- **X33.** The Rust initializer removes its private preparation after interruption.
  The [concurrent initialization test](../../crates/git-locks-core/tests/preview_store.rs)
  interrupts it after a competing claim publishes and verifies that the winner’s
  store survives. [#393](https://github.com/git-stunts/locks/issues/393)
- **X49.** The Rust supervisor sends SIGSTOP to the command group before
  stopping the wrapper. The [wrapper contract](../wrapper-lifetime.md) records
  the guarded Linux coverage. [#276](https://github.com/git-stunts/locks/issues/276)
- **X53.** Test stop and resume without caller job control in the native
  parity work. The prior report did not compare Bash or prove the failure
  natively. If a paired witness establishes a stranded command or
  reservation, scope a repair and add it as a cutover prerequisite.
  [#153](https://github.com/git-stunts/locks/issues/153) · [#288](https://github.com/git-stunts/locks/pull/288)

[#285](https://github.com/git-stunts/locks/issues/285) stays open until the
contract entries and witnesses are in place and the remaining terminal
evidence has been classified. The installation has its own verified-artifact
and rollback criteria in #155.
