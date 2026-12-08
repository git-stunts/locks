# Single-root Bash baseline, 2026-12-07

**Status: measured single-root baseline with censored largest-store cells.** The data describe the Bash reference selected for Git Locks #91.

| Measurement | Retained evidence |
| --- | --- |
| 1 and 32 live jobs, one or four writers | 48 accepted controlled timing cells. |
| 1,024 live jobs, fresh and five-generation churned stores, one or four writers | 48 accepted controlled timing cells. |
| 1 and 32 live jobs, sixteen writers | 24 accepted controlled timing cells. |
| 1,024 live jobs, sixteen writers | The whole-run guard stopped a separate run after 17 cells had logged terminal outcomes. Raw timing export did not complete. All four six-cell restarts exported raw results. The first, second, and fourth crossed the host's swap-growth threshold. The third restart stayed within host limits. It accepted three of six cells and rejected three after write operations exceeded 90 seconds. [Third restart](results/2026-12-07-single-root/matrix-large-16-chunks/cells-12/observations.jsonl) [First restart](results/2026-12-07-single-root/matrix-large-16-chunks/cells-0/host-result.json) · [Second restart](results/2026-12-07-single-root/matrix-large-16-chunks/cells-6/host-result.json) · [Fourth restart](results/2026-12-07-single-root/matrix-large-16-chunks/cells-18/host-result.json) |
| Single-writer check, release, and doctor | 24 accepted cells across all fixture shapes and cache treatments. |
| Publication attempts | An instrumented small-store run recorded 54 retries across 68 successful publishes, with at most three per publish. |

All 147 accepted timing cells have one repetition. The interactive report gives latency percentiles, total loose-object growth, and mean objects and bytes added per operation for each accepted cell. Growth includes objects left by retries and objects no longer reachable from the state root. With at most 16 samples per cell, the percentiles describe the measured operations. Each slice measures whole-operation latency. The separate publication counts do not time validation, object construction, or Git subprocess phases. [Interactive timings and evidence](results/2026-12-07-single-root/index.html)

## Method and environment

The original timing and small-store publication runs copied worktree snapshots based on `e0ef589f72d08cf9bcbbbab8373abdd0712a7bfc` with the benchmark inputs added. Their transcripts record the runner's separate snapshot digests. The measured Bash executable's SHA-256, `a92e6e9fc0a7d03e1c7b598e1122a76f8c56a3aadd40b8111ee7775c78ac58c9`, matches the tracked executable at that base commit. The worker used Git 2.39.5. The Linux worker ran on an Apple silicon Mac with two CPUs, 2 GiB memory, and no container swap. The numbered schedule interleaves scans with disjoint, overlapping, prefix, family and semaphore workloads using seed `912026`.

The runner checks loose-object page residency before launching each timing cell. Warm cells require all tested pages resident and cold cells require zero. Directory and inode caches are outside that measurement. Container and host pressure limits are recorded in the method and host preflight for each slice. Hostname and temporary path substitutions keep machine identifiers out of the retained archive. The raw timing and telemetry fields were copied intact. [Method](results/2026-12-07-single-root/matrix-large/large-timing/method.json) · [Host preflight](results/2026-12-07-single-root/matrix-large-host/host-preflight.json)

The [retained recipe](results/2026-12-07-single-root/matrix-small/recipe/) records the seed, fixture construction, cache conditioning, timing and publication instrumentation. Its inputs were placed under `pilot/` in a detached checkout of the measured source. The retained evidence includes the source commit and executable digest, the accepted and rejected pilots, and the interrupted sixteen-writer run. The repository evidence verifier checks the listed bytes and paths against the manifest. [Evidence manifest](results/2026-12-07-single-root/sha256.json)

The supplemental check, release, and doctor cells used the same Bash executable
bytes and Git version from benchmark checkout `98a261b64e86a23bd170549d93087e79f67690e6`.
Both slices finished inside the host pressure thresholds. Each cell has one
operation, so its displayed percentiles are the same observation.
[Small-store host result](results/2026-12-07-single-root/comparison-operations/small/host-result.json) · [Large-store host result](results/2026-12-07-single-root/comparison-operations/large/host-result.json)

## Large-store publication attempts

The traced large-store run retained 40 of 40 planned cells. 40 met the host and operation limits. The single-writer cells recorded 20 successful publishes and zero retries. With four simultaneous operations, 52 successful publishes used 64 retries in total (1.23 per successful publish), with at most 4 for one publish.
[Raw attempts](results/2026-12-07-single-root/matrix-large-attempts/observations.jsonl) · [Host result](results/2026-12-07-single-root/matrix-large-attempts/host-result.json)

## Reproduce a bounded slice

From a checkout that contains [the benchmark script](../../scripts/benchmark-single-root.py), choose a Git commit and a local `devrun` Linux image that provides Python 3, Bash, and Git. The historical measurements used Git 2.39.5. Keep the image and host fixed when comparing slices. The command below retains one timing cell and its host pressure record in a new directory on macOS.

```sh
head=$(git rev-parse HEAD)
out=$(mktemp -d)
monitor=docs/benchmarks/results/2026-12-07-single-root/host-monitor.py.txt
python3 "$monitor" --out "$out/host" -- \
  "$HOME/git/devcontainers/bin/devrun" locks . --commit "$head" \
  --image locks-rust-ci-bookworm:local --cpus 2 --memory 2g --exclusive \
  --timeout 730 --out "$out/raw" --export small-timing -- \
  python3 scripts/benchmark-single-root.py --bucket small --phase timing \
  --repeat 1 --writers 1 --cell-count 1
```

Use `--start-cell` and `--cell-count` to split an unchanged seeded schedule. Use a separate `--phase ref-attempts` run for publication counts because tracing adds I/O to each write. Keep observations from rejected runs alongside their host and worker records.

Select individual workloads with `--workloads`. The original six-workload
schedule remains the default. The additional `check`, `release`, and `doctor`
workloads use the same fixture sizes, cache checks, and worker bounds. The
`scan` workload measures `list --no-init`.

For the cutover comparison in [#154](https://github.com/git-stunts/locks/issues/154),
`--executable` uses a separately staged executable for fixture checks and timed
operations. Supply its SHA-256 from the verified release inventory with
`--executable-sha256`. The recipe checks the staged bytes before it constructs
any store. Both binaries can then use the same fixture and workload settings.
