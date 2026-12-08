# ---------------------------------------------------------------- doctor
#
# A read-only invariant check over one snapshot. Every finding is one line
# as it is found; the last line states the basis (how many refs and records
# were read, at what clock) and the verdict. A store that cannot be read is
# a store-read error, exit 2, never "healthy". Diagnosis only: nothing here
# writes, and repair is the separate `recover --offline` command.
#
# Operational observations (#75) are separate from structural findings: Git
# lock files at the authority's locations, directories the caller's
# permissions would not let a writer create files in, and executable hooks.
# They go in the summary's `operational` list and change neither `healthy`
# nor the exit status. Presence and permission bits only: no lock file is
# opened, judged by age or removed, and no write is attempted.

DOC_FINDINGS=0
DOC_CHECKS='"record-decodes","job-ref-name","path-ref-missing","path-ref-elsewhere","path-ref-orphan","path-ref-stray","path-overlap","parent-missing","parent-expired","parent-holder","family-cycle","sem-meta","sem-gen","sem-record","sem-capacity","unknown-ref"'

finding() { # check subject detail -> one finding line on stdout
  local _j1 _j2 _j3
  json_str _j1 "$1"
  json_str _j2 "$2"
  json_str _j3 "$3"
  printf '{"event":"finding","check":%s,"subject":%s,"detail":%s}\n' "${_j1}" "${_j2}" "${_j3}"
  DOC_FINDINGS=$((DOC_FINDINGS + 1))
}

doctor_path_overlap() { # path ancestor job ancestor-job
  finding path-overlap "$3" "live path '$1' overlaps '$2' owned by job $4"
}

doctor_lock_record() { # subject oid -> decoded lock or a diagnostic finding
  validate_record "$2" lock && return 0
  finding record-decodes "$1" "record ${2}: ${RECORD_ERROR}"
  return 1
}

doctor_slot_record() { # subject oid name job -> 0 when the record decodes as a slot of that semaphore for that job
  local v bad=0
  validate_record "$2" slot || {
    finding sem-record "$1" "slot record ${2}: ${RECORD_ERROR}"
    return 1
  }
  field_v v "$2" semaphore
  [[ "${v}" == "$3" ]] || {
    finding sem-record "$1" "slot record ${2} names semaphore '${v}'"
    bad=1
  }
  field_v v "$2" job
  [[ "${v}" == "$4" ]] || {
    finding sem-record "$1" "slot record ${2} names job '${v}'"
    bad=1
  }
  return "${bad}"
}

doctor_meta_record() { # name oid -> 0 when the record decodes as semaphore metadata; a misnamed one still counts
  local v
  validate_record "$2" meta || {
    finding sem-record "$1" "meta record ${2}: ${RECORD_ERROR}"
    return 1
  }
  field_v v "$2" semaphore
  [[ "${v}" == "$1" ]] || finding sem-record "$1" "meta record names semaphore '${v}'"
  return 0
}

doctor_hook_policy() { # VAR -> report the configured hooks without invoking any
  local configured rc directory hook executables=() _j1 _j2 joined
  # These read-only commands inspect the store's local configuration, with the
  # same environment isolation as its object operations but no hook override.
  # All object/index/ref operations use g(), which overrides core.hooksPath.
  configured="$(store_git --git-dir="${STORE}" config --path --get core.hooksPath 2>&1)"
  rc=$?
  if ((rc == 1)); then
    _j1=null
  elif ((rc == 0)); then
    json_str _j1 "${configured}"
  else
    store_error "cannot inspect hook configuration: ${configured}"
  fi
  directory="$(store_git --git-dir="${STORE}" rev-parse --path-format=absolute --git-path hooks 2>&1)" || store_error "cannot inspect hook directory: ${directory}"
  for hook in reference-transaction post-index-change; do
    if [[ -f "${directory}/${hook}" && -x "${directory}/${hook}" ]]; then
      executables+=("\"${hook}\"")
      DOC_HOOKS+=("${hook}")
    fi
  done
  DOC_HOOK_DIR="${directory}"
  local IFS=','
  joined="${executables[*]}"
  json_str _j2 "${directory}"
  printf -v "$1" '{"disabled":true,"fsmonitor_disabled":true,"configured_path":%s,"directory":%s,"executables":[%s]}' "${_j1}" "${_j2}" "${joined}"
}

