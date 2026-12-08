# ---------------------------------------------------------- offline migration
# Old clients do not share the new root CAS. There is no safe online import:
# --offline is the operator's assertion that every old reader/writer is stopped.

migrate_args() { # the arguments of migrate; runs before the store is resolved
  [[ $# == 1 && "$1" == --offline ]] || fail 'migration requires stopped writers: git locks migrate --offline' 2
}

cmd_migrate() {
  SNAP_LEGACY_ALLOWED=1
  # Classify before validating: a record the validator rejects, such as one from
  # 0.3.0 without acquisition, must reach doctor so the refusal names the
  # old-client repair route. Validation still runs before anything is written.
  DIAGNOSTIC_READ=1
  snapshot
  DIAGNOSTIC_READ=0
  local diagnostic ref entry next rc result at
  if [[ -z "${STATE_OID}" ]]; then
    for ref in "${!REF_OID[@]}"; do
      entry="${ref#"${NS}"/}"
      valid_state_entry_name "${entry}" || store_error "unsupported format: invalid legacy state entry name ${entry}"
    done
  fi
  now_v at # one clock for doctor and the validator: the doctor subshell inherits the cached value
  if ! diagnostic="$(cmd_doctor)"; then
    # Clients 0.3.0 to 0.7.x reject a root, so the old-client route applies only to a legacy per-ref store.
    [[ -n "${STATE_OID}" ]] || store_error "legacy state is unhealthy; repair with the old client before migration: ${diagnostic}"
    store_error "state is unhealthy; run git locks doctor, then git locks recover --offline --backup <dir>, or restore the store: ${diagnostic}"
  fi
  validate_snapshot
  if [[ -n "${STATE_OID}" ]]; then
    next="${STATE_OID}"
  else
    plan_reset
    for ref in "${!REF_OID[@]}"; do
      plan_set "${ref}" "${REF_OID[${ref}]}" "${REF_OID[${ref}]}"
    done
    next="$(state_tree 2>&1)" || store_write_error "could not build the migrated state tree: ${next}"
    result="$(
      {
        printf 'start\ncreate %s %s\n' "${STATE_REF}" "${next}"
        for ref in "${!REF_OID[@]}"; do
          printf 'delete %s %s\n' "${ref}" "${REF_OID[${ref}]}"
        done
        printf 'prepare\ncommit\n'
      } | g -c core.filesRefLockTimeout=0 -c core.packedRefsTimeout=0 update-ref --no-deref --stdin 2>&1
    )"
    rc=$?
    ((rc == 0)) || store_write_error "offline migration failed: ${result}"
  fi
  printf '{"event":"migrated","format":"git-locks-state/1","root":"%s","entries":%s}\n' "${next}" "${#REF_OID[@]}"
}
