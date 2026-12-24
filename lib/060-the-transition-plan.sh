# ---------------------------------------------------------------- the transition plan
#
# One final transition per ref. Every writer says what it expects a ref to hold
# now (an oid, or absent) and what it should hold after (an oid, absent, or the
# same: a verify). Two statements about one ref must agree on the expectation;
# a later statement may only sharpen an earlier verify into a change. Anything
# else is a contradiction found here, in planning, never by git.

declare -A T_BEFORE=() # ref -> expected current oid, or '' for absent
declare -A T_AFTER=()  # ref -> resulting oid, '' for delete, '=' for verify only
PLAN_ORDER=()
PLAN_CONFLICT=''

plan_reset() {
  T_BEFORE=()
  T_AFTER=()
  PLAN_ORDER=()
  PLAN_CONFLICT=''
}

plan_set() { # ref before after -> 0, or 1 with PLAN_CONFLICT set
  local ref="$1" before="$2" after="$3"
  if [[ -z "${T_BEFORE[${ref}]+x}" ]]; then
    T_BEFORE["${ref}"]="${before}"
    T_AFTER["${ref}"]="${after}"
    PLAN_ORDER+=("${ref}")
    return 0
  fi
  if [[ "${T_BEFORE[${ref}]}" != "${before}" ]]; then
    PLAN_CONFLICT="two expectations for ${ref}"
    return 1
  fi
  local have="${T_AFTER[${ref}]}"
  if [[ "${have}" == '=' ]]; then
    T_AFTER["${ref}"]="${after}"
    return 0
  fi
  [[ "${after}" == '=' || "${after}" == "${have}" ]] && return 0
  PLAN_CONFLICT="two transitions for ${ref}"
  return 1
}

TRANSACT_ERR=''
GIT_BUDGET=10          # seconds one budgeted Git call may run before it is terminated
GIT_ADMISSION_BUDGET=0 # scope reads, hashing and tree construction to admission
ADMISSION_CANCELLED=0  # the wrapper's admission pass sets this on TERM
PUBLISH_SCRATCH=''     # with and sem acquire name a scratch file here; then each publication runs within GIT_BUDGET

publication_input_v() { # VAR next: the update-ref --stdin transaction that moves the root from STATE_OID to next
  if [[ -n "${STATE_OID}" ]]; then
    printf -v "$1" 'start\nupdate %s %s %s\nprepare\ncommit\n' "${STATE_REF}" "$2" "${STATE_OID}"
  else
    printf -v "$1" 'start\ncreate %s %s\nprepare\ncommit\n' "${STATE_REF}" "$2"
  fi
}

git_budget_start_v() { # VAR -> the starting test epoch, empty if unreadable
  # Read the start before Git launches, so a test that advances the clock once Git is running
  # cannot move the baseline past the budget's start.
  if test_clock_enabled; then
    clock_file_v "$1" || printf -v "$1" '%s' ''
  else
    printf -v "$1" '%s' 0
  fi
}

wait_for_budgeted_git() { # pid start [completion_fd] -> Git's status or 2 with GIT_BUDGET_DETAIL set
  local pid="$1" start="$2" completion_fd="${3:-}" now=0 polls=0 try
  # Use the test clock in whole seconds, or count 10 ms polls on the host.
  # A wall-clock step cannot shorten those relative intervals.
  while kill -0 "${pid}" 2>/dev/null; do
    if ! test_clock_enabled; then
      now=$((polls / 100))
    else
      now=''
      [[ -z "${start}" ]] || clock_file_v now || now=''
    fi
    if [[ -n "${now}" ]] && ((now - start < GIT_BUDGET)); then
      if [[ -z "${completion_fd}" ]]; then
        sleep 0.01
      elif IFS= read -r -t 0.01 -u "${completion_fd}" _; then
        : # the completion pipe carries no data
      elif (($? == 1)); then
        # EOF wakes us immediately. Check the PID again: even a Git shim
        # that closes its inherited descriptor early must keep its budget.
        completion_fd=''
        continue
      fi
      polls=$((polls + 1))
      continue
    fi
    # Past the budget, or the test clock became unreadable: end the call. TERM lets Git remove its own ref lock.
    kill -TERM "${pid}" 2>/dev/null
    for ((try = 0; try < 100; try++)); do
      kill -0 "${pid}" 2>/dev/null || break
      sleep 0.01
    done
    kill -KILL "${pid}" 2>/dev/null
    wait "${pid}" 2>/dev/null
    GIT_BUDGET_DETAIL="the Git call exceeded its ${GIT_BUDGET}-second budget and was terminated"
    [[ -n "${now}" ]] || GIT_BUDGET_DETAIL="the Git call was terminated because the test clock could not time its ${GIT_BUDGET}-second budget: ${CLOCK_PROBLEM}"
    return 2
  done
  wait "${pid}"
}

