# Git compatibility evidence

The minimum Git CLI is **2.39.0**. Git 2.38.5, the newest release below it, fails the contract suite, so the floor is tight rather than merely sufficient. The supported ref backend is `files`, with loose and packed refs. The `reftable` backend is unsupported: it is untested, and no release at or near the floor has it.

The deciding operation is `symbolic-ref --quiet --no-recurse`. `lib/050-the-snapshot.sh` runs it on every snapshot to refuse a symbolic `refs/locks/state` without following it. Git 2.39.0 added `--no-recurse`. Earlier releases reject the option with exit 129, so every command that reads the store fails with ``cannot inspect state root: error: unknown option `no-recurse'`` and exit 2. The previously advertised floor, Git 2.31, has never run git-locks.

## How the evidence is produced

The `git-compatibility` CI job runs one matrix entry per release:

```sh
python3 scripts/git-compatibility.py fetch --release 2.39.0
python3 scripts/docker-run.py python3 scripts/git-compatibility.py test --release 2.39.0
```

`fetch` downloads `git-<release>.tar.xz` from `https://www.kernel.org/pub/software/scm/git/`, refuses more bytes than the pinned size, and requires the pinned SHA-256. The pins below match kernel.org's `sha256sums.asc`. Archives are kept untracked in `git-compat-input/` so the Docker source copier includes them.

`test` runs only inside the guarded worker: no network, two CPUs, 2 GiB of memory, 512 MiB temporary storage, and a 30-minute process deadline. It extracts the archive with member, byte, path and link limits, then builds and installs Git with `NO_PERL NO_PYTHON NO_TCLTK NO_GETTEXT NO_CURL NO_EXPAT NO_OPENSSL` under a temporary prefix. It requires the installed binary to report the pinned version. It then runs two checks.

1. `test/git-compatibility.py` invokes every command family below with the exact options `lib/` passes, under the environment `store_git` applies, against fresh fixtures. It judges each family by exit status and output, not by version strings. It then drives the CLI through five scenarios: a files-backend store; a packed root ref; a symbolic `refs/locks/state`, which must be refused with exit 2 and leave the store unchanged; literal paths containing `*`, `?` and brackets; and a SHA-256 subject repository beside the SHA-1 store that `init --object-format=sha1` creates. Each release declares the families it must reject. Any other outcome fails the job. The JSON receipt is `git-<release>.json` in the job's artifact.
2. For the floor and the release below it, the job runs every recipe line of `make test-container`, the full CLI contract suite, with the built Git first on `PATH`. A shim counts invocations of the built binary, so a run that never reached it fails. On the floor, every line must pass. Below the floor, at least one line must fail. The per-line outcomes are in `git-<release>-suite.txt`.

The tests set no wall-clock deadlines; the CI job's timeout bounds a hang. `test/git-floor-docs.py` in `lint-and-test` keeps this document, `README.md` and the floor pinned in `scripts/git-compatibility.py` in agreement.

## Releases tested

| Release | Role | Source archive | SHA-256 | Bytes | Families rejected | Scenarios | Contract suite |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 2.39.0 | Minimum | `git-2.39.0.tar.xz` | `ba199b13fb5a99ca3dec917b0bd736bc0eb5a9df87737d435eddfdf10d69265b` | 7157548 | none | 5 of 5 pass | every line passes |
| 2.38.5 | Newest release below the minimum | `git-2.38.5.tar.xz` | `f1b3d39684545a1954a3ab6e11972405c8eb2cf16ae069e96d0502d97843aea5` | 7098548 | `symbolic-ref` | 0 of 5 pass | fails |
| 2.31.0 | Previously advertised floor | `git-2.31.0.tar.xz` | `e8f162cbdb3283e13cd7388d864ed23485f1b046a19e969f12ed2685fb789a40` | 6414252 | `symbolic-ref`, store environment | 0 of 5 pass | not run |

2.38.5 is the last maintenance release of the series immediately below 2.39. Git maintenance releases carry fixes, not new options, so a rejection there covers the whole 2.38 series. Every release from 2.32 through 2.38 is below 2.39.0 and lacks `--no-recurse`; only 2.31.0 and 2.38.5 were executed.

