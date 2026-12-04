# Issue map

Recorded on 2026-12-03, when the open issues became `issue-dag/2` task records (see [Issue authority](../../ROADMAP.md#issue-authority)). The issue graph is authoritative for scheduling; this page maps the 2026-10-05.3 planning record onto it so a reader of a card can find the issue that now carries it. It is a snapshot: `taskalisk plan` is the current view.

## Roadmap cards

Each card's issue carries the card id in its `roadmap_card` note key. A card that failed the one-outcome test is listed with every issue it was split into.

| Card | Issues |
| --- | --- |
| GL-001 | [#66](https://github.com/git-stunts/locks/issues/66) |
| GL-002 | [#144](https://github.com/git-stunts/locks/issues/144) |
| GL-003 | [#172](https://github.com/git-stunts/locks/issues/172) (guarded bootstrap provider); [#93](https://github.com/git-stunts/locks/issues/93) (runner and CI use it) |
| GL-006 | [#143](https://github.com/git-stunts/locks/issues/143) |
| GL-007 | [#169](https://github.com/git-stunts/locks/issues/169) (input contract); [#74](https://github.com/git-stunts/locks/issues/74) (output contract); [#82](https://github.com/git-stunts/locks/issues/82) (usage tables checked against the schema); [#57](https://github.com/git-stunts/locks/issues/57) (Bash name grammar) |
| GL-008 | [#75](https://github.com/git-stunts/locks/issues/75) |
| GL-009 | [#61](https://github.com/git-stunts/locks/issues/61) |
| GL-010 | [#142](https://github.com/git-stunts/locks/issues/142) |
| GL-011 | [#69](https://github.com/git-stunts/locks/issues/69) |
| GL-012 | [#80](https://github.com/git-stunts/locks/issues/80) |
| GL-019 | [#70](https://github.com/git-stunts/locks/issues/70) |
| GL-021 | [#76](https://github.com/git-stunts/locks/issues/76) |
| GL-023 | [#92](https://github.com/git-stunts/locks/issues/92) |
| GL-024 | [#141](https://github.com/git-stunts/locks/issues/141) |
| GL-025 | [#140](https://github.com/git-stunts/locks/issues/140) |
| GL-026 | [#86](https://github.com/git-stunts/locks/issues/86) (Bash reference artifacts); [#152](https://github.com/git-stunts/locks/issues/152) (Rust candidate artifacts) |
| GL-027 | [#91](https://github.com/git-stunts/locks/issues/91) |
| GL-028 | [#62](https://github.com/git-stunts/locks/issues/62) |
| GL-029 | [#90](https://github.com/git-stunts/locks/issues/90) |
| GL-030 | [#159](https://github.com/git-stunts/locks/issues/159) (Rust migration release); the hardened Bash release stays with [#41](https://github.com/git-stunts/locks/issues/41) |
| GL-031 | [#139](https://github.com/git-stunts/locks/issues/139) |
| GL-032 | [#158](https://github.com/git-stunts/locks/issues/158) (contract evidence matrix); [#168](https://github.com/git-stunts/locks/issues/168) (cited tests fail on weakened controls) |
| GL-033 | [#138](https://github.com/git-stunts/locks/issues/138) |
| GL-039 | [#171](https://github.com/git-stunts/locks/issues/171) (select the resource); [#85](https://github.com/git-stunts/locks/issues/85) (prove fencing at its boundary) |
| GL-042 | [#151](https://github.com/git-stunts/locks/issues/151) |
| GL-043 | [#134](https://github.com/git-stunts/locks/issues/134) (Git reads), [#73](https://github.com/git-stunts/locks/issues/73) (typed records), [#72](https://github.com/git-stunts/locks/issues/72) (shared invariants), [#71](https://github.com/git-stunts/locks/issues/71) (claim planning), [#133](https://github.com/git-stunts/locks/issues/133) (renewal, release and sweep planning), [#132](https://github.com/git-stunts/locks/issues/132) (semaphore planning), [#137](https://github.com/git-stunts/locks/issues/137) (publication backend) |
| GL-044 | [#68](https://github.com/git-stunts/locks/issues/68) (dispatch and diagnostics), [#84](https://github.com/git-stunts/locks/issues/84) (store selection), [#136](https://github.com/git-stunts/locks/issues/136) (read commands), [#150](https://github.com/git-stunts/locks/issues/150) (claims), [#147](https://github.com/git-stunts/locks/issues/147) (extend, release, sweep), [#149](https://github.com/git-stunts/locks/issues/149) (semaphores), [#135](https://github.com/git-stunts/locks/issues/135) (doctor), [#148](https://github.com/git-stunts/locks/issues/148) (migrate, recovery, maintenance) |
| GL-045 | [#14](https://github.com/git-stunts/locks/issues/14) (acquire-and-wait primitive), [#146](https://github.com/git-stunts/locks/issues/146) (supervisor), [#78](https://github.com/git-stunts/locks/issues/78) (opt-in renewal) |
| GL-046 | [#167](https://github.com/git-stunts/locks/issues/167) (Linux parity matrix); [#173](https://github.com/git-stunts/locks/issues/173) (race and cancellation schedules); [#153](https://github.com/git-stunts/locks/issues/153) (verdict and native macOS cells) |
| GL-047 | [#154](https://github.com/git-stunts/locks/issues/154) (measurement), [#155](https://github.com/git-stunts/locks/issues/155) (cutover) |
| GL-048 | [#170](https://github.com/git-stunts/locks/issues/170) (versioned index persistence and migration); [#157](https://github.com/git-stunts/locks/issues/157) (opt-in shadow mode) |
| GL-049 | [#156](https://github.com/git-stunts/locks/issues/156) |

## Issues outside the cards

| Issue | Why it is in the graph |
| --- | --- |
| [#41](https://github.com/git-stunts/locks/issues/41) | The hardened Bash reference release decision; the issue's original purpose, kept apart from the Rust release in #159. |
| [#125](https://github.com/git-stunts/locks/issues/125), [#127](https://github.com/git-stunts/locks/issues/127), [#129](https://github.com/git-stunts/locks/issues/129), [#130](https://github.com/git-stunts/locks/issues/130) | Filed after the planning record. |
| [#131](https://github.com/git-stunts/locks/issues/131) | The decision on weighted multi-semaphore claims proposed by draft pull request #126. |
| [#145](https://github.com/git-stunts/locks/issues/145) | A Bash reference defect found while splitting GL-044: a malformed command creates a store before it is refused. |
| [#2](https://github.com/git-stunts/locks/issues/2), [#7](https://github.com/git-stunts/locks/issues/7), [#9](https://github.com/git-stunts/locks/issues/9), [#10](https://github.com/git-stunts/locks/issues/10), [#77](https://github.com/git-stunts/locks/issues/77), [#94](https://github.com/git-stunts/locks/issues/94) | Deferred ideas, now decisions that wait on the evidence the planning record said they need (the maintainer trial #90, the storage lifecycle #69, the lifecycle contract #138, or the diagnosis split #75). |
| [#79](https://github.com/git-stunts/locks/issues/79), [#83](https://github.com/git-stunts/locks/issues/83) | Deferred features: #79 implements #9 only if #9 adopts it; #83 waits on the Bash, Git and toolchain floors. |

## Closed during the migration

| Issue | Disposition |
| --- | --- |
| [#20](https://github.com/git-stunts/locks/issues/20) | Completed by pull request #96: semaphore state sits behind the single state-root compare-and-swap. The leftover `gen` entry question moved to #62. |
| [#81](https://github.com/git-stunts/locks/issues/81) | Not planned, superseded: pure planner tests are required by #71, #133 and #132. |
| [#127](https://github.com/git-stunts/locks/issues/127), [#129](https://github.com/git-stunts/locks/issues/129) | Completed by pull request #128. |

## Size limit

Every task is sized at 8 hours or less, the Taskalisk warning threshold. Cards whose issue exceeded it were split again on 2026-12-03 (GL-003, GL-007, GL-032, GL-039, GL-046, GL-048); the table above lists each piece. A `.blocked_by` entry that another path already implies was removed so the compiled graph has no redundant edges; the issue's Prerequisites section keeps the reason and names the path that implies it.
