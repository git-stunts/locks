# ---------------------------------------------------------------- semaphores
#
# refs/locks/sem/<name>/meta holds the capacity; slots/<job> one record per
# holder; gen a token every transaction on the semaphore rewrites, so two
# acquirers who both counted "n of N live" contend on one compare-and-swap and
# exactly one commits. The other re-reads.

valid_capacity() { # VAR value: decimal_uint, and positive
  decimal_uint "$1" "$2" && [[ "${!1}" != 0 ]]
}

sem_meta_ref() { printf '%s/sem/%s/meta' "${NS}" "$1"; }
sem_gen_ref() { printf '%s/sem/%s/gen' "${NS}" "$1"; }
sem_slot_ref() { printf '%s/sem/%s/slots/%s' "${NS}" "$1" "$2"; }

sem_missing() { # name -> stderr line, exit 1
  local _j1
  json_str _j1 "$1"
  printf '{"event":"missing","semaphore":%s}\n' "${_j1}" >&2
  exit 1
}

sem_refusal() { # name reason [capacity live]
  local _j1
  json_str _j1 "$1"
  case "$2" in
    capacity) printf '{"event":"refused","reason":"capacity","semaphore":%s,"capacity":%s,"live":%s}\n' "${_j1}" "$3" "$4" >&2 ;;
    exists) printf '{"event":"refused","reason":"exists","semaphore":%s}\n' "${_j1}" >&2 ;;
    live) printf '{"event":"refused","reason":"live","semaphore":%s,"live":%s}\n' "${_j1}" "$4" >&2 ;;
    *) transaction_refusal ;;
  esac
}

gen_blob() { # VAR: a fresh generation token as a blob
  local at content
  now_v at
  content="$(printf 'generation %s %s %s' "${at}" "$$" "${RANDOM}${RANDOM}")"
  write_blob "$1" "${content}"
}

# Reads a semaphore into: SEM_CAP, SEM_META_OID, SEM_GEN_OID, SEM_LIVE, and parallel arrays
# SLOT_JOBS SLOT_OIDS SLOT_LIVE (1/0) SLOT_COUNTS SLOT_HOLDER SLOT_CLAIMED SLOT_EXPIRES SLOT_REMAINING.
sem_read() {      # name -> 0, or 1 when the semaphore does not exist
  ensure_snapshot # in this shell, so the $(…) reads below inherit one fresh snapshot instead of each taking their own
  local name="$1" mref gref rows ref oid at exp claimed slot_count
  mref="$(sem_meta_ref "${name}")"
  SEM_META_OID="$(ref_oid "${mref}")"
  [[ -n "${SEM_META_OID}" ]] || return 1
  SEM_CAP="$(field "${SEM_META_OID}" capacity)"
  valid_capacity SEM_CAP "${SEM_CAP}" || store_error "semaphore ${name} has an invalid capacity"
  gref="$(sem_gen_ref "${name}")"
  SEM_GEN_OID="$(ref_oid "${gref}")"
  SLOT_JOBS=()
  SLOT_OIDS=()
  SLOT_LIVE=()
  SLOT_COUNTS=()
  SLOT_HOLDER=()
  SLOT_CLAIMED=()
  SLOT_EXPIRES=()
  SLOT_REMAINING=()
  SEM_LIVE=0
  now_v at
  rows="$(refs_under "${NS}/sem/${name}/slots/")"
  while IFS=' ' read -r ref oid; do
    [[ -z "${ref}" ]] && continue
    SLOT_JOBS+=("$(field "${oid}" job)")
    SLOT_OIDS+=("${oid}")
    SLOT_HOLDER+=("$(field "${oid}" holder)")
    claimed="$(field "${oid}" claimed)"
    SLOT_CLAIMED+=("${claimed:-0}")
    exp="$(field "${oid}" expires)"
    exp="${exp:-0}"
    SLOT_EXPIRES+=("${exp}")
    slot_count="${R_FIELD["${oid} count"]:-1}"
    SLOT_COUNTS+=("${slot_count}")
    if ((exp > at)); then
      SLOT_LIVE+=(1)
      SLOT_REMAINING+=("$((exp - at))")
      SEM_LIVE=$((SEM_LIVE + slot_count))
    else
      SLOT_LIVE+=(0)
      SLOT_REMAINING+=(0)
    fi
  done <<<"${rows}"
  return 0
}

