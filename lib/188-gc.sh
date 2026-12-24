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
  _cl_scratch="$(mktemp "${TMPDIR:-/tmp}/git-locks-count.XXXXXX" 2>/dev/null)" || store_error 'cannot create a temporary file'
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
  local _oj_loose='' _oj_packed='' _oj_size='' _oj_pack_size='' _oj_garbage='' _oj_garbage_size=''
  _oj_rows="$(g count-objects -v 2>&1)" || store_error "count-objects failed: ${_oj_rows}"
  while IFS= read -r _oj_line; do
    case "${_oj_line%%: *}" in
      count) _oj_var=_oj_loose ;;
      in-pack) _oj_var=_oj_packed ;;
      size) _oj_var=_oj_size ;;
      size-pack) _oj_var=_oj_pack_size ;;
      garbage) _oj_var=_oj_garbage ;;
      size-garbage) _oj_var=_oj_garbage_size ;;
      *) continue ;;
    esac
    decimal_uint "${_oj_var}" "${_oj_line#*: }" || store_error "count-objects line does not parse: ${_oj_line}"
  done <<<"${_oj_rows}"
  [[ -n "${_oj_loose}" && -n "${_oj_packed}" && -n "${_oj_size}" && -n "${_oj_pack_size}" && -n "${_oj_garbage}" && -n "${_oj_garbage_size}" ]] \
    || store_error "count-objects did not report every count: ${_oj_rows}"
  # Distinct objects, against those a ref, a reflog or the index reaches: what a prune horizon of now removes.
  count_lines_v _oj_total g cat-file --batch-all-objects --batch-check='%(objectname)'
  if [[ ${2:-} == maintained ]]; then
    # Only the published state belongs in a maintained store. A reflog or
    # index can keep historical objects that an ordinary store count reaches.
    _oj_reach=0
    if [[ -n "${STATE_OID}" ]]; then
      count_lines_v _oj_reach g rev-list --objects "${STATE_OID}"
    fi
  else
    count_lines_v _oj_reach g rev-list --objects --all --reflog --indexed-objects
  fi
  ((_oj_reach <= _oj_total)) || store_error "the store reaches ${_oj_reach} objects but holds ${_oj_total}"
  if [[ ${2:-} == maintained ]] && ((_oj_loose != 0 || _oj_total != _oj_reach || _oj_packed != _oj_reach || _oj_garbage != 0)); then
    store_write_error "maintenance growth bound failed: ${_oj_loose} loose objects, ${_oj_packed} packed copies for ${_oj_reach} reachable objects, ${_oj_garbage} garbage files, $((_oj_total - _oj_reach)) objects unreachable from the published root; inspect reflogs, kept packs and store-local gc configuration"
  fi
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

GC_INSPECT_TICKS=150 # 20 ms waits for one process inspector to answer: three seconds
GC_PHASE_TICKS=500   # 20 ms waits for all inspectors of one cooperative interval: ten seconds

gc_ps() { # replaces the calling subshell; procps reports only the leader state unless threads are requested
  local mode="$1"
  shift
  if [[ "${mode}" == live && "${BASH_VERSINFO[5]}" == *linux* ]]; then
    exec ps -L "$@"
  else
    exec ps "$@"
  fi
}

gc_inspect_v() { # as gc_inspect_once_v
  # Bash can lose the status of a process substitution it has already reaped
  # and report 255, which neither tool returns. Ask again, but not forever.
  local _gi_try _gi_status
  for ((_gi_try = 0; _gi_try < 3; _gi_try++)); do
    gc_inspect_once_v "$@"
    _gi_status=$?
    ((_gi_status == 255)) || break
  done
  return "${_gi_status}"
}

