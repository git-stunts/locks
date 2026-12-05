# Rust cutover migration guide

The Rust cutover ([#155](https://github.com/git-stunts/locks/issues/155)) replaces the installed Bash implementation of `git locks`. This guide covers D1, D4, D6, and D8 in the [deliberate-difference register](contract.md#deliberate-differences-from-the-bash-reference). It does not yet cover D3, D5, D7, or D9. See the register for those differences and [#285](https://github.com/git-stunts/locks/issues/285) for their cutover disposition.

## Breaking changes

### Argument errors use the `error` event (D1)

Rust emits one line on stderr with `event: "error"`, `reason: "usage"`, and a `detail` that names the argument. Argument errors still exit 2. Existing explicit help remains a separate operation.

If your script reads error JSON, accept the one-line `error` event and `usage` reason. While you support the Bash fallback, also accept its whole `usage` object, which has no `reason`. The Bash fallback retains this behavior for as long as it is supported. Remove the legacy branch from your caller after you stop using that fallback.

### `check` interprets `--` as an option delimiter (D4)

Rust rejects an option-looking operand before `--` with a usage error. After `--`, it accepts the operands as paths and excludes the delimiter from the results. The Bash fallback continues to treat every operand as a path, including `--` itself. That behavior remains for the life of the fallback.

For a path called `-report`, use `git locks check -- -report` when you have selected Rust. When the same invocation must work with the Bash fallback, use a relative path such as `git locks check ./-report` so neither parser needs a delimiter.

### An option value of `-h` or `--help` remains a value (D6)

For example, `claim --note -h` gives the reservation a note of `-h` when the other required arguments are present. The Bash fallback scans for help before parsing option values. It prints help, exits 0, and claims nothing in this example. The fallback retains that behavior for as long as it is supported.

Pass help as an explicit option when you mean to show help. When you need to pass `-h` or `--help` as a literal value, select the Rust implementation. Callers that continue to use the Bash fallback need to avoid these exact values before the delimiter.

### An empty `--parent` is a usage error

Register row D8 ([#211](https://github.com/git-stunts/locks/issues/211)).

| Invocation | Bash reference | After the cutover |
| --- | --- | --- |
| `claim` or `with` without `--parent` | No parent. | No parent. |
| `--parent <id>` with a valid name | Explicit parent. | Explicit parent. |
| `--parent ''` | No parent; exit 0 and a claim without `parent`. | Usage error naming `parent id ''`, exit 2, before the store is discovered, created or changed. |
| `--parent` as the last argument, with no value | Usage error, exit 2. | Usage error, exit 2. |

What to do: a script that passes `--parent "$PARENT"` with `PARENT` possibly empty must leave the option out when there is no parent, for example `${PARENT:+--parent "$PARENT"}` in Bash. `parent:` in a `batch` record is unaffected: an empty field there still means no parent, as for every other optional field.

At cutover, the installed CLI removes the empty-value exception. The Bash fallback still treats `--parent ''` as no parent for its supported lifetime. The register retains D8 while that fallback is supported.

An explicitly empty job, parent, or semaphore name uses the same grammar diagnostic. The reported role is `job id ''`, `parent id ''`, or `semaphore name ''`. A missing `--parent` value instead reports `--parent needs a value`.
