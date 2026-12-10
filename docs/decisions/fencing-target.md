# First fencing evaluation target

James Ross selected one artifact publication ref, `refs/fenced/demo`, in a dedicated bare repository owned by Git Locks. The project owner approved the resource and bounded evaluation. This decision selects the target for [#85](https://github.com/git-stunts/locks/issues/85). The design has yet to be tested. [Owner agreement](https://github.com/git-stunts/locks/issues/171#issuecomment-7572801460)

## Authority and publication

The ref names an immutable tree containing the accepted store incarnation, resource domain, active generation and acquisition ID, and the published artifact. Only the trusted adapter principal has filesystem write access to the repository. Worker principals can request activation or publication through the adapter. They have no repository credentials, writable mounts, or receive-pack endpoint. Provision the initial root before admitting workers.

Git Locks issues grants in its existing state store. The adapter must authenticate issuance against that configured store and check the full token specified in the [fencing proposal](../fencing-proposal.md). A caller-supplied generation or an object present in Git supplies no proof of issuance. Generations order grants, acquisition IDs distinguish grants, and object IDs identify the exact state read.

For activation, validate issuance and the domain against the current root. Accept a newer generation or acknowledge an exact duplicate idempotently. Reject lower generations and conflicting acquisitions at the same generation. Preserve the artifact when activating. A worker starts only after activation is acknowledged.

For publication, validate the token against the active grant and construct a successor tree preserving that grant. Both operations publish through the same conditional ref update:

```sh
git update-ref refs/fenced/demo "$NEXT" "$EXPECTED"
```

If Bob activates while Alice is paused after validation, Bob changes the root. Alice's conditional write against the earlier root must fail. After a mismatch, reread the root and repeat authority validation before constructing any successor. The guarantee under evaluation begins with newer activation. TTL expiry alone does not establish it.

## Evaluation bounds and recovery

Use one disposable local Linux environment with one lock store, one protected bare repository, one adapter principal and two unprivileged worker principals. Use synthetic artifacts up to 1 MiB, a 256 MiB limit for the protected repository, and a 60-second deadline per deterministic schedule. Stop and record an inconclusive result if a limit is reached. These are evaluation limits chosen for this record. No public deployment or persistent artifact service is required.

Follow the [storage lifecycle contract](storage-lifecycle.md). A whole-repository rollback can look internally consistent. Exercise stale backups of both the authority and resource, including coordinated rollback. If continuity of incarnation and generation cannot be established, quiesce the domain and refuse publication until coordinated reconciliation or reprovisioning rejects old tokens. The experiment supplies no OS-crash or power-loss durability guarantee. Retain the current tree and bounded test evidence. An unbounded chain of transition commits would need a separate retention decision.

## Alternatives and remaining evidence

- A pre-receive hook covers pushes only and requires an additional argument that every permitted mutation passes through it.
- A transaction that verifies a grant ref and updates an artifact ref remains a plausible alternative. A single root lets the evaluation exercise activation and publication through one expected value.
- An external artifact service or database introduces another storage system and owner when Git already supplies the required conditional mutation.

[#85](https://github.com/git-stunts/locks/issues/85) retains its original schedules, direct-write refusal test, evidence requirements and adopt-or-reject decision. Its prerequisites remain this decision and [#155](https://github.com/git-stunts/locks/issues/155). Production implementation requires a separate decision after the evaluation.