admission_git_within_budget() { # store Git args -> its output and status, with a timeout diagnostic on stderr
  local start input_fd pid rc GIT_BUDGET_DETAIL=''
  # Preserve input from pipes and redirections: an asynchronous subshell
  # would otherwise start with stdin redirected from /dev/null.
  exec {input_fd}<&0 || return 2
  git_budget_start_v start
  (
    exec {input_fd}<&-
    trap - INT QUIT
    store_git_exec "$@"
  ) <&"${input_fd}" &
  pid=$!
  exec {input_fd}<&-
  wait_for_budgeted_git "${pid}" "${start}"
  rc=$?
  [[ -z "${GIT_BUDGET_DETAIL}" ]] || printf '%s\n' "${GIT_BUDGET_DETAIL}" >&2
  return "${rc}"
}

publish_within_budget() { # input [acquisition] -> update-ref status or an uncertain publication error
  local pid start rc detail completion_fd GIT_BUDGET_DETAIL=''
  git_budget_start_v start
  # The subshell becomes Git, so the PID below is Git's. An asynchronous command ignores INT;
  # restore it so a group INT ends this publication as it ends a foreground one.
  # Git inherits the completion pipe on fd 3, with its output still captured separately.
  # wait_for_budgeted_git collects the process substitution's exit status below.
  # shellcheck disable=SC2312
  exec {completion_fd}< <(
    trap - INT QUIT
    store_git_with_options store_git_exec -c core.filesRefLockTimeout=0 -c core.packedRefsTimeout=0 \
      update-ref --no-deref --stdin 3>&1 < <(printf '%s' "$1") >"${PUBLISH_SCRATCH}" 2>&1
  )
  pid=$!
  wait_for_budgeted_git "${pid}" "${start}" "${completion_fd}"
  rc=$?
  exec {completion_fd}<&-
  if [[ -n "${GIT_BUDGET_DETAIL}" ]]; then
    : >"${PUBLISH_SCRATCH}.uncertain" # with cleans up by acquisition identity
    detail="could not publish the state root: ${GIT_BUDGET_DETAIL}; whether it published is unknown"
    [[ -z "${2:-}" ]] || detail+="; attempted acquisition ID: ${2}"
    store_write_error "${detail}"
  fi
  TRANSACT_ERR=''
  IFS= read -r -d '' TRANSACT_ERR <"${PUBLISH_SCRATCH}"
  while [[ "${TRANSACT_ERR}" == *$'\n' ]]; do TRANSACT_ERR="${TRANSACT_ERR%$'\n'}"; done
  # Rarely, Bash loses the status of a process substitution that has already
  # exited. $? is then -1 here, or 255 once a subshell or return has passed it
  # on. Git writes this line only once it committed.
  if ((rc == 255 || rc == -1)) && [[ $'\n'"${TRANSACT_ERR}" == *$'\ncommit: ok' ]]; then rc=0; fi
  return "${rc}"
}

publication_conflict() { # only Git's old-value mismatch can request a new plan
  if [[ -n "${STATE_OID}" ]]; then
    [[ "${TRANSACT_ERR}" == *"cannot lock ref '${STATE_REF}': is at "*" but expected ${STATE_OID}"* ]]
  else
    [[ "${TRANSACT_ERR}" == *"cannot lock ref '${STATE_REF}': reference already exists"* ]]
  fi
}

publication_lock_busy() { # a files-backend ref lock may belong to an active publisher
  [[ "${TRANSACT_ERR}" == *"cannot lock ref '${STATE_REF}': Unable to create "*"${STATE_REF}.lock': File exists."* ]]
}

transact() { # [attempted acquisition] -> success, stale snapshot (return 1), or operational error (exit 2)
  local next rc lock_try input
  ((ADMISSION_CANCELLED == 0)) || return 1
  next="$(state_tree 2>&1)" || store_write_error "could not build the successor state tree: ${next}"
  valid_oid "${next}" || store_write_error 'invalid successor state object id'
  test_gate "${GIT_LOCKS_PAUSE_BEFORE_COMMIT:-}" # tests force an interleaving between planning and commit
  publication_input_v input "${next}"
  # Git does not identify a .lock file's owner. Briefly retry the SAME candidate
  # to allow an active publisher to finish; never delete its lock or keep
  # rebuilding records while a possibly abandoned lock remains in place.
  for ((lock_try = 0; lock_try < 6; lock_try++)); do
    ((ADMISSION_CANCELLED == 0)) || return 1
    if [[ -n "${PUBLISH_SCRATCH}" ]]; then
      publish_within_budget "${input}" "${1:-}"
      rc=$?
    else
      TRANSACT_ERR="$(printf '%s' "${input}" | g -c core.filesRefLockTimeout=0 -c core.packedRefsTimeout=0 update-ref --no-deref --stdin 2>&1)"
      rc=$?
    fi
    SNAP_LOADED=0
    ((rc == 0)) && return 0
    ((ADMISSION_CANCELLED == 0)) || return 1
    publication_conflict && return 1
    if publication_lock_busy && ((lock_try < 5)); then
      sleep 0.02
      continue
    fi
    store_write_error "could not publish the state root: ${TRANSACT_ERR}"
  done
}
