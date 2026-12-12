# ---------------------------------------------------------------- the snapshot
#
# One root ref, one recursive tree read, and one cat-file --batch. The root
# identifies an immutable coherent state even when another writer publishes
# during the read. A transaction compares that root before publishing its
# successor. Unreadable or legacy state is never reported as "free".

declare -A REF_OID=()   # ref -> oid
declare -A BLOB=()      # oid -> record text
declare -A R_PARSED=()  # oid -> 1 once parsed
declare -A R_FIELD=()   # "oid key" -> value, for the header lines before paths: (first occurrence wins); values are stored whole, so no byte in one can read as a delimiter
declare -A R_PATHS=()   # oid -> the path lines, newline separated
declare -A R_INVALID=() # oid -> structural parse error (duplicate field, header line without ': '); validate_record reports it
SNAP_LOADED=0
DIAGNOSTIC_READ=0

capture_text() { # COMMAND... -> retain the configured record-capture location
  capture_text_at "${TMPDIR:-/tmp}" "$@"
}

capture_text_at() ( # directory COMMAND... -> complete non-NUL output, or plain error detail and nonzero status
  # Command substitution and ordinary read discard NUL bytes. Capture bytes in
  # a private file first, then use NUL as read's delimiter to detect them.
  local directory="$1" temporary='' text='' rc read_rc
  shift
  temporary="$(mktemp "${directory}/git-locks-read.XXXXXXXX" 2>&1)" || {
    printf 'cannot prepare text capture: %s' "${temporary}"
    return 2
  }
  trap 'rm -f -- "${temporary}"' EXIT
  trap 'exit 129' HUP
  trap 'exit 130' INT
  trap 'exit 143' TERM
  "$@" >"${temporary}" 2>&1
  rc=$?
  IFS= read -r -d '' text <"${temporary}"
  read_rc=$?
  if ((read_rc == 0)); then
    printf 'input contains a NUL byte'
    ((rc != 0)) || rc=2
    return "${rc}"
  fi
  ((read_rc == 1)) || {
    printf 'cannot read text capture (status %s)' "${read_rc}"
    return 2
  }
  printf '%s' "${text}"
  return "${rc}"
)

parse_record() { # oid -> R_FIELD["oid key"] and R_PATHS[oid] from BLOB[oid], once per shell; parameter expansion only, no fork
  [[ -n "${R_PARSED[$1]+x}" ]] && return 0
  local text="${BLOB[$1]:-}" line key paths='' in_paths=0
  if ! valid_utf8 "${text}"; then
    R_INVALID["$1"]='record is not valid UTF-8'
    R_PARSED["$1"]=1
    return 0
  fi
  while [[ -n "${text}" ]]; do
    line="${text%%$'\n'*}"
    if [[ "${line}" == "${text}" ]]; then text=''; else text="${text#*$'\n'}"; fi
    if ((in_paths)); then
      paths+="${line}"$'\n'
    elif [[ "${line}" == 'paths:' ]]; then
      in_paths=1
    elif [[ "${line}" == *': '* ]]; then
      key="${line%%: *}"
      if [[ -n "${R_FIELD["$1 ${key}"]+x}" ]]; then
        R_INVALID["$1"]="duplicate field ${key}"
      else
        R_FIELD["$1 ${key}"]="${line#*: }"
      fi
    else
      R_INVALID["$1"]='invalid header line'
    fi
  done
  R_PARSED["$1"]=1
  R_PATHS["$1"]="${paths%$'\n'}"
  test_hooks_enabled && [[ -n "${GIT_LOCKS_TRACE:-}" ]] && printf 'parse %s\n' "$1" >>"${GIT_LOCKS_TRACE}"
  return 0
}

valid_state_entry_name() {
  [[ "$1" =~ ^[A-Za-z0-9][A-Za-z0-9._/-]*$ && "/$1/" != *'/../'* && "/$1/" != *'/./'* && "$1" != *'//'* ]]
}

snapshot_batch() { # object IDs -> one cat-file batch
  if ((GIT_ADMISSION_BUDGET == 0)); then
    printf '%s\n' "$@" | sort -u | capture_text g cat-file --batch
  else
    # Open the record capture before staging input so failure preserves its diagnostic.
    capture_text snapshot_budgeted_batch "$@"
  fi
}

snapshot_budgeted_batch() (
  # Finish the producer before starting Git. An inherited input descriptor
  # can then neither block a writer nor delay the timeout of a batch read.
  local batch_path
  batch_path="$(mktemp "${TMPDIR:-/tmp}/git-locks-batch.XXXXXXXX")" || return 2
  trap 'rm -f -- "${batch_path}"' EXIT
  trap 'exit 129' HUP
  trap 'exit 130' INT
  trap 'exit 143' TERM
  printf '%s\n' "$@" | sort -u >"${batch_path}" || return 2
  g cat-file --batch <"${batch_path}"
)

