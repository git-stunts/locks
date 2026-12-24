# ---------------------------------------------------------- offline recovery
# docs/decisions/offline-recovery.md: repair only damage that grants nothing,
# refuse anything ambiguous. --offline is the operator's assertion that every
# client is stopped. Order: classify, then refuse or report clean (no writes);
# otherwise back up, verify, write a pending receipt, re-check the root, remove
# allowed lock files, build one successor tree, publish it once against the
# root that was read, check it with doctor, and write the final receipt.

RECOVER_OFFLINE=0
RECOVER_BACKUP=''
RECOVER_RECEIPT=''
RV_REFUSALS=()         # one pre-encoded refusal line per reason
RV_LOCKS=()            # lock files the procedure may remove
declare -A RV_SET=()   # ref -> the oid it gets
declare -A RV_DEL=()   # ref -> 1 when it is removed
declare -A RV_GEN=()   # semaphore -> 1 when its generation token is replaced
declare -A RV_CLASS=() # repaired class -> 1
RV_FILES=0
RV_BYTES=0
RV_MANIFEST=''
RV_REFS=''
RV_DIR=''           # the store's physical directory
RV_SELF=0           # 1 when that directory is the subject repository's own Git directory
RV_DOCTOR_HEALTHY=0 # 1 when doctor's findings are none or only parent-expired

