# Single-root Bash baseline, 2026-12-07

**Status: measured pilot and completed timing slices.** The baseline is still in progress. The data describe the Bash reference selected for Git Locks #91.

| Measurement | Retained evidence |
| --- | --- |
| 1 and 32 live jobs, one or four writers | 48 accepted controlled timing cells. |
| 1,024 live jobs, fresh and five-generation churned stores, one or four writers | 48 accepted controlled timing cells. |
| 1 and 32 live jobs, sixteen writers | 24 accepted controlled timing cells. |
| 1,024 live jobs, sixteen writers | The whole-run guard stopped a separate run after 17 cells had logged terminal outcomes. Raw timing export did not complete, so the latency table omits that run. |
| Publication attempts | An instrumented small-store run recorded 54 retries across 68 successful publishes, with at most three per publish. |

All 120 accepted timing cells have one repetition. The interactive report gives the latency percentiles and object growth for each cell. With at most 16 samples per cell, the percentiles describe the measured operations. Cross-repeat variability and large-store publication attempts remain open. [Interactive timings and evidence](results/2026-12-07-single-root/index.html)

## Method and environment

The procedure fixes the source revision (`e0ef589f72d08cf9bcbbbab8373abdd0712a7bfc`), the Bash executable digest (`a92e6e9fc0a7d03e1c7b598e1122a76f8c56a3aadd40b8111ee7775c78ac58c9`), and Git 2.39.5. The Linux worker ran on an Apple silicon Mac with two CPUs, 2 GiB memory, and no container swap. The numbered schedule interleaves scans with disjoint, overlapping, prefix, family and semaphore workloads using seed `912026`.

The runner checks loose-object page residency before launching each timing cell. Warm cells require all tested pages resident and cold cells require zero. Directory and inode caches are outside that measurement. Container and host pressure limits are recorded in the method and host preflight for each slice. Hostname and temporary path substitutions keep machine identifiers out of the retained archive. The raw timing and telemetry fields were copied intact. [Method](results/2026-12-07-single-root/matrix-large/large-timing/method.json) · [Host preflight](results/2026-12-07-single-root/matrix-large-host/host-preflight.json)

The [retained recipe](results/2026-12-07-single-root/matrix-small/recipe/) records the seed, fixture construction, cache conditioning, timing and publication instrumentation. Its inputs were placed under `pilot/` in a detached checkout of the measured source. The source archive, accepted pilot, rejected pilot and interrupted sixteen-writer run are retained with the published timing slices. The repository evidence verifier checks the listed bytes and paths against the manifest. [Evidence manifest](results/2026-12-07-single-root/sha256.json)
