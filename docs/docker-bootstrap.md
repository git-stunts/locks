# Private bootstrap provider

`scripts/docker-ci.py` builds a fresh toolchain image inside a private Docker daemon whose storage, processes and time are bounded, then runs a guarded command in that daemon and writes a receipt. It is a developer-facing command for a disposable GitHub-hosted Linux runner with root, and it refuses any other host. Nothing calls it yet: `scripts/docker-run.py` and CI keep their current path, an ordinary `docker build` for a missing or stale image, until git-stunts/locks#93 switches them to the provider.

## Status

The code, the receipt format and the synthetic tests are in place. The privileged evidence run has not happened. It needs an authorized disposable GitHub-hosted Linux runner with the kernel features below and at least 69.2 GiB free (the `privileged_linux` gate, see [external gates](planning/baseline.md#external-gates)). The provider accepts no other kind of host. Running it on a hosted runner needs a workflow job, which falls under the `workflow_permission` gate. Until that run produces passing receipts, the provider refuses by default and runs only when asked explicitly for an evidence run.

| Acceptance (git-stunts/locks#172) | Prepared here | Waits on the privileged run |
| --- | --- | --- |
| Receipt with image ID, loop `backing_file`, daemon driver and root, observed RUN cgroup membership, peak CPU, memory, disk and logs | Receipt fields and their collection; synthetic receipt and observation tests | The real values |
| Limits hold: 20 GiB build and cache data including Cargo, 4 GiB runtime, 128 MiB logs, two CPUs, 4 GiB memory, no swap; quota exhaustion stops the build | Every write path assigned to a budget (Cargo as described under [Boundary and budgets](#boundary-and-budgets)); quota-breach stop of a real process group with synthetic kernel facts | Real quota and cgroup enforcement |
| Free space checked before and during the build | Preflight refusal below 69.2 GiB; mid-build drop below 50 GiB stops a real process group | A fault-injection receipt on the real host |
| Timeout, INT, TERM, quota breach and monitor death leave nothing alive; unrelated host containers, volumes and images unchanged | Classified stops of real local process groups; signal handling; host inventory compared before and after | Inspection of the owned cgroup on real Docker processes |
| Unverified cleanup keeps mounted data and records `cleanup-failed`; the next run refuses | Cleanup cases and the preflight refusal over any earlier receipt, with recovery named for `cleanup-failed` or `cleanup-pending` | Real unmount failures |
| A host without the kernel features refuses, naming the feature, and creates nothing | Complete: `test/docker-bootstrap-preflight.py` | Nothing |

## Running it

```sh
sudo -E python3 scripts/docker-ci.py --evidence-run make test-container
```

The provider first runs its preflight. Without `--evidence-run` it then refuses. With it, it provisions, builds `git-locks-tests:local` from `scripts/docker/Dockerfile` with `--cgroup-parent` set to the owned slice, records the built image ID, runs `scripts/docker-run.py COMMAND` against the private daemon as the invoking user, and cleans up. Exit status 0 means the build and the command passed and cleanup was verified; 2 means a refusal, a guarded stop or a cleanup failure, with the reason on standard error and in the receipt.

## Preflight

Every check below runs before the provider creates a daemon, mount, unit, slice, file or image. A failure exits 2 with a message that names the missing fact.

- A native Linux kernel, root privileges, a disposable GitHub-hosted runner (`GITHUB_ACTIONS=true`, `RUNNER_ENVIRONMENT=github-hosted`; any other host is refused) and a non-root invoking user from `SUDO_UID` and `SUDO_GID`.
- The cgroup v2 unified hierarchy with the `cpu`, `memory` and `pids` controllers, `cgroup.kill` (Linux 5.14 or later) and `memory.swap.max`.
- The `ext4` and `overlay` filesystems and loop device support (`/dev/loop-control`).
- `systemd-run`, `systemctl`, `docker`, `dockerd`, `mkfs.ext4`, `mount` and `umount` on `PATH`.
- At least 69.2 GiB free on the checkout's filesystem and on the control directory's filesystem. The quota image is sparse and fills the control directory's filesystem as the build writes, so the run needs the 19 GiB image, the 64 MiB control reserve and the 128 MiB log budget above the 50 GiB working floor that the guard enforces during the run.
- No control directory, slice unit or slice cgroup left by an earlier run.
- No earlier receipt at `.test-results/bootstrap.json`. A receipt whose status is `cleanup-failed` or `cleanup-pending`, or that cannot be read, means mounted data may remain; recover it before another run. Any other earlier receipt must be archived so this run cannot overwrite it.
- No earlier `bootstrap-daemon.log`, `bootstrap-command.log` or `bootstrap-launch.json` in `.test-results`. Archive all four exported files together.

## Boundary and budgets

The provider uses a private daemon with its own socket and runtime directory, a 19 GiB ext4 loop filesystem mounted at the daemon's data root, and a cgroup v2 slice (`gitlocksci.slice`) with two CPUs, 4 GiB memory, no swap and at most 2048 tasks. The daemon runs classic `overlay2` with the containerd snapshotter disabled, because Docker's `data-root` alone does not contain the containerd image store; the provider checks the daemon's reported storage driver and root before using it. See [Docker daemon storage](https://docs.docker.com/engine/daemon/) and [daemon options](https://docs.docker.com/reference/cli/dockerd/).

Every path the provider, its daemon or its commands write belongs to one budget (`write_budgets()` in the script, checked by `test/docker-bootstrap-receipt.py`).

| Budget | Paths | Limit |
| --- | --- | --- |
| Build and cache | the loop image `storage.ext4` and everything on the quota filesystem: the daemon's `docker` data root, `run` exec root and PID file, and the command's `client` (Docker configuration and `HOME`), `tmp`, `home`, `cache` (`XDG_CACHE_HOME`), `cargo` (`CARGO_HOME`) and `cargo-target` (`CARGO_TARGET_DIR`) for host-side commands, and every image layer, including any Cargo writes made by build steps | 19 GiB filesystem within the 20 GiB aggregate; a 64 MiB reserve stops the run |
| Control | the control directory's `tmp`, socket, daemon configuration, launch record and health record | 64 MiB |
| Logs | daemon and command logs (counted twice to reserve their receipt copies), container JSON logs and `.test-results` | 128 MiB aggregate, less a 20 MiB reserve for the worker's live log tmpfs |

`CARGO_HOME`, `CARGO_TARGET_DIR`, `XDG_CACHE_HOME` and `CARGO_INCREMENTAL=0` are set for host-side commands only: the Docker client and `scripts/docker-run.py`. They are not forwarded into image build steps or the test worker. Cargo writes made by a build step land in image layers on the quota data root, inside the build budget. Cargo writes made in the worker land in its bounded tmpfs mounts, `/work` (512 MiB) and the container home (32 MiB). Runtime and test data live in the worker's tmpfs mounts (see [testing](testing.md)), about 1.1 GiB in total, inside the 4 GiB runtime budget. Pinning Cargo paths inside the image or worker belongs to git-stunts/locks#134.

The loop device's kernel `backing_file` attribute must equal the owned image path; the [Linux loop driver](https://github.com/torvalds/linux/blob/master/drivers/block/loop.c) exposes it. This proves the quota filesystem's identity, not that the daemon or the build occupy the owned cgroup. Membership is observed instead: while each phase runs, the provider records every child cgroup of the slice that holds processes, other than the daemon and command units. A `--cgroup-parent` flag or a configured limit is not evidence that descendants obey it.

## Guards and stops

The monitor runs its guard every quarter second while an owned command runs. Each pass acknowledges the separate heartbeat watchdog, records cgroup membership and peaks, and checks backing free space, the 30-minute deadline, the backing image size, the control reserve, the slice limits, the quota filesystem identity and reserve, and the log budget. A failed check kills the owned cgroup through `cgroup.kill`, kills the command's process group and stops the run with one of these reasons, which the receipt records:

| Reason | Cause |
| --- | --- |
| `low-free-space` | less than 50 GiB free on the host or backing storage |
| `quota-breach` | quota filesystem reserve, backing image, control reserve or log budget exhausted or changed |
| `limit-changed` | the slice's CPU, memory, swap or task limit changed, or `cgroup.kill` disappeared |
| `timeout` | the 30-minute deadline passed |
| `monitor-failure` | the heartbeat watchdog stopped acknowledging or exited |
| `interrupted` | INT or TERM reached the monitor |
| `command-failed` | the build or the guarded command exited nonzero |

INT and TERM become a guarded stop, so cleanup still runs; both are ignored once cleanup starts so a second signal cannot abort teardown. If the monitor itself dies, the watchdog sees its heartbeat pipe close and kills the owned cgroup.

After host admission, `scripts/docker-run.py` and `scripts/docker-exec.py` admit the small quota filesystem only with live proof: the host checks quota identity, monitor health, the daemon's storage settings, slice limits, physical backing space and the daemon and worker process identities and cgroup membership, then publishes a short-lived root-owned receipt through `scripts/docker-admission.py`. The inner runner requires a matching fresh receipt on every measurement. The ordinary path keeps its 50 GiB floor. Run the live receipt check with `python3 scripts/test-admission-live.py`; it uses the existing bounded worker and supplies a synthetic capacity, so it does not prove the private daemon or a real quota filesystem.

## Cleanup

Cleanup kills the owned cgroup, stops the command, daemon and slice units, closes the watchdog, and confirms through `cgroup.events` that no owned process remains. An already-collected transient unit counts as stopped only when a successful `systemctl show` reports `LoadState=not-found`, `ActiveState=inactive` and an empty `Job`; see the [systemd run reference](https://github.com/systemd/systemd/blob/v255/man/systemd-run.xml). It then lists the host daemon's containers, volumes and images again; any change fails the run.

The receipt is first written with status `cleanup-pending`. Logs and the launch record are exported beside it without overwriting earlier evidence. Only when process death is confirmed does cleanup unmount recursively, check the kernel mount table for any remaining mount at or below the owned path, remove the slice unit and delete the control directory. If process death or unmounting cannot be verified, the mounted data, unit and control directory stay in place for recovery and the receipt records `cleanup-failed`; the next run's preflight refuses until someone recovers it. The final status is published atomically; an interrupted publication leaves the pending receipt. See the [util-linux unmount manual](https://github.com/util-linux/util-linux/blob/master/sys-utils/umount.8.adoc) for recursive unmounting.

## Receipt

`.test-results/bootstrap.json`, beside `bootstrap-daemon.log`, `bootstrap-command.log` and `bootstrap-launch.json`:

| Field | Meaning |
| --- | --- |
| `protocol` | receipt format version, 1 |
| `status` | `passed`, `failed`, `cleanup-failed`, `cleanup-pending` or `incomplete` |
| `failure` | `null`, or the `reason` and `detail` of the stop |
| `command` | the guarded command |
| `limits` | the budgets above: `build_bytes`, `runtime_bytes`, `log_bytes`, `cpus`, `memory_bytes`, `swap_bytes`, `minimum_free_bytes`, `timeout_seconds` |
| `evidence.image_id` | ID of the freshly built image |
| `evidence.quota_backing_file` | the loop device's kernel `backing_file` |
| `evidence.daemon_storage_driver`, `evidence.daemon_root` | what the private daemon reported |
| `evidence.owned_cgroups` | per phase (`setup`, `build`, `test`), each owned child cgroup that held processes and the most processes seen in it |
| `evidence.peak_memory_bytes`, `evidence.cpu_usage_usec`, `evidence.peak_build_bytes` | slice memory peak, slice CPU time, peak quota filesystem use |
| `minimum_backing_free_bytes`, `peak_counted_log_bytes` | lowest free space seen and peak counted log bytes |
| `host_inventory_before`, `host_inventory_after` | the host daemon's containers, volumes and images |
| `cleanup_errors`, `processes_stopped`, `collected_units`, `cleanup_complete`, `mounted_data_retained` | teardown results |

## Tests

These run inside the guarded worker and mock Docker, systemd and kernel facts; the stopped workloads are real local process groups.

- `test/docker-bootstrap-preflight.py`: each missing host fact is named and nothing is created; the evidence-run gate.
- `test/docker-bootstrap-receipt.py`: write-path budgets, guarded stops, signal handling, failure classification, cgroup observation, receipt fields and host inventory.
- `test/docker-bootstrap-lifetime.py`, `test/docker-bootstrap-cleanup.py`, `test/docker-bootstrap-accounting.py`, `test/docker-bootstrap-health.py`: the watchdog, cleanup ownership and recovery, accounting races and health records.
- `test/docker-quota.py`, `test/docker-bootstrap-admission.py`, `test/docker-admission.py`, `test/docker-inner-admission.py`, `test/docker-quota-runners.py`, `test/docker-export.py`: quota identity, admission receipts, both runners' admission and bounded evidence export.
- `test/docker-bootstrap.py`: the runner's current image path, which git-stunts/locks#93 replaces.

None of these shows that real Docker descendants occupy the enforced cgroup, that the real quota stops a build, or that real teardown succeeds; that is what the privileged evidence run is for. A write path found outside the quota becomes its own issue rather than a larger budget.
