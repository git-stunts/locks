# Rust cutover migration guide

The Rust cutover ([#155](https://github.com/git-stunts/locks/issues/155)) replaces the installed Bash implementation of `git locks`. This guide covers D1, D4, D6, D8, X43, and X46 in the [deliberate-difference register](contract.md#deliberate-differences-from-the-bash-reference). It does not yet cover D3, D5, D7, or D9. See the register for those differences and [#285](https://github.com/git-stunts/locks/issues/285) for their cutover disposition.

## Breaking changes

### Argument errors use the `error` event (D1)

For a recognized command, Rust emits argument errors as one line on stderr with `event: "error"`, `reason: "usage"`, and a `detail` that names the argument. Argument errors still exit 2. A missing or unknown top-level command still emits the whole `usage` object on stderr and exits 2.

If your script reads error JSON, accept both forms. On the Bash fallback, a recognized command can still emit the whole `usage` object, which has no `reason`. The Bash fallback retains that behavior for as long as it is supported. Rust-only callers can expect the one-line `error` form once a command is recognized.

### `check` interprets `--` as an option delimiter (D4)

In Rust, `check -h` and `check --help` print help on stdout and exit 0. Other option-looking operands before `--` cause a usage error. After `--`, Rust takes the operands as paths and excludes the delimiter from the results. When Bash reaches the `check` operand parser, it takes every operand as a path, including `--` itself. The fallback keeps that behavior for as long as it is supported.

For a path called `-report`, use `git locks check -- -report` when you have selected Rust. When the same invocation must work with the Bash fallback, use a relative path such as `git locks check ./-report` so neither parser needs a delimiter.

### An option value of `-h` or `--help` remains a value (D6)

For example, `claim --note -h` gives the reservation a note of `-h` when the other required arguments are present. The Bash fallback scans for help before parsing option values. It prints help, exits 0, and claims nothing in this example. The fallback retains that behavior for as long as it is supported.

Pass help as an explicit option when you mean to show help. When you need to pass `-h` or `--help` as a literal value, select the Rust implementation. Callers that continue to use the Bash fallback need to avoid these exact values before the delimiter.

### Bash builtins and exported functions need an explicit shell (X43)

An invocation such as `git locks with --job build --holder ci build/ -- :`
uses a Bash builtin on the fallback. Rust resolves `:` as an executable
name and exits 127 if none exists. To run a Bash builtin explicitly, use
`git locks with --job build --holder ci build/ -- bash -c ':'`. Start the
shell explicitly for an exported Bash function as well. The function must be
available in that Bash process. See the [command contract](contract.md#commands-supplied-to-with).

### An empty `--parent` is a usage error

Register row D8 ([#211](https://github.com/git-stunts/locks/issues/211)).

| Invocation | Bash reference | After the cutover |
| --- | --- | --- |
| `claim` or `with` without `--parent` | No parent. | No parent. |
| `--parent <id>` with a valid name | Explicit parent. | Explicit parent. |
| `--parent ''` | Continues without a parent. A successful `claim` exits 0, and `with` reports the wrapped command's status after successful acquisition and cleanup. | Usage error naming `parent id ''`, exit 2, before the store is discovered, created or changed. |
| `--parent` as the last argument, with no value | Usage error, exit 2. | Usage error, exit 2. |

What to do: a script that passes `--parent "$PARENT"` with `PARENT` possibly empty must leave the option out when there is no parent, for example `${PARENT:+--parent "$PARENT"}` in Bash. `parent:` in a `batch` record is unaffected: an empty field there still means no parent, as for every other optional field.

At cutover, the installed CLI removes the empty-value exception. The Bash fallback still treats `--parent ''` as no parent for its supported lifetime. The register retains D8 while that fallback is supported.

An explicitly empty job, parent, or semaphore name uses the same grammar diagnostic. The reported role is `job id ''`, `parent id ''`, or `semaphore name ''`. A missing `--parent` value instead reports `--parent needs a value`.

### Wrapper launch when ps is unavailable or fails (X46)

Rust's `with` checks the terminal and process groups directly. A missing or
unexecutable `ps` no longer keeps an eligible foreground command in the
background. If `ps` would return another error, Bash would refuse launch with
exit 125. After cutover, the command can run if the operating system permits
the launch, and its normal status is reported. Use an explicit launch check
if your script relied on a failing `ps` to prevent the command from running.
See the [terminal ownership contract](contract.md#terminal-ownership-when-ps-is-unavailable).