sem_plan_evict_expired() { # name [keep-job] -> plans deletes for expired slots, except keep-job's
  local i sref
  for i in "${!SLOT_JOBS[@]}"; do
    ((SLOT_LIVE[i])) && continue
    [[ "${SLOT_JOBS[${i}]}" == "${2:-}" ]] && continue
    sref="$(sem_slot_ref "$1" "${SLOT_JOBS[${i}]}")"
    plan_set "${sref}" "${SLOT_OIDS[${i}]}" '' || return 1
  done
}

sem_plan_generation() { # name -> include the generation and capacity in the current plan
  local gref newgen mref
  gref="$(sem_gen_ref "$1")"
  mref="$(sem_meta_ref "$1")"
  gen_blob newgen
  plan_set "${gref}" "${SEM_GEN_OID}" "${newgen}" || fail "${PLAN_CONFLICT}" 1
  plan_set "${mref}" "${SEM_META_OID}" '=' || fail "${PLAN_CONFLICT}" 1
  return 0
}

sem_transact() { # name -> commit the current semaphore plan
  sem_plan_generation "$1"
  transact && return 0
  return 2
}

sem_show_line() { # name, after sem_read -> one JSON line or the text block
  local i _j1 _j2 _j3 _j4 _j5 items=() IFS acq count_field
  for i in "${!SLOT_JOBS[@]}"; do
    ((SLOT_LIVE[i])) || continue
    json_str _j2 "${SLOT_JOBS[${i}]}"
    json_str _j3 "${SLOT_HOLDER[${i}]}"
    json_str _j4 "${SLOT_OIDS[${i}]}"
    acq="$(field "${SLOT_OIDS[${i}]}" acquisition)"
    json_str _j5 "${acq}"
    count_field=''
    ((SLOT_COUNTS[i] == 1)) || count_field=",\"count\":${SLOT_COUNTS[i]}"
    items+=("{\"job\":${_j2},\"holder\":${_j3},\"claimed\":${SLOT_CLAIMED[${i}]},\"expires\":${SLOT_EXPIRES[${i}]},\"remaining\":${SLOT_REMAINING[${i}]},\"record\":${_j4},\"acquisition\":${_j5}${count_field}}")
  done
  json_str _j1 "$1"
  IFS=','
  printf '{"semaphore":%s,"capacity":%s,"live":%s,"slots":[%s]}\n' "${_j1}" "${SEM_CAP}" "${SEM_LIVE}" "${items[*]}"
}

sem_acquire_once() { # name job holder ttl -> 0 acquired (line printed), 1 refused, 2 usage/missing, 3 past the wait deadline before a replan
  local attempt rc
  local GIT_ADMISSION_BUDGET=1
  for ((attempt = 0; attempt < RETRIES; attempt++)); do
    if ((attempt > 0)); then
      replan_allowed || return
    fi
    snapshot
    sem_acquire_attempt "$1" "$2" "$3" "$4"
    rc=$?
    ((rc == 2)) || return "${rc}"
    sleep 0.01
  done
  transaction_refusal
  return 1
}

sem_acquire_attempt() { # one read-plan-transact; 0 acquired, 1 refused, 2 stale
  local attempted_acquisition=''
  plan_reset
  plan_sem_acquire "$1" "$2" "$3" "$4" '' '' attempted_acquisition || return 1
  transact "${attempted_acquisition}" || return 2
  printf '%s\n' "${SEM_ACQUIRED_LINE}"
}