gc_inspect_once_v() { # VAR COMMAND...: an inspector's output and status, or 124 past GC_INSPECT_TICKS (gc_ticks empty: no limit)
  # Reading a process substitution keeps this shell in a builtin while the
  # tool stalls: a trap can still run, and each timed read counts one tick.
  # Counting reads, unlike reading a clock, survives a wall-clock step.
  local _gi_fd _gi_text='' _gi_part _gi_rc _gi_waits=0
  # wait collects the process substitution's exit status below.
  # shellcheck disable=SC2312
  exec {_gi_fd}< <("${@:2}" 2>/dev/null)
  GC_INSPECTOR=$!
  while :; do
    _gi_part=''
    IFS= read -r -d '' -t 0.02 -u "${_gi_fd}" _gi_part
    _gi_rc=$?
    _gi_text+="${_gi_part}"
    ((_gi_rc > 128)) || break
    [[ -n "${gc_ticks}" ]] || continue
    gc_ticks=$((gc_ticks - 1))
    _gi_waits=$((_gi_waits + 1))
    if ((_gi_waits >= GC_INSPECT_TICKS)); then
      gc_stop_inspector
      exec {_gi_fd}<&-
      return 124
    fi
  done
  exec {_gi_fd}<&-
  # A tool can end its output and still not exit. The limit covers that too.
  while [[ -n "${gc_ticks}" ]] && kill -0 "${GC_INSPECTOR}" 2>/dev/null; do
    gc_ticks=$((gc_ticks - 1))
    _gi_waits=$((_gi_waits + 1))
    if ((_gi_waits >= GC_INSPECT_TICKS)); then
      gc_stop_inspector
      return 124
    fi
    sleep 0.02
  done
  wait "${GC_INSPECTOR}" 2>/dev/null
  _gi_rc=$?
  GC_INSPECTOR=''
  while [[ "${_gi_text}" == *$'\n' ]]; do _gi_text="${_gi_text%$'\n'}"; done
  printf -v "$1" '%s' "${_gi_text}"
  return "${_gi_rc}"
}

gc_stop_inspector() { # end and reap an inspector that a limit or a signal overtook
  [[ -n "${GC_INSPECTOR}" ]] || return 0
  kill -KILL "${GC_INSPECTOR}" 2>/dev/null
  wait "${GC_INSPECTOR}" 2>/dev/null
  GC_INSPECTOR=''
}

gc_ps_members_v() { # VAR PGID MODE: the group's members, or only those still running, one PID per line
  # Cancellation runs these helpers inside a trap, where a bare return gives
  # the status from before the trap. Every return here names its status.
  local _gp_table _gp_pid _gp_state _gp_pgid _gp_found=''
  gc_inspect_v _gp_table gc_ps "$3" -A -o pid= -o stat= -o pgid= || return "$?"
  [[ -n "${_gp_table}" ]] || return 1
  while IFS=$' \t' read -r _gp_pid _gp_state _gp_pgid; do
    [[ "${_gp_pid}" =~ ^[0-9]+$ && -n "${_gp_state}" && "${_gp_pgid}" =~ ^[0-9]+$ ]] || return 1
    [[ "${_gp_pgid}" == "$2" ]] || continue
    if [[ "$3" == live ]]; then
      [[ "${_gp_state}" == Z* ]] || _gp_found+="${_gp_found:+$'\n'}${_gp_pid}"
    elif [[ "$3" == startup || "${_gp_pid}" != "$2" ]]; then
      _gp_found+="${_gp_found:+$'\n'}${_gp_pid}"
    fi
  done <<<"${_gp_table}"
  printf -v "$1" '%s' "${_gp_found}"
}

gc_group_members_v() { # VAR PGID MODE: confirm an empty pgrep selection against the process table
  local _gm_pids _gm_pid _gm_found='' _gm_rc=0
  if ! command -v pgrep >/dev/null 2>&1; then
    gc_ps_members_v "$@"
    return "$?"
  fi
  gc_inspect_v _gm_pids exec pgrep -g "$2" '.*' || _gm_rc=$?
  if ((_gm_rc == 1)); then
    gc_ps_members_v "$@"
    return "$?"
  fi
  ((_gm_rc == 0)) || return "${_gm_rc}"
  while IFS= read -r _gm_pid; do
    # The coprocess leader stays alive until the coordinator closes its pipe.
    [[ -n "${_gm_pid}" && ("$3" == startup || "${_gm_pid}" != "$2") ]] || continue
    _gm_found+="${_gm_found:+$'\n'}${_gm_pid}"
  done <<<"${_gm_pids}"
  printf -v "$1" '%s' "${_gm_found}"
}

gc_start_confirmed() {
  # The anchor writes only after the fork: a suffix of ready, or Git's
  # status if ready was consumed, proves it cannot start another worker.
  # A zero-time Bash read tests readability without taking another byte.
  [[ "${started:-}" == ready ]] || IFS= read -r -t 0 -u "${anchor_output}"
}

