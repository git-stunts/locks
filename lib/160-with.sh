# ---------------------------------------------------------------- with

PASS_DEADLINE='' # empty in the first admission pass; afterwards the deadline D that bounds each replan
PASS_PREVIOUS='' # the last wait-clock sample before this pass, to catch a clock that moves backwards

replan_allowed() { # before a replan in a pass: 0 replan, 3 the deadline has passed, 2 clock error
  [[ -n "${PASS_DEADLINE}" ]] || return 0
  local _ra_clock
  system_now_v _ra_clock || return 2
  if ((_ra_clock < PASS_PREVIOUS)); then
    clock_backwards
    return 2
  fi
  ((_ra_clock > PASS_DEADLINE)) && return 3
  return 0
}

pause_then_sample() { # deadline previous-var: pause one second, then 0 when another pass may start, 1 when past the deadline, 2 on a clock error
  local _ps_clock
  clock_pause 1 || return 2
  ((${W_SIGNAL:-0} == 0)) || return 0 # a wrapper's INT or TERM: the caller ends admission
  system_now_v _ps_clock || return 2
  if ((_ps_clock < ${!2})); then
    clock_backwards
    return 2
  fi
  printf -v "$2" '%s' "${_ps_clock}"
  ((_ps_clock <= $1))
}

sem_acquire_with_wait() { # errfile -> 0 acquired (ACQUIRED_LINE set); waits from WAIT_START until WAIT_DEADLINE (wait_deadline)
  local errfile="$1" out rc clock deadline="${WAIT_DEADLINE}" previous="${WAIT_START}" last=''
  PASS_DEADLINE='' # the first pass always runs to its end
  while :; do
    SNAP_LOADED=0 # each attempt reads afresh; a subshell cannot invalidate for us
    PASS_PREVIOUS="${previous}"
    out="$(sem_acquire_once "${W_SEM}" "${W_JOB}" "${W_HOLDER}" "${W_TTL}" 2>"${errfile}")"
    rc=$?
    if ((rc == 0)); then
      ACQUIRED_LINE="${out}"
      return 0
    fi
    if ((rc == 3)); then # the deadline passed before a replan: report the refusal last observed
      printf '%s' "${last}" >&2
      return 1
    fi
    if ((rc != 1)); then
      cat "${errfile}" >&2
      return "${rc}"
    fi
    system_now_v clock || return 2
    if ((clock < previous)); then
      clock_backwards
      return 2
    fi
    previous="${clock}"
    if ((clock >= deadline)); then
      cat "${errfile}" >&2
      return "${rc}"
    fi
    IFS= read -r -d '' last <"${errfile}"
    pause_then_sample "${deadline}" previous
    rc=$?
    ((rc != 2)) || return 2
    if ((rc == 1)); then
      printf '%s' "${last}" >&2
      return 1
    fi
    PASS_DEADLINE="${deadline}"
  done
}

add_wrapper_semaphore() { # NAME or NAME*COUNT, before store discovery
  local claim="$1" name="${1%%\**}" count=1
  valid_job "${name}" || fail "semaphore name '${name}' must match [A-Za-z0-9][A-Za-z0-9._-]*" 2
  if [[ "${claim}" == *\** ]]; then
    if ! decimal_uint count "${claim#*\*}" || ((count < 1 || count > SLOT_COUNT_MAX)); then
      fail "semaphore slot count must be from 1 through ${SLOT_COUNT_MAX}" 2
    fi
  fi
  [[ -z "${W_SEM_COUNTS[${name}]+x}" ]] || fail "duplicate semaphore name '${name}'" 2
  W_SEM_NAMES+=("${name}")
  W_SEM_COUNTS["${name}"]="${count}"
}

