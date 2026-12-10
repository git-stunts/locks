# shellcheck shell=bash
# Sourced by the Bash CLI suites and aggregate parity entry.
# shellcheck source=scripts/require-docker.sh
source "${BASH_SOURCE[0]%/*}/../scripts/require-docker.sh" || exit 1
# Tests for git-locks. Pure bash, no framework: each case makes its own
# temporary repository, drives bin/git-locks, and asserts exit codes, stdout,
# stderr, and the refs left behind. RED before the binary exists: every case
# fails on "command not found".
#
# Oracle: exit status, exact refs under refs/locks/, and substrings of the
# messages that name a holder. Every input is constructed here; the clock is
# fixed with GIT_LOCKS_NOW, or moved by the test through a GIT_LOCKS_CLOCK file
# for a background command. Nothing here sleeps, reads the wall clock, or bounds
# a wait by real time: background commands are synchronized on the events they
# announce (see open_events). Blind spot: the concurrency case proves exactly one
# winner among N racers on one machine; it does not model a networked remote.
set -uo pipefail

# A git hook exports GIT_DIR and friends; inherited here, every git call in a
# temporary repository below would target the hook's repository instead.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_PREFIX GIT_OBJECT_DIRECTORY GIT_NAMESPACE

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export PATH="${HERE}/../bin:${PATH}"
# shellcheck source=test/candidate.sh
source "${HERE}/candidate.sh" || exit 1
select_test_cli "${HERE}/../bin/git-locks" || exit 1
# LOCKS_TEST_CANDIDATE=<path> runs every case against a candidate implementation, such as the Rust
# preview, under the name git-locks (#68). Unset or empty, the cases drive bin/git-locks as before.
# A candidate that is not an executable file is refused: a dangling link would let PATH fall back to
# bin/git-locks and pass as candidate evidence.
if [[ -n "${LOCKS_TEST_CANDIDATE:-}" ]]; then
  LOCKS_TEST_CANDIDATE="${LOCKS_TEST_CLI}"
  export LOCKS_TEST_CANDIDATE
  CANDIDATE_BIN="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-candidate.XXXXXX")" || exit 1
  trap 'rm -rf "${CANDIDATE_BIN}"' EXIT
  ln -s "${LOCKS_TEST_CANDIDATE}" "${CANDIDATE_BIN}/git-locks" || exit 1
  export PATH="${CANDIDATE_BIN}:${PATH}"
fi
fixture_git() { python3 "${HERE}/store-fixture.py" "$@"; }
PASS=0
FAIL=0
FAILED=()
# Case files use this line count after calling lines().
# shellcheck disable=SC2034
n=0

check() { # label got want
  if [[ "$2" == "$3" ]]; then
    PASS=$((PASS + 1))
    printf '  ok   %s\n' "$1"
  else
    FAIL=$((FAIL + 1))
    FAILED+=("$1")
    printf '  FAIL %s\n       got:  %q\n       want: %q\n' "$1" "$2" "$3"
  fi
}

contains() { # label haystack needle
  if [[ "$2" == *"$3"* ]]; then
    PASS=$((PASS + 1))
    printf '  ok   %s\n' "$1"
  else
    FAIL=$((FAIL + 1))
    FAILED+=("$1")
    printf '  FAIL %s\n       text: %q\n       lacks: %q\n' "$1" "$2" "$3"
  fi
}

mkrepo() {
  local d
  d="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-test.XXXXXX")"
  git -C "${d}" init -q -b main
  printf '%s' "${d}"
}

lines() { # VAR TEXT: set VAR to the number of lines in TEXT
  local count
  count="$(printf '%s\n' "$2" | wc -l)"
  printf -v "$1" '%s' "${count//[[:space:]]/}"
}

SCHEMA_FILE="${HERE}/../schema/git-locks.schema.json"
valid() { # label TEXT: every non-empty line of TEXT validates against the public schema (python3 + jsonschema)
  local rc
  python3 -c '
import json, sys
import jsonschema
schema = json.load(open(sys.argv[1]))
for line in sys.argv[2].splitlines():
    if line.strip():
        jsonschema.validate(json.loads(line), schema)
' "${SCHEMA_FILE}" "$2" >/dev/null 2>&1
  rc=$?
  check "$1 validates against schema/git-locks.schema.json" "${rc}" "0"
}

