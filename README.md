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

Requirements: **Bash 4+**, **Git 2.31+**, and `ps` with `pgid` and `tpgid` support (Linux and macOS).
On macOS, put a newer Bash on `PATH`; `/bin/bash` 3.2 is insufficient.

From a release or reviewed checkout:

```sh
make install                   # copies the script to ~/.local/bin
export PATH="$HOME/.local/bin:$PATH"
git locks version
```

Use `make install PREFIX=/your/prefix` for another location.
Installation copies a snapshot. Repeat the command to upgrade.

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

Weighted slots use the `git-locks-slot/2` record format. Upgrade every
client that accesses a shared store before using weighted slots. Clients from
0.3.0 through 0.8.x reject a weighted record instead of counting it as one
slot. Clients 0.1.x and 0.2.x do not read the current store format at all and
grant conflicting claims; never run them against it.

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

The store never runs Git garbage collection, so superseded state accumulates as unreachable objects until you maintain it. Beside running clients, use only `git -c gc.pruneExpire=2.weeks.ago --git-dir=<store> gc`, which keeps a two-week grace even if your own Git configuration sets a shorter `gc.pruneExpire`, or `git --git-dir=<store> repack -A -d`, which packs live objects but frees little, because it keeps every unreachable object. These keep the current state and every recently written object, but not the old objects of a state older than two weeks that is replaced during a running command; that command then exits 2 with `store-read` or `store-write`, changes nothing, and can be retried. A `with` wrapper caught this way after admission exits 125 instead and can keep its reservation until the TTL; release it explicitly. Such a `gc` can also make a concurrent write exit 2 while it briefly holds the state ref's lock. Anything that can delete younger unreachable objects, such as `git gc --prune=now`, plain `git prune`, or `git repack -a -d`, needs every client, including `with` wrappers, stopped first. In `self` mode the store is your project's own Git directory: your project's `gc.pruneExpire` applies to its automatic `git gc` and `git maintenance run --auto`, and running `git gc --prune=now`, `git prune` or `git repack -a -d` in the project is destructive maintenance on the store. If you cannot keep both within these rules, use a dedicated store. Clients older than 0.3.0 do not refuse a current store; they grant conflicting claims, so never run them against it. Publication is atomic if a process crashes, though a writer killed mid-publication, or a `gc` killed while packing refs, can leave `refs/locks/state.lock`, which blocks writes until you confirm that process has stopped and remove it. The store sets no fsync options, so a power loss or operating-system crash can roll back recent reservations or leave a store that refuses to open. The [storage lifecycle decision](docs/decisions/storage-lifecycle.md) states the full contract.

## How it works

```mermaid
flowchart LR
    W["Workers"] -->|"read and conditionally update"| R["refs/locks/state"]
    R --> T["Immutable Git tree"]
    T --> B["Lock records"]
```

One ref selects the complete lock state.
See the [Git object layout and two-worker example](docs/state-protocol.md) for the publication rules.

## Documentation

- [Roadmap and executable task plans](ROADMAP.md)

- [Commands, release guards, paths, output, and examples](docs/usage.md)
- [Wrapper lifetime and failure handling](docs/wrapper-lifetime.md)
- [Store setup](docs/store-initialization.md), [trust](docs/store-trust.md), and [recovery](docs/state-integrity.md)
- [State protocol and offline upgrade](docs/state-protocol.md)
- [Git-backed design options: libraries, indexing, notifications, and fencing](docs/design-options.md)
- [Development and releases](docs/development.md), [test isolation](docs/testing.md), and [changelog](CHANGELOG.md)

## License

[Apache 2.0](LICENSE). See [NOTICE](NOTICE).
