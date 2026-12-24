---
title: "git-locks: cooperative path reservations"
date: 2026-09-15
author: James Ross
description: "Advisory path locks for cooperative workers on one machine. Bash and Git, with JSON Lines output."
tags: [git, locking, bash, concurrency, jsonl]
draft: false
status: published
project: git-stunts/locks
version: 0.9.0
---
```
     ▄▄▄▄▄▄▄    ▄▄▄▄▄▄    ▄▄▄▄▄▄▄▄▄▄         ▄▄▄▄▄▄            ▄▄▄▄▄▄           ▄▄▄▄▄▄ ▄▄▄▄▄▄   ▄▄▄▄▄▄      ▄▄▄▄▄▄▄▄▄▄
  ▄██▀▀  ▀▀▀     ▓██▓  ▄░▄▀  ▓██▄  ▀▄░▄       ▒ ░▓          ▄██▀▀  ▀▀░▓▄     ▄██▀▀  ▀▀  ▓██▓     ▓██▓    ▄░▓░▀   ▓░█▓ 
 ░██▌            ▒█░▒        ▒██▓             ░█░▓         ░██▌      ▐░░▒   ░██▌        ▒█░▒    ▐▒█░▒   ▒░░▒          
▒██░  ▄▄▄▄▄▄▄▄▄  ▒ ░░        ▒██▓             ░ ░▓        ▒██░        ▒█░▒ ▒██░         ▒ ░░▄▄▄▀██ ▀     ▀▀░░▄▄▄▄     
▓█░░      ▓██▓   ▒██░        ▒██▒             ▒█░▓        ▓█░░        ▓██▒ ▓█░░         ▒██░   ▀▄███▄          ▀░██▄  
▓█░▒      ▒█░▓   ▒█░░        ▒██░             ▓██▓        ▓█░▒        ▓██░ ▓█░▒         ▒█░░     ▒█░░   ▒█░░     ▒█░░ 
 ▓▒▒▌     ███▓   ▓█░▒        ▓██▒             ▓██░      ▒  ▓▒▒▌      ▐░██   ▓▒▒▌        ▓█░▒     ▓█░▒   ▓█░▒    ▐██░▒ 
  ▀░▒▄▄  ▄███▓   ▓█░▓        ▓██▓             ▒██░▄▄▄▄▄░░   ▀░▒▄▄  ▄█░█▀     ▀░▒▄▄  ▄█  ▓█░▓     ▓█░▓   ▓█░▓   ▄███░▀ 
     ▀▀▀▀ ▀▀▀▀  ▀▀▀▀▀▀      ▀▀▀▀▀▀           ▀▀▀▀▀▀▀▀▀▀▀▀      ▀▀▀▀▀▀           ▀▀▀▀▀▀ ▀▀▀▀▀▀   ▀▀▀▀▀▀ ▀▀▀▀▀▀▀▀▀▀▀    
```

# git-locks

Reserve paths before parallel workers change them. A refusal identifies the holder, job, and reason for the existing reservation.

Bash and Git provide the store. No daemon is required. **Locks are advisory:** every worker must acquire a lock and obey its expiry.

## Install

