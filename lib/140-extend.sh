# ---------------------------------------------------------------- extend

renewal_refusal() { # job reason -> a refused renewal, exit 1
  local _j1
  json_str _j1 "$1"
  printf '{"event":"refused","reason":"%s","job":%s}\n' "$2" "${_j1}" >&2
  exit 1
}

EA_TTL='' # extend_args: the canonical --ttl

extend_args() { # parses extend arguments into JOB_ARG EA_TTL EA_ACQ; runs before the store is resolved
  local expected_acq='' ttl_arg='' options=()
  while (($# > 0)); do
    case "$1" in
      --job)
        [[ $# -ge 2 ]] || usage
        options+=("$1" "$2")
        shift 2
        ;;
      --ttl) # of job_arg's callers only extend lists --ttl, so it is parsed here, not by job_arg
        [[ $# -ge 2 ]] || usage
        ttl_arg="$2"
        shift 2
        ;;
      --acquisition)
        [[ $# -ge 2 ]] || usage
        valid_holder "$2" || fail '--acquisition must be a nonempty UTF-8 line' 2
        expected_acq="$2"
        shift 2
        ;;
      *) usage ;;
    esac
  done
  job_arg "${options[@]}"
  valid_ttl EA_TTL "${ttl_arg}" || fail '--ttl is a positive number of seconds' 2
  ttl_in_range "${EA_TTL}" # the renewal repeats it at the lease clock it reads
  EA_ACQ="${expected_acq}"
}

plan_guarded_slot_renewal() { # job acquisition observation-time expiry -> EXTENDED_SEMAPHORES
  local job="$1" acquisition="$2" at="$3" expires="$4" rows ref oid name slot_acq old_exp
  local record new_oid quoted mref gref names='' sorted_names
  local -a renewed_names=()
  rows="$(refs_under "${NS}/sem/")"
  while IFS=' ' read -r ref oid; do
    [[ "${ref}" == "${NS}/sem/"*"/slots/${job}" ]] || continue
    name="${ref#"${NS}/sem/"}"
    name="${name%"/slots/${job}"}"
    field_v slot_acq "${oid}" acquisition
    [[ "${slot_acq}" == "${acquisition}" ]] || renewal_refusal "${job}" superseded
    field_v old_exp "${oid}" expires
    ((old_exp > at)) || renewal_refusal "${job}" expired
    record="${BLOB[${oid}]%$'\n'}"
    # Sentinel newlines also delimit the first and last decoded header.
    record=$'\n'"${record}"$'\n'
    record="${record/$'\n'expires: "${old_exp}"$'\n'/$'\n'expires: "${expires}"$'\n'}"
    record="${record#$'\n'}"
    write_blob new_oid "${record%$'\n'}"
    plan_set "${ref}" "${oid}" "${new_oid}" || fail "${PLAN_CONFLICT}" 1
    mref="$(sem_meta_ref "${name}")"
    SEM_META_OID="$(ref_oid "${mref}")"
    gref="$(sem_gen_ref "${name}")"
    SEM_GEN_OID="$(ref_oid "${gref}")"
    sem_plan_generation "${name}"
    renewed_names+=("${name}")
  done <<<"${rows}"
  if ((${#renewed_names[@]})); then
    sorted_names="$(printf '%s\n' "${renewed_names[@]}" | LC_ALL=C sort)" || fail 'could not order renewed semaphore names' 1
    while IFS= read -r name; do
      json_str quoted "${name}"
      names+="${names:+,}${quoted}"
    done <<<"${sorted_names}"
  fi
  EXTENDED_SEMAPHORES=''
  [[ -z "${names}" ]] || EXTENDED_SEMAPHORES=',"semaphores":['"${names}"']'
}

cmd_extend() {
  local _j1 oid jref at expires record new_oid paths p ref have claimed parent family attempt acq note
  local ttl="${EA_TTL}" expected_acq="${EA_ACQ}"
  local EXTENDED_SEMAPHORES=''
  jref="$(job_ref "${JOB_ARG}")"
  for ((attempt = 0; attempt < RETRIES; attempt++)); do
    snapshot
    plan_reset
    oid="$(ref_oid "${jref}")"
    [[ -n "${oid}" ]] || missing "${JOB_ARG}"
    describe "${oid}"
    field_v acq "${oid}" acquisition
    [[ -z "${expected_acq}" || "${expected_acq}" == "${acq}" ]] || renewal_refusal "${JOB_ARG}" superseded
    [[ "${D_STATE}" == live ]] || renewal_refusal "${JOB_ARG}" expired
    now_v at
    expiry_v expires "${at}" "${ttl}"
    paths="$(record_paths "${oid}")"
    claimed="$(field "${oid}" claimed)"
    parent="$(field "${oid}" parent)"
    family="$(field "${oid}" family)"
    field_v note "${oid}" note
    record_text record "${D_JOB}" "${D_HOLDER}" "${claimed}" "${expires}" "${parent}" "${family:-0}" "${acq}" "${paths}" "${note}"
    write_blob new_oid "${record}"
    plan_set "${jref}" "${oid}" "${new_oid}" || fail "${PLAN_CONFLICT}" 1
    while IFS= read -r p; do
      [[ -z "${p}" ]] && continue
      path_ref ref "${p}"
      have="$(ref_oid "${ref}")"
      [[ "${have}" == "${oid}" ]] && { plan_set "${ref}" "${oid}" "${new_oid}" || fail "${PLAN_CONFLICT}" 1; }
    done <<<"${paths}"
    if [[ -n "${expected_acq}" ]]; then
      plan_guarded_slot_renewal "${JOB_ARG}" "${acq}" "${at}" "${expires}"
    fi
    transact && break
    sleep 0.01
  done
  ((attempt < RETRIES)) || {
    transaction_refusal
    exit 1
  }
  json_str _j1 "${JOB_ARG}"
  printf '{"event":"extended","job":%s,"expires":%s%s}\n' "${_j1}" "${expires}" "${EXTENDED_SEMAPHORES}"
}