plan_sem_acquire() { # name job holder ttl acquisition-or-empty [count [acquisition-var]] -> append to plan
  ensure_snapshot    # in this shell, so the $(…) reads below inherit one fresh snapshot instead of each taking their own
  local name="$1" job="$2" holder="$3" ttl="$4" i at expires record oid _j1 _j2 _j3 _j4 _j5 own_oid='' own_live=0 slot_ref live_after acq="$5"
  local count="${6:-}" schema="${SLOT_SCHEMA}" count_field='' count_json=''
  now_v at
  expiry_v expires "${at}" "${ttl}"
  sem_read "${name}" || sem_missing "${name}"
  for i in "${!SLOT_JOBS[@]}"; do
    if [[ "${SLOT_JOBS[${i}]}" == "${job}" ]]; then
      own_oid="${SLOT_OIDS[${i}]}"
      if ((SLOT_LIVE[i])); then
        own_live="${SLOT_COUNTS[i]}"
      fi
      ((own_live)) && [[ -z "${acq}" ]] && acq="$(field "${own_oid}" acquisition)" # a refresh keeps the acquisition; a re-acquire after expiry mints one
    fi
  done
  [[ -n "${acq}" ]] || new_acquisition acq
  if [[ -z "${count}" ]]; then
    count=1
    ((own_live == 0)) || count="${own_live}"
  fi
  if ((count > SEM_CAP - (SEM_LIVE - own_live))); then
    sem_refusal "${name}" capacity "${SEM_CAP}" "${SEM_LIVE}"
    return 1
  fi
  if ((count > 1)); then
    schema="${WEIGHTED_SLOT_SCHEMA}"
    printf -v count_field '\ncount: %s' "${count}"
    printf -v count_json ',"count":%s' "${count}"
  fi
  record="$(printf 'schema: %s\nsemaphore: %s\njob: %s\nholder: %s\nclaimed: %s\nexpires: %s\nacquisition: %s%s' "${schema}" "${name}" "${job}" "${holder}" "${at}" "${expires}" "${acq}" "${count_field}")"
  write_blob oid "${record}"
  sem_plan_evict_expired "${name}" "${job}" || fail "${PLAN_CONFLICT}" 1
  slot_ref="$(sem_slot_ref "${name}" "${job}")"
  if [[ -n "${own_oid}" ]]; then
    plan_set "${slot_ref}" "${own_oid}" "${oid}" || fail "${PLAN_CONFLICT}" 1 # live or expired: one transition, old to new
  else
    plan_set "${slot_ref}" '' "${oid}" || fail "${PLAN_CONFLICT}" 1
  fi
  live_after=$((SEM_LIVE - own_live + count))
  sem_plan_generation "${name}"
  json_str _j1 "${name}"
  json_str _j2 "${job}"
  json_str _j3 "${holder}"
  json_str _j4 "${oid}"
  json_str _j5 "${acq}"
  printf -v SEM_ACQUIRED_LINE '{"event":"acquired","semaphore":%s,"job":%s,"holder":%s,"claimed":%s,"expires":%s,"live":%s,"capacity":%s,"record":%s,"acquisition":%s%s}' \
    "${_j1}" "${_j2}" "${_j3}" "${at}" "${expires}" "${live_after}" "${SEM_CAP}" "${_j4}" "${_j5}" "${count_json}"
  [[ -z "${7:-}" ]] || printf -v "$7" '%s' "${acq}"
  return 0
}

sem_release_once() { # name job [record] [acquisition] -> 0 released or nothing to release; 1 only when the race never settles
  local attempt rc
  for ((attempt = 0; attempt < RETRIES; attempt++)); do
    snapshot
    sem_release_attempt "$1" "$2" "${3:-}" "${4:-}"
    rc=$?
    ((rc == 2)) || return "${rc}"
    sleep 0.01
  done
  transaction_refusal
  return 1
}

sem_release_attempt() { # one read-plan-transact; 0 done, 2 lost the race
  ensure_snapshot       # in this shell, so the $(…) reads below inherit one fresh snapshot instead of each taking their own
  local name="$1" job="$2" want_record="$3" want_acquisition="$4" i own_oid='' own_live=0 _j1 _j2 live_after slot_ref
  sem_read "${name}" || sem_missing "${name}"
  for i in "${!SLOT_JOBS[@]}"; do
    if [[ "${SLOT_JOBS[${i}]}" == "${job}" ]]; then
      own_oid="${SLOT_OIDS[${i}]}"
      if ((SLOT_LIVE[i])); then
        own_live="${SLOT_COUNTS[i]}"
      fi
    fi
  done
  json_str _j1 "${name}"
  json_str _j2 "${job}"
  if [[ -z "${own_oid}" ]]; then
    printf '{"event":"nothing","semaphore":%s,"job":%s}\n' "${_j1}" "${_j2}"
    return 0
  fi
  local own_acq
  own_acq="$(field "${own_oid}" acquisition)"
  if [[ (-n "${want_record}" && "${want_record}" != "${own_oid}") || (-n "${want_acquisition}" && "${want_acquisition}" != "${own_acq}") ]]; then
    printf '{"event":"nothing","semaphore":%s,"job":%s,"reason":"superseded"}\n' "${_j1}" "${_j2}"
    return 0
  fi
  live_after=$((SEM_LIVE - own_live))
  plan_reset
  sem_plan_evict_expired "${name}" "${job}" || fail "${PLAN_CONFLICT}" 1
  slot_ref="$(sem_slot_ref "${name}" "${job}")"
  plan_set "${slot_ref}" "${own_oid}" '' || fail "${PLAN_CONFLICT}" 1
  sem_transact "${name}" || return 2
  printf '{"event":"released","semaphore":%s,"job":%s,"live":%s,"capacity":%s}\n' "${_j1}" "${_j2}" "${live_after}" "${SEM_CAP}"
}

