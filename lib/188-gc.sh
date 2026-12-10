# ------------------------------------------------------ offline maintenance
# docs/decisions/storage-lifecycle.md: pruning runs only with every client
# stopped, and --offline is the operator's assertion of that; the tool cannot
# detect a running client. Order: refuse self mode and lock files, read and
# validate the whole store, require a healthy doctor and room to repack, then
# measure, retire the dirs/ entries that alone keep an object (one publication
# against the root that was read), run git gc --prune=now, check the result
# and measure again. Every failure is one error line and exit 2.

gc_args() { # the arguments of gc; runs before the store is resolved, so nothing is read without --offline
  local offline=0
  while (($# > 0)); do
    case "$1" in
      --offline) offline=1 ;;
      *) fail "gc: unknown argument $1; usage: git locks gc --offline" 2 ;;
    esac
    shift
  done
  ((offline)) || fail 'maintenance requires stopped clients: git locks gc --offline' 2
}

count_lines_v() { # VAR COMMAND...: the number of lines COMMAND prints; store-read when it fails
  local _cl_n _cl_scratch _cl_err=''
  _cl_scratch="$(mktemp "${TMPDIR:-/tmp}/git-locks-count.XXXXXX")" || store_error 'cannot create a temporary file'
  # Git's own diagnostic goes into the one error line, never onto stderr beside it.
  if ! _cl_n="$("${@:2}" 2>"${_cl_scratch}" | wc -l)"; then
    IFS= read -r -d '' _cl_err <"${_cl_scratch}"
    rm -f -- "${_cl_scratch}"
    while [[ "${_cl_err}" == *$'\n' ]]; do _cl_err="${_cl_err%$'\n'}"; done
    store_error "git ${3} failed while counting objects: ${_cl_err}"
  fi
  rm -f -- "${_cl_scratch}"
  _cl_n="${_cl_n//[[:space:]]/}"
  decimal_uint "$1" "${_cl_n}" || store_error "cannot count objects: '${_cl_n}'"
}

objects_json_v() { # VAR: the store's object counts and size as the objects JSON object
  local _oj_rows _oj_line _oj_var _oj_total _oj_reach
  local _oj_loose='' _oj_packed='' _oj_size='' _oj_pack_size='' _oj_garbage_size=''
  _oj_rows="$(g count-objects -v 2>&1)" || store_error "count-objects failed: ${_oj_rows}"
  while IFS= read -r _oj_line; do
    case "${_oj_line%%: *}" in
      count) _oj_var=_oj_loose ;;
      in-pack) _oj_var=_oj_packed ;;
      size) _oj_var=_oj_size ;;
      size-pack) _oj_var=_oj_pack_size ;;
      size-garbage) _oj_var=_oj_garbage_size ;;
      *) continue ;;
    esac
    decimal_uint "${_oj_var}" "${_oj_line#*: }" || store_error "count-objects line does not parse: ${_oj_line}"
  done <<<"${_oj_rows}"
  [[ -n "${_oj_loose}" && -n "${_oj_packed}" && -n "${_oj_size}" && -n "${_oj_pack_size}" && -n "${_oj_garbage_size}" ]] \
    || store_error "count-objects did not report every count: ${_oj_rows}"
  # Distinct objects, against those a ref, a reflog or the index reaches: what a prune horizon of now removes.
  count_lines_v _oj_total g cat-file --batch-all-objects --batch-check='%(objectname)'
  count_lines_v _oj_reach g rev-list --objects --all --reflog --indexed-objects
  ((_oj_reach <= _oj_total)) || store_error "the store reaches ${_oj_reach} objects but holds ${_oj_total}"
  printf -v "$1" '{"loose":%s,"packed":%s,"unreachable":%s,"kib":%s}' "${_oj_loose}" "${_oj_packed}" \
    "$((_oj_total - _oj_reach))" "$((_oj_size + _oj_pack_size + _oj_garbage_size))"
}