cmd_with() {
  W_JOB=''
  W_HOLDER=''
  W_TTL="${DEFAULT_TTL}"
  W_PARENT=''
  W_NOTE=''
  W_PATHS=()
  # Keep the snapshot, the store binding and the command together: the first
  # two become the head of the supervisor's argument tail.
  local wait=0 command=("$1" '') seen_dashdash=0 a W_SEM_NAMES=()
  shift
  local -A W_SEM_COUNTS=()
  while (($# > 0)); do
    a="$1"
    if ((seen_dashdash)); then
      command+=("${a}")
      shift
      continue
    fi
    case "${a}" in
      --job)
        [[ $# -ge 2 ]] || usage
        W_JOB="$2"
        shift 2
        ;;
      --holder)
        [[ $# -ge 2 ]] || usage
        W_HOLDER="$2"
        shift 2
        ;;
      --ttl)
        [[ $# -ge 2 ]] || usage
        W_TTL="$2"
        shift 2
        ;;
      --existing-store)
        [[ $# -ge 2 ]] || fail '--existing-store requires an absolute path' 2
        command[1]="x$2"
        shift 2
        ;;
      --wait)
        [[ $# -ge 2 ]] || usage
        wait="$2"
        shift 2
        ;;
      --parent)
        [[ $# -ge 2 ]] || usage
        W_PARENT="$2"
        shift 2
        ;;
      --sem)
        [[ $# -ge 2 ]] || usage
        add_wrapper_semaphore "$2"
        shift 2
        ;;
      --note)
        [[ $# -ge 2 ]] || usage
        W_NOTE="$2"
        shift 2
        ;;
      --)
        seen_dashdash=1
        shift
        ;;
      -*) usage ;;
      *)
        W_PATHS+=("${a}")
        shift
        ;;
    esac
  done
  # Keep the binding in positional parameters so parser state cannot shadow caller exports.
  set -- "${command[1]}" "${TMPDIR+x}" "${TMPDIR-}"
  command=("${command[0]}" "${command[@]:2}")
  if [[ -n "$1" ]]; then
    [[ "${1#x}" == /* && "${1#x}" != *$'\n'* ]] || fail '--existing-store requires an absolute path on one line' 2
    valid_utf8 "${1#x}" || fail '--existing-store requires a UTF-8 path' 2
  fi
  [[ -n "${W_JOB}" && -n "${W_HOLDER}" ]] || usage
  ((${#command[@]} > 1)) || usage
  ((${#W_SEM_NAMES[@]} + ${#W_PATHS[@]} > 0)) || usage
  decimal_uint wait "${wait}" || fail '--wait is a decimal integer from 0 through 9223372036854775807 seconds' 2
  # Validate everything before acquiring anything: the semaphore path does not pass through claim_args or cmd_sem.
  valid_job "${W_JOB}" || fail "job id '${W_JOB}' must match [A-Za-z0-9][A-Za-z0-9._-]*" 2
  valid_holder "${W_HOLDER}" || fail 'holder must be one valid UTF-8 line' 2
  valid_ttl W_TTL "${W_TTL}" || fail '--ttl is a positive number of seconds' 2
  valid_note "${W_NOTE}" || fail '--note must be one valid UTF-8 line' 2
  [[ -z "${W_PARENT}" ]] || valid_job "${W_PARENT}" || fail "parent id '${W_PARENT}' must match [A-Za-z0-9][A-Za-z0-9._-]*" 2
  wait_deadline "${wait}" # the wait starts here: with_wait does not sample the wait clock again before its first pass
  paths_valid "${W_PATHS[@]}"
  ttl_in_range "${W_TTL}"

  if [[ -z "$1" ]]; then
    resolve_store
  else
    bind_existing_store "${1#x}"
    # The caller's temporary directory can be inside the store that moves.
    local TMPDIR=/tmp
  fi

  local work result rc verify_rc status=0 input_fd error_fd supervisor_body report_lost=1 uncertain=0 unverified=0
  local pass_pid='' pass_interrupted=0
  work="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-with.XXXXXXXX" 2>&1)" || store_write_error "cannot prepare wrapper scratch space: ${work}"
  W_ACQUISITION=''
  W_CHILD=''
  W_SUPERVISOR=''
  W_SIGNAL=0
  W_COMMAND_STATUS=null
  W_ADMITTED=0
  new_acquisition W_ACQUISITION
  trap 'with_signal INT 130' INT
  trap 'with_signal TERM 143' TERM
  trap 'with_suspend' TSTP

  PUBLISH_SCRATCH="${work}/publish" # admission and cleanup publish within the Git budget
  with_wait "${work}/error"
  rc=$?
  if ((rc == 0)); then
    W_ADMITTED=1
    printf '%s\n' "${ACQUIRED_LINE}" >&2
  elif ((W_SIGNAL)); then
    # A group signal can kill Git after it commits but before its receipt.
    # Cleanup uses our preallocated identity even when admission is uncertain.
    W_ADMITTED=1
    report_lost=0
    status="${W_SIGNAL}"
  elif [[ -e "${PUBLISH_SCRATCH}.uncertain" ]]; then
    # A publication terminated at its budget may have committed: never launch, clean up by identity, keep exit 2.
    W_ADMITTED=1
    report_lost=0
    uncertain=1
    status="${rc}"
  else
    status="${rc}"
  fi
  if ((W_ADMITTED && W_SIGNAL == 0 && uncertain == 0)); then
    result="$(with_verify 2>&1)"
    verify_rc=$?
    if ((verify_rc != 0)); then
      printf '%s\n' "${result}" >&2
      ((verify_rc == 1)) || {
        with_failed verification
        unverified=1
      }
      status=125
      report_lost=0
    else
      # A short-lived supervisor gives the command the terminal through fg.
      # The parent uses interruptible wait so it can forward TERM/INT promptly.
      exec {input_fd}<&0
      exec {error_fd}>&2
      set +m
      supervisor_body="$(declare -f with_supervise)"
      (
        # Reset the asynchronous shell's INT disposition before exec. Sharing
        # the caller's group lets fg restore the terminal to that same group.
        trap - INT TERM TSTP
        set -- "$2" "$3" "${BASH}" --noprofile --norc -c "${supervisor_body}; with_supervise \"\$@\"" \
          git-locks-supervisor "$$" "${work}" "${input_fd}" "${error_fd}" "${1#x}" "${command[@]}"
        if [[ "${STORE}" != . ]]; then
          shift 2
          exec env BASH_ENV=/dev/null "$@" 2>/dev/null
        elif [[ -n "$1" ]]; then
          exec env BASH_ENV=/dev/null "TMPDIR=$2" "${@:3}" 2>/dev/null
        else
          exec env -u TMPDIR BASH_ENV=/dev/null "${@:3}" 2>/dev/null
        fi
      ) &
      W_SUPERVISOR=$!
      exec {input_fd}<&-
      exec {error_fd}>&-
      while [[ ! -s "${work}/pid" ]] && kill -0 "${W_SUPERVISOR}" 2>/dev/null; do sleep 0.01; done
      if [[ -s "${work}/pid" ]]; then
        read -r W_CHILD <"${work}/pid"
      else
        : >"${work}/failure"
      fi
      if ((W_SIGNAL == 0)); then
        : >"${work}/run"
        while :; do
          status=0
          wait "${W_SUPERVISOR}" 2>/dev/null || status=$?
          ((W_SIGNAL == 0)) || break
          kill -0 "${W_SUPERVISOR}" 2>/dev/null || break
        done
      fi
      with_stop_child
      if [[ -s "${work}/status" ]]; then
        # Bash may abort fg with status 1 for an interrupted foreground job.
        # The command shell's EXIT receipt preserves the command's real status.
        read -r status <"${work}/status"
      fi
      if [[ -e "${work}/failure" ]]; then
        with_failed launch
        status=125
      elif [[ -e "${work}/store-moved" ]]; then
        with_failed verification
        unverified=1
        status=125
      else
        W_COMMAND_STATUS="${status}"
      fi
      ((W_SIGNAL == 0)) || status="${W_SIGNAL}"
    fi
  fi
  if ((W_ADMITTED)); then
    result="$(with_cleanup "${report_lost}" 2>&1)"
    rc=$?
    [[ -z "${result}" ]] || printf '%s\n' "${result}" >&2
    # After an uncertain publication, 125 means nothing of this invocation was present to release.
    if ((rc != 0)) && ! ((uncertain && rc == 125)); then
      ((rc == 125)) || with_failed cleanup
      status=125
    fi
    result="$(bound_store_current 2>&1)" || {
      # A move noticed before launch has been reported already.
      if ((unverified == 0)); then
        printf '%s\n' "${result}" >&2
        with_failed verification
      fi
      status=125
    }
  fi
  ((W_SIGNAL == 0)) || status="${W_SIGNAL}"
  trap - INT TERM TSTP
  rm -rf -- "${work}"
  return "${status}"
}

with_supervise() { # wrapper-pid work input-fd error-fd expected-store option-snapshot command...; fresh Bash
  local parent_pid="$1" work="$2" input_fd="$3" error_fd="$4"
  shift 4
  exec 2>&"${error_fd}"
  exec {error_fd}>&-
  trap : INT TERM
  trap - TSTP
  # Keep Bash's initial terminal-group cache empty until the first foreground
  # handoff. A wrapper started in the background may be foregrounded later.
  set -m 2>/dev/null
  # Expand arguments in the fresh command shell, after the parent's gate.
  # It turns job control off first (#255): when the caller exports SHELLOPTS,
  # this shell's set -m reaches the command shell through it, which would then
  # run the command in a background group of its own.
  # shellcheck disable=SC2016
  BASH_ENV=/dev/null "${BASH}" --noprofile --norc -c '
    set +m
    input_fd="$1"
    work="$2"
    shift 2
    # $1 is the expected store and $2 the option snapshot; do not bind
    # caller_shellopts - that name may already be an exported application
    # variable (#546).
    exec {input_fd}<&-
    trap '\''result=$?; printf "%s\n" "${result}" >"${work}/status"'\'' EXIT
    trap '\''exit 130'\'' INT
    trap '\''exit 143'\'' TERM
    kill -STOP "${BASHPID}"
    while [[ ! -e "${work}/run" ]]; do sleep 0.01; done
    if [[ -n "$1" && ! "$1" -ef . ]]; then
      : >"${work}/store-moved"
      exit 125
    fi
    shift
    exec {command_error}>&2
    # Bash prefixes a command-lookup error with this launcher and its line
    # number. Report known lookup failures before running the command. The
    # command keeps its own stderr, including text that resembles a shell error.
    (
      _git_locks_path="$2" _git_locks_reason="" _git_locks_status=126
      if [[ "$2" != */* ]]; then
        _git_locks_path=""
        if ! _git_locks_kind="$(builtin type -t -- "$2")"; then
          _git_locks_reason="command not found"
        elif [[ "${_git_locks_kind}" == file || "${_git_locks_kind}" == keyword || "${_git_locks_kind}" == alias ]]; then
          if _git_locks_path="$(builtin type -P -- "$2" && printf x)"; then
            # Strip the output delimiter and sentinel, preserving newlines in the name.
            _git_locks_path="${_git_locks_path%??}"
          else
            _git_locks_reason="command not found"
          fi
        fi
      fi
      _git_locks_missing_interpreter_status() (
        local probe_dir="$1" error status=0
        if [[ -z "${probe_dir}" ]]; then
          probe_dir="$(mktemp -d /tmp/git-locks-interpreter.XXXXXXXX 2>/dev/null)" || return 0
          trap '\''rm -rf -- "${probe_dir}"'\'' EXIT
        fi
        error="$({
          export LC_ALL=C
          CDPATH="" builtin cd -P -- "${probe_dir}" &&
            printf "%s\n" "#!./absent-interpreter" >interpreter-probe &&
            chmod u+x interpreter-probe &&
            ./interpreter-probe
        } 2>&1)" || status=$?
        if ((status == 126 || status == 127)); then
          case "${error}" in
            *": No such file or directory" | *": cannot execute: required file not found") return "${status}" ;;
          esac
        fi
        return 0
      )
      _git_locks_missing_interpreter() {
        local probe_fd probe_pid interpreter error status=0
        # Bound the header read and keep its open off the command shell. A
        # replacement FIFO can block open even after the regular-file check.
        exec {probe_fd}< <(
          export LC_ALL=C
          {
            IFS= read -r -d "" -n 256 sample || :
            if [[ "${sample}" == "#!"* ]]; then
              blanks=$'\'' \t'\''
              separators=$'\'' \t\n'\''
              header="${sample:2}"
              # Darwin terminates the interpreter line at a comment character.
              if [[ "${BASH_VERSINFO[5]}" == *-darwin* ]]; then header="${header%%#*}"; fi
              header="${header#"${header%%[!${blanks}]*}"}"
              interpreter="${header%%[${separators}]*}"
              # A long optional argument can fill the sample. Only a possibly
              # truncated interpreter path makes the classification uncertain.
              if [[ -n "${interpreter}" ]] &&
                { ((${#sample} < 256)) || [[ "${header}" != "${interpreter}" ]]; }; then
                printf "%s\n" "${interpreter}"
              fi
            fi
          } 2>/dev/null <"$1"
        )
        probe_pid=$!
        IFS= read -r -t 1 -u "${probe_fd}" interpreter || status=$?
        exec {probe_fd}<&-
        if ((status != 0)); then
          ((status <= 128)) || kill -TERM "${probe_pid}" 2>/dev/null || :
          return 0
        fi
        [[ "${interpreter}" == /* ]] || interpreter="./${interpreter}"
        # Linux follows nested script interpreters up to its recursion limit.
        if [[ "${BASH_VERSINFO[5]}" == *linux* && -f "${interpreter}" && -x "${interpreter}" && -r "${interpreter}" ]] && ((${2:-0} < 5)); then
          _git_locks_missing_interpreter "${interpreter}" "$((${2:-0} + 1))"
          return "$?"
        fi
        if error="$(CDPATH="" LC_ALL=C builtin cd -P -- "${interpreter}" 2>&1)" ||
          [[ "${error}" != *": No such file or directory" || -e "${interpreter}" || ! -e "$1" ]]; then
          return 0
        fi
        # Prefer the requested script launch result. On Linux a write-open
        # executable fails with ETXTBSY (Text file busy / 126) before the shebang
        # is read; a missing interpreter fails without running the script body.
        # A scratch probe would rewrite the busy case as No such file or directory.
        error="$(
          export LC_ALL=C
          "$BASH" --noprofile --norc -c '\''exec "$1"'\'' bash "$1" 2>&1
        )" || status=$?
        if ((status == 126 || status == 127)); then
          # Busy failures can arrive as "...: Text file busy" or
          # "...: bad interpreter: Text file busy", sometimes with a second
          # Bash line after the reason, so match the reason as a substring.
          case "${error}" in
            *": Text file busy"*)
              _git_locks_reason="Text file busy"
              return "${status}"
              ;;
            *": No such file or directory"* | *": cannot execute: required file not found"* | *": bad interpreter:"*)
              return "${status}"
              ;;
          esac
        fi
        # A missing shebang interpreter can produce 126 or 127, depending on
        # the launcher Bash. Ask that same shell with a private, empty script
        # whose interpreter cannot exist when the requested file did not yield
        # a clear busy or missing-interpreter result itself.
        status=0
        _git_locks_missing_interpreter_status "${work}" || return "$?"
        # A custom TMPDIR may permit temporary files but forbid executable
        # probes. Try the wrapper default in that case.
        [[ "${work%/*}" == /tmp ]] || _git_locks_missing_interpreter_status ""
      }
      if [[ "${_git_locks_path}" == */* ]]; then
        if [[ -d "${_git_locks_path}" ]]; then
          _git_locks_reason="Is a directory"
        elif [[ -e "${_git_locks_path}" ]]; then
          if [[ ! -x "${_git_locks_path}" ]]; then
            _git_locks_reason="Permission denied"
          elif [[ -f "${_git_locks_path}" && -r "${_git_locks_path}" ]]; then
            _git_locks_missing_interpreter "${_git_locks_path}" || {
              _git_locks_status=$?
              [[ -n "${_git_locks_reason}" ]] || _git_locks_reason="No such file or directory"
            }
          fi
        else
          # A physical directory lookup asks the kernel about the whole path
          # without opening a file, following link chains and applying the
          # filesystem limits to each component. An existent file can make cd
          # fail too, so leave a file that just appeared to Bash.
          if ! _git_locks_lookup="$(CDPATH="" LC_ALL=C builtin cd -P -- "${_git_locks_path}" 2>&1)" &&
            [[ ! -e "${_git_locks_path}" ]]; then
            case "${_git_locks_lookup}" in
              *": No such file or directory") _git_locks_reason="command not found" ;;
              *": Permission denied") _git_locks_reason="Permission denied" ;;
              *": Not a directory") _git_locks_reason="Not a directory" ;;
              *": File name too long") _git_locks_reason="File name too long" ;;
              *": Too many levels of symbolic links") _git_locks_reason="Too many levels of symbolic links" ;;
            esac
          fi
        fi
      fi
      if [[ -n "${_git_locks_reason}" ]]; then
        printf "git-locks: %s: %s\n" "$2" "${_git_locks_reason}" >&"${command_error}"
        [[ "${_git_locks_reason}" == "command not found" ]] && exit 127
        exit "${_git_locks_status}"
      fi
    ) || exit "$?"
    # Bash exports its current options. Restore the caller settings for the
    # two options the wrapper enabled if SHELLOPTS is exported.
    if [[ ${SHELLOPTS@a} == *x* ]]; then
      [[ "$1" == *:nounset:* ]] || set +u
      [[ "$1" == *:pipefail:* ]] || set +o pipefail
    fi
    shift
    { "$@" 2>&"${command_error}" {command_error}>&-; } 2>/dev/null
  ' git-locks-command "${input_fd}" "${work}" "$@" <&"${input_fd}" &
  local command_pid=$!
  exec {input_fd}<&-
  # The command cannot finish before fg: only foregrounding resumes this stop.
  wait "${command_pid}" 2>/dev/null || true
  printf '%s\n' "${command_pid}" >"${work}/pid"
  trap 'exit 130' INT
  trap 'exit 143' TERM
  local terminal_fd=2
  # Bash uses stderr as its terminal descriptor in a noninteractive shell.
  # Keep that descriptor attached to the controlling terminal for fg, even
  # when the caller redirected stderr. Only the supervisor ignores TTOU.
  trap '' TTOU
  { exec {terminal_fd}<>/dev/tty; } 2>/dev/null || exec {terminal_fd}>/dev/null
  # Bash breaks enclosing loops when a foreground job stops. Keep fg outside
  # a loop, and re-enter after the caller resumes this invocation.
  with_foreground() {
    local command_status=0 groups='' ps_status=0 caller_group='' foreground_group=''
    groups="$(ps -o pgid= -o tpgid= -p "${parent_pid}" 2>/dev/null)" || ps_status=$?
    # macOS ps is setuid; a sandbox that forbids setuid exec refuses to run it
    # (126), and a system may lack it (127). Without the groups there is no
    # foreground handoff: supervise as for a caller outside the terminal's
    # foreground group. Any other ps status, or groups that cannot be parsed,
    # still fails closed.
    if ((ps_status == 0)); then
      read -r caller_group foreground_group <<<"${groups}"
      if [[ ! "${caller_group}" =~ ^[0-9]+$ || ! "${foreground_group}" =~ ^-?[0-9]+$ ]]; then
        : >"${work}/failure"
        return 125
      fi
    elif ((ps_status != 126 && ps_status != 127)); then
      : >"${work}/failure"
      return 125
    fi
    if [[ -n "${caller_group}" && "${caller_group}" == "${foreground_group}" ]]; then
      set -m 2>&"${terminal_fd}"
      fg %+ >/dev/null 2>&"${terminal_fd}" || command_status=$?
    else
      bg %+ >/dev/null 2>&1
      wait "${command_pid}" 2>/dev/null || command_status=$?
    fi
    jobs -ps >"${work}/stopped"
    if [[ ! -s "${work}/stopped" ]]; then
      return "${command_status}"
    fi
    kill -TSTP "${parent_pid}"
    # Wait without job control (#139): each external here would be a foreground
    # job that takes the terminal from the caller's shell, and on its exit Bash
    # hands the terminal to this stopped wrapper's group.
    set +m
    while [[ ! -e "${work}/continue" ]]; do sleep 0.01; done
    rm -f -- "${work}/continue"
    set -m 2>/dev/null
    with_foreground
  }
  with_foreground
}

with_active_refusal() { # [semaphore] -> this job is already owned by a live invocation
  local _j1 _j2 extra=''
  json_str _j1 "${W_JOB}"
  if [[ -n "${1:-}" ]]; then
    json_str _j2 "$1"
    extra=",\"semaphore\":${_j2}"
  fi
  printf '{"event":"refused","reason":"active","job":%s%s}\n' "${_j1}" "${extra}" >&2
  return 1
}

with_acquire_once() { # one root publication owns every requested resource: 0 admitted, 1 refused, 3 past the wait deadline before a replan
  local attempt ref oid at name sem_lines=()
  local GIT_ADMISSION_BUDGET=1 ADMISSION_CANCELLED=0
  # Let budgeted Git finish before the wrapper starts cleanup by acquisition ID.
  trap 'ADMISSION_CANCELLED=1' TERM
  for ((attempt = 0; attempt < RETRIES; attempt++)); do
    ((ADMISSION_CANCELLED == 0)) || return 1
    if ((attempt > 0)); then
      replan_allowed || return
    fi
    bound_store_current
    snapshot
    claim_reset
    sem_lines=()
    now_v at
    if ((${#W_PATHS[@]})); then
      ref="$(job_ref "${W_JOB}")"
      oid="${REF_OID[${ref}]:-}"
      if [[ -n "${oid}" ]] && record_live "${oid}" "${at}"; then
        with_active_refusal
        return 1
      fi
    fi
    for name in "${W_SEM_NAMES[@]}"; do
      ref="$(sem_slot_ref "${name}" "${W_JOB}")"
      oid="${REF_OID[${ref}]:-}"
      if [[ -n "${oid}" ]] && record_live "${oid}" "${at}"; then
        with_active_refusal "${name}"
        return 1
      fi
    done
    if ((${#W_PATHS[@]})); then
      plan_claim "${W_JOB}" "${W_HOLDER}" "${W_TTL}" "${W_PARENT}" "${W_NOTE}" "${W_ACQUISITION}" "${W_PATHS[@]}"
      ((CONFLICTS == 0)) || return 1
    fi
    for name in "${W_SEM_NAMES[@]}"; do
      plan_sem_acquire "${name}" "${W_JOB}" "${W_HOLDER}" "${W_TTL}" "${W_ACQUISITION}" "${W_SEM_COUNTS[${name}]}" || return 1
      sem_lines+=("${SEM_ACQUIRED_LINE}")
    done
    bound_store_current
    if transact; then
      ((${#sem_lines[@]} == 0)) || printf '%s\n' "${sem_lines[@]}"
      ((${#W_PATHS[@]} == 0)) || printf '%s\n' "${CLAIM_LINE}"
      return 0
    fi
    ((ADMISSION_CANCELLED == 0)) || return 1
    sleep 0.01
  done
  transaction_refusal
  return 1
}

with_wait() { # errfile -> complete admission or refusal, never a partial slot; waits from WAIT_START until WAIT_DEADLINE (wait_deadline)
  local errfile="$1" clock deadline="${WAIT_DEADLINE}" previous="${WAIT_START}" out rc last=''
  PASS_DEADLINE='' # the first pass has no wait deadline
  while ((W_SIGNAL == 0)); do
    PASS_PREVIOUS="${previous}"
    with_acquire_once >"${work}/admitted" 2>"${errfile}" &
    pass_pid=$!
    # Cover a trap between starting the pass and recording its PID.
    if ((W_SIGNAL)); then
      kill -TERM "${pass_pid}" 2>/dev/null || true
    fi
    # Bash interrupts wait to run the wrapper's trap. Join the same pass
    # afterwards so it cannot publish after cleanup starts.
    while :; do
      pass_interrupted=0
      wait "${pass_pid}" 2>/dev/null
      rc=$?
      ((pass_interrupted)) || break
    done
    pass_pid=''
    out=''
    [[ ! -f "${work}/admitted" ]] || out="$(<"${work}/admitted")"
    # Bash 4.4 can report success after TERM interrupts an empty capture.
    if ((rc == 0)) && [[ "${W_SIGNAL}" == 0 || -n "${out}" ]]; then
      ACQUIRED_LINE="${out}"
      return 0
    fi
    ((W_SIGNAL == 0)) || return "${W_SIGNAL}"
    if ((rc == 3)); then # the deadline passed before a replan: report the refusal last observed
      printf '%s' "${last}" >&2
      return 1
    fi
    if ((rc != 1)); then
      cat "${errfile}" >&2
      return "${rc}"
    fi
    system_now_v clock || return 2
    if ((clock < previous)); then
      clock_backwards
      return 2
    fi
    previous="${clock}"
    if ((clock >= deadline)); then
      cat "${errfile}" >&2
      return "${rc}"
    fi
    IFS= read -r -d '' last <"${errfile}"
    pause_then_sample "${deadline}" previous
    rc=$?
    ((rc != 2)) || return 2
    ((W_SIGNAL == 0)) || return "${W_SIGNAL}"
    if ((rc == 1)); then
      printf '%s' "${last}" >&2
      return 1
    fi
    PASS_DEADLINE="${deadline}"
  done
  return "${W_SIGNAL}"
}

with_reason() { # ref -> W_OWN_OID, W_REASON for this invocation's acquisition
  W_OWN_OID="${REF_OID[$1]:-}"
  W_REASON=''
  local acquired at
  if [[ -z "${W_OWN_OID}" ]]; then
    W_REASON=missing
    return 0
  fi
  field_v acquired "${W_OWN_OID}" acquisition
  if [[ "${acquired}" != "${W_ACQUISITION}" ]]; then
    W_REASON=superseded
    return 0
  fi
  now_v at
  record_live "${W_OWN_OID}" "${at}" || W_REASON=expired
  return 0
}

with_lost_line() { # reason [semaphore]
  local _j1 _j2 _j3 extra=''
  json_str _j1 "${W_JOB}"
  json_str _j2 "${W_ACQUISITION}"
  if [[ -n "${2:-}" ]]; then
    json_str _j3 "$2"
    extra=",\"semaphore\":${_j3}"
  fi
  printf '{"event":"lost","reason":"%s","job":%s,"acquisition":%s,"command_status":%s%s}\n' \
    "$1" "${_j1}" "${_j2}" "${W_COMMAND_STATUS}" "${extra}"
}

with_failed() { # cleanup|verification|launch -> lifecycle failed independently of command status
  local _j1
  json_str _j1 "${W_JOB}"
  printf '{"event":"with-failed","reason":"%s","job":%s,"command_status":%s}\n' "$1" "${_j1}" "${W_COMMAND_STATUS}" >&2
}

with_verify() { # check ownership and liveness once more before launching the command
  local ref lost=0 name
  bound_store_current
  GIT_ADMISSION_BUDGET=1 snapshot
  if ((${#W_PATHS[@]})); then
    ref="$(job_ref "${W_JOB}")"
    with_reason "${ref}"
    if [[ -n "${W_REASON}" ]]; then
      with_lost_line "${W_REASON}"
      lost=1
    fi
  fi
  for name in "${W_SEM_NAMES[@]}"; do
    ref="$(sem_slot_ref "${name}" "${W_JOB}")"
    with_reason "${ref}"
    if [[ -n "${W_REASON}" ]]; then
      with_lost_line "${W_REASON}" "${name}"
      lost=1
    fi
  done
  bound_store_current
  return "${lost}"
}

with_cleanup() { # report-lost (0/1) -> one guarded release of all still-owned resources
  local attempt ref lost line _j1 _j2 live_after i name
  local lines=() losses=()
  json_str _j1 "${W_JOB}"
  for ((attempt = 0; attempt < RETRIES; attempt++)); do
    # Report an already unreadable budget clock before starting the cleanup reads.
    if test_clock_enabled; then
      system_now_v _ || return 2
    fi
    GIT_ADMISSION_BUDGET=1 snapshot
    plan_reset
    lines=()
    losses=()
    lost=0
    if ((${#W_PATHS[@]})); then
      ref="$(job_ref "${W_JOB}")"
      with_reason "${ref}"
      if [[ -n "${W_REASON}" ]]; then
        lost=1
        losses+=("$(with_lost_line "${W_REASON}")")
      fi
      if [[ -z "${W_REASON}" || "${W_REASON}" == expired ]]; then
        plan_terminate "${W_JOB}" || fail "${PLAN_CONFLICT}" 1
        line="{\"event\":\"released\",\"job\":${_j1},\"paths\":${TERMINATED_PATHS}"
        [[ "${TERMINATED_CASCADE}" == '[]' ]] || line+=",\"cascaded\":${TERMINATED_CASCADE}"
        lines+=("${line}}")
      fi
    fi
    for name in "${W_SEM_NAMES[@]}"; do
      ref="$(sem_slot_ref "${name}" "${W_JOB}")"
      with_reason "${ref}"
      if [[ -n "${W_REASON}" ]]; then
        lost=1
        losses+=("$(with_lost_line "${W_REASON}" "${name}")")
      fi
      if [[ -z "${W_REASON}" || "${W_REASON}" == expired ]]; then
        sem_read "${name}" || sem_missing "${name}"
        live_after="${SEM_LIVE}"
        for i in "${!SLOT_JOBS[@]}"; do
          if [[ "${SLOT_JOBS[${i}]}" == "${W_JOB}" ]] && ((SLOT_LIVE[i])); then
            live_after=$((live_after - SLOT_COUNTS[i]))
          fi
        done
        plan_set "${ref}" "${W_OWN_OID}" '' || fail "${PLAN_CONFLICT}" 1
        sem_plan_generation "${name}"
        json_str _j2 "${name}"
        lines+=("{\"event\":\"released\",\"semaphore\":${_j2},\"job\":${_j1},\"live\":${live_after},\"capacity\":${SEM_CAP}}")
      fi
    done
    if ((${#PLAN_ORDER[@]} > 0)) && ! transact; then
      sleep 0.01
      continue
    fi
    ((${#lines[@]} == 0)) || printf '%s\n' "${lines[@]}"
    if ((lost)); then
      (($1 == 0)) || printf '%s\n' "${losses[@]}"
      return 125
    fi
    return 0
  done
  transaction_refusal
  return 1
}

with_suspend() { # keep ownership while the foreground command is stopped
  if [[ -n "${pass_pid}" ]]; then
    pass_interrupted=1
  fi
  if ((W_SIGNAL == 0)); then
    [[ -z "${W_CHILD}" ]] || kill -STOP -- "-${W_CHILD}" 2>/dev/null || true
    kill -STOP "$$"
  fi
  # Execution resumes here after the caller foregrounds/continues the wrapper.
  : >"${work}/continue"
}

with_signal() { # signal exit-status: defer cleanup until any active Git publication finishes
  W_SIGNAL="$2"
  if [[ -n "${pass_pid}" ]]; then
    pass_interrupted=1
    kill -TERM "${pass_pid}" 2>/dev/null || true
  fi
  [[ -z "${W_CHILD}" ]] || kill -s "$1" -- "-${W_CHILD}" 2>/dev/null || true
}

with_stop_child() { # TERM/INT already forwarded; allow two seconds, then stop the whole group
  local attempt
  [[ -n "${W_CHILD}" ]] || return 0
  # Covers a signal arriving between the background fork and PID registration.
  if ((W_SIGNAL == 130)); then
    kill -INT -- "-${W_CHILD}" 2>/dev/null || true
  else
    kill -TERM -- "-${W_CHILD}" 2>/dev/null || true
  fi
  # A stopped command must continue to receive a pending terminating signal.
  : >"${work}/continue"
  kill -CONT -- "-${W_CHILD}" 2>/dev/null || true
  for ((attempt = 0; attempt < 100; attempt++)); do
    kill -0 -- "-${W_CHILD}" 2>/dev/null || break
    sleep 0.02
  done
  kill -KILL -- "-${W_CHILD}" 2>/dev/null || true
  wait "${W_SUPERVISOR}" 2>/dev/null || true
  W_CHILD=''
  W_SUPERVISOR=''
}