snapshot() {
  NOW_CACHED='' # a lost publication or a new wait attempt needs a fresh lease clock
  local -A refs=() blobs=()
  local rows ref oid oids=() rc mode kind path symref root_target
  # A Git helper can outlive its parent. Keep bounded calls' stdout and
  # stderr on a regular file so an inherited writer cannot hold this
  # command substitution open after the budgeted Git process is reaped.
  local read_git=(g)
  if ((GIT_ADMISSION_BUDGET)); then
    local directory="${TMPDIR:-/tmp}"
    # Preflight precedes command scratch allocation. Spool only Git metadata in
    # a private system temp file if the configured location is unavailable.
    # Records and command scratch still require the configured directory.
    [[ -d "${directory}" && -w "${directory}" && -x "${directory}" ]] || directory=/tmp
    read_git=(capture_text_at "${directory}" g)
  fi
  rows="$("${read_git[@]}" for-each-ref --format='%(refname) %(objectname) %(symref)' "${NS}/" 2>&1)"
  rc=$?
  ((rc == 0)) || store_error "for-each-ref exited ${rc}: ${rows}"
  # Enumeration omits dangling and cyclic symbolic refs. Inspect the root
  # itself without following it before treating an omitted root as absent.
  root_target="$("${read_git[@]}" symbolic-ref --quiet --no-recurse "${STATE_REF}" 2>&1)"
  rc=$?
  ((rc != 0)) || store_error 'state authority must use a direct ref, not a symbolic ref'
  [[ ${rc} == 1 && -z "${root_target}" ]] || store_error "cannot inspect state root: ${root_target}"
  STATE_OID=''
  while IFS=' ' read -r ref oid symref; do
    [[ -z "${ref}" ]] && continue
    valid_oid "${oid}" || store_error "for-each-ref line does not parse: ${ref} ${oid}"
    [[ -z "${symref}" ]] || store_error 'state authority must use direct refs, not symbolic refs'
    if [[ "${ref}" != "${STATE_REF}" ]]; then
      ((SNAP_LEGACY_ALLOWED)) || store_error 'legacy per-ref state: stop all writers, then run git locks migrate --offline'
      refs["${ref}"]="${oid}"
      oids+=("${oid}")
      continue
    fi
    [[ -z "${STATE_OID}" ]] || store_error 'duplicate state root'
    STATE_OID="${oid}"
  done <<<"${rows}"
  if [[ -n "${STATE_OID}" ]]; then
    ((${#refs[@]} == 0)) || store_error 'state root and legacy refs coexist; restore the store before use'
    kind="$("${read_git[@]}" cat-file -t "${STATE_OID}" 2>&1)" || store_error "cannot read state root: ${kind}"
    [[ "${kind}" == tree ]] || store_error 'state root is not a tree'
    rows="$("${read_git[@]}" ls-tree -r "${STATE_OID}" 2>&1)" || store_error "cannot read state tree: ${rows}"
    local line meta
    # Split on the first tab only: ls-tree does not quote spaces, so reading
    # the name as an IFS field would strip leading and trailing spaces and
    # accept "jobs/a " as "jobs/a" before the entry-name rule sees it.
    while IFS= read -r line; do
      [[ -n "${line}" ]] || continue
      [[ "${line}" == *$'\t'* ]] || store_error 'state tree line does not parse'
      meta="${line%%$'\t'*}"
      path="${line#*$'\t'}"
      mode="${meta%% *}"
      meta="${meta#* }"
      kind="${meta%% *}"
      oid="${meta#* }"
      [[ "${mode}" == 100644 && "${kind}" == blob ]] || store_error 'state entries must be ordinary record blobs'
      valid_oid "${oid}" || store_error 'invalid state entry object id'
      valid_state_entry_name "${path}" || store_error 'invalid state entry name'
      ref="${NS}/${path}"
      [[ -z "${refs[${ref}]+x}" ]] || store_error 'duplicate state entry'
      refs["${ref}"]="${oid}"
      oids+=("${oid}")
    done <<<"${rows}"
  fi
  if ((${#oids[@]} > 0)); then
    local out
    out="$(
      snapshot_batch "${oids[@]}" 2>&1
      rc=$?
      printf x # preserve trailing newlines on success and failure
      exit "${rc}"
    )"
    rc=$?
    ((rc == 0)) || store_error "cat-file --batch exited ${rc}: ${out%x}"
    out="${out%x}"
    local header size body nl
    # read -N over the captured text is linear; slicing ${out:pos:size} copies from pos every time and is quadratic in the store
    while IFS= read -r header; do
      [[ "${header}" =~ ^([0-9a-f]+)\ blob\ ([0-9]+)$ ]] || store_error "cat-file --batch header does not parse: ${header}"
      oid="${BASH_REMATCH[1]}"
      size="${BASH_REMATCH[2]}"
      body=''
      ((size > 0)) && { IFS= read -r -N "${size}" body || store_error "cat-file --batch object ${oid} is short"; }
      IFS= read -r -N 1 nl || nl=''
      [[ "${nl}" == $'\n' ]] || store_error "cat-file --batch object ${oid} is not newline terminated"
      blobs["${oid}"]="${body}"
    done <<<"${out%$'\n'}"
    for oid in "${oids[@]}"; do
      [[ -n "${blobs[${oid}]+x}" ]] || store_error "object ${oid} named by a ref is missing from the store"
    done
  fi
  REF_OID=()
  BLOB=()
  R_PARSED=()
  R_FIELD=()
  R_PATHS=()
  R_INVALID=()
  for ref in "${!refs[@]}"; do REF_OID["${ref}"]="${refs[${ref}]}"; done
  for oid in "${!blobs[@]}"; do BLOB["${oid}"]="${blobs[${oid}]}"; done
  SNAP_LOADED=1
  ((DIAGNOSTIC_READ)) || validate_snapshot
  test_hooks_enabled && [[ -n "${GIT_LOCKS_TRACE:-}" ]] && printf 'snapshot %s\n' "${#refs[@]}" >>"${GIT_LOCKS_TRACE}"
  test_gate "${GIT_LOCKS_PAUSE_AFTER_READ:-}" # tests force an interleaving between a read and what follows it
}

test_gate() { # file-or-empty: when set, say so in <file>.ready and wait here until the file exists; tests only
  test_hooks_enabled && [[ -n "$1" ]] || return 0
  # The test waits for this before racing us: a sleep would let the racer win before we had read and planned.
  # A FIFO the test made gets one line per pass, and the write blocks until the test reads it; the gate then
  # waits for its release with no real-time cap (the test, or its suite's job limit, ends the wait).
  # Otherwise the marker is a file the test must poll for, and the gate gives up after 30 s.
  local waited=0 cap=600
  if [[ -p "$1.ready" ]]; then
    printf 'ready\n' >"$1.ready"
    cap=-1
  else
    : >"$1.ready"
  fi
  until [[ -e "$1" ]] || ((cap >= 0 && waited >= cap)); do
    sleep 0.05
    waited=$((waited + 1))
  done
  return 0
}

ensure_snapshot() { ((SNAP_LOADED)) || snapshot; }

ref_oid() { # ref -> oid or empty
  ensure_snapshot
  printf '%s' "${REF_OID[$1]:-}"
}

field_v() { # VAR oid key: set VAR to the value of `key:` in the record's header (before paths:), empty when absent; no fork, so the parse memoises in this shell
  ensure_snapshot
  parse_record "$2"
  printf -v "$1" '%s' "${R_FIELD["$2 $3"]:-}"
}

field() { # oid key -> the value on stdout; inside $(…) the parse happens in the subshell, so hot paths use field_v
  local v
  field_v v "$1" "$2"
  printf '%s' "${v}"
}

record_paths_v() { # VAR oid: set VAR to the paths, newline separated; no fork
  ensure_snapshot
  parse_record "$2"
  printf -v "$1" '%s' "${R_PATHS[$2]:-}"
}

record_paths() { # oid -> paths, one per line
  local v
  record_paths_v v "$1"
  [[ -n "${v}" ]] && printf '%s\n' "${v}"
  return 0
}

refs_under() { # prefix -> "ref oid" lines, sorted by ref, from the snapshot
  ensure_snapshot
  local ref
  for ref in "${!REF_OID[@]}"; do
    if [[ "${ref}" == "$1"* ]]; then
      printf '%s %s\n' "${ref}" "${REF_OID[${ref}]}" || return 1
    fi
  done | sort
}

job_refs() { refs_under "${NS}/jobs/"; }

D_HOLDER=''
D_JOB=''
D_EXPIRES=0
D_REMAINING=0
D_STATE=''
D_NOTE=''
D_NOTE_JSON='' # ',"note":<json>' when the record has one, else empty: splice it after the holder

describe() { # oid -> D_HOLDER D_JOB D_EXPIRES D_REMAINING D_STATE D_NOTE D_NOTE_JSON; no fork
  field_v D_HOLDER "$1" holder
  field_v D_NOTE "$1" note
  D_NOTE_JSON=''
  if [[ -n "${D_NOTE}" ]]; then
    local _dn
    json_str _dn "${D_NOTE}"
    D_NOTE_JSON=",\"note\":${_dn}"
  fi
  field_v D_JOB "$1" job
  local exp at
  field_v exp "$1" expires
  D_EXPIRES="${exp:-0}"
  now_v at
  D_REMAINING=$((D_EXPIRES - at))
  ((D_REMAINING < 0)) && D_REMAINING=0
  if ((D_EXPIRES > at)); then D_STATE='live'; else D_STATE='expired'; fi
}

in_list() { # needle list...
  local needle="$1" item
  shift
  for item in "$@"; do [[ "${item}" == "${needle}" ]] && return 0; done
  return 1
}

write_blob() {  # VAR CONTENT: write CONTENT as a blob, seed the snapshot with it, set VAR to its oid
  local written # not `oid`: printf -v writes to the caller's variable of that name, which a local would shadow
  written="$(printf '%s\n' "$2" | g hash-object -w --stdin 2>&1)" || store_write_error "could not write the record: ${written}"
  valid_oid "${written}" || store_write_error "hash-object returned an invalid record id: ${written}"
  ensure_snapshot
  BLOB["${written}"]="$2"$'\n'
  printf -v "$1" '%s' "${written}"
}