jval() { # VAR JSON-LINE KEY: the raw JSON value of KEY at the top level of the first object that has it (string with quotes, number, array, literal), or empty
  local line="$2" key="$3" val=''
  if [[ "${line}" =~ \"${key}\":(\"([^\"\\]|\\.)*\"|-?[0-9]+|\[[^]]*\]|true|false|null) ]]; then
    val="${BASH_REMATCH[1]}"
  fi
  printf -v "$1" '%s' "${val}"
}

jfields() { # label JSON-LINE key=value... : each key's raw JSON value equals the expectation, in any key order
  local label="$1" line="$2" pair key want got ok=1 missing=''
  shift 2
  for pair in "$@"; do
    key="${pair%%=*}"
    want="${pair#*=}"
    jval got "${line}" "${key}"
    if [[ "${got}" != "${want}" ]]; then
      ok=0
      missing+=" ${key}: got ${got:-<absent>}, want ${want};"
    fi
  done
  if ((ok)); then
    PASS=$((PASS + 1))
    printf '  ok   %s\n' "${label}"
  else
    FAIL=$((FAIL + 1))
    FAILED+=("${label}")
    printf '  FAIL %s\n       line: %q\n       mismatch:%s\n' "${label}" "${line}" "${missing}"
  fi
}

jstr() { # VAR JSON-LINE KEY: the string value of KEY (first occurrence), or empty
  local line="$2" key="$3" val=''
  [[ "${line}" =~ \"${key}\":\"([^\"]*)\" ]] && val="${BASH_REMATCH[1]}"
  printf -v "$1" '%s' "${val}"
}

# Background commands are synchronized on events, never on time. Each such case opens a fresh
# directory EV whose one FIFO, events, the test holds open read-write on fd 9. The command's gate
# readiness (GATE.ready) and clock announcements (CLOCK.ready) are symlinks to it, so they arrive
# in order and never block the command; the background subshell adds "pid N" when the command
# starts and "exit N" when it ends, so a command that exits early fails the case instead of
# leaving a read waiting. A gate opens when the test creates GATE; time passes when the test
# rewrites CLOCK. A command that never announces and never exits is ended by the runner's job
# limit, not by a time bound here.
open_events() { # epoch: a fresh EV with its GATE and CLOCK, the clock at epoch, its events on fd 9
  EV="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-events.XXXXXX")"
  # Case files pass this path to the command under test.
  # shellcheck disable=SC2034
  GATE="${EV}/gate"
  CLOCK="${EV}/clock"
  mkfifo "${EV}/events"
  ln -s events "${EV}/gate.ready"
  ln -s events "${EV}/clock.ready"
  mkdir "${EV}/tmp"
  set_clock "$1"
  exec 9<>"${EV}/events"
  BG_PID=''
  BG_EXIT=''
}

set_clock() { # epoch: replace the clock file in one rename, so a command never reads a partial write
  printf '%s\n' "$1" >"${CLOCK}.next" && mv -f "${CLOCK}.next" "${CLOCK}"
}

spawn() { # out err command...: run command in the background on the case's clock (err - joins out); BG is its subshell
  local out="$1" err="$2"
  shift 2
  (
    if [[ "${err}" == - ]]; then
      env -u GIT_LOCKS_NOW GIT_LOCKS_CLOCK="${CLOCK}" TMPDIR="${EV}/tmp" "$@" >"${out}" 2>&1 &
    else
      env -u GIT_LOCKS_NOW GIT_LOCKS_CLOCK="${CLOCK}" TMPDIR="${EV}/tmp" "$@" >"${out}" 2>"${err}" &
    fi
    printf 'pid %s\n' "$!" >&9
    wait "$!"
    rc=$?
    printf 'exit %s\n' "${rc}" >&9
    exit "${rc}"
  ) &
  BG=$!
}

read_event() { # VAR: exactly one line from fd 9; records BG_PID and BG_EXIT (locals are prefixed: printf -v would fill a same-named local, not the caller's)
  local _re_line=''
  IFS= read -r _re_line <&9
  case "${_re_line}" in
    'pid '*) BG_PID="${_re_line#pid }" ;;
    'exit '*) BG_EXIT="${_re_line#exit }" ;;
    *) ;;
  esac
  printf -v "$1" '%s' "${_re_line}"
}