Each row is asserted by the CI job, which fails if a release rejects a different set of families, passes a scenario below the floor, or produces a different suite outcome. CI runs are listed under [Runs](#runs).

## Operation inventory

The 12 command families are those in the complete production command inventory of [`docs/native-library-audit.md`](native-library-audit.md). Store plumbing runs through `store_git`, which removes inherited `GIT_*` variables (except `GIT_LOCKS_*`) and exports `GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_NO_REPLACE_OBJECTS=1 GIT_NO_LAZY_FETCH=1 GIT_ALLOW_PROTOCOL= GIT_TERMINAL_PROMPT=0`. Its `g` wrapper adds `-c core.hooksPath=/dev/null -c core.fsmonitor=false --git-dir=<store>`; `init` passes the two `-c` options without `--git-dir`, and the doctor's two reads pass `--git-dir=<store>` alone.

| Family | Exact options git-locks passes | Source | Contract checked | Oldest tested release that accepts it |
| --- | --- | --- | --- | --- |
| `rev-parse` | `rev-parse --path-format=absolute --git-common-dir` (subject discovery); `rev-parse --is-bare-repository` (store validation); `rev-parse --path-format=absolute --git-path hooks` (doctor) | `lib/040-the-store.sh`, `lib/175-doctor.sh` | Absolute common directory from a nested directory; `true` for a bare store; absolute hook path | 2.31.0 |
| `config` | `config --get locks.store` (store selector); `config --path --get core.hooksPath` (doctor) | `lib/040-the-store.sh`, `lib/175-doctor.sh` | Value with exit 0; exit 1 and no output when unset; `~` expanded | 2.31.0 |
| `init` | `init -q --bare --object-format=sha1 --template= <store>` with `-c core.hooksPath=/dev/null -c core.fsmonitor=false` | `lib/040-the-store.sh` | Bare SHA-1 repository, no template files | 2.31.0 |
| `for-each-ref` | `for-each-ref --format='%(refname) %(objectname) %(symref)' refs/locks/` | `lib/050-the-snapshot.sh` | Direct and symbolic refs listed with their targets | 2.31.0 |
| `symbolic-ref` | `symbolic-ref --quiet --no-recurse refs/locks/state` | `lib/050-the-snapshot.sh` | Exit 1 and no output for a direct ref; exit 0 and the immediate target for a dangling or chained symbolic ref | **2.39.0** |
| `cat-file` | `cat-file -t <oid>`; `cat-file --batch` | `lib/050-the-snapshot.sh` | Object kind; exact batch framing, including `missing` | 2.31.0 |
| `hash-object` | `hash-object --stdin` (one path hash); `hash-object --no-filters --stdin-paths` with `-C <dir>` (batched path hashes); `hash-object -w --stdin` (record write) | `lib/030-time-refs-records.sh`, `lib/035-path-hashes.sh`, `lib/050-the-snapshot.sh` | Git blob IDs equal to SHA-1 of the raw bytes, with no filter or line-ending conversion; written object present | 2.31.0 |
| `ls-tree` | `ls-tree -r <root>` | `lib/050-the-snapshot.sh` | Raw mode, type, ID and name | 2.31.0 |
| `read-tree` | `read-tree <root>`; `read-tree --empty` (private `GIT_INDEX_FILE`) | `lib/045-state-tree.sh` | Exit 0 for both bases | 2.31.0 |
| `update-index` | `update-index --index-info` | `lib/045-state-tree.sh` | Upsert of a path with glob characters and a delete | 2.31.0 |
| `write-tree` | `write-tree` | `lib/045-state-tree.sh` | Edited root and the empty tree | 2.31.0 |
| `update-ref` | `update-ref --no-deref --stdin` with `-c core.filesRefLockTimeout=0` and `-c core.packedRefsTimeout=0`, fed `start`, `create` or `update`, `prepare`, `commit`; migration adds conditional `delete` lines | `lib/060-the-transition-plan.sh`, `lib/185-migrate.sh` | Create; compare-and-swap; stale swap refused with the ref unchanged; swap of a packed root; create plus conditional delete | 2.31.0 |
| Store environment | `GIT_CONFIG_GLOBAL=/dev/null` | `lib/040-the-store.sh` | A `~/.gitconfig` value does not reach store plumbing | 2.38.5 |

The store environment row is not a command family. Git 2.31 ignores `GIT_CONFIG_GLOBAL`, so a caller's global configuration would reach store plumbing there.

## Ref backends and object formats

| Configuration | Status | Evidence |
| --- | --- | --- |
| `files` backend, loose refs | Supported | Every scenario, and the contract suite, on 2.39.0 |
| `files` backend, packed `refs/locks/state` | Supported | `packed root ref` scenario and the `update-ref` packed swap on 2.39.0 |
| Symbolic `refs/locks/state` | Refused with exit 2, store unchanged | `symbolic root refused` scenario on 2.39.0 |
| SHA-1 store | Supported | Every store git-locks creates; `init --object-format=sha1` |
| SHA-256 subject repository beside the SHA-1 store | Supported | `sha256 subject with sha1 store` scenario on 2.39.0 |
| SHA-256 store selected explicitly | Supported, already covered by `test/store-environment.py` and `test/state-coherence.py` | Contract suite on 2.39.0 |
| `reftable` backend | Unsupported (untested) | Git added `reftable` in 2.45.0, after the floor. A store git-locks creates always uses `files`, because `store_git` hides `GIT_DEFAULT_REF_FORMAT` and global `init.defaultRefFormat`. An existing `reftable` repository selected with `GIT_LOCKS_STORE` or `locks.store` is not refused; behaviour there is unknown. |

## Limits

- The binaries are Linux builds from upstream source in the Debian-based worker. They say nothing about Apple Git, Git for Windows, or vendor-patched distribution packages.
- Only 2.31.0, 2.38.5 and 2.39.0 were executed. Releases between them are covered by the release-notes record and the rejection of the newest 2.38 release, not by execution.
- Synthetic stores do not establish behaviour on stores written by every historical git-locks release.
- `GIT_NO_LAZY_FETCH` is newer than 2.39.0, which ignores it. Lazy fetching matters only when the store is a partial clone, which only `GIT_LOCKS_STORE=self` in a partial-clone subject can produce. There `GIT_ALLOW_PROTOCOL=` still forbids every transport, so a missing object fails instead of being fetched. This path was not executed.
- The CLI does not check the Git version at runtime. Below 2.39.0 it fails closed with `cannot inspect state root` rather than a message naming the minimum.

## Runs

| Commit | Run | Result |
| --- | --- | --- |
| Pending | The first run of the `git-compatibility` job on pull request #194 | Pending |
