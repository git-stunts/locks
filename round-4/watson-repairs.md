# Watson recall

Role: Watson.
Manner: plain.
Phase: recall, labeled sequential pass in a new continuation of the same reviewer. The first deposition remains unchanged.
Prior exposure: the first deposition, Holmes testimony, Moriarty testimony, and the probe outputs were available.

## Repair menu

No required repair is proposed. The acceptance cases for guarded renewal of a `with --sem` job are supported by the suite and the probes. Follow-up items below do not meet the adverse-consequence rule for a required repair of this decision.

W-R-1: Finding F-1, help omission.
Type: DOC.
Concrete edit: mention in the `extend` help paragraph that guarded renewal also renews the job's semaphore slots, and that a superseded or expired slot refuses the whole renewal.
Audience: operators who read `git locks help`.
Rationale: help currently describes expiry, paths, and family only. The usage command table already states the slot rule, so an operator who uses the documented command reference can tell what guarded renewal does.
Effort: small documentation change.
Disposition: FOLLOW_UP.
Scope: FOLLOW_UP.
Dependencies: none.
Acceptance check: help text names slot renewal and the slot refusal.
Validation: PROPOSED.
Wrong action: an operator who reads only help might refresh slots separately with `sem acquire` after a guarded extend, or might not expect a slot refusal. That is incomplete guidance. The usage table remains the command reference named by issue #392. This does not require a repair before the scoped decision.

W-R-2: Finding F-2, separately acquired slot.
Type: DOC.
Concrete edit: state that a slot whose acquisition differs from the job's acquisition refuses guarded renewal, including a slot created by `sem acquire`.
Audience: operators who claim a job and then acquire a slot for the same job name.
Rationale: the observed refusal is `superseded` and writes nothing. That matches the superseded-slot rule. Naming the case would prevent a caller from treating the refusal as a lost job acquisition.
Effort: small documentation change.
Disposition: FOLLOW_UP.
Scope: FOLLOW_UP.
Dependencies: none.
Acceptance check: usage text names the differing-acquisition slot case.
Validation: PROPOSED.
The behavior itself is the specified refusal. No code repair is proposed.

W-R-3: Finding F-3, leftover slot after job-name reuse.
Type: DOC.
Concrete edit: state that every stored slot for the job name participates in guarded renewal, including a slot left after the previous job was released, and that the refusal leaves the current job unchanged.
Audience: operators who reuse a job name after releasing a job that held a slot.
Rationale: the replacement acquisition is live, and guarded extend refuses `superseded` while the leftover slot remains. The root is unchanged. Unique job names are the documented practice. Optional guidance would tell the operator to release the leftover slot or use a new name.
Effort: small documentation change.
Disposition: FOLLOW_UP.
Scope: FOLLOW_UP.
Dependencies: none.
Acceptance check: usage text names leftover slots for a reused job name.
Validation: PROPOSED.
This does not fail the recorded acceptance cases, which renew the same `with` acquisition.

W-R-4: Finding F-4, pull request body cites earlier heads.
Type: PR_BODY.
Concrete edit: cite verification for the sealed head when the description is next updated.
Audience: maintainers reading the pull request body.
Rationale: the body cites `79c288e` and `4c65bc1`. The examined head is `daaf089`. The stale citation does not change the sealed behavior.
Effort: small text update.
Disposition: FOLLOW_UP.
Scope: FOLLOW_UP.
Dependencies: none.
Acceptance check: the body names the head it claims to have verified, or labels earlier receipts as earlier.
Validation: PROPOSED.

## Probe triage

W-P-1: `no-slot-guarded`. ARCHIVE. Investigative confirmation of the unchanged reply shape. The maintained no-slot renewal cases already cover path-only extend.

W-P-2: `unguarded-leaves-slots`. ARCHIVE. Records that unguarded extend leaves slot expiry unchanged. Optional later coverage if unguarded slot behavior becomes a stated contract.

W-P-3: `other-job-slot-unchanged`. ARCHIVE. Confirms other jobs' slots stay put. Useful as investigation evidence.

W-P-4: `ttl-shorten`. MINIMIZE_THEN_PROMOTE only if a maintained case for shortening is later wanted. The contract allows shortening. Current suite checks the lengthened expiry. ARCHIVE for this decision.

W-P-5: `expiry-equality`. MINIMIZE_THEN_PROMOTE as a candidate regression for slot expiry equality. The job equality case already exists for path expiry. Not required for this decision. ARCHIVE pending a maintained oracle if the suite later adds it.

W-P-6: refusal-order probes. ARCHIVE. They record deterministic reasons for two arrangements. The maintained refusal cases cover one failing slot.

W-P-7: `separate-sem-acquire`. ARCHIVE. Documents specified refusal for a differing slot acquisition.

W-P-8: leftover-slot probes. ARCHIVE. Documents refusal when a previous lifetime's slot remains.

W-P-9: `path-index-and-repeat`. ARCHIVE. Confirms path index identity and repeated generation advance.

W-P-10: slots-only observation. ARCHIVE. No job record exists for that admission.

W-P-11: `wrong-guard`. PROMOTE is already represented by the maintained wrong-guard case. ARCHIVE the probe copy.

W-P-12: help probe. ARCHIVE. Source and executed help output record the omission.

W-P-13: `test/renewal.py` and `test/output-contract.py`. RETAIN_IN_SPECIALIZED_SUITE is unnecessary; these are the maintained suites. Their oracles follow the acceptance contract: shared expiry and acquisition, unchanged root on refusal, reply names, and cleanup. They passed at this head. Mutation calibration was not performed in this case.

## Audiences

Maintainers can use the usage table, changelog, suite, and this examination. Operators who read `docs/usage.md` can tell that guarded renewal updates slots and that a superseded or expired slot refuses the whole renewal. Callers of `extended` see `semaphores` only when slots were renewed. Nothing further is required of those audiences for this decision.