next_event() { # VAR: the next announcement, or the recorded "exit N" once the command has ended
  local _ne_line
  if [[ -n "${BG_EXIT}" ]]; then
    _ne_line="exit ${BG_EXIT}"
  else
    read_event _ne_line
    while [[ "${_ne_line}" == 'pid '* ]]; do
      read_event _ne_line
    done
  fi
  printf -v "$1" '%s' "${_ne_line}"
}

signal_bg() { # signal: send it to the background command itself, not its subshell, unless it has ended
  local _sb_line
  # One line at a time: the pid line may follow the announcement, and nothing else arrives while the command waits.
  while [[ -z "${BG_PID}" && -z "${BG_EXIT}" ]]; do
    read_event _sb_line
  done
  [[ -n "${BG_EXIT}" ]] || kill "-$1" "${BG_PID}" 2>/dev/null
}

announced() { # label want: the command's next event is want; anything else fails and stops the command
  local got
  next_event got
  check "$1" "${got}" "$2"
  [[ "${got}" == "$2" ]] || signal_bg KILL
}

finish_bg() { # VAR: wait for the command to end, passing further gate passes; a clock announcement means it waits again, which fails and stops it
  local _event
  while [[ -z "${BG_EXIT}" ]]; do
    next_event _event
    case "${_event}" in
      ready | 'exit '*) ;;
      *)
        check "the command ends without waiting for its clock again" "${_event}" 'exit'
        signal_bg KILL
        ;;
    esac
  done
  wait "${BG}" 2>/dev/null
  exec 9<&-
  printf -v "$1" '%s' "${BG_EXIT}"
}

refs() { # subject-repo [prefix] -> refs in whatever store resolves for it; directory tokens (refs/locks/dirs/, not locks) are left out unless asked for
  local store line
  line="$(cd "$1" && git-locks store)" || return 1
  jstr store "${line}" store
  fixture_git --git-dir="${store}" for-each-ref --format='%(refname)' "refs/locks/${2:-}" | grep -v '^refs/locks/dirs/' | sort
  return 0
}

dir_tokens() { # subject-repo -> the number of directory token refs
  local store line
  line="$(cd "$1" && git-locks store)" || return 1
  jstr store "${line}" store
  fixture_git --git-dir="${store}" for-each-ref --format='%(refname)' 'refs/locks/dirs/' | wc -l | tr -d ' '
}

export GIT_LOCKS_TEST_HOOKS=1 GIT_LOCKS_NOW=1000000
REAL_HOME="${HOME}"
HOME="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-home.XXXXXX")"
export HOME
unset GIT_LOCKS_STORE GIT_LOCKS_HOME
# Never under the operator's home: every store this suite creates lives in the throwaway HOME above.
case "${HOME}/" in
  "${REAL_HOME}/"*)
    printf 'test.sh: refusing to run with HOME under %s\n' "${REAL_HOME}" >&2
    exit 2
    ;;
  *) ;;
esac

broken_read_shim() {
  local directory git
  directory="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-broken.XXXXXX")" || return 1
  git="$(command -v git)" || return 1
  printf '#!/usr/bin/env bash\nif [[ " $* " == *" for-each-ref "* ]]; then echo "fatal: injected read failure" >&2; exit 128; fi\nexec "%s" "$@"\n' "${git}" >"${directory}/git"
  chmod +x "${directory}/git" || return 1
  printf "%s\n" "${directory}"
}

jsonl_ok() { python3 -c 'import json,sys; [json.loads(l) for l in sys.stdin if l.strip()]'; }

finish_cli_suite() {
  printf '\n%d passed, %d failed\n' "${PASS}" "${FAIL}"
  if ((FAIL > 0)); then
    printf 'failed: %s\n' "${FAILED[@]}"
    exit 1
  fi
}