Run `make doctor-dev` in a checkout for the [development prerequisites](docs/development.md#change-and-verify).

Requirements: **Bash 4.4+** (older Bash is refused at startup; see [Bash compatibility](docs/bash-compatibility.md)), **Git 2.39+** (every store read needs `symbolic-ref --no-recurse`; see [Git compatibility](docs/git-compatibility.md) for the tested releases and the supported `files` ref backend), and, for the terminal foreground handoff in `git locks with`, `ps` with `pgid` and `tpgid` support (Linux and macOS). Where the shell cannot execute `ps` (status 126 or 127), for example in a sandbox that forbids setuid binaries, `with` still runs and supervises its command, without handing it the terminal's foreground (see [Wrapper lifetime](docs/wrapper-lifetime.md#cancellation)).
Offline GC requires `ps` with process ID, group ID, and state fields so cancellation can verify helper exit. It checks this before changing the store.
On macOS, put a newer Bash on `PATH`; `/bin/bash` 3.2 is insufficient.

From a release or reviewed checkout:

```sh
make install                   # copies the script to ~/.local/bin
export PATH="$HOME/.local/bin:$PATH"
git locks version
```

Use `make install PREFIX=/your/prefix` for another location.
Installation copies a snapshot. Repeat the command to upgrade. The previous executable stays available until the new copy is ready.

### Verify a download

For releases that include signed checksums, download `git-locks`, `git-locks.schema.json`, `release-manifest.json`, `SHA256SUMS`, and `SHA256SUMS.sigstore.json` into one directory. Install [Cosign](https://docs.sigstore.dev/cosign/system_config/installation/) and Python 3, then save this block as `verify-git-locks.sh` in that directory.

For a set that includes Rust candidates, download the candidate binaries alongside the Bash files. The candidate names use `x86_64-unknown-linux-gnu` for Linux x86-64 and `aarch64-apple-darwin` for Apple silicon. The same verification command checks the whole set. The Bash script remains the default and fallback.

<!-- begin release verification -->
```sh
set -eu
expected_workflow=${1:?Provide the trusted release workflow identity}
cosign verify-blob --bundle SHA256SUMS.sigstore.json \
  --certificate-identity "$expected_workflow" \
  --certificate-oidc-issuer 'https://token.actions.githubusercontent.com' \
  SHA256SUMS
python3 - <<'PYVERIFY'
import hashlib
import json
from pathlib import Path
import re

def checksum(name, data):
    return f"{hashlib.sha256(data).hexdigest()}  {name}\n".encode()

manifest_name = "release-manifest.json"
sums = Path("SHA256SUMS").read_bytes()
manifest_bytes = Path(manifest_name).read_bytes()
if sums.splitlines(keepends=True).count(checksum(manifest_name, manifest_bytes)) != 1:
    raise SystemExit("release manifest checksum mismatch")

manifest = json.loads(manifest_bytes)
program = Path("git-locks").read_bytes()
versions = re.findall(rb"^VERSION='([^'\n]+)'$", program, re.MULTILINE)
sources = re.findall(rb"^# git-locks-release-source: ([0-9a-f]+)$", program, re.MULTILINE)
source = manifest.get("source_commit", "")
if not re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", source) or sources != [source.encode()]:
    raise SystemExit("release source commit mismatch")
if versions != [manifest.get("version", "").encode()]:
    raise SystemExit("release version mismatch")
if (manifest.get("format"), manifest.get("bash_floor"), manifest.get("build_command")) != (
    "git-locks-release/1", "4.4", "make build"
):
    raise SystemExit("unsupported release manifest")

targets = ("x86_64-unknown-linux-gnu", "aarch64-apple-darwin")
entries = manifest.get("rust_candidates", [])
if not isinstance(entries, list) or ("rust_candidates" in manifest and not entries):
    raise SystemExit("invalid Rust candidate inventory")
payloads = {"git-locks": program, "git-locks.schema.json": Path("git-locks.schema.json").read_bytes(),
            manifest_name: manifest_bytes}
fields = {"filename", "target", "source_commit", "rustc_version", "cargo_lock_sha256", "build_command"}
for entry in entries:
    if not isinstance(entry, dict) or entry.keys() != fields or not all(isinstance(item, str) for item in entry.values()):
        raise SystemExit("invalid Rust candidate manifest entry")
    target = entry["target"]
    if target not in targets:
        raise SystemExit(f"unsupported Rust candidate platform: {target}")
    name = f"git-locks-preview-{target}"
    if entry["filename"] != name:
        raise SystemExit(f"unsupported Rust candidate filename: {entry['filename']} for {target}")
    if (name in payloads or entry["source_commit"] != source
            or not re.fullmatch(r"rustc [^\r\n]+", entry["rustc_version"])
            or not re.fullmatch(r"[0-9a-f]{64}", entry["cargo_lock_sha256"])
            or entry["build_command"] != f"cargo build --release --locked --bin git-locks-preview --target {target}"):
        raise SystemExit(f"invalid Rust candidate manifest entry for {target}")
    payloads[name] = Path(name).read_bytes()

if sums != b"".join(checksum(name, data) for name, data in payloads.items()):
    raise SystemExit("release checksum mismatch")
print(f"Verified git-locks v{manifest['version']} from {source}")
PYVERIFY
```
<!-- end release verification -->

Run it with the project's pinned production workflow identity. Take this identity from these instructions or another trusted source, never from a downloaded artifact.

```sh
sh verify-git-locks.sh 'https://github.com/git-stunts/locks/.github/workflows/ci.yml@refs/heads/main'
```

## Quick start

Run this example from your project's root:

```sh
git locks with --job "report-$$" --holder "${USER:-worker}" \
  --note 'update the report' --ttl 60 --wait 10 report.md -- \
  sh -c 'printf "%s\n" "Ready" > report.md'

git locks list
git locks doctor
```

`with` acquires the paths, starts the command, and attempts release after it exits.
Bash option restoration preserves the application’s exported `caller_shellopts` and `W_CALLER_SHELLOPTS` values.
A trailing `/` reserves a directory prefix.
`--wait 10` waits up to ten seconds for the locks.
Without `--wait`, a conflict returns immediately.

`git locks list --no-init` reads the same selected store as acquisition without
creating it. An absent store produces a `store-missing` event on stderr and exits
1. An existing empty store exits 0 with no lease lines. Invalid or inaccessible
stores exit 2.

`with` can acquire several semaphores and the path holds in one operation.
Use `--sem NAME` for one slot, or `--sem 'NAME*COUNT'` for a count from one
through 4,294,967,295. Supply each name once. Capacity refusal publishes no
reservations and leaves the command unstarted.
The wrapper reports command lookup failures and missing script interpreters on stderr.
[Launcher diagnostics](docs/wrapper-lifetime.md#cancellation)

Weighted slots use the `git-locks-slot/2` record format. Upgrade every client that accesses a shared store before using weighted slots, and wait for every `git locks with` started by a 0.8.0 client to exit, or stop it. A client that reads only the old one-slot format, such as 0.8.0, rejects a weighted record instead of counting it as one slot. While the record remains, that client refuses the whole store, not only the weighted semaphore: `doctor` exits 1 with a `sem-record` finding, and every other command that reads the store exits 2 with `store-read`. A 0.8.0 `with` that was already running when the record appeared, and exits while it remains, exits 125 even when its command succeeded, and its reservations stay held until they expire or are released with `git locks release --job JOB` and `git locks sem release NAME --job JOB`. A 0.8.0 client also keeps only the last `--sem`, so run invocations with repeated `--sem` only through 0.9.0 or later. [Decision record](docs/decisions/weighted-semaphore-admission.md) Clients 0.1.x and 0.2.x do not read the current store format at all and grant conflicting claims; never run them against it.

**TTL is the reservation lifetime, in seconds.** `with` does not renew automatically or stop the command at expiry.
Keep work that holds semaphore slots within its TTL. Path reservations can use
[acquisition-guarded renewal](docs/time.md#renewal).
`check` only reports state; it does not grant a lock.

Workers must use the same store and path names.
Linked worktrees share the default store, separate from project refs.
For different repositories to share a resource, select the same explicit [store](docs/store-initialization.md).

## When to use

- Cooperative agents, scripts, and build workers on one machine.
- Several paths that must be acquired together, or directory prefixes.
- Visible ownership and refusal reasons, with JSON Lines output for tools.
- A shared concurrency limit through a [semaphore](docs/usage.md#semaphores).

## When not to use

| Need | Use instead |
| --- | --- |
| One simple local command lock | [util-linux `flock`](https://man7.org/linux/man-pages/man1/flock.1.html), where available. |
| Coordination across machines | A service such as [etcd](https://etcd.io/docs/v3.6/dev-guide/api_concurrency_reference_v3/). The protected resource must reject writes from expired owners when required. |
| Protection against workers that ignore locks | OS permissions or a sandbox. git-locks cannot prevent their writes. |
| Enforced CPU, memory, or disk limits | OS/container limits and filesystem quotas. For example, [Docker CPU and memory limits](https://docs.docker.com/engine/containers/resource_constraints/). Semaphores only count admissions. |

All writers contend on one Git ref. Store scans grow with stored state.
Measure your workload before use at high volume.
Tests cover specified cases; they do not prove correctness for every possible execution.

## Limits

No ordinary command runs Git garbage collection, so superseded state accumulates as unreachable objects until you maintain it. To maintain a dedicated store, stop every client, including `with` wrappers, and run `git locks gc --offline`: it refuses self mode, a store with refs outside `refs/locks/`, a linked object directory or configured alternates, lock files, an unreadable or unhealthy store and too little free space before any write, then reclaims everything the current state does not reach and checks that the packed count equals the number of objects reachable from the published root and that no loose objects, unreachable objects or garbage files remain. If a reflog, kept pack or local GC setting preserves extra objects, the command reports a store-write error and exits 2. The Bash implementation requires a writable temporary directory for object counting (`TMPDIR`, or `/tmp` by default). Run maintenance when `git locks store --objects` reports more unreachable objects or KiB than you accept; nothing needs migrating first, and a store you never maintain behaves as before ([maintenance](docs/usage.md#maintenance)). Run any other pruning maintenance, which is `git gc` with any prune horizon including the two-week default, `git prune`, `git repack -a -d`, or any `git maintenance run`, only after every client, including `with` wrappers, has stopped. A pruning `gc` beside running clients is unsupported: Git documents that a concurrent `gc` can delete an object another process is about to reference, which here could leave a published state naming a missing object, so the store refuses to open (exit 2, `store-read`) until it is restored from a backup or retired offline ([offline recovery](docs/state-integrity.md#offline-recovery)). Beside running clients, use only a non-deleting repack, such as `git --git-dir=<store> repack -A -d`, which packs live objects but frees little, because it keeps every unreachable object. Your own Git configuration applies to commands you run against the store, so check that its aliases and `gc.*`, `repack.*` and `maintenance.*` keys do not make them prune. In `self` mode the store is your project's own Git directory: ordinary commands such as `git commit` start automatic maintenance, and scheduled maintenance can run too, which with Git's default settings can delete unreachable objects older than the project's `gc.pruneExpire`; that breaks this rule while clients run. Use a dedicated store unless the project's automatic and scheduled maintenance cannot prune and nobody runs pruning commands in the project while clients run. Clients older than 0.3.0 do not refuse a current store; they grant conflicting claims, so never run them against it. Publication is atomic if a process crashes, though a writer killed mid-publication, or a `gc` killed while packing refs, can leave `refs/locks/state.lock`, which blocks writes until you confirm that process has stopped and remove it: with every client stopped, `git locks recover --offline --backup <dir>` backs up the store and removes it, along with the other damage that grants nothing. The store sets no fsync options (setting `core.fsync` in the store narrows the window but does not close it), so a power loss or operating-system crash can roll back recent reservations or leave a store that refuses to open; a job that resumes after the reboot can still believe it holds a reservation the rolled-back store no longer contains. The [storage lifecycle decision](docs/decisions/storage-lifecycle.md) states the full contract.

If Git garbage collection fails, the CLI reports the Git exit status and up to 1,024 bytes of its diagnostic output. A longer diagnostic ends with `[truncated]`.

## How it works

```mermaid
flowchart LR
    W["Workers"] -->|"read and conditionally update"| R["refs/locks/state"]
    R --> T["Immutable Git tree"]
    T --> B["Lock records"]
```

One ref selects the complete lock state.
See the [Git object layout and two-worker example](docs/state-protocol.md) for the publication rules.

## Repository publication guard

Rust callers can use [PublicationGuard](docs/development.md#repository-publication-guard) for cooperative Git ref publication. See [prepare a release candidate](docs/development.md#prepare-a-publicationguard-release-candidate) and [verify and use the guard source package](docs/development.md#verify-and-use-the-guard-source-package). The installed lease-based CLI has its own coordination contract.

## Documentation

- [Roadmap and executable task plans](ROADMAP.md)

- [Commands, release guards, paths, output, and examples](docs/usage.md)
- [Public input contract: names, arguments, diagnostics, and version policy](docs/contract.md)
- The released Bash CLI supports `with --existing-store <path>`. It keeps a replaced store's updates out of the replacement on Linux only; on macOS that protection is partial and untested. The preview rejects this option. See [store move restrictions](docs/usage.md).
- [Rust preview build and parity tests](docs/development.md#rust-preview-binary) and [local parity evidence directories](docs/testing.md#linux-cli-parity)
- [Rust cutover migration guide: what changes when the Rust implementation replaces the Bash reference](docs/rust-cutover-migration.md)
- [Wrapper lifetime and failure handling](docs/wrapper-lifetime.md)
- [Store setup](docs/store-initialization.md), [trust](docs/store-trust.md), [offline maintenance](docs/usage.md#maintenance), and [recovery](docs/state-integrity.md)
- [State protocol and offline upgrade](docs/state-protocol.md)
- [Git-backed design options: libraries, indexing, notifications, and fencing](docs/design-options.md)
- [Development and releases](docs/development.md), [test isolation](docs/testing.md), and [changelog](CHANGELOG.md)
- [Contributing and merge review](CONTRIBUTING.md#merge-review)

## License

[Apache 2.0](LICENSE). See [NOTICE](NOTICE).