gc_wait_group() { # PGID: the Git leader may exit while a repack still handles TERM
  local group="$1" mode="${2:-cancel}" members current processes pid_group state readable first=1 remaining=50 status
  # A finishing group has no limit: Git already reported, and a signal interrupts the wait.
  local gc_ticks=''
  [[ "${mode}" == finish ]] || gc_ticks="${GC_PHASE_TICKS}"
  while kill -0 -- "-${group}" 2>/dev/null; do
    # A healthy startup anchor eventually acknowledges that Git was forked.
    # From then on it only holds the group alive and waits for our EOF.
    if [[ "${mode}" == startup ]] && gc_start_confirmed; then
      mode=cancel
      anchor_ready=1
    fi
    # Bound cooperative TERM processing even if helpers keep replacing themselves.
    if [[ "${mode}" != finish ]]; then
      ((remaining > 0 && gc_ticks > 0)) || return 2
      remaining=$((remaining - 1))
    fi
    # Both BSD and procps pgrep select a process group. Query ps only for
    # the selected PIDs, checking their group in case a PID was reused.
    status=0
    gc_group_members_v members "${group}" "${mode}" || status=$?
    if ((status == 124 && first)); then
      # A stalled inspector must not withhold TERM. The group still gets one
      # cooperative interval before a second stall escalates.
      kill -TERM -- "-${group}" 2>/dev/null || true
      first=0
      gc_ticks="${GC_PHASE_TICKS}"
      continue
    fi
    ((status == 0)) || return 1
    [[ -n "${members}" ]] || return 0
    # Process inventories cannot identify exactly which helpers received a
    # group broadcast. Give every recipient one uninterrupted cleanup interval.
    if [[ "${mode}" != finish ]] && ((first)); then
      kill -TERM -- "-${group}" 2>/dev/null || true
      first=0
    fi
    readable=0
    status=0
    gc_inspect_v processes gc_ps live -p "${members//$'\n'/,}" -o pgid= -o stat= || status=$?
    ((status != 124)) || return 1
    if ((status == 0)); then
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
    gc_group_members_v current "${group}" "${mode}" || return 1
    [[ -n "${current}" ]] || return 0
    if [[ "${members}" == "${current}" ]]; then
      return "$((1 - readable))"
    fi
  done
}

gc_force_group() { # PGID: observe only after the final group signal, which includes the anchor
  local live gc_ticks
  kill -KILL -- "-$1" 2>/dev/null || true
  while :; do
    gc_ticks="${GC_PHASE_TICKS}"
    gc_ps_members_v live "$1" live || return 1
    [[ -n "${live}" ]] || return 0
    sleep 0.02
  done
} 2>/dev/null # Bash may report the killed coprocess while waiting; the caller emits the JSON failure.

gc_cancel_error() { # completed shutdown detail, including its trailing separator
  # One cancellation prints one line.
  trap '' HUP INT TERM
  store_write_error "maintenance was cancelled by a signal; ${1}the store keeps its published root and may still hold unreachable objects: run git locks doctor, then git locks gc --offline again" 2>&"${GC_STDERR}"
}

gc_cancel() { # HUP, INT or TERM: end a running git gc, then fail closed
  local observation='' status=0 anchor_ready=0
  trap '' HUP INT TERM
  {
    gc_stop_inspector # the signal can interrupt one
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
  } 2>/dev/null # Bash reports an anchor that was killed from outside; only the JSON error belongs on stderr.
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
  trap '' HUP INT TERM
  {
    kill -KILL '%?GC_ANCHOR' || true
    gc_release_anchor
  } 2>/dev/null
  rm -f -- "${scratch}"
  gc_cancel_error ''
}

