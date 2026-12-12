# Decision check

Reviewer basis: SEQUENTIAL_SELF_CHECK.
Prior exposure: the same reviewer sealed the head, performed the triage Holmes pass, prepared the earlier draft, and later observed the completed rust-core log. The reviewer did not author the pull request. Prior findings from rounds 1 and 2 were visible.
Fresh checker context: unavailable.
Manner: plain.
Checked edition: `00a4b67dc98a68263d5ce4a39a6661802df051fd8349520ad428a474b60b7766`.

Draft decision: READY for head `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50`.

Claims about the sealed head use committed blobs of that commit.

## Decision obligations

C-1 Bash budget coverage: HOLDS as source correspondence. The delta does not change Bash budget files.

C-2 verification timeout mapping: HOLDS as source correspondence. The delta does not change the Bash verification mapping.

C-3 cleanup timeout mapping: HOLDS as source correspondence. The delta does not change the Bash cleanup mapping.

C-4 Bash inherited descriptors: HOLDS as source correspondence. The delta does not change Bash capture or staging.

C-5 Rust budgeted source: HOLDS as source correspondence. The delta does not change `with.rs`.

C-6 Rust output cancellation: HOLDS as source correspondence, and the surrounding bounded tests passed in rust-core. Output workers still wait in `pipe_ready`. The delta does not change `drain`.

C-7 Rust stdin cancellation: HOLDS. Source shows bounded stdin marked nonblocking, with `WouldBlock` retry through `pipe_ready`. rust-core job `150541636101` for this head ran `deadline_returns_while_external_stdin_reader_retains_the_pipe` and recorded `ok`. That regression retains a stdin reader outside the process group, writes 256 KiB, and requires `Bounded::Deadline` within 2 seconds. The earlier unresolved status is closed by that reported execution. This case did not run the test locally. Darwin runtime was not observed.

C-8 merge integration: HOLDS. The merge-tree result matches the sealed head tree.

C-9 assembled executable: HOLDS. Assembly into the case store matched the committed `bin/git-locks`.

C-10 cancellation-pipe Spawn mapping: HOLDS. `run_bounded` still maps `io::pipe()` failure to `Bounded::Spawn`.

C-11 publication classification: HOLDS. `publish` still maps `Bounded::Spawn` to `Publication::Failed`.

C-12 post-start failures: HOLDS. Later I/O failures remain `Bounded::Io`. A deadline kill remains `Bounded::Deadline`.

C-13 F-1 repaired: HOLDS. The original blocking-write mechanism is absent, and the retained-reader regression passed in rust-core for this head.

C-14 fixture pid conversion: HOLDS. Line 230 uses `i32::try_from`. rust-core clippy for this head completed successfully.

## Material reassurances

The claim that Bash applies the budget to verification and cleanup reads holds for the inspected call sites and assembled executable.

The claim that Rust output cancellation returns when an external writer remains holds for workers blocked in `poll`, and the corresponding bounded tests passed in rust-core.

The claim that a pre-spawn cancellation-pipe failure is a known startup failure holds for the publication and migration mappings.

The claim that bounded Rust stdin writes return at the deadline when a reader remains open holds for the inspected write path and the reported rust-core pass of the retained-reader regression.

## Required repairs

No open REQUIRED_REPAIR remains. F-1 is WITHDRAWN at this head as a source repair of the blocking write, with the retained-reader regression recorded as ok. F-4 is WITHDRAWN at this head after the fixture pid conversion changed to `i32::try_from`, and rust-core clippy succeeded. F-2, F-3, and F-5 remain FOLLOW_UP below HIGH severity.

F-2 remains a changelog omission. It does not change runtime behavior.

F-3 remains a stale body citation. It does not change the sealed behavior.

F-5 remains a wall-clock convention departure in the new regression. The clock lint scans `test/` and does not scan this Rust file. Existing bounded tests already call `Instant::now`. The departure does not lose the timeout guarantee.

## Probe dispositions

P-1 ARCHIVE: HOLDS. Triage executed no local probe. The retained-reader regression is already maintained. Its rust-core pass is recorded. Mutation calibration was not performed and is not required to accept the observed pass as evidence for this decision.

## Coverage

Polling and retry behavior was inspected in source. The retained stdin reader and surrounding bounded tests were exercised by rust-core for this head and observed from that log. That row is EXERCISED for the reported Linux CI run. Darwin runtime and remaining-budget variation near expiry remain unobserved and stay visible as coverage limits. They do not leave the material timeout invariant unattempted.

Saved positive evidence is INAPPLICABLE. Identity and readiness checks were inspected in source. CLI recovery commands are INAPPLICABLE beyond the inspected error mapping. Repository conventions were inspected; rust-core format, clippy, and crate tests succeeded.

Coverage limits that remain visible: Watson, Moriarty, recall, and probe triage were not performed; suites and the Rust preview were not executed in this case; sequential review was not blind; a fresh checker context was unavailable; the fresh blind code pass was not performed.

## Decision

READY holds for the examined behavior of this head. The source repair of F-1 is present. The retained-reader regression passed in rust-core. No open HIGH finding remains. No required repair remains. C-7 is supported within the recorded source and the reported CI run.

This is not CHANGES_REQUIRED: no established required repair remains open. This is not BLOCKED: no demonstrated disqualifier prevents essential intended use. This is not INVESTIGATION_REQUIRED: the earlier missing runtime check is now observed.

READY is the Baker Street verdict. It does not by itself make the head merge-ready. At this check, CI run `48945896193` was still in progress, and CodeRabbit `CHANGES_REQUESTED` remained. The hosted-fast receipt for this head records commit `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50`, exit code 0, and `test-tier: 30 suites in 143.3 s, 0 failed, 25 skipped`. Those merge-gate items do not replace this verdict. Merging remains with the reviewer or code owner after the other requirements are met.

Recommendation: issue as drafted.

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