sem_args() { # parses sem arguments into SA_VERB SA_NAME SA_JOB SA_HOLDER SA_TTL SA_CAPACITY SA_RECORD SA_ACQ; runs before the store is resolved
  (($# > 0)) || usage
  local verb="$1" name='' job='' holder='' ttl="${DEFAULT_TTL}" wait=0 capacity='' record='' acquisition=''
  shift
  case "${verb}" in
    list) (($# == 0)) || usage ;;
    create | acquire | release | show | delete)
      (($# > 0)) || usage
      name="$1"
      shift
      valid_job "${name}" || fail "semaphore name '${name}' must match [A-Za-z0-9][A-Za-z0-9._-]*" 2
      ;;
    *) usage ;;
  esac
  while (($# > 0)); do
    # Per-verb allowlist, from each sem synopsis in sub_usage_text: a verb refuses any option it would otherwise
    # parse and ignore, before the store is discovered, created or read, as for every subcommand usage error.
    case "${verb} $1" in
      'create --capacity' | 'acquire --job' | 'acquire --holder' | 'acquire --ttl' | 'acquire --wait') ;;
      'release --job' | 'release --record' | 'release --acquisition') ;;
      'acquire --record' | 'acquire --acquisition')
        # Release-only guards: an acquire that parsed and ignored them would refresh a slot the caller may no longer own.
        fail "$1 is a release guard; sem acquire does not accept it" 2
        ;;
      *' --job' | *' --holder' | *' --ttl' | *' --wait' | *' --capacity' | *' --record' | *' --acquisition')
        fail "sem ${verb} does not accept $1" 2
        ;;
      *) ;;
    esac
    case "$1" in
      --job)
        [[ $# -ge 2 ]] || usage
        job="$2"
        shift 2
        ;;
      --holder)
        [[ $# -ge 2 ]] || usage
        holder="$2"
        shift 2
        ;;
      --ttl)
        [[ $# -ge 2 ]] || usage
        ttl="$2"
        shift 2
        ;;
      --wait)
        [[ $# -ge 2 ]] || usage
        wait="$2"
        shift 2
        ;;
      --capacity)
        [[ $# -ge 2 ]] || usage
        capacity="$2"
        shift 2
        ;;
      --record)
        [[ $# -ge 2 ]] || usage
        valid_oid "$2" || fail '--record is an object id' 2
        record="$2"
        shift 2
        ;;
      --acquisition)
        [[ $# -ge 2 ]] || usage
        valid_holder "$2" || fail '--acquisition must be a nonempty UTF-8 line' 2
        acquisition="$2"
        shift 2
        ;;
      *) usage ;;
    esac
  done
  case "${verb}" in
    create)
      valid_capacity capacity "${capacity}" || fail '--capacity is a decimal integer from 1 through 9223372036854775807' 2
      ;;
    acquire)
      [[ -n "${job}" && -n "${holder}" ]] || usage
      valid_job "${job}" || fail "job id '${job}' must match [A-Za-z0-9][A-Za-z0-9._-]*" 2
      valid_ttl ttl "${ttl}" || fail '--ttl is a positive number of seconds' 2
      valid_holder "${holder}" || fail 'holder must be one valid UTF-8 line' 2
      decimal_uint wait "${wait}" || fail '--wait is a decimal integer from 0 through 9223372036854775807 seconds' 2
      wait_deadline "${wait}" # the wait starts here: sem_acquire_with_wait does not sample the wait clock again before its first pass
      ttl_in_range "${ttl}"
      ;;
    release)
      [[ -n "${job}" ]] || usage
      valid_job "${job}" || fail "job id '${job}' must match [A-Za-z0-9][A-Za-z0-9._-]*" 2
      ;;
    *) ;;
  esac
  SA_VERB="${verb}"
  SA_NAME="${name}"
  SA_JOB="${job}"
  SA_HOLDER="${holder}"
  SA_TTL="${ttl}"
  SA_CAPACITY="${capacity}"
  SA_RECORD="${record}"
  SA_ACQ="${acquisition}"
}

cmd_sem() {
  local verb="${SA_VERB}" name="${SA_NAME}" job="${SA_JOB}" holder="${SA_HOLDER}" ttl="${SA_TTL}"
  local capacity="${SA_CAPACITY}" record="${SA_RECORD}" acquisition="${SA_ACQ}" _j1
  case "${verb}" in
    list)
      local rows ref oid
      rows="$(refs_under "${NS}/sem/")"
      while IFS=' ' read -r ref oid; do
        name="${ref#"${NS}"/sem/}"
        [[ "${name#*/}" == meta ]] || continue # not */meta: that also matches the slot of a job named meta
        name="${name%/meta}"
        sem_read "${name}" || continue
        sem_show_line "${name}"
      done <<<"${rows}"
      return 0
      ;;
    create)
      local at meta gen mref gref content attempt created=0
      for ((attempt = 0; attempt < RETRIES; attempt++)); do
        ((attempt == 0)) || snapshot
        if sem_read "${name}"; then
          sem_refusal "${name}" exists
          exit 1
        fi
        now_v at
        content="$(printf 'schema: %s\nsemaphore: %s\ncapacity: %s\ncreated: %s' "${SEM_SCHEMA}" "${name}" "${capacity}" "${at}")"
        write_blob meta "${content}"
        gen_blob gen
        mref="$(sem_meta_ref "${name}")"
        gref="$(sem_gen_ref "${name}")"
        plan_reset
        plan_set "${mref}" '' "${meta}"
        plan_set "${gref}" '' "${gen}"
        if transact; then
          created=1
          break
        fi
        sleep 0.01
      done
      ((created)) || {
        transaction_refusal
        exit 1
      }
      json_str _j1 "${name}"
      printf '{"event":"created","semaphore":%s,"capacity":%s}\n' "${_j1}" "${capacity}"
      ;;
    acquire)
      W_SEM="${name}"
      W_JOB="${job}"
      W_HOLDER="${holder}"
      W_TTL="${ttl}"
      local scratch rc
      scratch="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-sem.XXXXXX" 2>&1)" || fail "cannot create a temporary directory: ${scratch}" # mktemp's words go in the line, never raw on stderr
      # A slot committed by a publication terminated at its budget expires at its TTL.
      PUBLISH_SCRATCH="${scratch}/publish"
      sem_acquire_with_wait "${scratch}/error"
      rc=$?
      rm -rf -- "${scratch}"
      ((rc == 0)) || exit "${rc}"
      printf '%s\n' "${ACQUIRED_LINE}"
      ;;
    release)
      sem_release_once "${name}" "${job}" "${record}" "${acquisition}" || exit 1
      ;;
    show)
      sem_read "${name}" || sem_missing "${name}"
      sem_show_line "${name}"
      ;;
    delete)
      local attempt deleted=0 i mref gref sref
      for ((attempt = 0; attempt < RETRIES; attempt++)); do
        snapshot
        sem_read "${name}" || sem_missing "${name}"
        if ((SEM_LIVE > 0)); then
          sem_refusal "${name}" live "${SEM_CAP}" "${SEM_LIVE}"
          exit 1
        fi
        plan_reset
        mref="$(sem_meta_ref "${name}")"
        gref="$(sem_gen_ref "${name}")"
        plan_set "${mref}" "${SEM_META_OID}" ''
        plan_set "${gref}" "${SEM_GEN_OID}" ''
        for i in "${!SLOT_JOBS[@]}"; do
          sref="$(sem_slot_ref "${name}" "${SLOT_JOBS[${i}]}")"
          plan_set "${sref}" "${SLOT_OIDS[${i}]}" ''
        done
        if transact; then
          deleted=1
          break
        fi
        sleep 0.01
      done
      ((deleted)) || {
        transaction_refusal
        exit 1
      }
      json_str _j1 "${name}"
      printf '{"event":"deleted","semaphore":%s}\n' "${_j1}"
      ;;
    *) usage ;;
  esac
}
