# Rust cutover migration guide

The Rust cutover ([#155](https://github.com/git-stunts/locks/issues/155)) replaces the installed Bash reference with the Rust implementation. The Rust implementation meets the [public input contract](contract.md); the Bash reference departs from it only where the [deliberate-difference register](contract.md#deliberate-differences-from-the-bash-reference) says so. A departure the cutover removes changes what the installed `git locks` does, so each one that breaks a caller is listed here with what to change before switching. The register in `docs/contract.md` stays the authoritative list of differences; the owner's ruling on each of them is tracked in [#285](https://github.com/git-stunts/locks/issues/285), and this guide gains an entry for each ruling that makes the cutover breaking.

## Breaking changes

### An empty `--parent` is a usage error

Register row D8 ([#211](https://github.com/git-stunts/locks/issues/211)).

| Invocation | Bash reference | After the cutover |
| --- | --- | --- |
| `claim` or `with` without `--parent` | No parent. | No parent. |
| `--parent <id>` with a valid name | Explicit parent. | Explicit parent. |
| `--parent ''` | No parent; exit 0 and a claim without `parent`. | Usage error naming `parent id ''`, exit 2, before the store is discovered, created or changed. |
| `--parent` as the last argument, with no value | Usage error, exit 2. | Usage error, exit 2. |

What to do: a script that passes `--parent "$PARENT"` with `PARENT` possibly empty must leave the option out when there is no parent, for example `${PARENT:+--parent "$PARENT"}` in Bash. `parent:` in a `batch` record is unaffected: an empty field there still means no parent, as for every other optional field.