gc_run() { # a private group leader holds its identity until all cancellation signals have been sent
  local scratch rc size detail='' suffix='' limit=1024 anchor_input anchor_output started
  scratch="$(mktemp "${TMPDIR:-/tmp}/git-locks-gc.XXXXXX" 2>/dev/null)" || store_write_error 'cannot create a temporary file'
  ((cancel_requested == 0)) || gc_cancel
  # Bash writes a notice to stderr when it reaps an anchor killed from outside.
  # The waits below discard it; a trap that interrupts one reports here.
  exec {GC_STDERR}>&2
  set -m
  coproc GC_ANCHOR {
    set +m
    exec {GC_STDERR}>&-
    gc_startup_gate "${GIT_LOCKS_GC_BEFORE_LAUNCH:-}" 0
    # This caught handler protects the anchor across the Git launch.
    # The exec child resets it; Git must still receive normal group TERM.
    trap ':' HUP INT TERM
    printf 'anchored\n'
    # A group TERM can interrupt read after the coordinator has accepted
    # the anchor. Keep ownership until a launch record or genuine pipe EOF.
    until IFS= read -r permission; do
      (($? > 128)) || exit 0
    done
    [[ "${permission}" == launch ]] || exit 0
    # Git and its helpers inherit this pipe on descriptor 3. If the anchor
    # dies, the coordinator reads EOF only after the last of them exits.
    (store_git_exec -c core.hooksPath=/dev/null -c core.fsmonitor=false -c gc.keepLargestPack=false \
      -c gc.bigPackThreshold=0 --git-dir="${STORE}" gc --prune=now --quiet) </dev/null 3>&1 >"${scratch}" 2>&1 &
    git_pid=$!
    trap '' HUP INT TERM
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
  # Bash closes a coprocess's own descriptors when it reaps it. Keep a copy, so
  # losing the anchor cannot hide a worker that still holds the other end.
  exec {anchor_output}<&"${GC_ANCHOR[0]}"
  # Until the anchor has installed its handler, never use its numeric
  # group ID. It cannot spawn Git until this coordinator authorizes launch.
  trap gc_cancel_before_launch HUP INT TERM
  ((cancel_requested == 0)) || gc_cancel_before_launch
  if ! IFS= read -r -u "${anchor_output}" started || [[ "${started}" != anchored ]]; then
    trap '' HUP INT TERM
    gc_release_anchor
    rm -f -- "${scratch}"
    store_write_error 'the GC anchor exited before launch authorization'
  fi
  trap 'cancel_requested=1' HUP INT TERM
  ((cancel_requested == 0)) || gc_cancel_before_launch
  # A lost anchor makes this a write to a closed pipe: the read below reports it.
  trap '' PIPE
  { printf 'launch\n' >&"${anchor_input}"; } 2>/dev/null
  trap - PIPE
  trap 'gc_cancel startup' HUP INT TERM
  ((cancel_requested == 0)) || gc_cancel startup
  while ! IFS= read -r -u "${anchor_output}" started; do
    # A deferred signal can interrupt read before the ready record arrives.
    # Otherwise this is EOF: the anchor, Git and every helper have exited.
    if [[ -z "${GC_ANCHOR_PID:-}" ]]; then
      trap '' HUP INT TERM
      gc_release_anchor
      rm -f -- "${scratch}"
      store_write_error 'the GC group exited before launch acknowledgement' 2>&"${GC_STDERR}"
    fi
  done 2>/dev/null
  trap gc_cancel HUP INT TERM
  ((cancel_requested == 0)) || gc_cancel
  if [[ "${started}" == ready ]]; then
    IFS= read -r -u "${anchor_output}" rc || rc=''
  fi 2>/dev/null
  # Keep the anchor and the cancellation trap until even orphaned helpers
  # have exited. A later signal cannot strand a worker after this proof.
  test_gate "${GIT_LOCKS_PAUSE_AT_GC_HANDOFF:-}"
  if ! gc_wait_group "${GC_PID}" finish 2>/dev/null; then
    trap 'cancel_requested=1' HUP INT TERM
    detail='cannot inspect the remaining GC group; requested SIGKILL'
    gc_force_group "${GC_PID}" || detail+='; could not confirm GC group exit'
    gc_release_anchor
    rm -f -- "${scratch}"
    trap 'gc_cancel_error "${detail}; "' HUP INT TERM
    ((cancel_requested == 0)) || gc_cancel_error "${detail}; "
    trap '' HUP INT TERM # one failure prints one line
    store_write_error "${detail}"
  fi
  trap 'cancel_requested=1' HUP INT TERM
  gc_release_anchor resume
  trap gc_cancel HUP INT TERM
  ((cancel_requested == 0)) || gc_cancel
  if [[ -z "${rc}" ]]; then
    trap '' HUP INT TERM
    rm -f -- "${scratch}"
    store_write_error 'the GC anchor exited before it reported the status of git gc; the store keeps its published root'
  fi
  if ((rc != 0)); then
    trap '' HUP INT TERM # one failure prints one line
    # Size counts raw bytes even when a NUL ends the text that Bash can display.
    size="$(wc -c <"${scratch}")"
    IFS= read -r -d '' -n "${limit}" detail <"${scratch}"
    if ((size > limit)); then suffix=' [truncated]'; fi
    while [[ "${detail}" == *$'\n' ]]; do detail="${detail%$'\n'}"; done
  fi
  rm -f -- "${scratch}"
  ((rc == 0)) || store_write_error "git gc exited ${rc}; the store keeps its published root: ${detail}${suffix}"
}

gc_check_object_directory() {
  local parent name relative path entry layout bucket
  # Compare the paths Git will use with the dedicated store before any write.
  layout="$(g rev-parse --path-format=absolute --git-common-dir --git-path objects 2>/dev/null && printf x)" \
    || store_error 'cannot resolve the GC object directory'
  [[ "${layout}" == "${RV_DIR}"$'\n'"${RV_DIR}/objects"$'\n'x ]] \
    || fail 'gc requires a dedicated object directory: Git resolves a different store layout' 2
  for relative in objects objects/pack objects/info objects/info/alternates; do
    path="${RV_DIR}/${relative}"
    parent="${path%/*}"
    name="${relative##*/}"
    if [[ "${name}" != alternates && -L "${path}" ]]; then
      fail "gc requires a dedicated object directory: ${relative} is a symbolic link" 2
    fi
    if [[ ! -e "${path}" ]]; then
      # Bash file tests cannot distinguish ENOENT from an inspection error.
      # Confirm absence in the parent before accepting a missing component.
      entry="$(find -H "${parent}" -mindepth 1 -maxdepth 1 -name "${name}" -print 2>/dev/null)" \
        || store_error "cannot inspect the GC object layout at ${path}"
      [[ -z "${entry}" ]] || store_error "cannot inspect the GC object layout at ${path}"
      [[ "${name}" != pack ]] || continue # an unpacked store still needs its alternates check
      return 0
    fi
    if [[ "${name}" == alternates ]]; then
      [[ -f "${path}" ]] || store_error "cannot inspect the GC object layout at ${path}"
      [[ ! -s "${path}" ]] || fail 'gc requires a dedicated object directory: objects/info/alternates is configured' 2
    else
      [[ -d "${path}" && -x "${path}" ]] || store_error "cannot inspect the GC object layout at ${path}"
      if [[ "${relative}" == objects ]]; then
        entry="$(LC_ALL=C find "${path}" -mindepth 1 -maxdepth 1 -name '[0-9a-fA-F][0-9a-fA-F]' -type l -print -quit 2>/dev/null)" \
          || store_error "cannot inspect the GC object layout at ${path}"
        [[ -z "${entry}" ]] || fail 'gc requires a dedicated object directory: a loose-object directory is a symbolic link' 2
        # Ask the filesystem to resolve the canonical names Git opens as well.
        for ((bucket = 0; bucket < 256; bucket++)); do
          printf -v name '%02x' "${bucket}"
          [[ ! -L "${path}/${name}" ]] || fail 'gc requires a dedicated object directory: a loose-object directory is a symbolic link' 2
        done
      fi
    fi
  done
}

cmd_gc() {
  local locks first before after retired next input _j1 root=null need avail
  local GC_PID='' GC_STDERR=2 GC_INSPECTOR='' scratch='' cancel_requested=0 gc_ticks=''
  trap gc_cancel HUP INT TERM
  store_physical
  if ((RV_SELF)); then # self, or any other name of the subject's own Git directory
    fail "gc refuses self mode: the store is the project's own Git directory, whose other refs and objects it must not prune; maintain a dedicated store" 2
  fi
  gc_check_object_directory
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
  gc_ps_members_v first "$$" live || store_write_error 'cannot inspect GC process groups with ps; nothing was written'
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
  trap 'cancel_requested=1' HUP INT TERM
  gc_run
  SNAP_LOADED=0
  snapshot
  [[ "${STATE_OID}" == "${next}" ]] || store_write_error 'the root moved during maintenance: a client is running; run git locks doctor'
  recover_healthy || store_error 'after maintenance git locks doctor reports findings: run git locks doctor'
  objects_json_v after maintained
  trap - HUP INT TERM
  json_str _j1 "${STORE}"
  [[ -z "${next}" ]] || root="\"${next}\""
  printf '{"event":"maintained","store":%s,"root":%s,"retired":%s,"before":%s,"after":%s}\n' \
    "${_j1}" "${root}" "${retired}" "${before}" "${after}"
}