observation() { # VAR check subject detail basis -> append one operational object to VAR
  local _ob1 _ob2
  json_str _ob1 "$3"
  json_str _ob2 "$4"
  printf -v "$1" '%s%s{"check":"%s","subject":%s,"detail":%s,"basis":"%s"}' "${!1}" "${!1:+,}" "$2" "${_ob1}" "${_ob2}" "$5"
}

doctor_operational() { # VAR -> the JSON array of operational observations; reads only file metadata
  local _do_out='' _do_rel _do_path _do_hook
  # Git takes these lock files with O_CREAT|O_EXCL, so any entry there, a dangling link included, stops a writer.
  for _do_rel in refs/locks/state.lock packed-refs.lock; do
    _do_path="${STORE}/${_do_rel}"
    if [[ -e "${_do_path}" || -L "${_do_path}" ]]; then
      observation _do_out lock-file "${_do_rel}" 'a Git lock file is present: a writer may be updating the store now, or one stopped without finishing; while it exists, writers that need it fail. doctor does not judge its owner or its age' observed
    fi
  done
  # Writers create objects in existing fan-out directories as well as under objects itself.
  local -a _do_dirs=(. objects refs refs/locks)
  for _do_path in "${STORE}"/objects/[0-9A-Fa-f][0-9A-Fa-f]; do
    _do_rel="${_do_path##*/}"
    [[ "${_do_rel}" == [0-9A-Fa-f][0-9A-Fa-f] ]] || continue
    _do_dirs+=("objects/${_do_rel}")
  done
  for _do_rel in "${_do_dirs[@]}"; do
    _do_path="${STORE}/${_do_rel}"
    [[ "${_do_rel}" != . ]] || _do_path="${STORE}"
    [[ -d "${_do_path}" ]] || continue
    if ! [[ -w "${_do_path}" && -x "${_do_path}" ]]; then
      observation _do_out access "${_do_rel}" 'the caller lacks write or search permission on this directory, so writers that create files in it would fail; inferred from permission checks, not a guarantee: ACLs, mounts and network filesystems can decide differently' inferred
    fi
  done
  for _do_hook in "${DOC_HOOKS[@]}"; do
    observation _do_out hook-executable "${_do_hook}" "an executable ${_do_hook} hook in ${DOC_HOOK_DIR}: git-locks disables hooks for its own store operations and never runs it, but other Git commands that write this store may" observed
  done
  printf -v "$1" '[%s]' "${_do_out}"
}