recover_args() { # the arguments of recover; runs before the store is resolved, so nothing is read without --offline
  local seen_backup=0
  while (($# > 0)); do
    case "$1" in
      --offline) RECOVER_OFFLINE=1 ;;
      --backup)
        if (($# < 2)) || [[ -z "$2" ]]; then fail 'recover: --backup needs a directory' 2; fi
        ((seen_backup == 0)) || fail 'recover: --backup given twice' 2
        seen_backup=1
        RECOVER_BACKUP="$2"
        shift
        ;;
      *) fail "recover: unknown argument $1; usage: git locks recover --offline --backup <dir>" 2 ;;
    esac
    shift
  done
  ((RECOVER_OFFLINE)) || fail 'recovery requires stopped clients: git locks recover --offline --backup <dir>' 2
  ((seen_backup)) || fail 'recover needs --backup <dir>: a new directory outside the store for its copy' 2
}

recover_backup_path() { # make RECOVER_BACKUP absolute and check it is new and outside the store
  local path="${RECOVER_BACKUP}" parent name parent_phys store_phys
  [[ "${path}" != *$'\n'* ]] || fail 'recover: the backup path must not contain a newline' 2
  while [[ "${path}" != / && "${path}" == */ ]]; do path="${path%/}"; done
  [[ "${path}" == */* ]] || path="./${path}"
  parent="${path%/*}"
  parent="${parent:-/}"
  name="${path##*/}"
  [[ -n "${name}" && "${name}" != . && "${name}" != .. ]] || fail "recover: the backup path must name a new directory: ${RECOVER_BACKUP}" 2
  # The sentinel keeps a trailing newline in a physical path, so it is refused rather than silently stripped.
  parent_phys="$(builtin cd -P -- "${parent}" 2>/dev/null && pwd -P && printf x)" || fail "recover: the backup's parent directory does not exist: ${parent}" 2
  parent_phys="${parent_phys%x}"
  parent_phys="${parent_phys%$'\n'}"
  [[ "${parent_phys}" != *$'\n'* ]] || fail 'recover: the backup path must not contain a newline' 2
  store_physical
  store_phys="${RV_DIR}"
  RECOVER_BACKUP="${parent_phys%/}/${name}"
  RECOVER_RECEIPT="${RECOVER_BACKUP}.receipt.json"
  [[ ! -e "${RECOVER_BACKUP}" && ! -L "${RECOVER_BACKUP}" ]] || fail "recover: the backup path already exists: ${RECOVER_BACKUP}" 2
  [[ ! -e "${RECOVER_RECEIPT}" && ! -L "${RECOVER_RECEIPT}" ]] || fail "recover: the receipt path already exists: ${RECOVER_RECEIPT}" 2
  [[ "${RECOVER_BACKUP}" != "${store_phys}" && "${RECOVER_BACKUP}" != "${store_phys}/"* ]] || fail 'recover: the backup must be outside the store' 2
}

store_physical() { # pin STORE to its physical directory (RV_DIR) and set RV_SELF
  local store_phys
  store_phys="$(builtin cd -P -- "${STORE}" && pwd -P && printf x)" || store_error "cannot resolve the store directory: ${STORE}"
  store_phys="${store_phys%x}"
  store_phys="${store_phys%$'\n'}"
  [[ "${store_phys}" != *$'\n'* ]] || store_error 'the physical store path must not contain a newline'
  # Every later read, copy, scan and write uses the physical directory, so moving a link that selected the
  # store cannot make an offline command check one store and write another.
  RV_DIR="${store_phys}"
  STORE="${store_phys}"
  recover_self
}

space_kib_v() { # NEED AVAIL measured-dir target-dir: KiB the first uses and KiB free where the second lives
  # On failure (1) each variable holds what du or df printed, for the refusal to quote.
  local _sk_need _sk_avail
  _sk_need="$(du -sk -- "$3" 2>/dev/null)" && _sk_need="${_sk_need%%[[:space:]]*}" || _sk_need=''
  _sk_avail="$(df -Pk -- "$4" 2>/dev/null)" && _sk_avail="${_sk_avail##*$'\n'}" && read -r _ _ _ _sk_avail _ <<<"${_sk_avail}" || _sk_avail=''
  printf -v "$1" '%s' "${_sk_need}"
  printf -v "$2" '%s' "${_sk_avail}"
  # An unknown size or free space is not room enough: the caller refuses rather than write on a guess.
  decimal_uint "$1" "${_sk_need}" && decimal_uint "$2" "${_sk_avail}"
}

recover_self() { # RV_SELF=1 when the store is physically the subject's own Git directory, whatever name selected it
  local common
  RV_SELF=0
  [[ "${STORE_SELF}" == false ]] || RV_SELF=1
  common="$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null && printf x)" || return 0 # outside a repository
  common="${common%x}"
  common="${common%$'\n'}"
  common="$(builtin cd -P -- "${common}" 2>/dev/null && pwd -P && printf x)" || return 0
  common="${common%x}"
  [[ "${common%$'\n'}" != "${RV_DIR}" ]] || RV_SELF=1
}

recover_refuse() { # class subject detail
  local _j1 _j2
  json_str _j1 "$2"
  json_str _j2 "$3"
  RV_REFUSALS+=("{\"event\":\"refused\",\"reason\":\"recovery\",\"class\":\"$1\",\"subject\":${_j1},\"detail\":${_j2}}")
}

recover_refused() { # print every refusal and exit 1
  local line
  for line in "${RV_REFUSALS[@]}"; do printf '%s\n' "${line}" >&2; done
  exit 1
}

recover_legacy_store() {
  store_error 'legacy per-ref state: stop all writers, then run git locks migrate --offline'
}

recover_nul_is_only_in_reservations() { # OID_TO_ENTRIES from the root listing
  local -n _rv_entries="$1"
  local oid detail path sem_entry found=0
  # The failed batch only tells us that some blob held a NUL. Read the blobs
  # individually on this refusal path to learn which entry roles name them.
  for oid in "${!_rv_entries[@]}"; do
    if detail="$(capture_text g cat-file blob "${oid}" 2>&1)"; then continue; fi
    [[ "${detail}" == 'input contains a NUL byte' ]] || return 1
    found=1
    while IFS= read -r path; do
      case "${path}" in
        '' | jobs/* | paths/*) ;;
        sem/*)
          sem_entry="${path#sem/}"
          [[ "${sem_entry#*/}" == slots/* ]] || return 1
          ;;
        *) return 1 ;;
      esac
    done <<<"${_rv_entries[${oid}]}"
  done
  ((found))
}

