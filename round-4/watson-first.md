# Watson first deposition

Case: locks-pr-560-daaf089-r4
Head: daaf0895699cca03a1f4ee42bb5d22cdd8529768
Phase: first deposition, labeled sequential pass
Manner: plain
Prior exposure: the same agent had already sealed the head, read the pull request body, issue #392, prior review comments, and the renewal sources before this deposition was written. This is not a blind first read. Fresh contexts were unavailable.

## Audience

Maintainers deciding the Baker Street gate; operators who renew a job that holds semaphore slots; callers that read the `extended` reply.

## Available material

Pull request title and body, issue #392, `docs/usage.md`, `CHANGELOG.md`, `git locks help` source in `lib/000-prelude.sh`, `schema/git-locks.schema.json`, and the renewal implementation and tests at the sealed head.

## Maintainer

The pull request says guarded `extend` renews the job, its paths, and matching semaphore slots in one publication in Bash and Rust. A superseded or expired slot refuses the renewal and preserves the original root. Success names the renewed semaphores. A job without slots keeps the previous reply shape.

Issue #392 states the same outcome and lists acceptance cases: shared expiry and acquisition after `with --sem cpu*2` and guarded extend; a different acquisition changes neither the job nor its slots; one superseded slot refuses and leaves the job unchanged; wrapper cleanup still releases after renewal; the `extended` line names the renewed semaphores.

The command table in `docs/usage.md` tells a maintainer that guarded renewal in the Bash reference updates paths and slots together, that a superseded or expired slot refuses the whole renewal, and that `extended` lists renewed names in `semaphores` when slots were renewed. The changelog records the Bash behavior under Unreleased.

A maintainer can tell what the change claims to do and which documents were updated. The phrase "in Bash and Rust" matches the changed preview planner as well as the production Bash CLI.

## Operator

An operator who reads `docs/usage.md` can tell that guarded renewal now moves slot expiry with the job, and that a superseded or expired slot refuses the whole renewal. The identity section still says `extend` refuses an expired or replaced acquisition and sets expiry to now plus TTL. That remains true. The slot rule is in the command table rather than that paragraph.

An operator who reads only `git locks help` or `extend --help` sees that extend moves a live lock's expiry to now plus TTL, keeping its paths and family, and that `--acquisition` guards against a replaced owner. The help text does not say that guarded renewal also renews semaphore slots, or that a slot can refuse the renewal. An operator who relies on help alone would not learn the new slot behavior from that text. The usage table is the documented command reference named by the issue.

The usage table attributes the slot rule to the Bash reference. The production CLI is that Bash reference. A reader of the preview would not find a separate statement that the preview follows the same rule, although the pull request says both implementations renew slots.

## Caller of the extended reply

The schema adds an optional `semaphores` array with at least one unique string. The usage table says the field is present when slots were renewed. A caller that previously accepted only `event`, `job`, and `expires` still sees those fields. A caller that rejects unknown fields would need the schema, which now declares the field. The pull request says the no-slot reply keeps its existing shape, which matches the optional field.

## Observations

W-C-1. The usage command table states the guarded slot-renewal rule, the refusal rule, and the `semaphores` field. Basis: SOURCE. Assessment of reader guidance, not of runtime behavior.

W-C-2. Help text for `extend` does not mention semaphore slots. Basis: SOURCE, `lib/000-prelude.sh` lines 93-96 and the extend synopsis.

W-F-1. Help omission. An operator who consults only command help does not see that guarded extend renews slots or that a slot state can refuse the renewal. The usage table and changelog do state the behavior. Whether this causes a wrong action depends on which text the operator treats as authoritative. Recorded for later adjudication. No repair is prescribed in this deposition.

W-C-3. The identity paragraph in `docs/usage.md` does not repeat the slot rule. The command table does. A reader who continues to the command reference can find it.

## Limits

This deposition judges what the written materials tell a reader. It does not establish runtime behavior. Probe results are outside this phase.