cmd_doctor() {
  ensure_snapshot
  local rows ref oid job name rest at refs_n=0 recs_n="${#BLOB[@]}" hook_policy DOC_HOOK_DIR=''
  local -a DOC_HOOKS=() # executable hooks this call reports in its operational findings
  doctor_hook_policy hook_policy
  local -A JOB_OID=() OID_JOBS=() PATHREF_OID=() EXPECTED_PATHREF=() JOB_OK=() LOCK_OK=()
  local -A SEM_META=() SEM_BARE_META=() SEM_GEN=() SEM_SLOT_OIDS=() SEM_SLOT_JOBS=() SEM_NAMES=()
  local jobs=() sems=() pathrefs=() all_paths=() p paths
  now_v at
  rows="$(refs_under "${NS}/")" # sorted, so findings come in a stable order
  while IFS=' ' read -r ref oid; do
    [[ -z "${ref}" ]] && continue
    refs_n=$((refs_n + 1))
    case "${ref}" in
      "${NS}"/jobs/*)
        job="${ref#"${NS}"/jobs/}"
        JOB_OID["${job}"]="${oid}"
        OID_JOBS["${oid}"]+="${job} "
        jobs+=("${job}")
        ;;
      "${NS}"/paths/*)
        PATHREF_OID["${ref}"]="${oid}"
        pathrefs+=("${ref}")
        ;;
      "${NS}"/dirs/*) ;; # a directory token: the last record that touched the directory; any object will do, the snapshot already checked it exists
      "${NS}"/sem/*)
        rest="${ref#"${NS}"/sem/}"
        name="${rest%%/*}"
        if [[ -z "${SEM_NAMES[${name}]+x}" ]]; then
          SEM_NAMES["${name}"]=1
          sems+=("${name}")
        fi
        if [[ "${rest}" != */* ]]; then
          # A bare sem/<name> entry is none of the semaphore's own entries: validate_relations reads metadata and
          # generation only from sem/<name>/meta and sem/<name>/gen (#213). validate_snapshot's ${rest#*/} split,
          # which returns the whole rest here, still decodes a bare sem/meta as a meta record and skips a bare
          # sem/gen, so doctor checks that record and accepts that entry.
          case "${rest}" in
            meta) SEM_BARE_META["${name}"]="${oid}" ;;
            gen) ;;
            *) finding unknown-ref "${ref}" 'a semaphore ref that is not meta, gen or a slot' ;;
          esac
          continue
        fi
        rest="${rest#*/}"
        case "${rest}" in
          meta) SEM_META["${name}"]="${oid}" ;;
          gen) SEM_GEN["${name}"]="${oid}" ;;
          slots/*)
            SEM_SLOT_OIDS["${name}"]+="${oid} "
            SEM_SLOT_JOBS["${name}"]+="${rest#slots/} "
            ;;
          *) finding unknown-ref "${ref}" 'a semaphore ref that is not meta, gen or a slot' ;;
        esac
        ;;
      *) finding unknown-ref "${ref}" 'a ref in the namespace that is not a job, path or semaphore ref' ;;
    esac
  done <<<"${rows}"

  # Job records decode and name their own job; collect every path they list.
  for job in "${jobs[@]}"; do
    oid="${JOB_OID[${job}]}"
    doctor_lock_record "${job}" "${oid}" || continue
    JOB_OK["${job}"]=1
    LOCK_OK["${oid}"]=1
    field_v rest "${oid}" job
    [[ "${rest}" == "${job}" ]] || finding job-ref-name "${job}" "the job ref points at a record for job '${rest}'"
    record_paths_v paths "${oid}"
    while [[ -n "${paths}" ]]; do
      p="${paths%%$'\n'*}"
      if [[ "${p}" == "${paths}" ]]; then paths=''; else paths="${paths#*$'\n'}"; fi
      [[ -n "${p}" ]] && all_paths+=("${p}")
    done
  done
  hash_paths "${all_paths[@]}"

  # Every listed path has a path ref pointing at this record; every path ref is listed by the record it points at.
  local have key
  for job in "${jobs[@]}"; do
    [[ -n "${JOB_OK[${job}]+x}" ]] || continue
    oid="${JOB_OID[${job}]}"
    record_paths_v paths "${oid}"
    while [[ -n "${paths}" ]]; do
      p="${paths%%$'\n'*}"
      if [[ "${p}" == "${paths}" ]]; then paths=''; else paths="${paths#*$'\n'}"; fi
      [[ -n "${p}" ]] || continue
      ref="${NS}/paths/${PATH_HASH[${p}]}"
      have="${PATHREF_OID[${ref}]:-}"
      if [[ -z "${have}" ]]; then
        finding path-ref-missing "${job}" "no path ref for '${p}': a claim on it would not see this lock"
      elif [[ "${have}" != "${oid}" ]]; then
        finding path-ref-elsewhere "${job}" "the path ref for '${p}' points at record ${have} (job ${OID_JOBS[${have}]:-of no job ref})"
      fi
      EXPECTED_PATHREF["${ref}|${oid}"]=1 # this record lists a path hashing to this ref
    done
  done
  for ref in "${pathrefs[@]}"; do # in ref order, from the sorted rows
    oid="${PATHREF_OID[${ref}]}"
    if [[ -z "${OID_JOBS[${oid}]+x}" ]]; then
      finding path-ref-orphan "${ref}" "points at record ${oid}, which no job ref points at: the path reads as held by nothing a release can name"
    elif [[ -n "${LOCK_OK[${oid}]+x}" ]] && key="${ref}|${oid}" && [[ -z "${EXPECTED_PATHREF[${key}]+x}" ]]; then
      finding path-ref-stray "${ref}" "points at record ${oid} (job ${OID_JOBS[${oid}]% }) which lists no path hashing to this ref"
    fi
  done

  check_path_overlaps doctor_path_overlap "${at}" "${jobs[@]}"

  # Families: the parent exists, is live, has the same holder, and the chain has no cycle.
  local parent pexp pholder holder cur steps
  for job in "${jobs[@]}"; do
    [[ -n "${JOB_OK[${job}]+x}" ]] || continue
    oid="${JOB_OID[${job}]}"
    field_v parent "${oid}" parent
    [[ -n "${parent}" ]] || continue
    if [[ -z "${JOB_OID[${parent}]+x}" ]]; then
      finding parent-missing "${job}" "names parent '${parent}', which has no job ref: a child cannot outlive its parent"
      continue
    fi
    [[ -n "${JOB_OK[${parent}]+x}" ]] || continue # its decoder already reported the corrupt parent
    field_v pexp "${JOB_OID[${parent}]}" expires
    ((${pexp:-0} > at)) || finding parent-expired "${job}" "parent '${parent}' expired at ${pexp:-0}; sweep removes both"
    field_v holder "${oid}" holder
    field_v pholder "${JOB_OID[${parent}]}" holder
    [[ "${holder}" == "${pholder}" ]] || finding parent-holder "${job}" "held by '${holder}' but parent '${parent}' is held by '${pholder}'"
    cur="${parent}"
    steps=0
    while [[ -n "${cur}" && -n "${JOB_OID[${cur}]+x}" ]] && ((steps <= ${#jobs[@]})); do
      if [[ "${cur}" == "${job}" ]]; then
        finding family-cycle "${job}" "its parent chain returns to itself"
        break
      fi
      field_v cur "${JOB_OID[${cur}]}" parent
      steps=$((steps + 1))
    done
  done

  # Semaphores: meta and gen exist, records decode, live slots fit the capacity.
  local cap live sjob soid slot_oids slot_jobs exp count
  for name in "${sems[@]}"; do
    cap=''
    if [[ -z "${SEM_META[${name}]+x}" ]]; then
      finding sem-meta "${name}" 'no meta ref: the semaphore has no capacity'
    elif doctor_meta_record "${name}" "${SEM_META[${name}]}"; then
      field_v cap "${SEM_META[${name}]}" capacity
    fi
    # A bare sem/meta's record is checked, never read as the capacity.
    if [[ -n "${SEM_BARE_META[${name}]+x}" ]]; then
      doctor_meta_record "${name}" "${SEM_BARE_META[${name}]}" || :
    fi
    [[ -n "${SEM_GEN[${name}]+x}" ]] || finding sem-gen "${name}" 'no gen ref: acquire and release cannot compare-and-swap'
    live=0
    slot_oids="${SEM_SLOT_OIDS[${name}]:-}"
    slot_jobs="${SEM_SLOT_JOBS[${name}]:-}"
    while [[ -n "${slot_oids}" ]]; do
      soid="${slot_oids%% *}"
      slot_oids="${slot_oids#* }"
      sjob="${slot_jobs%% *}"
      slot_jobs="${slot_jobs#* }"
      doctor_slot_record "${name}/${sjob}" "${soid}" "${name}" "${sjob}" || continue
      field_v exp "${soid}" expires
      if ((exp > at)); then
        count="${R_FIELD["${soid} count"]:-1}"
        if ((live > INTEGER_MAX - count)); then
          finding sem-capacity "${name}" 'live slot count overflows'
          break
        fi
        live=$((live + count))
      fi
    done
    if [[ -n "${cap}" ]] && ((live > cap)); then
      finding sem-capacity "${name}" "${live} live slots over a capacity of ${cap}"
    fi
  done

  local _j1 healthy=true operational
  ((DOC_FINDINGS == 0)) || healthy=false
  doctor_operational operational
  json_str _j1 "${STORE}"
  printf '{"event":"doctor","store":%s,"basis":{"refs":%s,"records":%s,"now":%s},"checks":[%s],"findings":%s,"healthy":%s,"hooks":%s,"operational":%s}\n' \
    "${_j1}" "${refs_n}" "${recs_n}" "${at}" "${DOC_CHECKS}" "${DOC_FINDINGS}" "${healthy}" "${hook_policy}" "${operational}"
  ((DOC_FINDINGS == 0))
}