recover_unreadable() { # the store cannot be read: name the class from what Git can still see
  local detail="$1" rows root='' others=0 complete=1 ref oid mode kind path
  rows="$(g for-each-ref --format='%(refname) %(objectname)' "${NS}/" 2>&1)" || store_error "for-each-ref failed: ${rows}"
  while IFS=' ' read -r ref oid; do
    [[ -n "${ref}" ]] || continue
    if [[ "${ref}" != "${NS}/"* ]] || ! valid_oid "${oid}"; then
      complete=0 # Git's warning may describe a ref omitted from the listing.
      continue
    fi
    if [[ "${ref}" == "${STATE_REF}" ]]; then root="${oid}"; else others=$((others + 1)); fi
  done <<<"${rows}"
  if [[ -n "${root}" ]] && ((others > 0)); then
    recover_refuse incomplete-migration "${NS}" "the state root and ${others} legacy refs coexist: restore the backup taken before migration and migrate again"
    return
  fi
  local symbolic status
  symbolic="$(g symbolic-ref --quiet --no-recurse "${STATE_REF}" 2>&1)"
  status=$?
  if [[ -z "${root}" ]]; then
    if ((status == 1 && complete && others > 0)) && [[ -z "${symbolic}" ]]; then
      recover_legacy_store
    fi
    recover_refuse other "${STATE_REF}" "${detail}"
    return
  fi
  if ((status == 0)); then
    recover_refuse other "${STATE_REF}" "${detail}"
    return
  fi
  if ! g cat-file -e "${root}" 2>/dev/null; then
    recover_refuse missing-object "${STATE_REF}" "the root ${root} cannot be read"
    return
  fi
  kind="$(g cat-file -t "${root}" 2>&1)"
  if [[ "${kind}" != tree ]]; then
    recover_refuse other "${STATE_REF}" "${detail}"
    return
  fi
  if ! rows="$(g ls-tree -r "${root}" 2>&1)"; then
    recover_refuse missing-object "${STATE_REF}" "a subtree of the root cannot be read: ${rows}"
    return
  fi
  local -A where=()
  while IFS=$'\t' read -r mode path; do
    [[ -n "${mode}" ]] || continue
    oid="${mode##* }"
    where["${oid}"]+="${path}"$'\n'
  done <<<"${rows}"
  if ((${#where[@]} > 0)); then
    rows="$(printf '%s\n' "${!where[@]}" | g cat-file --batch-check='%(objectname) %(objecttype)' 2>&1)" || store_error "cat-file --batch-check failed: ${rows}"
    while IFS=' ' read -r oid kind; do
      [[ "${kind}" == missing ]] || continue
      while IFS= read -r path; do
        [[ -z "${path}" ]] || recover_refuse missing-object "${path}" "object ${oid} is missing from the store"
      done <<<"${where[${oid}]}"
    done <<<"${rows}"
  fi
  ((${#RV_REFUSALS[@]} == 0)) || return
  if [[ "${detail}" == *'NUL byte'* ]] && recover_nul_is_only_in_reservations where; then
    recover_refuse malformed-record "${STATE_REF}" "a record holds a NUL byte, so its expiry cannot be read: ${detail}"
  else
    recover_refuse other "${STATE_REF}" "${detail}"
  fi
}

recover_expiry_v() { # VAR oid: the single expires value in a record's header; 1 when it is not exactly one decimal line
  local _rx_text="${BLOB[$2]:-}" _rx_line _rx_value='' _rx_count=0
  valid_utf8 "${_rx_text}" || return 1
  while [[ -n "${_rx_text}" ]]; do
    _rx_line="${_rx_text%%$'\n'*}"
    if [[ "${_rx_line}" == "${_rx_text}" ]]; then _rx_text=''; else _rx_text="${_rx_text#*$'\n'}"; fi
    [[ "${_rx_line}" != 'paths:' ]] || break
    [[ "${_rx_line}" == expires:* ]] || continue
    _rx_count=$((_rx_count + 1))
    _rx_value="${_rx_line#expires: }"
    [[ "${_rx_value}" != "${_rx_line}" ]] || return 1
  done
  ((_rx_count == 1)) && decimal_uint "$1" "${_rx_value}"
}

recover_parents_v() { # VAR oid: every parent header value in a record's header, one per line; 1 when there are several
  local _rp_text="${BLOB[$2]:-}" _rp_line _rp_out='' _rp_count=0
  while [[ -n "${_rp_text}" ]]; do
    _rp_line="${_rp_text%%$'\n'*}"
    if [[ "${_rp_line}" == "${_rp_text}" ]]; then _rp_text=''; else _rp_text="${_rp_text#*$'\n'}"; fi
    [[ "${_rp_line}" != 'paths:' ]] || break
    [[ "${_rp_line}" == parent:* ]] || continue
    _rp_count=$((_rp_count + 1))
    _rp_line="${_rp_line#parent:}"
    _rp_out+="${_rp_line# }"$'\n'
  done
  printf -v "$1" '%s' "${_rp_out}"
  ((_rp_count < 2))
}

recover_doctor() { # refuse every doctor finding the procedure does not repair
  local out rc line check subject detail class extra _j1
  out="$(cmd_doctor)"
  rc=$?
  ((rc < 2)) || exit 2                                                   # doctor already printed the store error
  if test_hooks_enabled && [[ -n "${GIT_LOCKS_DOCTOR_APPEND:-}" ]]; then # tests: lines read as if doctor printed them
    extra="$(cat -- "${GIT_LOCKS_DOCTOR_APPEND}")" || fail 'GIT_LOCKS_DOCTOR_APPEND must name a readable file' 2
    out+=$'\n'"${extra}"
  fi
  RV_DOCTOR_HEALTHY=1
  while IFS= read -r line; do
    [[ "${line}" == '{"event":"finding"'* ]] || continue # the doctor line, or a blank
    [[ "${line}" == '{"event":"finding","check":"parent-expired",'* ]] || RV_DOCTOR_HEALTHY=0
    if ! [[ "${line}" =~ ^\{\"event\":\"finding\",\"check\":\"([a-z-]+)\",\"subject\":(\"([^\"\\]|\\.)*\"),\"detail\":(\"([^\"\\]|\\.)*\")\}$ ]]; then
      json_str _j1 "${line}" # a finding this parser cannot read is refused, never skipped
      RV_REFUSALS+=("{\"event\":\"refused\",\"reason\":\"recovery\",\"class\":\"other\",\"subject\":\"doctor\",\"detail\":\"unreadable doctor finding: ${_j1:1}}")
      continue
    fi
    check="${BASH_REMATCH[1]}"
    subject="${BASH_REMATCH[2]}"
    detail="${BASH_REMATCH[4]}"
    case "${check}" in
      record-decodes | sem-record | path-ref-missing | path-ref-elsewhere | path-ref-orphan | path-ref-stray | parent-expired) continue ;;
      path-overlap) class=ambiguous-ownership ;;
      *) class=other ;;
    esac
    # subject and detail are already JSON strings from doctor
    RV_REFUSALS+=("{\"event\":\"refused\",\"reason\":\"recovery\",\"class\":\"${class}\",\"subject\":${subject},\"detail\":\"${check}: ${detail:1}}")
  done <<<"${out}"
}

recover_plan() { # classify records and the path index; plan repairs without writing anything
  local at ref oid job parent exp error p paths rest name kind
  local -A job_oid=() named=() has_child=() parents=() valid=() remove=() expected=() owner=()
  local all=()
  now_v at
  for ref in "${!REF_OID[@]}"; do
    [[ "${ref}" == "${NS}"/jobs/* ]] || continue
    job="${ref#"${NS}"/jobs/}"
    oid="${REF_OID[${ref}]}"
    job_oid["${job}"]="${oid}"
    named["${oid}"]=1
    # Every parent header counts, not just the first the parser keeps: each names a job that must stay.
    recover_parents_v parent "${oid}" || parents["${job}"]=1
    while IFS= read -r p; do
      [[ -z "${p}" ]] || has_child["${p}"]=1
    done <<<"${parent}"
  done
  for job in "${!job_oid[@]}"; do
    oid="${job_oid[${job}]}"
    if validate_record "${oid}" lock; then
      [[ "${R_FIELD["${oid} job"]}" != "${job}" ]] || valid["${job}"]="${oid}" # job-ref-name is doctor's refusal
      continue
    fi
    error="${RECORD_ERROR}"
    if [[ -n "${parents[${job}]+x}" ]]; then
      recover_refuse malformed-record "jobs/${job}" "record ${oid}: ${error}; it has more than one parent header, so its family is ambiguous"
    elif ! recover_expiry_v exp "${oid}"; then
      recover_refuse malformed-record "jobs/${job}" "record ${oid}: ${error}; its expiry cannot be read, so it may still be live"
    elif ((exp > at)); then
      recover_refuse malformed-record "jobs/${job}" "record ${oid}: ${error}; it expires at ${exp}, after ${at}, so it may still be live"
    elif [[ -n "${has_child[${job}]+x}" ]]; then
      recover_refuse malformed-record "jobs/${job}" "record ${oid}: ${error}; another job names it as parent, and removing it would change a family"
    else
      remove["${oid}"]=1
      RV_CLASS["malformed-record"]=1
    fi
  done
  # Semaphores: a malformed expired slot is removed and its generation replaced; meta records are never repaired.
  for ref in "${!REF_OID[@]}"; do
    [[ "${ref}" == "${NS}"/sem/* ]] || continue
    oid="${REF_OID[${ref}]}"
    rest="${ref#"${NS}"/sem/}"
    name="${rest%%/*}"
    kind="${rest#*/}"
    case "${kind}" in
      meta)
        if ! validate_record "${oid}" meta; then
          recover_refuse other "sem/${name}/meta" "meta record ${oid}: ${RECORD_ERROR}; a capacity cannot be derived"
        elif [[ "${R_FIELD["${oid} semaphore"]}" != "${name}" ]]; then
          recover_refuse other "sem/${name}/meta" "meta record ${oid} names another semaphore"
        fi
        ;;
      slots/*)
        job="${kind#slots/}"
        if validate_record "${oid}" slot; then
          [[ "${R_FIELD["${oid} semaphore"]}" == "${name}" && "${R_FIELD["${oid} job"]}" == "${job}" ]] \
            || recover_refuse other "sem/${name}/${kind}" "slot record ${oid} names another semaphore or job"
          continue
        fi
        error="${RECORD_ERROR}"
        if recover_expiry_v exp "${oid}" && ((exp <= at)); then
          RV_DEL["${ref}"]=1
          RV_GEN["${name}"]=1
          RV_CLASS["malformed-record"]=1
        else
          recover_refuse malformed-record "sem/${name}/${kind}" "slot record ${oid}: ${error}; it may still be live"
        fi
        ;;
      *) ;; # gen tokens are opaque; doctor refuses unknown semaphore entries
    esac
  done
  # The path index is derived from the valid job records.
  for job in "${!valid[@]}"; do
    record_paths_v paths "${valid[${job}]}"
    while IFS= read -r p; do all+=("${p}"); done <<<"${paths}"
  done
  hash_paths "${all[@]}"
  for job in "${!valid[@]}"; do
    oid="${valid[${job}]}"
    record_paths_v paths "${oid}"
    while IFS= read -r p; do
      ref="${NS}/paths/${PATH_HASH[${p}]}"
      if [[ -n "${expected[${ref}]+x}" && "${expected[${ref}]}" != "${oid}" ]]; then
        recover_refuse ambiguous-ownership "paths/${PATH_HASH[${p}]}" "jobs ${owner[${ref}]} and ${job} both list '${p}'"
        continue
      fi
      expected["${ref}"]="${oid}"
      owner["${ref}"]="${job}"
    done <<<"${paths}"
  done
  for ref in "${!REF_OID[@]}"; do
    oid="${REF_OID[${ref}]}"
    case "${ref}" in
      "${NS}"/jobs/*) [[ -z "${remove[${oid}]+x}" ]] || RV_DEL["${ref}"]=1 ;;
      "${NS}"/paths/*)
        if [[ -n "${remove[${oid}]+x}" && -n "${expected[${ref}]+x}" ]]; then # a valid job lists the path: point it there
          RV_SET["${ref}"]="${expected[${ref}]}"
          RV_CLASS["path-index"]=1
        elif [[ -n "${remove[${oid}]+x}" ]]; then
          RV_DEL["${ref}"]=1
        elif [[ "${expected[${ref}]:-}" == "${oid}" ]]; then
          :
        elif [[ -n "${named[${oid}]+x}" ]]; then # names a current job record that does not list this path
          if [[ -n "${expected[${ref}]+x}" ]]; then RV_SET["${ref}"]="${expected[${ref}]}"; else RV_DEL["${ref}"]=1; fi
          RV_CLASS["path-index"]=1
        elif recover_expiry_v exp "${oid}" && ((exp <= at)); then # an orphan whose record has expired
          if [[ -n "${expected[${ref}]+x}" ]]; then RV_SET["${ref}"]="${expected[${ref}]}"; else RV_DEL["${ref}"]=1; fi
          RV_CLASS["path-index"]=1
        else
          recover_refuse ambiguous-ownership "${ref#"${NS}"/}" "points at record ${oid}, which no job entry names and which may still be live: the release or the job entry was lost, and the store cannot say which"
        fi
        ;;
      *) ;;
    esac
  done
  for ref in "${!expected[@]}"; do
    [[ "${REF_OID[${ref}]:-}" != "${expected[${ref}]}" ]] || continue
    RV_SET["${ref}"]="${expected[${ref}]}"
    RV_CLASS["path-index"]=1
  done
}

recover_lock_scan() { # VAR: every *.lock under the store with its identity, one per line; RV_LOCKS gets the removable ones
  local _rl_list='' _rl_file _rl_rel _rl_tmp _rl_id _rl_hash _rl_format='%d:%i %Y %s'
  _rl_tmp="$(mktemp "${TMPDIR:-/tmp}/git-locks-recover.XXXXXX" 2>/dev/null)" || store_error 'cannot create a temporary file'
  if ! find "${RV_DIR}" -name '*.lock' -print0 >"${_rl_tmp}" 2>/dev/null; then
    rm -f -- "${_rl_tmp}"
    store_error 'cannot search the store for lock files'
  fi
  stat -c '%i' -- "${_rl_tmp}" >/dev/null 2>&1 || _rl_format='' # BSD stat
  RV_LOCKS=()
  while IFS= read -r -d '' _rl_file; do
    _rl_rel="${_rl_file#"${RV_DIR}"/}"
    # Identity, not just the name: a lock file replaced at the same path is another writer's.
    if [[ -n "${_rl_format}" ]]; then
      _rl_id="$(stat -c "${_rl_format}" -- "${_rl_file}" 2>&1)" || _rl_id="unreadable: ${_rl_id}"
    else
      _rl_id="$(stat -f '%d:%i %m %z' -- "${_rl_file}" 2>&1)" || _rl_id="unreadable: ${_rl_id}"
    fi
    _rl_hash=''
    if [[ -f "${_rl_file}" && ! -L "${_rl_file}" ]]; then
      _rl_hash="$(g hash-object --no-filters -- "${_rl_file}" 2>&1)" || _rl_hash="unreadable: ${_rl_hash}"
    fi
    printf -v _rl_rel '%q' "${_rl_rel}"
    _rl_list+="${_rl_rel} ${_rl_id} ${_rl_hash}"$'\n'
    _rl_rel="${_rl_file#"${RV_DIR}"/}"
    if [[ ! -f "${_rl_file}" || -L "${_rl_file}" ]]; then
      recover_refuse lock-residue "${_rl_rel}" 'not a regular lock file'
    elif [[ "${_rl_rel}" == refs/locks/* ]]; then
      RV_LOCKS+=("${_rl_file}")
    elif [[ "${_rl_rel}" == packed-refs.lock ]] && ((RV_SELF == 0)); then
      RV_LOCKS+=("${_rl_file}")
    elif [[ "${_rl_rel}" == packed-refs.lock ]]; then
      recover_refuse lock-residue "${_rl_rel}" "in a self-mode store it may belong to the project's own Git, which the offline assertion does not cover"
    else
      recover_refuse lock-residue "${_rl_rel}" 'only lock files under refs/locks/, and packed-refs.lock in a dedicated store, are removed'
    fi
  done <"${_rl_tmp}"
  rm -f -- "${_rl_tmp}"
  printf -v "$1" '%s' "${_rl_list}"
}

recover_manifest() ( # dir -> the manifest on stdout, then a "files bytes" line; 1 on a special file or a read error
  local dir="$1" entry info mode size target n=0 i=0 files=() hashes=() line work format='%a %s'
  local -a entries=() infos=()
  work="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-manifest.XXXXXX" 2>/dev/null)" || exit 1
  trap 'rm -rf -- "${work}"' EXIT
  builtin cd -P -- "${dir}" || exit 1
  # Each step writes a file and is checked, so a failed find, stat or hash is never a short manifest.
  find . -print0 >"${work}/found" || exit 1
  sort -z "${work}/found" >"${work}/entries" || exit 1
  mapfile -d '' -t entries <"${work}/entries"
  ((${#entries[@]} > 0)) || exit 1
  stat -c '%a' . >/dev/null 2>&1 || format='' # BSD stat
  if [[ -n "${format}" ]]; then
    xargs -0 stat -c "${format}" -- <"${work}/entries" >"${work}/infos" || exit 1
  else
    xargs -0 stat -f '%Lp %z' -- <"${work}/entries" >"${work}/infos" || exit 1
  fi
  mapfile -t infos <"${work}/infos"
  ((${#infos[@]} == ${#entries[@]})) || exit 1
  for entry in "${entries[@]}"; do
    [[ "${entry}" != *$'\n'* ]] || exit 1
    [[ -L "${entry}" || ! -f "${entry}" ]] || files+=("${entry}")
  done
  if ((${#files[@]} > 0)); then
    printf '%s\n' "${files[@]}" >"${work}/files" || exit 1
    g -C "${PWD}" hash-object --no-filters --stdin-paths <"${work}/files" >"${work}/hashes" || exit 1
    mapfile -t hashes <"${work}/hashes"
    ((${#hashes[@]} == ${#files[@]})) || exit 1
  fi
  local bytes=0
  for ((n = 0; n < ${#entries[@]}; n++)); do
    entry="${entries[${n}]}"
    info="${infos[${n}]}"
    mode="${info%% *}"
    size="${info#* }"
    if [[ -L "${entry}" ]]; then
      # The sentinel keeps a trailing newline in the target; %q makes any target one unambiguous word.
      target="$(readlink -- "${entry}" && printf x)" || exit 1
      target="${target%x}"
      printf -v target '%q' "${target%$'\n'}"
      line="l ${target}"
    elif [[ -d "${entry}" ]]; then
      line="d ${mode}"
    elif [[ -f "${entry}" ]]; then
      line="f ${mode} ${size} ${hashes[${i}]}"
      i=$((i + 1))
      bytes=$((bytes + size))
    else
      exit 1 # a FIFO, socket or device file is never copied
    fi
    printf '%s %s\n' "${line}" "${entry}"
  done
  printf '%s %s\n' "${#files[@]}" "${bytes}"
)

recover_backup() { # copy the store, verify the copy, and set RV_FILES RV_BYTES RV_MANIFEST
  local before after need avail result
  before="$(recover_manifest "${RV_DIR}")" || {
    recover_refuse backup "${STORE}" 'the store holds a special file or cannot be read; nothing was copied'
    recover_refused
  }
  if ! space_kib_v need avail "${RV_DIR}" "${RECOVER_BACKUP%/*}/"; then
    recover_refuse backup "${RECOVER_BACKUP}" "cannot measure the store (du: '${need}') or the free space (df: '${avail}'); nothing was copied"
    recover_refused
  fi
  if ((need > avail)); then
    recover_refuse backup "${RECOVER_BACKUP}" "the backup needs ${need} KiB and its filesystem has ${avail} KiB free; nothing was copied"
    recover_refused
  fi
  if ! result="$(cp -PRp -- "${RV_DIR}" "${RECOVER_BACKUP}" 2>&1)"; then
    recover_refuse backup "${RECOVER_BACKUP}" "the copy failed and is left for inspection; the store is untouched: ${result}"
    recover_refused
  fi
  after=''
  [[ -L "${RECOVER_BACKUP}" || ! -d "${RECOVER_BACKUP}" ]] || after="$(recover_manifest "${RECOVER_BACKUP}")"
  if [[ "${after}" != "${before}" ]]; then
    recover_refuse backup "${RECOVER_BACKUP}" 'the copy differs from the store and is left for inspection; the store is untouched'
    recover_refused
  fi
  read -r RV_FILES RV_BYTES <<<"${before##*$'\n'}"
  RV_MANIFEST="$(printf '%s\n' "${before}" | g hash-object --stdin 2>&1)" || store_error "cannot hash the backup manifest: ${RV_MANIFEST}"
}

recover_receipt() { # status [repaired-root]: write the receipt by rename, then print it
  local line _j1 _j2 _j3 root=null classes='' class tmp
  json_str _j1 "${STORE}"
  json_str _j2 "${RECOVER_BACKUP}"
  json_str _j3 "${RECOVER_RECEIPT}"
  [[ -z "${STATE_OID}" ]] || root="\"${STATE_OID}\""
  for class in lock-residue malformed-record path-index; do # sorted
    [[ -z "${RV_CLASS[${class}]+x}" ]] || classes+="\"${class}\","
  done
  line="{\"event\":\"recovery\",\"status\":\"$1\",\"store\":${_j1},\"backup\":${_j2},\"receipt\":${_j3},\"root\":${root},\"files\":${RV_FILES},\"bytes\":${RV_BYTES},\"manifest\":\"${RV_MANIFEST}\",\"classes\":[${classes%,}]"
  if (($# > 1)); then
    if [[ -n "$2" ]]; then line+=",\"repaired_root\":\"$2\""; else line+=',"repaired_root":null'; fi
  fi
  line+='}'
  tmp="${RECOVER_RECEIPT}.$$.tmp"
  { printf '%s\n' "${line}" >"${tmp}" && mv -f -- "${tmp}" "${RECOVER_RECEIPT}"; } 2>/dev/null || {
    rm -f -- "${tmp}"
    store_write_error "cannot write the receipt ${RECOVER_RECEIPT}"
  }
  printf '%s\n' "${line}"
}

recover_healthy() { # doctor on the published store: healthy, or only parent-expired findings
  local out rc line
  out="$(
    SNAP_LOADED=0
    snapshot
    cmd_doctor
  )"
  rc=$?
  ((rc == 0)) && return 0
  ((rc == 1)) || return 1
  while IFS= read -r line; do
    [[ "${line}" != '{"event":"finding",'* || "${line}" == '{"event":"finding","check":"parent-expired",'* ]] || return 1
  done <<<"${out}"
}

cmd_recover() {
  local probe locks_before locks_after refs_now ref next token input rc changes=0
  recover_backup_path
  SNAP_LEGACY_ALLOWED=1 # read as migrate does, to tell legacy refs beside a root from a legacy store
  DIAGNOSTIC_READ=1
  # Probe the read in a subshell, so an unreadable store becomes a named refusal rather than an exit.
  # shellcheck disable=SC2329 # the override is called by snapshot inside the subshell
  if ! probe="$(
    store_error() {
      printf '%s' "$1" >&3
      exit 2
    }
    snapshot 3>&1 >/dev/null
  )"; then
    recover_unreadable "${probe}"
    recover_refused
  fi
  # The baseline is listed before the planning read: a root that moves during that read differs from it at the recheck.
  RV_REFS="$(g for-each-ref --format='%(refname) %(objectname)' "${NS}/" 2>&1)" || store_error "for-each-ref failed: ${RV_REFS}"
  snapshot
  if [[ -z "${STATE_OID}" ]] && ((${#REF_OID[@]} > 0)); then
    recover_legacy_store
  fi
  SNAP_LEGACY_ALLOWED=0
  recover_doctor
  recover_plan
  recover_lock_scan locks_before
  ((${#RV_LOCKS[@]} == 0)) || RV_CLASS["lock-residue"]=1
  # Plan the entry changes now, before any backup, so a contradiction is a refusal that writes nothing.
  # Generation tokens are new objects and are planned only after the receipt.
  plan_reset
  for ref in "${!RV_DEL[@]}"; do
    plan_set "${ref}" "${REF_OID[${ref}]}" '' || recover_refuse other "${ref#"${NS}"/}" "${PLAN_CONFLICT}"
  done
  for ref in "${!RV_SET[@]}"; do
    plan_set "${ref}" "${REF_OID[${ref}]:-}" "${RV_SET[${ref}]}" || recover_refuse other "${ref#"${NS}"/}" "${PLAN_CONFLICT}"
  done
  ((${#RV_REFUSALS[@]} == 0)) || recover_refused
  changes=$((${#RV_SET[@]} + ${#RV_DEL[@]} + ${#RV_GEN[@]}))
  if ((changes == 0 && ${#RV_LOCKS[@]} == 0)); then
    # Clean needs two witnesses: an empty plan and a doctor with no finding but parent-expired.
    if ((RV_DOCTOR_HEALTHY == 0)); then
      recover_refuse other "${STATE_REF}" 'doctor reports findings that no repair addresses, so the store is not clean; run git locks doctor'
      recover_refused
    fi
    local _j1 root=null
    json_str _j1 "${STORE}"
    [[ -z "${STATE_OID}" ]] || root="\"${STATE_OID}\""
    printf '{"event":"recovery","status":"clean","store":%s,"root":%s}\n' "${_j1}" "${root}"
    return 0
  fi
  recover_backup
  recover_receipt pending
  # The assertion is the proof that clients stopped; these checks only catch a writer it missed.
  refs_now="$(g for-each-ref --format='%(refname) %(objectname)' "${NS}/" 2>&1)" || refs_now="unreadable: ${refs_now}"
  recover_lock_scan locks_after
  RV_REFUSALS=()
  if [[ "${refs_now}" != "${RV_REFS}" || "${locks_after}" != "${locks_before}" ]]; then
    recover_refuse concurrent-writer "${STATE_REF}" 'the root or a lock file changed after the backup: a client is still running'
    recover_receipt refused
    recover_refused
  fi
  if ((${#RV_LOCKS[@]} > 0)) && ! rm -f -- "${RV_LOCKS[@]}" 2>/dev/null; then
    recover_receipt failed
    store_write_error 'cannot remove a stale lock file'
  fi
  next="${STATE_OID}"
  if ((changes > 0)); then
    for ref in "${!RV_GEN[@]}"; do
      # gen_blob's own write failure would exit with the receipt still pending; write the token here instead.
      now_v token
      if ! token="$(printf 'generation %s %s %s\n' "${token}" "$$" "${RANDOM}${RANDOM}" | g hash-object -w --stdin 2>&1)" \
        || ! valid_oid "${token}"; then
        recover_receipt failed
        store_write_error "could not write a semaphore generation token: ${token}"
      fi
      plan_set "${NS}/sem/${ref}/gen" "${REF_OID["${NS}/sem/${ref}/gen"]}" "${token}" || {
        recover_receipt failed
        store_write_error "${PLAN_CONFLICT}"
      }
    done
    next="$(state_tree 2>&1)" || {
      recover_receipt failed
      store_write_error "could not build the repaired state tree: ${next}"
    }
    test_gate "${GIT_LOCKS_PAUSE_BEFORE_COMMIT:-}" # tests interrupt or race the repair here
    publication_input_v input "${next}"
    TRANSACT_ERR="$(printf '%s' "${input}" | g -c core.filesRefLockTimeout=0 -c core.packedRefsTimeout=0 update-ref --no-deref --stdin 2>&1)"
    rc=$?
    if ((rc != 0)); then
      if publication_conflict; then
        recover_refuse concurrent-writer "${STATE_REF}" "the root moved during the repair; nothing was published: ${TRANSACT_ERR}"
        recover_receipt refused
        recover_refused
      fi
      recover_receipt failed
      store_write_error "could not publish the repaired root: ${TRANSACT_ERR}"
    fi
  fi
  if ! recover_healthy; then
    recover_receipt failed "${next}"
    store_write_error 'the repaired store does not pass git locks doctor; restore the backup'
  fi
  recover_receipt repaired "${next}"
}