gc_retire_v() { # VAR: plan the removal of every dirs/ entry whose object no other root entry names; VAR = how many
  # A directory token is not authority: the root's compare-and-swap already orders every publication, and a
  # claim that finds no token creates one. An entry whose object the root names elsewhere frees nothing, so it
  # stays; the rest are the only reason their records survive.
  local _gr_ref _gr_n=0
  local -A _gr_named=()
  for _gr_ref in "${!REF_OID[@]}"; do
    [[ "${_gr_ref}" == "${NS}"/dirs/* ]] || _gr_named["${REF_OID[${_gr_ref}]}"]=1
  done
  plan_reset
  for _gr_ref in "${!REF_OID[@]}"; do
    [[ "${_gr_ref}" == "${NS}"/dirs/* && -z "${_gr_named[${REF_OID[${_gr_ref}]}]+x}" ]] || continue
    plan_set "${_gr_ref}" "${REF_OID[${_gr_ref}]}" '' || store_write_error "${PLAN_CONFLICT}"
    _gr_n=$((_gr_n + 1))
  done
  printf -v "$1" '%s' "${_gr_n}"
}

gc_ps() { # procps reports only the leader state unless threads are requested.
  local mode="$1"
  shift
  if [[ "${mode}" == live && "${BASH_VERSINFO[5]}" == *linux* ]]; then
    ps -L "$@"
  else
    ps "$@"
  fi
}

gc_ps_members() { # PGID MODE: report group members, or only those still running
  local group="$1" mode="$2" table pid state pgid
  table="$(gc_ps "${mode}" -A -o pid= -o stat= -o pgid= 2>/dev/null)" || return 1
  [[ -n "${table}" ]] || return 1
  while IFS=$' \t' read -r pid state pgid; do
    [[ "${pid}" =~ ^[0-9]+$ && -n "${state}" && "${pgid}" =~ ^[0-9]+$ ]] || return 1
    [[ "${pgid}" == "${group}" ]] || continue
    if [[ "${mode}" == live ]]; then
      [[ "${state}" == Z* ]] || printf '%s\n' "${pid}"
    elif [[ "${mode}" == startup || "${pid}" != "${group}" ]]; then
      printf '%s\n' "${pid}"
    fi
  done <<<"${table}"
  return 0
}

gc_group_members() { # PGID: confirm an empty pgrep selection against the process table
  local members pid
  if ! command -v pgrep >/dev/null 2>&1; then
    gc_ps_members "$1" "$2"
    return
  fi
  members="$(pgrep -g "$1" '.*' 2>/dev/null)" || {
    [[ $? == 1 ]] || return 1
    gc_ps_members "$1" "$2"
    return
  }
  while IFS= read -r pid; do
    # The coprocess leader stays alive until the coordinator closes its pipe.
    [[ -n "${pid}" && ("$2" == startup || "${pid}" != "$1") ]] || continue
    printf '%s\n' "${pid}"
  done <<<"${members}"
}

gc_start_confirmed() {
  # The anchor writes only after the fork: a suffix of ready, or Git's
  # status if ready was consumed, proves it cannot start another worker.
  # A zero-time Bash read tests readability without taking another byte.
  [[ "${started:-}" == ready ]] || IFS= read -r -t 0 -u "${anchor_output}"
}

gc_wait_group() { # PGID: the Git leader may exit while a repack still handles TERM
  local group="$1" mode="${2:-cancel}" members current processes pid_group state readable first=1 remaining=50
  while kill -0 -- "-${group}" 2>/dev/null; do
    # A healthy startup anchor eventually acknowledges that Git was forked.
    # From then on it only holds the group alive and waits for our EOF.
    if [[ "${mode}" == startup ]] && gc_start_confirmed; then
      mode=cancel
      anchor_ready=1
    fi
    # Bound cooperative TERM processing even if helpers keep replacing themselves.
    if [[ "${mode}" != finish ]]; then
      ((remaining > 0)) || return 2
      remaining=$((remaining - 1))
    fi
    # Both BSD and procps pgrep select a process group. Query ps only for
    # the selected PIDs, checking their group in case a PID was reused.
    members="$(gc_group_members "${group}" "${mode}")" || return 1
    [[ -n "${members}" ]] || return 0
    # Process inventories cannot identify exactly which helpers received a
    # group broadcast. Give every recipient one uninterrupted cleanup interval.
    if [[ "${mode}" != finish ]] && ((first)); then
      kill -TERM -- "-${group}" 2>/dev/null || true
      first=0
    fi
    readable=0
    if processes="$(gc_ps live -p "${members//$'\n'/,}" -o pgid= -o stat= 2>/dev/null)"; then
      readable=1
      while IFS=$' \t' read -r pid_group state; do
        [[ "${pid_group}" =~ ^[0-9]+$ && -n "${state}" ]] || return 1
        if [[ "${pid_group}" == "${group}" && "${state}" != Z* ]]; then
          sleep 0.02
          continue 2
        fi
      done <<<"${processes}"
    fi
    # A member could fork between the PID inventory and ps, then exit.
    # Only a stable set of exited members proves that no helper still runs.
    current="$(gc_group_members "${group}" "${mode}")" || return 1
    [[ -n "${current}" ]] || return 0
    if [[ "${members}" == "${current}" ]]; then
      return "$((1 - readable))"
    fi
  done
}

gc_force_group() { # PGID: observe only after the final group signal, which includes the anchor
  local live
  kill -KILL -- "-$1" 2>/dev/null || true
  while :; do
    live="$(gc_ps_members "$1" live)" || return 1
    [[ -n "${live}" ]] || return 0
    sleep 0.02
  done
} 2>/dev/null # Bash may report the killed coprocess while waiting; the caller emits the JSON failure.

gc_cancel_error() { # completed shutdown detail, including its trailing separator
  store_write_error "maintenance was cancelled by a signal; ${1}the store keeps its published root and may still hold unreachable objects: run git locks doctor, then git locks gc --offline again"
}

gc_cancel() { # INT or TERM: end a running git gc, then fail closed
  local observation='' status=0 anchor_ready=0
  trap '' INT TERM
  if [[ -n "${GC_PID}" ]]; then
    gc_wait_group "${GC_PID}" "${1:-cancel}" || status=$?
    if ((status != 0)); then
      if ((status == 2)); then
        observation='GC group did not exit after TERM; requested SIGKILL; '
      else
        observation='could not inspect the remaining GC group; requested SIGKILL; '
      fi
      gc_force_group "${GC_PID}" || observation+='could not confirm GC group exit; '
      gc_release_anchor
    elif [[ "${1:-}" == startup ]] && ((anchor_ready == 0)); then
      gc_release_anchor
    else
      gc_release_anchor resume
    fi
  fi
  [[ -z "${scratch}" ]] || rm -f -- "${scratch}"
  gc_cancel_error "${observation}"
}

gc_release_anchor() { # discard the signal target before allowing its process to exit
  local anchor="${GC_PID}"
  GC_PID=''
  # Git and its helpers have settled. A stopped anchor must resume to
  # consume EOF. Use the shell-owned job and never resume a forced group.
  if [[ "${1:-}" == resume ]]; then
    kill -CONT '%?GC_ANCHOR' 2>/dev/null || true
  fi
  exec {anchor_input}>&-
  wait "${anchor}" 2>/dev/null || true
}

gc_startup_gate() { # test-only FIFO gate using builtins so the pre-launch group has no helper
  local gate="$1"
  test_hooks_enabled && [[ -n "${gate}" && -p "${gate}.ready" && -p "${gate}" ]] || return 0
  printf '%s %s\n' "${BASHPID}" "$2" >"${gate}.ready"
  IFS= read -r _ <"${gate}"
}

gc_cancel_before_launch() { # no launch permission was sent: only the shell-owned job can exist
  trap '' INT TERM
  {
    kill -KILL '%?GC_ANCHOR' || true
    gc_release_anchor
  } 2>/dev/null
  rm -f -- "${scratch}"
  gc_cancel_error ''
}

gc_run() { # a private group leader holds its identity until all cancellation signals have been sent
  local scratch rc detail='' anchor_input anchor_output started
  scratch="$(mktemp "${TMPDIR:-/tmp}/git-locks-gc.XXXXXX")" || store_write_error 'cannot create a temporary file'
  ((cancel_requested == 0)) || gc_cancel
  set -m
  coproc GC_ANCHOR {
    set +m
    gc_startup_gate "${GIT_LOCKS_GC_BEFORE_LAUNCH:-}" 0
    # This caught handler protects the anchor across the Git launch.
    # The exec child resets it; Git must still receive normal group TERM.
    trap ':' INT TERM
    printf 'anchored\n'
    # A group TERM can interrupt read after the coordinator has accepted
    # the anchor. Keep ownership until a launch record or genuine pipe EOF.
    until IFS= read -r permission; do
      (($? > 128)) || exit 0
    done
    [[ "${permission}" == launch ]] || exit 0
    (store_git_exec -c core.hooksPath=/dev/null -c core.fsmonitor=false -c gc.keepLargestPack=false \
      -c gc.bigPackThreshold=0 --git-dir="${STORE}" gc --prune=now --quiet) </dev/null >"${scratch}" 2>&1 &
    git_pid=$!
    trap '' INT TERM
    gc_startup_gate "${GIT_LOCKS_GC_BEFORE_READY:-}" "${git_pid}"
    printf 'ready\n'
    wait "${git_pid}" 2>/dev/null
    printf '%s\n' "$?"
    # EOF is the parent's acknowledgement, including on a normal exit.
    IFS= read -r _ || true
  }
  GC_PID=$!
  set +m
  anchor_input="${GC_ANCHOR[1]}"
  anchor_output="${GC_ANCHOR[0]}"
  # Until the anchor has installed its handler, never use its numeric
  # group ID. It cannot spawn Git until this coordinator authorizes launch.
  trap gc_cancel_before_launch INT TERM
  ((cancel_requested == 0)) || gc_cancel_before_launch
  if ! IFS= read -r -u "${anchor_output}" started || [[ "${started}" != anchored ]]; then
    gc_release_anchor
    rm -f -- "${scratch}"
    store_write_error 'the GC anchor exited before launch authorization'
  fi
  trap 'cancel_requested=1' INT TERM
  ((cancel_requested == 0)) || gc_cancel_before_launch
  printf 'launch\n' >&"${anchor_input}"
  trap 'gc_cancel startup' INT TERM
  ((cancel_requested == 0)) || gc_cancel startup
  while ! IFS= read -r -u "${anchor_output}" started; do
    # A deferred signal can interrupt read before the ready record arrives.
    if [[ -z "${GC_ANCHOR_PID:-}" ]]; then
      gc_release_anchor
      rm -f -- "${scratch}"
      store_write_error 'the GC group exited before launch acknowledgement'
    fi
  done
  trap gc_cancel INT TERM
  ((cancel_requested == 0)) || gc_cancel
  rc=1
  if [[ "${started}" == ready ]]; then
    IFS= read -r -u "${anchor_output}" rc || rc=1
  fi
  # Keep the anchor and the cancellation trap until even orphaned helpers
  # have exited. A later signal cannot strand a worker after this proof.
  test_gate "${GIT_LOCKS_PAUSE_AT_GC_HANDOFF:-}"
  if ! gc_wait_group "${GC_PID}" finish; then
    trap 'cancel_requested=1' INT TERM
    detail='cannot inspect the remaining GC group; requested SIGKILL'
    gc_force_group "${GC_PID}" || detail+='; could not confirm GC group exit'
    gc_release_anchor
    rm -f -- "${scratch}"
    trap 'gc_cancel_error "${detail}; "' INT TERM
    ((cancel_requested == 0)) || gc_cancel_error "${detail}; "
    store_write_error "${detail}"
  fi
  trap 'cancel_requested=1' INT TERM
  gc_release_anchor resume
  trap gc_cancel INT TERM
  ((cancel_requested == 0)) || gc_cancel
  IFS= read -r -d '' detail <"${scratch}"
  rm -f -- "${scratch}"
  while [[ "${detail}" == *$'\n' ]]; do detail="${detail%$'\n'}"; done
  ((rc == 0)) || store_write_error "git gc exited ${rc}; the store keeps its published root: ${detail}"
}

cmd_gc() {
  local locks first before after retired next input _j1 root=null need avail
  local GC_PID='' scratch='' cancel_requested=0
  trap gc_cancel INT TERM
  store_physical
  if ((RV_SELF)); then # self, or any other name of the subject's own Git directory
    fail "gc refuses self mode: the store is the project's own Git directory, whose other refs and objects it must not prune; maintain a dedicated store" 2
  fi
  # A store the tool creates holds no other ref. Another ref means another repository's history (for example a
  # project's bare repository selected from outside it, which RV_SELF cannot see), whose objects gc must not prune.
  local refs other
  refs="$(g for-each-ref --format='%(refname)' 2>&1)" || store_error "for-each-ref failed: ${refs}"
  while IFS= read -r other; do
    [[ -z "${other}" || "${other}" == "${NS}"/* ]] || fail "gc maintains only a dedicated lock store, and this store holds ${other}, outside ${NS}/: its other refs and objects are not the tool's to prune" 2
  done <<<"${refs}"
  # A lock file is a writer that is running or was killed; recover, not maintenance, decides about it.
  recover_lock_scan locks
  if [[ -n "${locks}" ]]; then
    first="${locks%%$'\n'*}"
    store_write_error "a lock file remains in the store (${first%% *}): a client is running or was killed; with every client stopped, run git locks recover --offline --backup <dir>"
  fi
  gc_ps_members "$$" live >/dev/null || store_write_error 'cannot inspect GC process groups with ps; nothing was written'
  # The whole store is read and validated before anything is written: an unknown entry or schema is store-read.
  SNAP_LOADED=0
  snapshot
  recover_healthy || store_error 'git locks doctor reports findings; maintenance runs only on a healthy store: run git locks doctor'
  if ! space_kib_v need avail "${RV_DIR}/objects" "${RV_DIR}/"; then
    store_write_error "cannot measure the objects (du: '${need}') or the free space (df: '${avail}'); nothing was written"
  fi
  ((need <= avail)) || store_write_error "repacking needs up to ${need} KiB and the store's filesystem has ${avail} KiB free; nothing was written"
  objects_json_v before
  next="${STATE_OID}"
  gc_retire_v retired
  if ((retired > 0)); then
    next="$(state_tree 2>&1)" || store_write_error "could not build the maintained state tree: ${next}"
    valid_oid "${next}" || store_write_error 'invalid maintained state object id'
    test_gate "${GIT_LOCKS_PAUSE_BEFORE_COMMIT:-}" # tests race the publication here
    publication_input_v input "${next}"
    if ! TRANSACT_ERR="$(printf '%s' "${input}" | g -c core.filesRefLockTimeout=0 -c core.packedRefsTimeout=0 update-ref --no-deref --stdin 2>&1)"; then
      publication_conflict && store_write_error "the root moved before maintenance published: a client is running; nothing was pruned: ${TRANSACT_ERR}"
      store_write_error "could not publish the maintained root; nothing was pruned: ${TRANSACT_ERR}"
    fi
  fi
  # A trap can run before mktemp returns its path or before $! is assigned.
  trap 'cancel_requested=1' INT TERM
  gc_run
  SNAP_LOADED=0
  snapshot
  [[ "${STATE_OID}" == "${next}" ]] || store_write_error 'the root moved during maintenance: a client is running; run git locks doctor'
  recover_healthy || store_error 'after maintenance git locks doctor reports findings: run git locks doctor'
  objects_json_v after
  trap - INT TERM
  json_str _j1 "${STORE}"
  [[ -z "${next}" ]] || root="\"${next}\""
  printf '{"event":"maintained","store":%s,"root":%s,"retired":%s,"before":%s,"after":%s}\n' \
    "${_j1}" "${root}" "${retired}" "${before}" "${after}"
}
