#!/usr/bin/env bash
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
# LOCKS_TEST_CANDIDATE=<path> runs every case against a candidate implementation, such as the Rust
# preview, under the name git-locks (#68). Unset or empty, the cases drive bin/git-locks as before.
# A candidate that is not an executable file is refused: a dangling link would let PATH fall back to
# bin/git-locks and pass as candidate evidence.
if [[ -n "${LOCKS_TEST_CANDIDATE:-}" ]]; then
  [[ "${LOCKS_TEST_CANDIDATE}" == /* ]] || LOCKS_TEST_CANDIDATE="${PWD}/${LOCKS_TEST_CANDIDATE}"
  if [[ ! -f "${LOCKS_TEST_CANDIDATE}" || ! -x "${LOCKS_TEST_CANDIDATE}" ]]; then
    printf 'LOCKS_TEST_CANDIDATE is not an executable file: %s\n' "${LOCKS_TEST_CANDIDATE}" >&2
    exit 1
  fi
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
n=0 # line counts, set by lines()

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

OUT_WAITER="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"
OUT_WAITER2="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"
OUT_SWEEP="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"
OUT_PRE="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"
ERR_PRE="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"
OUT_LEAF3="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"
ERR_LEAF3="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"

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

# A read can fail before a command reaches either of its two announcements (#221).
open_events 1000000
mkdir "${EV}/git-shim"
cat >"${EV}/git-shim/git" <<'SH'
#!/usr/bin/env bash
if [[ " $* " == *" symbolic-ref "* && " $* " == *" --no-recurse "* ]]; then
  printf '%s\n' "error: unknown option \`no-recurse'" >&2
  exit 129
fi
exec "${EARLY_EXIT_GIT}" "$@"
SH
chmod +x "${EV}/git-shim/git"
early_exit_git="$(command -v git)" || exit 1
spawn "${EV}/out" "${EV}/err" env PATH="${EV}/git-shim:${PATH}" EARLY_EXIT_GIT="${early_exit_git}" \
  GIT_LOCKS_STORE="${EV}/store.git" GIT_LOCKS_PAUSE_AFTER_READ="${GATE}" \
  git-locks with --job waiter --holder h --wait 20 x.md -- true
announced "a failed store read reports exit before the snapshot gate" 'exit 2'
announced "a second announcement check still reports the failed read's exit" 'exit 2'
early_exit_rc=''
finish_bg early_exit_rc
check "the background command ended with a failed store read" "${early_exit_rc}" 2
early_exit_err="$(<"${EV}/err")"
jfields "the failed read still reports its structured error" "${early_exit_err}" 'event="error"' 'reason="store-read"'
contains "the failed read names the unsupported Git option" "${early_exit_err}" 'unknown option `no-recurse'

# ---------------------------------------------------------------- claim / check / list

R="$(mkrepo)"
cd "${R}" || exit 2
out="$(git-locks claim --job j1 --holder alice notes/x.md 'briefs/2026-09-15/y z.md' 2>&1)"
rc=$?
check "claim exits 0" "${rc}" "0"
jfields "claim prints the holder" "${out}" 'holder="alice"'
got="$(refs "${R}" | wc -l | tr -d ' ')"
check "claim writes one job ref and one ref per path" "${got}" "3"
got="$(refs "${R}" jobs/)"
check "the job ref exists" "${got}" "refs/locks/jobs/j1"

out="$(git-locks check notes/x.md 2>&1)"
rc=$?
check "check on a held path exits 1" "${rc}" "1"
contains "check names the holder" "${out}" "alice"
contains "check names the job" "${out}" "j1"

out="$(git-locks check notes/free.md 2>&1)"
rc=$?
check "check on a free path exits 0" "${rc}" "0"
jfields "check says free" "${out}" 'state="free"'

out="$(git-locks check 'briefs/2026-09-15/y z.md' 2>&1)"
check "a path with a space is held" "$?" "1"

out="$(git-locks check ./notes/x.md 2>&1)"
check "a leading ./ names the same path" "$?" "1"

out="$(git-locks list 2>&1)"
contains "list shows the holder" "${out}" "alice"
contains "list shows the job" "${out}" "j1"
contains "list shows the path with the space" "${out}" "briefs/2026-09-15/y z.md"

# Read the acquisition store without initializing a missing one.
inventory_store="${HOME}/read-only-inventory/store.git"
inventory_err="${HOME}/inventory.err"
out="$(GIT_LOCKS_STORE="${inventory_store}" git-locks list --no-init 2>"${inventory_err}")"
check "list --no-init reports an absent store" "$?" "1"
check "an absent store produces no inventory lines" "${out}" ""
out="$(cat "${inventory_err}")"
jfields "absent inventory has a distinct event" "${out}" 'event="store-missing"'
valid "absent inventory event" "${out}"
reported_store=''
jstr reported_store "${out}" store
check "the missing event names the selected store" "${reported_store}" "${inventory_store}"
if test -e "${HOME}/read-only-inventory"; then status=0; else status=1; fi
check "list --no-init creates no store directories" "${status}" "1"

empty_inventory="${HOME}/empty-inventory.git"
GIT_LOCKS_STORE="${empty_inventory}" git-locks store >/dev/null
check "the empty control has an initialized store" "$?" "0"
out="$(GIT_LOCKS_STORE="${empty_inventory}" git-locks list --no-init 2>&1)"
check "an initialized empty inventory is a successful read" "$?" "0"
check "an initialized empty inventory emits no events" "${out}" ""

out="$(GIT_LOCKS_STORE="${inventory_store}" git-locks claim --job inventory --holder alice inventory/ 2>&1)"
check "the acquisition creates its selected store" "$?" "0"
out="$(GIT_LOCKS_STORE="${inventory_store}" git-locks list --no-init 2>&1)"
check "list --no-init reads the same store as claim" "$?" "0"
jfields "read-only inventory reports the live lease" "${out}" 'job="inventory"' 'state="live"'

out="$(GIT_LOCKS_STORE="${inventory_store}/HEAD/no-store" git-locks list --no-init 2>&1)"
check "an invalid store ancestor is an operational error" "$?" "2"
jfields "an invalid store cannot appear empty" "${out}" 'event="error"' 'reason="store-read"'

printf -v oversized_component '%0700d' 0
out="$(GIT_LOCKS_STORE="${HOME}/${oversized_component}/store.git" git-locks list --no-init 2>&1)"
check "an overlong store path is an operational error" "$?" "2"
jfields "an overlong store path cannot appear absent" "${out}" 'event="error"' 'reason="store-read"'

nested_missing="${HOME}/missing-inventory-parent"
out="$(GIT_LOCKS_STORE="${nested_missing}/${oversized_component}/store.git" git-locks list --no-init 2>&1)"
check "an overlong component below an absent parent is an operational error" "$?" "2"
jfields "the hidden invalid component cannot appear absent" "${out}" 'event="error"' 'reason="store-read"'
if test -e "${nested_missing}"; then status=0; else status=1; fi
check "checking an invalid component creates no parent" "${status}" "1"

inventory_siblings="${HOME}/inventory-siblings"
mkdir -p "${inventory_siblings}"
check "create the directory for the sibling symlink fixture" "$?" "0"
ln -s "${inventory_siblings}/${oversized_component}" "${inventory_siblings}/store.git"
check "create the unrelated sibling symlink" "$?" "0"
if test -L "${inventory_siblings}/store.git"; then status=0; else status=1; fi
check "the unrelated fixture really is a symlink" "${status}" "0"
out="$(GIT_LOCKS_STORE="${inventory_siblings}/missing/store.git" git-locks list --no-init 2>&1)"
check "an unrelated sibling symlink cannot invalidate an absent store" "$?" "1"
jfields "a valid path beside the unrelated symlink reports absence" "${out}" 'event="store-missing"'
if test -e "${inventory_siblings}/missing"; then status=0; else status=1; fi
check "a sibling probe creates no directories" "${status}" "1"

# Git's diagnostic buffer can be shorter than a valid pathname on Linux.
path_max="$(getconf PATH_MAX "${HOME}")"
long_inventory="${HOME}/missing-inventory"
printf -v part '%096d' 0
while ((${#long_inventory} + ${#part} + 3 < path_max)); do
  long_inventory+="/${part}"
done
printf -v tail '%0*d' "$((path_max - ${#long_inventory} - 2))" 0
long_inventory+="/${tail}"
out="$(GIT_LOCKS_STORE="${long_inventory}" git-locks list --no-init 2>&1)"
check "a missing store near the pathname limit is still absent" "$?" "1"
jfields "a valid long path reports absence" "${out}" 'event="store-missing"'
out="$(GIT_LOCKS_STORE="${long_inventory}0" git-locks list --no-init 2>&1)"
check "a pathname over the limit remains an operational error" "$?" "2"
jfields "an invalid long path still fails closed" "${out}" 'reason="store-read"'

# ---------------------------------------------------------------- conflict / disjoint / re-claim

out="$(git-locks claim --job j2 --holder bob notes/x.md 2>&1)"
rc=$?
check "overlapping claim by another job exits 1" "${rc}" "1"
contains "overlapping claim names the holder" "${out}" "alice"
contains "overlapping claim names the path" "${out}" "notes/x.md"
got="$(refs "${R}" jobs/j2)"
check "a refused claim leaves no job ref behind" "${got}" ""

out="$(git-locks claim --job j2 --holder bob notes/other.md 2>&1)"
check "a disjoint claim by another job exits 0" "$?" "0"
got="$(refs "${R}" | wc -l | tr -d ' ')"
check "two jobs, three paths" "${got}" "5"

out="$(git-locks claim --job j1 --holder alice notes/x.md notes/added.md 2>&1)"
check "re-claim by the same job exits 0" "$?" "0"
git-locks check 'briefs/2026-09-15/y z.md' >/dev/null 2>&1
check "re-claim frees the path no longer listed" "$?" "0"
git-locks check notes/added.md >/dev/null 2>&1
check "re-claim holds the path newly listed" "$?" "1"

out="$(git-locks claim --job j2 --holder bob notes/added.md 2>&1)"
check "the re-claimed path is held against another job" "$?" "1"

# ---------------------------------------------------------------- release

out="$(git-locks release --job j1 2>&1)"
check "release exits 0" "$?" "0"
got="$(refs "${R}")"
h="$(printf '%s' notes/other.md | git hash-object --stdin)" # content hash: identical in any store
check "release removes the job ref and its path refs" "${got}" "refs/locks/jobs/j2
refs/locks/paths/${h}"
out="$(git-locks release --job j1 2>&1)"
check "release of a missing lock exits 0" "$?" "0"
jfields "release of a missing lock says so" "${out}" 'event="nothing"'

# ---------------------------------------------------------------- expiry

R="$(mkrepo)"
cd "${R}" || exit 2
GIT_LOCKS_NOW=1000 git-locks claim --job old --holder bob --ttl 100 notes/e.md >/dev/null 2>&1
out="$(GIT_LOCKS_NOW=1050 git-locks check notes/e.md 2>&1)"
check "before expiry the path is held" "$?" "1"
out="$(GIT_LOCKS_NOW=1200 git-locks check notes/e.md 2>&1)"
rc=$?
check "after expiry the path is free" "${rc}" "0"
jfields "after expiry check still names the expired holder" "${out}" 'state="expired"'
contains "after expiry check names who held it" "${out}" "bob"
out="$(GIT_LOCKS_NOW=1200 git-locks list 2>&1)"
jfields "list marks the lock expired" "${out}" 'state="expired"'
out="$(GIT_LOCKS_NOW=1200 git-locks claim --job new --holder alice notes/e.md 2>&1)"
check "a claim over an expired lock succeeds" "$?" "0"
got="$(refs "${R}" jobs/)"
check "the expired job ref is evicted by the claim" "${got}" "refs/locks/jobs/new"
out="$(GIT_LOCKS_NOW=1050 git-locks claim --job other --holder bob notes/e.md 2>&1)"
check "the new lock is held again" "$?" "1"

GIT_LOCKS_NOW=1000 git-locks claim --job sweepme --holder bob --ttl 10 notes/s.md >/dev/null 2>&1
out="$(GIT_LOCKS_NOW=5000 git-locks sweep 2>&1)"
check "sweep exits 0" "$?" "0"
jfields "sweep names what it removed" "${out}" 'event="swept"' 'job="sweepme"'
got="$(refs "${R}" jobs/)"
check "sweep removes only expired locks" "${got}" "refs/locks/jobs/new"

# ---------------------------------------------------------------- usage refusals

R="$(mkrepo)"
cd "${R}" || exit 2
git-locks claim --job u --holder h >/dev/null 2>&1
check "claim with no path exits 2" "$?" "2"
git-locks claim --holder h a.md >/dev/null 2>&1
check "claim with no --job exits 2" "$?" "2"
git-locks claim --job u a.md >/dev/null 2>&1
check "claim with no --holder exits 2" "$?" "2"
git-locks claim --job u --holder h /abs/path.md >/dev/null 2>&1
check "an absolute path is refused with 2" "$?" "2"
git-locks claim --job u --holder h ../escape.md >/dev/null 2>&1
check "a .. path is refused with 2" "$?" "2"
git-locks claim --job 'bad name' --holder h a.md >/dev/null 2>&1
check "a job id with a space is refused with 2" "$?" "2"
git-locks bogus >/dev/null 2>&1
check "an unknown subcommand exits 2" "$?" "2"
got="$(refs "${R}")"
check "usage refusals leave no refs" "${got}" ""

# ---------------------------------------------------------------- one winner under contention

R="$(mkrepo)"
cd "${R}" || exit 2
wins=0
pids=()
for i in $(seq 1 20); do
  (git-locks claim --job "racer${i}" --holder "h${i}" contended.md >/dev/null 2>&1) &
  pids+=($!)
done
for p in "${pids[@]}"; do
  if wait "${p}"; then wins=$((wins + 1)); fi
done
check "twenty concurrent claims on one path: exactly one wins" "${wins}" "1"
got="$(refs "${R}" jobs/ | wc -l | tr -d ' ')"
check "exactly one job ref survives the race" "${got}" "1"
got="$(refs "${R}" paths/ | wc -l | tr -d ' ')"
check "exactly one path ref survives the race" "${got}" "1"

# ---------------------------------------------------------------- multi-path claims are all-or-nothing

R="$(mkrepo)"
cd "${R}" || exit 2
git-locks claim --job a --holder ha shared.md >/dev/null 2>&1
git-locks claim --job b --holder hb mine.md shared.md >/dev/null 2>&1
check "a claim with one held path among several is refused" "$?" "1"
git-locks check mine.md >/dev/null 2>&1
check "and the free path in that claim was not taken" "$?" "0"

# ---------------------------------------------------------------- where the store lives

R="$(mkrepo)"
cd "${R}" || exit 2
top="$(git rev-parse --show-toplevel)"
line="$(git-locks store)"
jstr got "${line}" store
check "the default store is under HOME/.git-stunts/locks mirroring the subject's absolute path" "${got}" "${HOME}/.git-stunts/locks${top}"
git-locks claim --job d --holder h a.md >/dev/null 2>&1
got="$(git -C "${R}" for-each-ref refs/locks/)"
check "by default the subject repo gets no refs at all" "${got}" ""
bare="$(git --git-dir="${HOME}/.git-stunts/locks${top}" rev-parse --is-bare-repository)"
check "the default store is a bare repository" "${bare}" "true"
R2="$(mkrepo)"
cd "${R2}" || exit 2
git-locks check a.md >/dev/null 2>&1
check "a second subject repo has its own store, so the same path is free there" "$?" "0"

cd "${R}" || exit 2
git -c user.name=test -c user.email=test@example.invalid commit --allow-empty -qm 'worktree fixture'
check "worktree fixture has an initial commit on supported Git versions" "$?" "0"
git worktree add -q "${R}-wt" -b wt >/dev/null 2>&1
cd "${R}-wt" || exit 2
git-locks check a.md >/dev/null 2>&1
check "a linked worktree shares its main repo's store" "$?" "1"

cd "${R}" || exit 2
common="$(git rev-parse --path-format=absolute --git-common-dir)"
line="$(GIT_LOCKS_STORE=self git-locks store)"
jstr got "${line}" store
check "GIT_LOCKS_STORE=self resolves to the subject's own git dir" "${got}" "${common}"
GIT_LOCKS_STORE=self git-locks claim --job s --holder h self.md >/dev/null 2>&1
got="$(fixture_git --git-dir="${common}" for-each-ref --format='%(refname)' refs/locks/jobs/)"
check "self mode writes refs into the subject repo" "${got}" "refs/locks/jobs/s"
GIT_LOCKS_STORE=self git-locks check a.md >/dev/null 2>&1
check "self mode does not see the default store's locks" "$?" "0"

custom="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-store.XXXXXX")/store"
git config locks.store "${custom}"
line="$(git-locks store)"
jstr got "${line}" store
check "git config locks.store picks a custom store path" "${got}" "${custom}"
git-locks claim --job c --holder h custom.md >/dev/null 2>&1
bare="$(git --git-dir="${custom}" rev-parse --is-bare-repository)"
check "the custom store is created bare on first use" "${bare}" "true"
line="$(GIT_LOCKS_STORE=self git-locks store)"
jstr got "${line}" store
check "the environment overrides the config" "${got}" "${common}"
git config --unset locks.store
line="$(GIT_LOCKS_HOME=/tmp/elsewhere git-locks store)"
jstr got "${line}" store
check "GIT_LOCKS_HOME relocates the default store root" "${got}" "/tmp/elsewhere/locks${top}"
git-locks store extra >/dev/null 2>&1
check "store takes no arguments" "$?" "2"

# ---------------------------------------------------------------- the CLI surface: JSON Lines, always

R="$(mkrepo)"
cd "${R}" || exit 2
out="$(git-locks --help 2>&1)"
check "--help exits 0" "$?" "0"
contains "--help is a usage object" "${out}" '{"event":"usage","usage":"usage: git locks claim'
out="$(git-locks help 2>&1)"
check "help exits 0" "$?" "0"
git-locks >/dev/null 2>&1
check "no arguments is still a usage error, exit 2" "$?" "2"
out="$(git-locks version 2>&1)"
check "version exits 0" "$?" "0"
contains "version is JSON by default" "${out}" '{"name":"git-locks","version":"'
rc=1
[[ "${out}" =~ \"version\":\"[0-9]+\.[0-9]+\.[0-9]+\" ]] && rc=0
check "version carries a semver" "${rc}" "0"
out="$(git-locks claim --help 2>&1)"
check "claim --help exits 0" "$?" "0"
contains "claim --help shows claim's own usage" "${out}" "--holder"

jsonl_ok() { python3 -c 'import json,sys; [json.loads(l) for l in sys.stdin if l.strip()]'; }

out="$(git-locks claim --job jj --holder hh 'a b.md' c.md 2>&1)"
lines n "${out}"
check "claim is one JSON line" "${n}" "1"
jfields "claim line carries the event" "${out}" 'event="claimed"'
jfields "claim line carries the paths as an array" "${out}" 'paths=["a b.md","c.md"]'
jsonl_ok <<<"${out}" >/dev/null 2>&1
check "claim line parses as JSON" "$?" "0"
valid "claim line" "${out}"

out="$(git-locks check 'a b.md' free.md c.md 2>/dev/null)"
check "check still exits 1 when a path is held" "$?" "1"
lines n "${out}"
check "check streams one line per path" "${n}" "3"
contains "check line carries the path with its space" "${out}" '"path":"a b.md","state":"held","holder":"hh","job":"jj","expires":'
line="$(grep -F '"path":"free.md"' <<<"${out}")"
jfields "check reports the free path as free" "${line}" 'path="free.md"' 'state="free"'
jsonl_ok <<<"${out}" >/dev/null 2>&1
check "check lines parse as JSON" "$?" "0"
valid "check lines (held and free)" "${out}"

err="$(git-locks claim --job other --holder oo 'a b.md' c.md 2>&1 >/dev/null)"
lines n "${err}"
check "a refused claim streams one refusal line per held path on stderr" "${n}" "2"
jfields "refusal line names the holder" "${err}" 'event="refused"' 'path="a b.md"' 'holder="hh"' 'job="jj"'
jsonl_ok <<<"${err}" >/dev/null 2>&1
check "refusal lines parse as JSON" "$?" "0"
valid "refusal lines" "${err}"

out="$(git-locks list 2>&1)"
lines n "${out}"
check "list streams one line per lock" "${n}" "1"
contains "list line carries job, holder, state" "${out}" '{"job":"jj","holder":"hh","state":"live","claimed":'
jfields "list line carries the paths as an array" "${out}" 'paths=["a b.md","c.md"]'
jsonl_ok <<<"${out}" >/dev/null 2>&1
check "list line parses as JSON" "$?" "0"
valid "list line" "${out}"

out="$(git-locks release --job jj 2>&1)"
jfields "release is one JSON line" "${out}" 'event="released"' 'job="jj"' 'paths=2'
valid "release line" "${out}"

# An older or foreign record may list a path twice while indexing it once.
for object_format in sha1 sha256; do
  duplicate_store="${R}/duplicate-release-${object_format}.git"
  git init -q --bare --object-format="${object_format}" "${duplicate_store}"
  GIT_LOCKS_STORE="${duplicate_store}" git-locks claim --job repeated --holder hh 'a b.md' c.md >/dev/null
  GIT_LOCKS_STORE="${duplicate_store}" git-locks claim --job keep --holder hh keep.md >/dev/null
  duplicate_record="$(fixture_git --git-dir="${duplicate_store}" show refs/locks/jobs/repeated)"
  duplicate_oid="$(printf '%s\na b.md\n' "${duplicate_record}" | fixture_git --git-dir="${duplicate_store}" hash-object -w --stdin)"
  {
    printf 'update refs/locks/jobs/repeated %s\n' "${duplicate_oid}"
    for duplicate_path in 'a b.md' c.md; do
      duplicate_hash="$(printf '%s' "${duplicate_path}" | fixture_git --git-dir="${duplicate_store}" hash-object --stdin)"
      printf 'update refs/locks/paths/%s %s\n' "${duplicate_hash}" "${duplicate_oid}"
    done
  } | fixture_git --git-dir="${duplicate_store}" update-ref --stdin
  keep_hash="$(printf 'keep.md' | fixture_git --git-dir="${duplicate_store}" hash-object --stdin)"
  keep_entries="$(fixture_git --git-dir="${duplicate_store}" for-each-ref refs/locks/jobs/keep "refs/locks/paths/${keep_hash}")"
  out="$(GIT_LOCKS_STORE="${duplicate_store}" git-locks release --job repeated 2>&1)"
  check "release with a repeated path exits 0 (${object_format})" "$?" 0
  check "release counts each indexed path once (${object_format})" "${out}" '{"event":"released","job":"repeated","paths":2}'
  remaining="$(fixture_git --git-dir="${duplicate_store}" for-each-ref refs/locks/jobs refs/locks/paths)"
  check "release retains only the unrelated reservation (${object_format})" "${remaining}" "${keep_entries}"
done

out="$(git-locks release --job jj 2>&1)"
valid "release-nothing line" "${out}"
out="$(git-locks list 2>&1)"
check "list with no locks streams nothing" "${out}" ""
out="$(git-locks store 2>&1)"
contains "store is one JSON line" "${out}" '{"store":"'
valid "store line" "${out}"
out="$(git-locks version 2>&1)"
valid "version line" "${out}"
GIT_LOCKS_NOW=1000 git-locks claim --job exp --holder h --ttl 1 gone.md >/dev/null 2>&1
out="$(GIT_LOCKS_NOW=2000 git-locks check gone.md 2>&1)"
valid "check line for an expired lock" "${out}"
out="$(GIT_LOCKS_NOW=2000 git-locks list 2>&1)"
valid "list line for an expired lock" "${out}"
out="$(GIT_LOCKS_NOW=2000 git-locks sweep 2>&1)"
valid "sweep line" "${out}"

out="$(git-locks schema 2>&1)"
check "schema exits 0" "$?" "0"
lines n "${out}"
check "schema is one line" "${n}" "1"
python3 -c 'import json,sys; a=json.loads(sys.argv[1]); b=json.load(open(sys.argv[2])); sys.exit(0 if a==b else 1)' "${out}" "${SCHEMA_FILE}" >/dev/null 2>&1
check "schema output is the same document as schema/git-locks.schema.json" "$?" "0"
python3 -c 'import json,sys; json.load(open(sys.argv[1]))' "${SCHEMA_FILE}" >/dev/null 2>&1
check "the schema file is valid JSON" "$?" "0"

# Streaming: the first line arrives before the last path is examined.
first="$( (
  git-locks check one.md two.md three.md 2>/dev/null
  true
) | head -n 1)"
jfields "the first check line is a complete object on its own" "${first}" 'path="one.md"' 'state="free"'

# ---------------------------------------------------------------- see everything: show, ttl, extend, remaining

R="$(mkrepo)"
cd "${R}" || exit 2
GIT_LOCKS_NOW=1000 git-locks claim --job s1 --holder hs --ttl 500 one.md two.md >/dev/null 2>&1
out="$(GIT_LOCKS_NOW=1100 git-locks show --job s1 2>&1)"
check "show exits 0 for a live lock" "$?" "0"
jfields "show carries the state and remaining seconds" "${out}" 'job="s1"' 'holder="hs"' 'state="live"' 'claimed=1000' 'expires=1500' 'remaining=400' 'paths=["one.md","two.md"]'
valid "show line" "${out}"
out="$(GIT_LOCKS_NOW=2000 git-locks show --job s1 2>&1)"
check "show exits 0 for an expired lock too" "$?" "0"
jfields "show reports expired with remaining 0" "${out}" 'state="expired"' 'claimed=1000' 'expires=1500' 'remaining=0'
err="$(git-locks show --job nope 2>&1 >/dev/null)"
check "show exits 1 for a missing lock" "$?" "1"
jfields "show missing is a JSON line on stderr" "${err}" 'event="missing"' 'job="nope"'
valid "missing line" "${err}"

out="$(GIT_LOCKS_NOW=1100 git-locks ttl --job s1 2>&1)"
check "ttl exits 0" "$?" "0"
check "ttl is one JSON line with the remaining seconds" "${out}" '{"job":"s1","expires":1500,"remaining":400}'
valid "ttl line" "${out}"
git-locks ttl --job nope >/dev/null 2>&1
check "ttl exits 1 for a missing lock" "$?" "1"

out="$(GIT_LOCKS_NOW=1100 git-locks extend --job s1 --ttl 1000 2>&1)"
check "extend exits 0" "$?" "0"
jfields "extend reports the new expiry" "${out}" 'event="extended"' 'job="s1"' 'expires=2100'
valid "extend line" "${out}"
out="$(GIT_LOCKS_NOW=1100 git-locks ttl --job s1 2>&1)"
jfields "extend moved the expiry" "${out}" 'remaining=1000'
GIT_LOCKS_NOW=1100 git-locks check one.md >/dev/null 2>&1
check "extend keeps every path held" "$?" "1"
git-locks extend --job nope --ttl 5 >/dev/null 2>&1
check "extend exits 1 for a missing lock" "$?" "1"

out="$(GIT_LOCKS_NOW=1100 git-locks list 2>&1)"
jfields "list lines carry remaining seconds" "${out}" 'remaining=1000'
valid "list line with remaining" "${out}"
out="$(GIT_LOCKS_NOW=1100 git-locks check one.md 2>&1)"
jfields "check lines carry remaining seconds" "${out}" 'remaining=1000'
valid "check line with remaining" "${out}"

# ---------------------------------------------------------------- with: claim, run, release

R="$(mkrepo)"
cd "${R}" || exit 2
out="$(git-locks with --job w1 --holder hw a.md -- sh -c 'git-locks check a.md; echo ran' 2>/dev/null)"
rc=$?
check "with exits with the command's status (0)" "${rc}" "0"
jfields "the command ran while the path was held" "${out}" 'path="a.md"' 'state="held"' 'holder="hw"' 'job="w1"'
contains "the command's stdout passes through untouched" "${out}" "ran"
git-locks check a.md >/dev/null 2>&1
check "with released the lock afterwards" "$?" "0"
err="$(git-locks with --job w1 --holder hw a.md -- true 2>&1 >/dev/null)"
jfields "with reports its own claim on stderr, not stdout" "${err}" 'event="claimed"' 'job="w1"'
line="$(grep -F '"event":"released"' <<<"${err}")"
jfields "with reports its release on stderr" "${line}" 'event="released"' 'job="w1"'
valid "with lifecycle lines" "${err}"
git-locks with --job w2 --holder hw b.md -- sh -c 'exit 7' >/dev/null 2>&1
check "with propagates a non-zero exit status" "$?" "7"
git-locks check b.md >/dev/null 2>&1
check "with releases even when the command fails" "$?" "0"
git-locks claim --job holder --holder other c.md >/dev/null 2>&1
err="$(git-locks with --job w3 --holder hw c.md -- echo never 2>&1 >/dev/null)"
check "with exits 1 when the path is held and no --wait is given" "$?" "1"
jfields "with refusal names the holder" "${err}" 'event="refused"' 'path="c.md"' 'holder="other"' 'job="holder"'
out="$(git-locks with --job w3 --holder hw c.md -- echo never 2>/dev/null)"
check "the command never ran" "${out}" ""
# --wait: the waiter is refused and waits for its next clock second; the holder releases; the clock moves; with runs.
open_events 1000000
spawn "${EV}/out" /dev/null git-locks with --job w4 --holder hw --wait 10 c.md -- echo finally
announced "with --wait is refused, then waits for the next second on its clock" 1000001
git-locks release --job holder >/dev/null 2>&1
set_clock 1000001
finish_bg rc
check "with --wait acquires once the holder releases and exits 0" "${rc}" "0"
out="$(cat "${EV}/out")"
check "with --wait acquires once the holder releases and runs the command" "${out}" "finally"
git-locks claim --job holder2 --holder other d.md >/dev/null 2>&1
open_events 1000000
spawn "${EV}/out" /dev/null git-locks with --job w5 --holder hw --wait 1 d.md -- echo never
announced "with --wait 1 waits for the next second on its clock" 1000001
set_clock 1000002 # past its wait: one more attempt, then no further wait
finish_bg rc
check "with --wait gives up with exit 1 after the wait" "${rc}" "1"
out="$(cat "${EV}/out")"
check "and its command never ran" "${out}" ""
git-locks with --job w6 --holder hw e.md >/dev/null 2>&1
check "with without -- and a command is a usage error" "$?" "2"
git-locks with --job w6 --holder hw -- echo x >/dev/null 2>&1
check "with without a path is a usage error" "$?" "2"
got="$(refs "${R}" jobs/w6)"
check "a usage error in with leaves no lock" "${got}" ""

# Bash wrapper-only TERM must stop a pass whose real root comparison lost.
term_cli="${HERE}/../bin/git-locks"
R="$(mkrepo)"
cd "${R}" || exit 2
"${term_cli}" claim --job incumbent --holder alice incumbent.md >/dev/null 2>&1 || exit 1
term_store=''
line="$("${term_cli}" store)" || exit 1
jstr term_store "${line}" store
term_original="$(fixture_git --git-dir="${term_store}" rev-parse --verify refs/locks/state)" || exit 1
open_events 1000000
mkdir "${EV}/git-shim"
mkfifo "${EV}/compare" "${EV}/receipt"
exec {term_compare_fd}<>"${EV}/compare" {term_receipt_fd}<>"${EV}/receipt"
cat >"${EV}/git-shim/git" <<'TERM_GIT'
#!/usr/bin/env bash
if [[ "$*" == *'update-ref --no-deref --stdin'* ]]; then
  printf 'attempt\n' >>"${TERM_EVENTS}/attempts"
  if [[ -e "${TERM_EVENTS}/first" ]]; then
    printf 'unexpected retry\n' >&9
    exit 1
  fi
  : >"${TERM_EVENTS}/first"
  printf 'compare\n' >&9
  read -r go <"${TERM_EVENTS}/compare"
  "${TERM_REAL_GIT}" "$@" 2>"${TERM_EVENTS}/compare.err"
  rc=$?
  printf 'compare status %s\n' "${rc}" >&9
  read -r go <"${TERM_EVENTS}/receipt"
  cat "${TERM_EVENTS}/compare.err" >&2
  exit "${rc}"
fi
exec "${TERM_REAL_GIT}" "$@"
TERM_GIT
chmod +x "${EV}/git-shim/git"
cat >"${EV}/observe-term" <<'TERM_TRAP'
# Acknowledge the pass's TERM trap after it has run, while Git is still gated.
trap() {
  if [[ "${BASHPID}" != "$$" && "${2:-}" == TERM && "${1:-}" != - ]]; then
    builtin trap "$1"'; printf "pass received TERM\n" >&9' TERM
  else
    builtin trap "$@"
  fi
}
TERM_TRAP
term_real_git="$(command -v git)" || exit 1
spawn "${EV}/out" "${EV}/err" env PATH="${EV}/git-shim:${PATH}" \
  TERM_REAL_GIT="${term_real_git}" TERM_EVENTS="${EV}" BASH_ENV="${EV}/observe-term" \
  "${term_cli}" with --job cancelled --holder alice cancelled.md -- touch "${EV}/ran"
announced "the contended wrapper prepared its first comparison" compare
"${term_cli}" claim --job competitor --holder bob competitor.md >/dev/null 2>&1 || exit 1
term_winner="$(fixture_git --git-dir="${term_store}" rev-parse --verify refs/locks/state)" || exit 1
term_moved=no
[[ "${term_winner}" == "${term_original}" ]] || term_moved=yes
check "the competing publication advanced the root" "${term_moved}" yes
printf 'go\n' >&"${term_compare_fd}"
announced "the wrapper's real comparison lost before it received TERM" 'compare status 128'
contains "Git reports the competing root on the failed comparison" "$(<"${EV}/compare.err")" "is at ${term_winner} but expected ${term_original}"
signal_bg TERM
announced "the admission pass received TERM before Git returned" 'pass received TERM'
printf 'go\n' >&"${term_receipt_fd}"
exec {term_compare_fd}>&- {term_receipt_fd}>&-
term_result=''
next_event term_result
check "wrapper-only TERM ends the contended pass without a second attempt" "${term_result}" 'exit 143'
finish_bg rc
check "the cancelled wrapper made exactly one publication attempt" "$(<"${EV}/attempts")" attempt
term_after="$(fixture_git --git-dir="${term_store}" rev-parse --verify refs/locks/state)" || exit 1
check "the cancelled wrapper left the competing root intact" "${term_after}" "${term_winner}"
term_launched=no
[[ ! -e "${EV}/ran" ]] || term_launched=yes
check "the cancelled contended wrapper never launched its command" "${term_launched}" no

# ---------------------------------------------------------------- outside a git repository

D="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-plain.XXXXXX")"
cd "${D}" || exit 2
here="$(pwd)"
line="$(git-locks store 2>&1)"
jstr got "${line}" store
check "outside a repository the store is keyed on the directory" "${got}" "${HOME}/.git-stunts/locks${here}"
git-locks claim --job p1 --holder hp file.txt >/dev/null 2>&1
check "claim works outside a git repository" "$?" "0"
git-locks check file.txt >/dev/null 2>&1
check "check sees it" "$?" "1"
git-locks release --job p1 >/dev/null 2>&1
check "release works outside a git repository" "$?" "0"
GIT_LOCKS_STORE=self git-locks list >/dev/null 2>&1
check "self store outside a repository is refused with 2" "$?" "2"

# ---------------------------------------------------------------- parent/child: a child lives and dies with its parent

R="$(mkrepo)"
cd "${R}" || exit 2
git-locks claim --job parent --holder hp p.md >/dev/null 2>&1
out="$(git-locks claim --job kid --parent parent --holder hp k.md 2>&1)"
check "a child claim under a live parent by the same holder exits 0" "$?" "0"
jfields "the claim line carries the parent" "${out}" 'parent="parent"'
valid "claim line with parent" "${out}"
out="$(git-locks show --job kid 2>&1)"
jfields "show carries the parent" "${out}" 'parent="parent"'
valid "show line with parent" "${out}"
out="$(git-locks list 2>&1)"
valid "list lines with and without parent" "${out}"
err="$(git-locks claim --job orphan --parent nope --holder hp o.md 2>&1 >/dev/null)"
check "a child claim under a missing parent exits 1" "$?" "1"
jfields "the refusal names the missing parent" "${err}" 'event="refused"' 'reason="parent"' 'job="orphan"' 'parent="nope"' 'detail="missing"'
valid "parent refusal line" "${err}"
err="$(git-locks claim --job stranger --parent parent --holder other s.md 2>&1 >/dev/null)"
check "a child claim under another holder's parent exits 1" "$?" "1"
jfields "the refusal says the holder differs" "${err}" 'detail="holder"'
got="$(refs "${R}" jobs/)"
check "refused children leave no refs" "${got}" "refs/locks/jobs/kid
refs/locks/jobs/parent"
git-locks release --job kid >/dev/null 2>&1
git-locks show --job parent >/dev/null 2>&1
check "releasing the child leaves the parent" "$?" "0"
git-locks claim --job kid --parent parent --holder hp k.md >/dev/null 2>&1
git-locks claim --job grandkid --parent kid --holder hp g.md >/dev/null 2>&1
out="$(git-locks release --job parent 2>&1)"
check "releasing the parent exits 0" "$?" "0"
jfields "the release line counts the family" "${out}" 'event="released"' 'job="parent"' 'paths=3' 'cascaded=["grandkid","kid"]'
valid "cascading release line" "${out}"
got="$(refs "${R}")"
check "releasing the parent removed every descendant, atomically" "${got}" ""

GIT_LOCKS_NOW=1000 git-locks claim --job oldp --holder hp --ttl 10 op.md >/dev/null 2>&1
GIT_LOCKS_NOW=1000 git-locks claim --job z-livekid --parent oldp --holder hp --ttl 100000 lk.md >/dev/null 2>&1
out="$(GIT_LOCKS_NOW=2000 git-locks sweep 2>&1)"
jfields "sweep of an expired parent names the child it took with it" "${out}" 'event="swept"' 'job="oldp"' 'holder="hp"' 'expires=1010' 'cascaded=["z-livekid"]'
lines n "${out}"
check "sweep reports a removed descendant only in its parent cascade" "${n}" "1"
valid "cascading sweep line" "${out}"
got="$(refs "${R}" jobs/)"
check "a live child does not outlive its swept parent" "${got}" ""

# ---------------------------------------------------------------- several locks at once, or none at all

R="$(mkrepo)"
cd "${R}" || exit 2
git-locks claim --job a --holder h a.md >/dev/null 2>&1
git-locks claim --job b --holder h b.md >/dev/null 2>&1
git-locks claim --job c --holder h c.md >/dev/null 2>&1
out="$(git-locks release --job a --job b 2>&1)"
check "release with several --job exits 0" "$?" "0"
lines n "${out}"
check "release with several --job emits one line per job" "${n}" "2"
got="$(refs "${R}" jobs/)"
check "both were released in one transaction and the third remains" "${got}" "refs/locks/jobs/c"

spec='job: x
holder: hx
ttl: 100
paths:
x1.md
x2.md

job: y
holder: hx
parent: x
paths:
y1.md
'
out="$(printf '%s' "${spec}" | git-locks batch 2>&1)"
check "batch claims every lock in the spec, exit 0" "$?" "0"
lines n "${out}"
check "batch emits one claimed line per lock" "${n}" "2"
jfields "batch honoured the per-lock ttl" "${out}" 'job="x"' 'holder="hx"' 'claimed=1000000' 'expires=1000100'
line="$(grep -F '"job":"y"' <<<"${out}")"
jfields "batch let a child name a parent claimed in the same batch, same holder" "${line}" 'job="y"' 'holder="hx"'
valid "batch claim lines" "${out}"
got="$(refs "${R}" jobs/)"
check "batch created both job refs" "${got}" "refs/locks/jobs/c
refs/locks/jobs/x
refs/locks/jobs/y"

spec2='job: m
holder: hm
paths:
m.md

job: n
holder: hn
paths:
c.md
'
err="$(printf '%s' "${spec2}" | git-locks batch 2>&1 >/dev/null)"
check "a batch with one held path is refused, exit 1" "$?" "1"
jfields "the batch refusal names the holder of the held path" "${err}" 'event="refused"' 'path="c.md"' 'holder="h"' 'job="c"'
git-locks check m.md >/dev/null 2>&1
check "and the free path in that batch was not taken: none at all" "$?" "0"
printf 'job: bad name\nholder: h\npaths:\nz.md\n' | git-locks batch >/dev/null 2>&1
check "a batch with a malformed record is a usage error, exit 2" "$?" "2"
printf '' | git-locks batch >/dev/null 2>&1
check "an empty batch is a usage error" "$?" "2"

# ---------------------------------------------------------------- semaphores: capacity, not exclusivity

R="$(mkrepo)"
cd "${R}" || exit 2
out="$(git-locks sem create gpu --capacity 2 2>&1)"
check "sem create exits 0" "$?" "0"
check "sem create is one JSON line" "${out}" '{"event":"created","semaphore":"gpu","capacity":2}'
valid "sem create line" "${out}"
git-locks sem create gpu --capacity 2 >/dev/null 2>&1
check "creating a semaphore twice exits 1" "$?" "1"
git-locks sem create bad --capacity 0 >/dev/null 2>&1
check "capacity must be positive: exit 2" "$?" "2"
git-locks sem acquire nope --job j --holder h >/dev/null 2>&1
check "acquiring a missing semaphore exits 1" "$?" "1"

out="$(git-locks sem acquire gpu --job a --holder ha 2>&1)"
check "first acquire exits 0" "$?" "0"
contains "acquire line names the slot taken" "${out}" '{"event":"acquired","semaphore":"gpu","job":"a","holder":"ha","claimed":1000000,"expires":1014400,"live":1,"capacity":2,"record":"'
valid "acquire line" "${out}"
git-locks sem acquire gpu --job b --holder hb >/dev/null 2>&1
check "second acquire fills the semaphore" "$?" "0"
err="$(git-locks sem acquire gpu --job c --holder hc 2>&1 >/dev/null)"
check "a third acquire is refused with exit 1" "$?" "1"
check "the refusal says capacity, with the numbers" "${err}" '{"event":"refused","reason":"capacity","semaphore":"gpu","capacity":2,"live":2}'
valid "capacity refusal line" "${err}"
out="$(git-locks sem acquire gpu --job a --holder ha 2>&1)"
check "re-acquiring a slot the job already holds exits 0 and does not consume another" "$?" "0"
jfields "re-acquire reports live unchanged" "${out}" 'live=2' 'capacity=2'

out="$(git-locks sem show gpu 2>&1)"
check "sem show exits 0" "$?" "0"
contains "sem show carries capacity and live" "${out}" '{"semaphore":"gpu","capacity":2,"live":2,"slots":['
contains "sem show lists each holder with remaining" "${out}" '{"job":"a","holder":"ha","claimed":1000000,"expires":1014400,"remaining":14400,"record":"'
valid "sem show line" "${out}"
out="$(git-locks sem list 2>&1)"
jfields "sem list streams one line per semaphore" "${out}" 'semaphore="gpu"' 'capacity=2' 'live=2'
valid "sem list line" "${out}"

# Both semaphore guards must match; a later --record cannot erase a stale acquisition.
out="$(git-locks sem show gpu)"
record="$(printf '%s' "${out}" | python3 -c 'import json,sys; print(next(h["record"] for h in json.load(sys.stdin)["slots"] if h["job"] == "a"))')"
out="$(git-locks sem release gpu --job a --acquisition stale-owner --record "${record}" 2>&1)"
check "semaphore dual-guard mismatch exits 0" "$?" "0"
jfields "a matching record cannot override a stale semaphore acquisition" "${out}" 'event="nothing"' 'reason="superseded"'
out="$(git-locks sem show gpu)"
jfields "dual-guard mismatch preserves both semaphore holders" "${out}" 'live=2'
out="$(git-locks sem release gpu --job a 2>&1)"
check "sem release exits 0" "$?" "0"
check "sem release is one JSON line" "${out}" '{"event":"released","semaphore":"gpu","job":"a","live":1,"capacity":2}'
valid "sem release line" "${out}"
git-locks sem acquire gpu --job c --holder hc >/dev/null 2>&1
check "the freed slot can be taken" "$?" "0"
out="$(git-locks sem release gpu --job zzz 2>&1)"
check "releasing a slot the job does not hold exits 0" "$?" "0"
jfields "and says nothing was held" "${out}" 'event="nothing"' 'semaphore="gpu"' 'job="zzz"'

GIT_LOCKS_NOW=1000 git-locks sem create batch --capacity 1 >/dev/null 2>&1
GIT_LOCKS_NOW=1000 git-locks sem acquire batch --job old --holder ho --ttl 10 >/dev/null 2>&1
GIT_LOCKS_NOW=1005 git-locks sem acquire batch --job new --holder hn >/dev/null 2>&1
check "a live slot blocks at capacity" "$?" "1"
out="$(GIT_LOCKS_NOW=2000 git-locks sem acquire batch --job new --holder hn 2>&1)"
check "an expired slot frees its capacity" "$?" "0"
jfields "the expired slot was evicted, live is 1 not 2" "${out}" 'live=1' 'capacity=1'
out="$(GIT_LOCKS_NOW=2000 git-locks sem show batch 2>&1)"
contains "show no longer lists the evicted job" "${out}" '"slots":[{"job":"new"'

GIT_LOCKS_NOW=2000 git-locks sem delete batch >/dev/null 2>&1
check "deleting a semaphore with live slots exits 1" "$?" "1"
GIT_LOCKS_NOW=2000 git-locks sem release batch --job new >/dev/null 2>&1
out="$(GIT_LOCKS_NOW=2000 git-locks sem delete batch 2>&1)"
check "deleting an empty semaphore exits 0" "$?" "0"
check "sem delete is one JSON line" "${out}" '{"event":"deleted","semaphore":"batch"}'
valid "sem delete line" "${out}"
git-locks sem show batch >/dev/null 2>&1
check "a deleted semaphore is gone" "$?" "1"

# Decimal capacity must preserve its numeric value in storage and every JSON line.
for capacity_case in '01:1' '08:8' '010:10'; do
  capacity_input="${capacity_case%:*}"
  capacity_want="${capacity_case#*:}"
  out="$(git-locks sem create "decimal-${capacity_want}" --capacity "${capacity_input}" 2>&1)"
  check "capacity ${capacity_input} creates a semaphore" "$?" "0"
  jfields "capacity ${capacity_input} emits decimal ${capacity_want}" "${out}" "capacity=${capacity_want}"
  valid "capacity ${capacity_input} create line" "${out}"
  out="$(git-locks sem show "decimal-${capacity_want}" 2>&1)"
  check "capacity ${capacity_input} can be read" "$?" "0"
  jfields "capacity ${capacity_input} reads decimal ${capacity_want}" "${out}" "capacity=${capacity_want}"
  valid "capacity ${capacity_input} show line" "${out}"
done

# exactly K winners under contention
git-locks sem create race --capacity 3 >/dev/null 2>&1
wins=0
pids=()
for i in $(seq 1 20); do
  (git-locks sem acquire race --job "r${i}" --holder "h${i}" >/dev/null 2>&1) &
  pids+=($!)
done
for pid in "${pids[@]}"; do
  if wait "${pid}"; then wins=$((wins + 1)); fi
done
check "twenty racers on capacity three: exactly three win" "${wins}" "3"
out="$(git-locks sem show race 2>&1)"
jfields "and the semaphore agrees" "${out}" 'capacity=3' 'live=3'

# Atomic admission binds all requested semaphore counts and paths to one root.
previous_store="${GIT_LOCKS_STORE-}"
export GIT_LOCKS_STORE="${HOME}/weighted-wrapper.git"
git-locks sem create weighted-a --capacity 2 >/dev/null
git-locks sem create weighted-b --capacity 1 >/dev/null
git --git-dir="${GIT_LOCKS_STORE}" config core.logAllRefUpdates always
git-locks claim --job unrelated --holder alice unrelated/ >/dev/null
weighted_log="${GIT_LOCKS_STORE}/logs/refs/locks/state"
before="$(wc -l <"${weighted_log}" | tr -d ' ')"
weighted_err="${R}/weighted.err"
out="$(git-locks with --sem 'weighted-a*2' --sem weighted-b --job weighted --holder alice batch/ -- sh -c '
  git-locks sem show weighted-a
  git-locks sem show weighted-b
  git-locks sem acquire weighted-a --job competing --holder bob 2>&1
  git-locks list
  exit 7
' 2>"${weighted_err}")"
check "weighted multi-semaphore with preserves its child's failure" "$?" "7"
after="$(wc -l <"${weighted_log}" | tr -d ' ')"
check "weighted admission and cleanup each publish one root" "$((after - before))" "2"
contains "child sees two occupied slots in the first semaphore" "${out}" '"semaphore":"weighted-a","capacity":2,"live":2'
contains "child sees the second semaphore" "${out}" '"semaphore":"weighted-b","capacity":1,"live":1'
contains "weighted occupancy blocks another slot" "${out}" '"reason":"capacity","semaphore":"weighted-a"'
contains "child sees the requested path under the same job" "${out}" '"paths":["batch/"]'
contains "show includes the weighted record's count" "${out}" '"count":2'
weighted_events="$(cat "${weighted_err}")"
valid "weighted wrapper lifecycle" "${weighted_events}"
valid "weighted child observations" "${out}"
contains "acquisition includes the number of slots" "${weighted_events}" '"count":2'
out="$(git-locks sem show weighted-a 2>&1)"
jfields "weighted slots are released together" "${out}" 'live=0'
out="$(git-locks sem show weighted-b 2>&1)"
jfields "the second semaphore is released together" "${out}" 'live=0'
git-locks check batch/ >/dev/null
check "cleanup releases the path" "$?" "0"
git-locks check unrelated/ >/dev/null
check "cleanup preserves the unrelated reservation" "$?" "1"

marker="${R}/unexpected-weighted-child"
out="$(git-locks with --sem missing-first --sem weighted-b --job refused-weighted --holder alice -- touch "${marker}" 2>&1)"
check "a missing first semaphore refuses the entire invocation" "$?" "1"
jfields "failure names the missing first semaphore" "${out}" 'event="missing"' 'semaphore="missing-first"'
if test -e "${marker}"; then status=0; else status=1; fi
check "a missing semaphore never starts the child" "${status}" "1"

git-locks sem acquire weighted-b --job occupied --holder bob >/dev/null
out="$(git-locks with --sem 'weighted-a*2' --sem weighted-b --job denied --holder alice untouched/ -- touch "${marker}" 2>&1)"
check "late capacity refusal rejects the entire request" "$?" "1"
jfields "the late refusal names the full semaphore" "${out}" 'reason="capacity"' 'semaphore="weighted-b"'
if test -e "${marker}"; then status=0; else status=1; fi
check "late capacity refusal never starts the child" "${status}" "1"
out="$(git-locks sem show weighted-a 2>&1)"
jfields "a late refusal leaves the first semaphore free" "${out}" 'live=0'
git-locks check untouched/ >/dev/null
check "a late refusal leaves the requested path free" "$?" "0"
git-locks sem release weighted-b --job occupied >/dev/null

# The inner shell expands the observations it reads inside the acquired lease.
# shellcheck disable=SC2016
out="$(git-locks with --sem 'weighted-a*2' --job refreshed --holder alice --ttl 60 -- bash -c '
  previous="$(git-locks sem show weighted-a)" || exit 9
  refreshed="$(git-locks sem acquire weighted-a --job refreshed --holder alice --ttl 120)" || exit 9
  stored="$(git-locks sem show weighted-a)" || exit 9
  export previous refreshed stored
  acquisition="$(python3 -c "
import json
import os

old = json.loads(os.environ[\"previous\"])[\"slots\"][0]
new = json.loads(os.environ[\"refreshed\"])
inventory = json.loads(os.environ[\"stored\"])
slot = inventory[\"slots\"][0]
assert old[\"count\"] == new[\"count\"] == slot[\"count\"] == 2
assert new[\"live\"] == inventory[\"live\"] == 2
assert old[\"acquisition\"] == new[\"acquisition\"] == slot[\"acquisition\"]
assert old[\"record\"] != new[\"record\"] == slot[\"record\"]
assert old[\"expires\"] + 60 == new[\"expires\"] == slot[\"expires\"]
print(slot[\"acquisition\"])
")" || exit 9
  git-locks sem release weighted-a --job refreshed --acquisition "${acquisition}"
' 2>/dev/null)"
check "wrapper detects a weighted slot released by its child" "$?" "125"
jfields "standalone refresh preserves weight and guarded release frees it" "${out}" 'event="released"' 'live=0'

weighted_slot=$'schema: git-locks-slot/1\nsemaphore: weighted-a\njob: mixed\nholder: alice\nclaimed: 1000000\nexpires: 1014400\nacquisition: original\ncount: 2'
weighted_oid="$(printf '%s' "${weighted_slot}" | git --git-dir="${GIT_LOCKS_STORE}" hash-object -w --stdin)"
fixture_git --git-dir="${GIT_LOCKS_STORE}" update-ref refs/locks/sem/weighted-a/slots/mixed "${weighted_oid}"
out="$(git-locks sem show weighted-a 2>&1)"
check "ordinary reads reject a count on a version-one slot" "$?" "2"
jfields "a malformed legacy slot fails closed" "${out}" 'reason="store-read"'
out="$(git-locks doctor 2>&1)"
check "doctor rejects a count on a version-one slot" "$?" "1"
contains "doctor diagnoses the invalid count field" "${out}" 'an unweighted slot record declares a count'
if [[ -n "${previous_store}" ]]; then
  export GIT_LOCKS_STORE="${previous_store}"
else
  unset GIT_LOCKS_STORE
fi

invalid_store="${HOME}/invalid-wrapper-sem.git"
out="$(GIT_LOCKS_STORE="${invalid_store}" git-locks with --sem weighted-a --sem 'weighted-a*2' --job invalid --holder alice -- true 2>&1)"
check "duplicate semaphore names fail before store initialization" "$?" "2"
if test -e "${invalid_store}"; then status=0; else status=1; fi
check "duplicate claims leave the store absent" "${status}" "1"

# with --sem: take a slot, run, release
git-locks sem create pool --capacity 1 >/dev/null 2>&1
out="$(git-locks with --sem pool --job w --holder hw -- sh -c 'git-locks sem show pool; echo ran' 2>/dev/null)"
check "with --sem exits with the command's status" "$?" "0"
jfields "the slot was held while the command ran" "${out}" 'capacity=1' 'live=1'
contains "the command ran" "${out}" "ran"
out="$(git-locks sem show pool 2>&1)"
jfields "with --sem released the slot afterwards" "${out}" 'live=0'
git-locks sem acquire pool --job other --holder ho >/dev/null 2>&1
git-locks with --sem pool --job w2 --holder hw -- echo never >/dev/null 2>&1
check "with --sem at capacity exits 1 without --wait" "$?" "1"

# ---------------------------------------------------------------- git processes: one per protocol, not per object (issue #12)

SHIM="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-shim.XXXXXX")"
REAL_GIT="$(command -v git)"
printf '#!/usr/bin/env bash\nprintf 1 >> "%s/count"\nexec "%s" "$@"\n' "${SHIM}" "${REAL_GIT}" >"${SHIM}/git"
chmod +x "${SHIM}/git"
git_count() { # runs the args with the shim first on PATH; sets n to the number of git processes spawned
  rm -f "${SHIM}/count"
  PATH="${SHIM}:${PATH}" "$@" >/dev/null 2>&1
  if [[ -f "${SHIM}/count" ]]; then
    n="$(wc -c <"${SHIM}/count")"
    n="${n//[[:space:]]/}"
  else n=0; fi
}
R="$(mkrepo)"
cd "${R}" || exit 2
for i in $(seq 1 50); do git-locks claim --job "j${i}" --holder h "p${i}.md" >/dev/null 2>&1; done
git_count git-locks list
check "list of 50 locks spawns at most 9 git processes (snapshot plus one batched path-index validation)" "$((n <= 9))" "1"
git_count git-locks check p1.md p2.md p3.md
check "check of 3 known paths spawns at most 9 git processes (validated path hashes are reused)" "$((n <= 9))" "1"
git_count git-locks show --job j7
check "show spawns at most 9 git processes" "$((n <= 9))" "1"
git_count git-locks claim --job jx --holder h a.md b.md c.md
check "a 3-path claim spawns at most 17 git processes (validated snapshot, new path hashes, record, index, root CAS)" "$((n <= 17))" "1"
git-locks sem create s --capacity 5 >/dev/null 2>&1
for i in 1 2 3; do git-locks sem acquire s --job "t${i}" --holder h >/dev/null 2>&1; done
git_count git-locks sem show s
check "sem show spawns at most 9 git processes" "$((n <= 9))" "1"
out="$(git-locks list 2>&1)"
lines n "${out}"
check "the snapshot path lists every lock" "${n}" "51"
valid "list lines after the snapshot refactor" "${out}"

# ================================================================ correctness review, 2026-09-15: every finding reproduced first

# ---------------------------------------------------------------- MUST 2: one final transition per ref

R="$(mkrepo)"
cd "${R}" || exit 2
GIT_LOCKS_NOW=1000 git-locks claim --job expired-two --holder h --ttl 10 a.md b.md >/dev/null 2>&1
out="$(GIT_LOCKS_NOW=2000 git-locks claim --job taker --holder h a.md b.md 2>&1)"
check "claiming two paths held by one expired job succeeds (the expired job ref is deleted once, not twice)" "$?" "0"
got="$(refs "${R}" jobs/)"
check "the expired job is evicted and the taker holds both" "${got}" "refs/locks/jobs/taker"

git-locks claim --job P --holder h p.md >/dev/null 2>&1
spec='job: c1
holder: h
parent: P
paths:
c1.md

job: c2
holder: h
parent: P
paths:
c2.md
'
out="$(printf '%s' "${spec}" | git-locks batch 2>&1)"
check "a batch of two children under one existing parent succeeds (the parent is verified once)" "$?" "0"
git-locks release --job P >/dev/null 2>&1
git-locks sem create s --capacity 1 >/dev/null 2>&1
GIT_LOCKS_NOW=1000 git-locks sem acquire s --job s1 --holder h --ttl 10 >/dev/null 2>&1
out="$(GIT_LOCKS_NOW=2000 git-locks sem acquire s --job s1 --holder h 2>&1)"
check "re-acquiring an expired slot under the same job id succeeds (one transition for that slot ref)" "$?" "0"
jfields "and reports one live slot" "${out}" 'live=1' 'capacity=1'

# ---------------------------------------------------------------- MUST 1: a failed read is an error, never a free path; waits see releases

R="$(mkrepo)"
cd "${R}" || exit 2
git-locks claim --job held --holder h x.md >/dev/null 2>&1
BROKEN="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-broken.XXXXXX")"
printf '#!/usr/bin/env bash\nif [[ " $* " == *" for-each-ref "* ]]; then echo "fatal: injected read failure" >&2; exit 128; fi\nexec "%s" "$@"\n' "${REAL_GIT}" >"${BROKEN}/git"
chmod +x "${BROKEN}/git"
out="$(PATH="${BROKEN}:${PATH}" git-locks check x.md 2>/dev/null)"
rc=$?
err="$(PATH="${BROKEN}:${PATH}" git-locks check x.md 2>&1 >/dev/null)"
check "a failed store read exits 2, not 0" "${rc}" "2"
check "a failed store read prints no path line" "${out}" ""
jfields "a failed store read is a structured error line" "${err}" 'event="error"' 'reason="store-read"'
valid "store-read error line" "${err}"

git-locks sem create w --capacity 1 >/dev/null 2>&1
git-locks sem acquire w --job other --holder o >/dev/null 2>&1
open_events 1000000
spawn "${EV}/out" - git-locks sem acquire w --job waiter --holder h --wait 10
announced "sem acquire --wait is refused, then waits for the next second on its clock" 1000001
git-locks sem release w --job other >/dev/null 2>&1
set_clock 1000001
finish_bg rc
check "sem acquire --wait sees a release made during the wait (the cached read is refreshed per attempt)" "${rc}" "0"
out="$(cat "${EV}/out")"
jfields "and its line is the waiter's acquisition" "${out}" 'event="acquired"' 'job="waiter"'

# A timeout can hide a committed slot. Its diagnostic must name the old
# acquisition so a retry can leave a later replacement of the same job alone.
# This witness drives the Bash publication budget with the file-backed clock.
sem_timeout_cli="${HERE}/../bin/git-locks"
"${sem_timeout_cli}" sem create uncertain-reacquire --capacity 1 >/dev/null 2>&1
open_events 1000000
mkdir -p "${EV}/git-shim"
mkfifo "${EV}/block-publication"
cat >"${EV}/git-shim/git" <<'SH'
#!/usr/bin/env bash
for arg; do
  if [[ "${arg}" == update-ref ]]; then
    "${SEM_TIMEOUT_GIT}" "$@" || exit "$?"
    printf 'ready\n' >"${SEM_TIMEOUT_EVENTS}/events"
    IFS= read -r _ <"${SEM_TIMEOUT_EVENTS}/block-publication"
    exit 0
  fi
done
exec "${SEM_TIMEOUT_GIT}" "$@"
SH
chmod +x "${EV}/git-shim/git"
sem_timeout_git="$(command -v git)" || exit 1
spawn "${EV}/out" "${EV}/err" env PATH="${EV}/git-shim:${PATH}" \
  SEM_TIMEOUT_GIT="${sem_timeout_git}" SEM_TIMEOUT_EVENTS="${EV}" \
  "${sem_timeout_cli}" sem acquire uncertain-reacquire --job wearer --holder original --ttl 30
announced "the semaphore publication committed before its receipt was withheld" ready
set_clock 1000010
finish_bg rc
check "an uncertain semaphore acquisition exits 2" "${rc}" 2
sem_timeout_detail=''
jstr sem_timeout_detail "$(<"${EV}/err")" detail
contains "the uncertain acquisition reports its attempted ID" "${sem_timeout_detail}" 'attempted acquisition ID: '
if [[ "${sem_timeout_detail}" == *'; attempted acquisition ID: '* ]]; then
  sem_timeout_acquisition="${sem_timeout_detail##*; attempted acquisition ID: }"
  out="$(GIT_LOCKS_NOW=1000031 "${sem_timeout_cli}" sem acquire uncertain-reacquire --job wearer --holder replacement)"
  jstr sem_replacement_acquisition "${out}" acquisition
  sem_replacement_changed=no
  if [[ -n "${sem_replacement_acquisition}" && "${sem_timeout_acquisition}" != "${sem_replacement_acquisition}" ]]; then
    sem_replacement_changed=yes
  fi
  check "the replacement has a different acquisition ID" "${sem_replacement_changed}" yes
  out="$(GIT_LOCKS_NOW=1000031 "${sem_timeout_cli}" sem release uncertain-reacquire --job wearer --acquisition "${sem_timeout_acquisition}")"
  jfields "the uncertain ID cannot release the replacement slot" "${out}" 'event="nothing"' 'reason="superseded"'
  out="$(GIT_LOCKS_NOW=1000031 "${sem_timeout_cli}" sem show uncertain-reacquire)"
  contains "the replacement slot remains present" "${out}" "${sem_replacement_acquisition}"
fi

# ---------------------------------------------------------------- MUST 3: membership is part of the conflict boundary

R="$(mkrepo)"
cd "${R}" || exit 2
git-locks claim --job P --holder h p.md >/dev/null 2>&1
open_events 1000000
spawn /dev/null /dev/null env GIT_LOCKS_PAUSE_BEFORE_COMMIT="${GATE}" git-locks release --job P
announced "the release has read the family (no children) and is paused before its transaction" ready
git-locks claim --job C --parent P --holder h c.md >/dev/null 2>&1
check "a child claim while a release is paused before commit succeeds (the parent still exists)" "$?" "0"
: >"${GATE}"
finish_bg rc
check "the paused release still exits 0 (it re-reads after its stale plan is refused)" "${rc}" "0"
got="$(refs "${R}" jobs/)"
check "no child survives its parent's release: the release took C with it or was told about it" "${got}" ""

spec='job: px
holder: hx
paths:
px.md

job: cy
holder: hy
parent: px
paths:
cy.md
'
err="$(printf '%s' "${spec}" | git-locks batch 2>&1 >/dev/null)"
check "a batch child under a same-batch parent with a different holder is refused" "$?" "1"
jfields "the refusal says holder" "${err}" 'reason="parent"' 'job="cy"' 'parent="px"' 'detail="holder"'
got="$(refs "${R}" jobs/)"
check "and neither record landed" "${got}" ""

GIT_LOCKS_NOW=1000 git-locks claim --job oldp --holder h --ttl 10 op.md >/dev/null 2>&1
GIT_LOCKS_NOW=1000 git-locks claim --job kid --parent oldp --holder h --ttl 100000 k.md >/dev/null 2>&1
GIT_LOCKS_NOW=2000 git-locks claim --job newp --holder h op.md >/dev/null 2>&1
check "a claim that evicts an expired parent succeeds" "$?" "0"
got="$(GIT_LOCKS_NOW=2000 refs "${R}" jobs/)"
check "claim-time eviction of a parent cascades like release and sweep do: the live child is gone too" "${got}" "refs/locks/jobs/newp"

# ---------------------------------------------------------------- MUST 4: release the acquisition you made, not whatever wears the name now

R="$(mkrepo)"
cd "${R}" || exit 2
out="$(git-locks claim --job build --holder A x.md 2>&1)"
contains "a claim line carries the record id of this acquisition" "${out}" '"record":"'
rec="$(printf '%s' "${out}" | sed -n 's/.*"record":"\([0-9a-f]*\)".*/\1/p')"
git-locks claim --job build --holder B y.md >/dev/null 2>&1
out="$(git-locks release --job build --record "${rec}" 2>&1)"
check "release --record of a superseded acquisition exits 0 and releases nothing" "$?" "0"
jfields "and says so" "${out}" 'event="nothing"' 'job="build"' 'reason="superseded"'
git-locks check y.md >/dev/null 2>&1
check "B's acquisition under the same job name survives A's release" "$?" "1"
git-locks with --job w --holder A z.md -- sh -c 'git-locks claim --job w --holder B other.md >/dev/null 2>&1' >/dev/null 2>&1
git-locks check other.md >/dev/null 2>&1
check "with releases only the acquisition it made: a re-claim of its job name by another holder survives" "$?" "1"
git-locks release --job w >/dev/null 2>&1

# ---------------------------------------------------------------- MUST 5: the JSON contract survives failures

R="$(mkrepo)"
cd "${R}" || exit 2
ctrl="$(printf 'h\001x')"
out="$(git-locks claim --job ctrl --holder "${ctrl}" a.md 2>&1)"
check "a control character in a holder does not break the claim" "$?" "0"
jsonl_ok <<<"${out}" >/dev/null 2>&1
check "the claim line is still valid JSON (control characters escaped)" "$?" "0"
jfields "the escape is the JSON one" "${out}" 'holder="h\u0001x"'
err="$(git-locks claim --job bad --holder h --ttl nope a.md 2>&1 >/dev/null)"
check "a usage failure still exits 2" "$?" "2"
jfields "a usage failure is a structured error line in JSON mode" "${err}" 'event="error"' 'reason="usage"'
valid "usage error line" "${err}"
BROKEN2="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-broken2.XXXXXX")"
printf '#!/usr/bin/env bash\nif [[ " $* " == *" update-ref "* ]]; then printf "fatal: injected\\nsecond line with \\"quotes\\"\\n" >&2; exit 128; fi\nexec "%s" "$@"\n' "${REAL_GIT}" >"${BROKEN2}/git"
chmod +x "${BROKEN2}/git"
err="$(PATH="${BROKEN2}:${PATH}" git-locks claim --job t --holder h t.md 2>&1 >/dev/null)"
check "a permanent transaction failure exits 2" "$?" "2"
jsonl_ok <<<"${err}" >/dev/null 2>&1
check "a multi-line git diagnostic inside a store error is still valid JSON" "$?" "0"
jfields "a permanent transaction failure is an operational store error" "${err}" 'event="error"' 'reason="store-write"'
valid "transaction error line" "${err}"

# ---------------------------------------------------------------- SHOULD: what a path identifies

R="$(mkrepo)"
cd "${R}" || exit 2
git-locks claim --job n1 --holder h dir/file.md >/dev/null 2>&1
git-locks check 'dir//file.md' >/dev/null 2>&1
check "dir//file.md names the same path as dir/file.md" "$?" "1"
git-locks check 'dir/./file.md' >/dev/null 2>&1
check "dir/./file.md names the same path as dir/file.md" "$?" "1"
git-locks check 'dir/file.md/' >/dev/null 2>&1
check "a trailing slash is a prefix, not the same key: dir/file.md/ asks about paths under dir/file.md, and none is held" "$?" "0"

# ---------------------------------------------------------------- acquisition identity survives renewal (review MUST 4, second half)

R="$(mkrepo)"
cd "${R}" || exit 2
out="$(git-locks claim --job ren --holder A r.md 2>&1)"
contains "a claim line carries an acquisition id distinct from the record oid" "${out}" '"acquisition":"'
acq=''
rec=''
acq2=''
rec2=''
pacq=''
pacq2=''
jstr acq "${out}" acquisition
jstr rec "${out}" record
distinct=no
[[ -n "${acq}" && "${acq}" != "${rec}" ]] && distinct=yes
check "acquisition and record differ in kind: the acquisition is not the oid" "${distinct}" "yes"
out="$(git-locks extend --job ren --ttl 999 2>&1)"
line="$(git-locks show --job ren 2>&1)"
jstr acq2 "${line}" acquisition
jstr rec2 "${line}" record
check "extend keeps the acquisition id" "${acq2}" "${acq}"
changed=no
[[ "${rec2}" != "${rec}" ]] && changed=yes
check "extend changes the record oid" "${changed}" "yes"
out="$(git-locks release --job ren --acquisition "${acq}" 2>&1)"
check "release --acquisition after a renewal releases the lock" "$?" "0"
jfields "and reports it released" "${out}" 'event="released"' 'job="ren"'
git-locks claim --job ren --holder B other.md >/dev/null 2>&1
out="$(git-locks release --job ren --acquisition "${acq}" 2>&1)"
jfields "release --acquisition of a superseded acquisition releases nothing" "${out}" 'event="nothing"' 'job="ren"' 'reason="superseded"'
git-locks check other.md >/dev/null 2>&1
check "B's acquisition survives" "$?" "1"
git-locks release --job ren >/dev/null 2>&1

git-locks with --job w --holder A z.md -- sh -c 'git-locks extend --job w --ttl 5000 >/dev/null 2>&1' >/dev/null 2>&1
check "with exits 0 when the command renewed the lock" "$?" "0"
git-locks check z.md >/dev/null 2>&1
check "with still releases its lock after the command renewed it (release by acquisition, not by record)" "$?" "0"

# a parent renewed by extend keeps its acquisition and its children
git-locks claim --job P --holder h p.md >/dev/null 2>&1
git-locks claim --job C --parent P --holder h c.md >/dev/null 2>&1
line="$(git-locks show --job P 2>&1)"
jstr pacq "${line}" acquisition
git-locks extend --job P --ttl 7777 >/dev/null 2>&1
line="$(git-locks show --job P 2>&1)"
jstr pacq2 "${line}" acquisition
check "a parent keeps its acquisition id across a child admission and a renewal" "${pacq2}" "${pacq}"
git-locks release --job P >/dev/null 2>&1

# ---------------------------------------------------------------- forced schedule: renewal between a release's read and its commit

R="$(mkrepo)"
cd "${R}" || exit 2
git-locks claim --job P --holder h p.md >/dev/null 2>&1
open_events 1000000
spawn /dev/null /dev/null env GIT_LOCKS_PAUSE_BEFORE_COMMIT="${GATE}" git-locks release --job P
announced "the release is paused before its transaction" ready
git-locks extend --job P --ttl 4242 >/dev/null 2>&1
check "a renewal while a release is paused before commit succeeds" "$?" "0"
: >"${GATE}"
finish_bg rc
check "the paused release still exits 0 after the renewal moved the record" "${rc}" "0"
got="$(refs "${R}" jobs/)"
check "and the renewed lock is gone: the release re-planned against the new record" "${got}" ""

# ---------------------------------------------------------------- forced schedule: a waiter's stale read, then a release (#23)

R="$(mkrepo)"
cd "${R}" || exit 2
git-locks sem create w3 --capacity 1 >/dev/null 2>&1
git-locks sem acquire w3 --job holder --holder o >/dev/null 2>&1
TRACE3="$(mktemp "${TMPDIR:-/tmp}/git-locks-trace3.XXXXXX")"
# The waiter reads (semaphore full), then pauses after that read. The holder releases. The gate opens.
# Its clock never moves: it must see the release by reading again, not by waiting for time to pass.
open_events 1000000
spawn "${OUT_WAITER}" - env GIT_LOCKS_PAUSE_AFTER_READ="${GATE}" GIT_LOCKS_TRACE="${TRACE3}" git-locks sem acquire w3 --job waiter --holder h --wait 20
announced "the waiter has read the full semaphore and is paused" ready
git-locks sem release w3 --job holder >/dev/null 2>&1
: >"${GATE}"
finish_bg rc
check "the waiter acquires after the release it could not see at first" "${rc}" "0"
out="$(cat "${OUT_WAITER}")"
jfields "the waiter's line is a real acquisition" "${out}" 'event="acquired"' 'job="waiter"' 'live=1' 'capacity=1'
reads="$(grep -c '^snapshot' "${TRACE3}")"
check "the waiter took exactly two reads: the stale one it was paused on, and one fresh read that saw the release" "${reads}" "2"
out="$(git-locks sem show w3 2>&1)"
jfields "the semaphore holds one live slot, the waiter's" "${out}" 'live=1' 'capacity=1'

# The same gate on a path lock: with --wait sees a release made after its stale read.
git-locks claim --job blocker --holder o p3.md >/dev/null 2>&1
TRACE4="$(mktemp "${TMPDIR:-/tmp}/git-locks-trace4.XXXXXX")"
open_events 1000000
spawn "${OUT_WAITER2}" /dev/null env GIT_LOCKS_PAUSE_AFTER_READ="${GATE}" GIT_LOCKS_TRACE="${TRACE4}" git-locks with --job waiter2 --holder h --wait 20 p3.md -- sh -c "cp '${TRACE4}' '${TRACE4}.at-run'; echo ran"
announced "the wrapper has read the held path and is paused" ready
git-locks release --job blocker >/dev/null 2>&1
: >"${GATE}"
announced "the wrapper's stale plan is refused, and it waits for its next clock second" 1000001
set_clock 1000001
finish_bg rc
check "with --wait runs its command after a release it could not see at first" "${rc}" "0"
ran="$(cat "${OUT_WAITER2}")"
check "and the command ran once" "${ran}" "ran"
reads="$(grep -c '^snapshot' "${TRACE4}.at-run")"
check "with reads stale state, retries, then verifies ownership before launch" "${reads}" "3"
git-locks check p3.md >/dev/null 2>&1
check "with released its lock afterwards" "$?" "0"

# ---------------------------------------------------------------- #11: bin/git-locks is built from lib/, byte for byte

BUILT="$(mktemp "${TMPDIR:-/tmp}/git-locks-built.XXXXXX")"
(cd "${HERE}/.." && bash scripts/build.sh "${BUILT}") >/dev/null 2>&1
check "scripts/build.sh assembles the script from lib/ and the schema" "$?" "0"
cmp -s "${BUILT}" "${HERE}/../bin/git-locks"
check "the committed bin/git-locks is exactly what lib/ builds (run make build after editing lib/)" "$?" "0"
libs=("${HERE}/../lib/"*.sh)
check "lib/ has more than one module" "$((${#libs[@]} > 1))" "1"

# ---------------------------------------------------------------- #24: records are parsed once

R="$(mkrepo)"
cd "${R}" || exit 2
for i in $(seq 1 200); do git-locks claim --job "l${i}" --holder h "f${i}.md" >/dev/null 2>&1; done
out="$(git-locks list 2>&1)"
lines n "${out}"
check "list renders all 200 locks" "${n}" "200"
TRACE5="$(mktemp "${TMPDIR:-/tmp}/git-locks-trace5.XXXXXX")"
GIT_LOCKS_TRACE="${TRACE5}" git-locks list >/dev/null 2>&1
parses="$(grep -c '^parse' "${TRACE5}")"
check "each record is parsed exactly once for a list (one parse line per blob in the trace)" "${parses}" "200"

# ---------------------------------------------------------------- #19: doctor, a read-only invariant check

findings() { # VAR TEXT CHECK: the number of finding lines for that check (the local is not named n: printf -v would fill it instead of the caller's)
  local _c
  _c="$(printf '%s\n' "$2" | grep -c "\"event\":\"finding\",\"check\":\"$3\"")"
  printf -v "$1" '%s' "${_c}"
}
aref='' r='' xr='' yr='' # filled by pref, which shellcheck cannot see through

R="$(mkrepo)"
cd "${R}" || exit 2
line="$(git-locks store)"
S=''
jstr S "${line}" store
gs() { fixture_git --git-dir="${S}" "$@"; }
blob() { gs hash-object -w --stdin; } # stdin -> oid, written into the store (tests corrupt the store directly)
pref() {                              # VAR path: the path ref for a path
  local h
  h="$(printf '%s' "$2" | gs hash-object --stdin)"
  printf -v "$1" 'refs/locks/paths/%s' "${h}"
}

out="$(git-locks doctor 2>&1)"
check "doctor on an empty store exits 0" "$?" "0"
jfields "and says so on one line with its basis" "${out}" 'event="doctor"' 'findings=0' 'healthy=true'
valid "doctor line" "${out}"
lines n "${out}"
check "an empty store has no finding lines" "${n}" "1"

git-locks claim --job a --holder alice a.md b.md >/dev/null 2>&1
git-locks claim --job c --holder alice --parent a c.md >/dev/null 2>&1
git-locks sem create s --capacity 2 >/dev/null 2>&1
git-locks sem acquire s --job s1 --holder bob >/dev/null 2>&1
out="$(git-locks doctor 2>&1)"
check "doctor on a store the tool built exits 0" "$?" "0"
jfields "and reports it healthy against the refs it read" "${out}" 'findings=0' 'healthy=true'
valid "doctor line on a populated store" "${out}"
lines n "${out}"
check "a healthy store has no finding lines" "${n}" "1"

git_count git-locks doctor
before="${n}"
for i in $(seq 1 30); do git-locks claim --job "d${i}" --holder alice "d${i}.md" "e${i}.md" >/dev/null 2>&1; done
git_count git-locks doctor
after="${n}"
check "doctor spawns the same number of git processes for 3 locks as for 33 (paths are hashed in one process)" "${after}" "${before}"

# A path ref hijacked to another job's record: job a lists a.md but its path ref points at job d1's record.
d1="$(gs rev-parse refs/locks/jobs/d1)"
pref aref a.md
gs update-ref "${aref}" "${d1}"
out="$(git-locks doctor 2>&1)"
check "a hijacked path ref makes doctor exit 1" "$?" "1"
findings n "${out}" path-ref-elsewhere
check "and is reported once as path-ref-elsewhere, against job a" "${n}" "1"
findings n "${out}" path-ref-stray
check "and once as path-ref-stray, against the ref: d1's record lists no a.md" "${n}" "1"
contains "the elsewhere finding names the path and the record it points at" "${out}" "\"subject\":\"a\""
valid "finding lines" "${out}"
aoid="$(gs rev-parse refs/locks/jobs/a)"
gs update-ref "${aref}" "${aoid}"
git-locks doctor >/dev/null 2>&1
check "restoring the ref restores health" "$?" "0"

# A path ref with no job: delete job d2's job ref and leave its path refs behind.
gs update-ref -d refs/locks/jobs/d2
out="$(git-locks doctor 2>&1)"
findings n "${out}" path-ref-orphan
check "two orphan path refs are two path-ref-orphan findings" "${n}" "2"
last="$(printf '%s\n' "${out}" | tail -1)"
jfields "the summary counts them and is not healthy" "${last}" 'findings=2' 'healthy=false'
pref r d2.md
gs update-ref -d "${r}"
pref r e2.md
gs update-ref -d "${r}"

# A job whose path ref is missing.
pref r e3.md
gs update-ref -d "${r}"
out="$(git-locks doctor 2>&1)"
findings n "${out}" path-ref-missing
check "a job listing a path with no path ref is one path-ref-missing finding" "${n}" "1"
contains "naming the job" "${out}" "\"subject\":\"d3\""
d3="$(gs rev-parse refs/locks/jobs/d3)"
gs update-ref "${r}" "${d3}"

# A child whose parent is gone, and a parent held by someone else.
gs update-ref -d refs/locks/jobs/a
gs update-ref -d "${aref}"
pref r b.md
gs update-ref -d "${r}"
out="$(git-locks doctor 2>&1)"
findings n "${out}" parent-missing
check "a child whose parent has no job ref is one parent-missing finding" "${n}" "1"
git-locks release --job c >/dev/null 2>&1
check "release does not silently repair a missing parent" "$?" 2
# Fixture teardown is explicit; normal commands cannot repair damaged authority.
gs update-ref -d refs/locks/jobs/c
pref r c.md
gs update-ref -d "${r}"
git-locks claim --job p --holder alice p.md >/dev/null 2>&1
git-locks claim --job q --holder alice --parent p q.md >/dev/null 2>&1
poid="$(gs rev-parse refs/locks/jobs/p)"
rewritten="$(gs cat-file -p "${poid}" | sed 's/^holder: alice$/holder: mallory/' | blob)"
gs update-ref refs/locks/jobs/p "${rewritten}"
pref r p.md
gs update-ref "${r}" "${rewritten}"
out="$(git-locks doctor 2>&1)"
findings n "${out}" parent-holder
check "a parent held by someone else is one parent-holder finding" "${n}" "1"
gs update-ref refs/locks/jobs/p "${poid}"
gs update-ref "${r}" "${poid}"
git-locks release --job p >/dev/null 2>&1
check "release works after the fixture restores coherent parent ownership" "$?" 0

# A cycle, written by hand: x's parent is y and y's parent is x.
xrec="$(printf 'schema: git-locks/1\njob: x\nholder: alice\nclaimed: 1000000\nexpires: 2000000\nparent: y\nfamily: 0\nacquisition: t-1\npaths:\nx.md' | blob)"
yrec="$(printf 'schema: git-locks/1\njob: y\nholder: alice\nclaimed: 1000000\nexpires: 2000000\nparent: x\nfamily: 0\nacquisition: t-2\npaths:\ny.md' | blob)"
gs update-ref refs/locks/jobs/x "${xrec}"
gs update-ref refs/locks/jobs/y "${yrec}"
pref xr x.md
pref yr y.md
gs update-ref "${xr}" "${xrec}"
gs update-ref "${yr}" "${yrec}"
out="$(git-locks doctor 2>&1)"
findings n "${out}" family-cycle
check "a two-job cycle is reported for each job in it" "${n}" "2"
gs update-ref -d refs/locks/jobs/x
gs update-ref -d refs/locks/jobs/y
gs update-ref -d "${xr}"
gs update-ref -d "${yr}"

# A record that does not decode.
bad="$(printf 'not a record' | blob)"
gs update-ref refs/locks/jobs/z "${bad}"
out="$(git-locks doctor 2>&1)"
findings n "${out}" record-decodes
check "a job ref at a blob that is not a record is one record-decodes finding" "${n}" "1"
gs update-ref -d refs/locks/jobs/z

# A job ref at another job's record.
d5="$(gs rev-parse refs/locks/jobs/d5)"
gs update-ref refs/locks/jobs/w "${d5}"
out="$(git-locks doctor 2>&1)"
findings n "${out}" job-ref-name
check "a job ref pointing at a record for a different job is one job-ref-name finding" "${n}" "1"
gs update-ref -d refs/locks/jobs/w

# Semaphores: a slot over capacity, then a missing gen.
git-locks sem create one --capacity 1 >/dev/null 2>&1
git-locks sem acquire one --job o1 --holder bob >/dev/null 2>&1
o2="$(printf 'schema: git-locks-slot/1\nsemaphore: one\njob: o2\nholder: bob\nclaimed: 1000000\nexpires: 2000000\nacquisition: t-3' | blob)"
gs update-ref refs/locks/sem/one/slots/o2 "${o2}"
out="$(git-locks doctor 2>&1)"
findings n "${out}" sem-capacity
check "two live slots on a capacity of one is one sem-capacity finding" "${n}" "1"
contains "naming the semaphore and the numbers" "${out}" '"subject":"one","detail":"2 live slots over a capacity of 1"'
gs update-ref -d refs/locks/sem/one/slots/o2
one_gen="$(gs rev-parse refs/locks/sem/one/gen)"
gs update-ref -d refs/locks/sem/one/gen
out="$(git-locks doctor 2>&1)"
findings n "${out}" sem-gen
check "a semaphore without its gen ref is one sem-gen finding" "${n}" "1"
valid "semaphore finding lines" "${out}"
gs update-ref refs/locks/sem/one/gen "${one_gen}"

# Doctor reads a stored capacity with the same decimal rule as sem_read: leading zeros are decimal, out of range is a sem-record finding.
git-locks sem create legacy --capacity 1 >/dev/null 2>&1
legacy_meta="$(gs rev-parse refs/locks/sem/legacy/meta)"
for capacity_case in '08:0' '010:0' '9223372036854775808:1' '18446744073709551617:1'; do
  capacity_stored="${capacity_case%:*}"
  capacity_findings="${capacity_case#*:}"
  rewritten="$(gs cat-file -p "${legacy_meta}" | sed "s/^capacity: 1\$/capacity: ${capacity_stored}/" | blob)"
  gs update-ref refs/locks/sem/legacy/meta "${rewritten}"
  out="$(git-locks doctor 2>&1)"
  findings n "${out}" sem-record
  check "doctor on stored capacity ${capacity_stored} has ${capacity_findings} sem-record findings" "${n}" "${capacity_findings}"
  valid "doctor lines on stored capacity ${capacity_stored}" "${out}"
done
gs update-ref refs/locks/sem/legacy/meta "${legacy_meta}"
for i in $(seq 1 9); do
  slot="$(printf 'schema: git-locks-slot/1\nsemaphore: legacy\njob: l%s\nholder: bob\nclaimed: 1000000\nexpires: 2000000\nacquisition: t-l%s' "${i}" "${i}" | blob)"
  gs update-ref "refs/locks/sem/legacy/slots/l${i}" "${slot}"
done
rewritten="$(gs cat-file -p "${legacy_meta}" | sed 's/^capacity: 1$/capacity: 010/' | blob)"
gs update-ref refs/locks/sem/legacy/meta "${rewritten}"
out="$(git-locks doctor 2>&1)"
findings n "${out}" sem-capacity
check "nine live slots under stored capacity 010 (ten, not octal eight) are not a sem-capacity finding" "${n}" "0"
for i in $(seq 1 9); do gs update-ref -d "refs/locks/sem/legacy/slots/l${i}"; done
gs update-ref refs/locks/sem/legacy/meta "${legacy_meta}"
git-locks sem delete legacy >/dev/null 2>&1

# An unreadable store is an error, never healthy.
err="$(PATH="${BROKEN}:${PATH}" git-locks doctor 2>&1 >/dev/null)"
rc="$?"
out="$(PATH="${BROKEN}:${PATH}" git-locks doctor 2>/dev/null)"
check "doctor on an unreadable store exits 2" "${rc}" "2"
check "and prints no doctor line" "${out}" ""
jfields "and the error is a store-read error" "${err}" 'event="error"' 'reason="store-read"'

out="$(git-locks doctor extra 2>&1)"
check "doctor takes no arguments" "$?" "2"
out="$(git-locks doctor --help 2>&1)"
jfields "doctor --help is a usage object" "${out}" 'event="usage"'

# ---------------------------------------------------------------- review of 0.4.0: ttl is decimal, a holder is one line stored whole, sweep never deletes a renewed lock

R="$(mkrepo)"
cd "${R}" || exit 2
out="$(GIT_LOCKS_NOW=1000 git-locks claim --job oct --holder h --ttl 010 x.md 2>&1)"
check "claim --ttl 010 is ten seconds, not octal eight" "$?" "0"
out="$(GIT_LOCKS_NOW=1000 git-locks ttl --job oct 2>&1)"
jfields "and the lock expires at now + 10" "${out}" 'expires=1010'
GIT_LOCKS_NOW=1000 git-locks extend --job oct --ttl 020 >/dev/null 2>&1
out="$(GIT_LOCKS_NOW=1000 git-locks ttl --job oct 2>&1)"
jfields "extend --ttl 020 is twenty seconds" "${out}" 'expires=1020'
out="$(GIT_LOCKS_NOW=1000 git-locks extend --job oct --ttl 08 2>&1)"
check "extend --ttl 08 is eight seconds, not an arithmetic error" "$?" "0"
out="$(GIT_LOCKS_NOW=1000 git-locks ttl --job oct 2>&1)"
jfields "and expires at now + 8" "${out}" 'expires=1008'
git-locks sem create o --capacity 1 >/dev/null 2>&1
out="$(GIT_LOCKS_NOW=1000 git-locks sem acquire o --job s --holder h --ttl 010 2>&1)"
check "sem acquire --ttl 010 is accepted" "$?" "0"
out="$(GIT_LOCKS_NOW=1000 git-locks sem show o 2>&1)"
contains "and the slot has ten seconds" "${out}" '"remaining":10'
out="$(printf 'job: b\nholder: h\nttl: 010\npaths:\nb.md\n' | GIT_LOCKS_NOW=1000 git-locks batch 2>&1)"
check "batch ttl: 010 is accepted" "$?" "0"
out="$(GIT_LOCKS_NOW=1000 git-locks ttl --job b 2>&1)"
jfields "and is ten seconds" "${out}" 'expires=1010'

out="$(printf 'parent: oct\n' | git-locks batch 2>&1)"
check "a batch record with only parent: is malformed, not silently dropped" "$?" "2"
out="$(printf 'parent: oct\n\njob: k\nholder: h\npaths:\nk.md\n' | git-locks batch 2>&1)"
check "and cannot leak its parent into the next record" "$?" "2"
git-locks show --job k >/dev/null 2>&1
check "so no lock k was made" "$?" "1"

out="$(GIT_LOCKS_NOW=1000 git-locks claim --job ctl --holder $'a\x1eexpires: 5\x1fjob\x1e' --ttl 10 c1.md 2>&1)"
check "a holder carrying bytes that look like field delimiters claims" "$?" "0"
out="$(GIT_LOCKS_NOW=1000 git-locks show --job ctl 2>&1)"
jfields "and cannot shadow a field: expires and job are the record's own" "${out}" 'expires=1010' 'job="ctl"' 'holder="a\u001eexpires: 5\u001fjob\u001e"'
valid "a show line with control bytes in the holder" "${out}"
out="$(git-locks claim --job ctl2 --holder $'two\nlines' c2.md 2>&1)"
check "a holder with a newline is refused at claim" "$?" "2"
out="$(git-locks sem acquire o --job ctl --holder $'a\nb' 2>&1)"
check "a holder with a newline is refused at sem acquire" "$?" "2"
out="$(git-locks sem acquire o --job ctl --holder $'a\rb' 2>&1)"
check "and so is a carriage return" "$?" "2"
out="$(git-locks with --job ctl2 --holder $'a\nb' c2.md -- true 2>&1)"
check "and a newline at with" "$?" "2"
git-locks check c2.md >/dev/null 2>&1
check "none of those refusals left a lock behind" "$?" "0"

out="$(git-locks with --job z --holder h --sem o --ttl 0 -- true 2>&1)"
check "with --sem refuses --ttl 0 before acquiring anything" "$?" "2"
out="$(git-locks sem show o 2>&1)"
rc=0
[[ "${out}" != *'"job":"z"'* ]] || rc=1
check "and left no slot for it" "${rc}" "0"
out="$(git-locks with --job z --holder h --sem 'bad name' -- true 2>&1)"
check "with --sem validates the semaphore name" "$?" "2"

# A signal during an atomic path/slot wait must leave no partial slot.
git-locks sem create w1 --capacity 1 >/dev/null 2>&1
git-locks claim --job blocker --holder o held.md >/dev/null 2>&1
open_events 1000000
spawn /dev/null /dev/null git-locks with --job waiter --holder h --sem w1 --wait 30 held.md -- true
announced "the atomic path/slot waiter is refused and waits on its clock" 1000001
signal_bg TERM
finish_bg rc
check "TERM ends the atomic wait with 143" "${rc}" "143"
out="$(git-locks sem show w1 2>&1)"
jfields "a TERM during the atomic wait left no semaphore slot" "${out}" 'live=0'

# sweep: an expired acquisition replaced between its read and transaction is not deleted.
R="$(mkrepo)"
cd "${R}" || exit 2
GIT_LOCKS_NOW=1000 git-locks claim --job renew --holder h --ttl 10 r.md >/dev/null 2>&1
open_events 2000
spawn "${OUT_SWEEP}" "${ERR_PRE}" env GIT_LOCKS_PAUSE_AFTER_READ="${GATE}" git-locks sweep
announced "the sweep has read the expired acquisition and is paused" ready
GIT_LOCKS_NOW=2000 git-locks claim --job renew --holder h --ttl 100 r.md >/dev/null 2>&1
: >"${GATE}"
finish_bg rc
check "sweep exits 0 when the expired acquisition it saw was replaced underneath" "${rc}" "0"
out="$(cat "${OUT_SWEEP}")"
check "and sweeps nothing" "${out}" ""
out="$(cat "${ERR_PRE}")"
jfields "and reports the lock it skipped on stderr" "${out}" 'event="skipped"' 'job="renew"' 'reason="changed underneath"'
out="$(GIT_LOCKS_NOW=2000 git-locks ttl --job renew 2>&1)"
jfields "the replacement lock is still there with its new expiry" "${out}" 'expires=2100'

out="$(git-locks version extra 2>&1)"
check "version takes no arguments" "$?" "2"

# ---------------------------------------------------------------- #8: a note on a claim, carried wherever the lock is named

R="$(mkrepo)"
cd "${R}" || exit 2
out="$(git-locks claim --job rel --holder alice --note 'building the release bundle' dist/a.js 2>&1)"
check "claim --note exits 0" "$?" "0"
jfields "the claim line carries the note" "${out}" 'note="building the release bundle"'
valid "claim line with a note" "${out}"
out="$(git-locks show --job rel 2>&1)"
jfields "show carries the note" "${out}" 'note="building the release bundle"'
valid "show line with a note" "${out}"
out="$(git-locks list 2>&1)"
jfields "list carries the note" "${out}" 'note="building the release bundle"'
out="$(git-locks check dist/a.js 2>&1)"
jfields "check on the held path carries the note beside the holder" "${out}" 'state="held"' 'holder="alice"' 'note="building the release bundle"'
valid "check line with a note" "${out}"
err="$(git-locks claim --job other --holder bob dist/a.js 2>&1 >/dev/null)"
check "another job's claim is refused" "$?" "1"
jfields "and the refusal says why the path is held" "${err}" 'holder="alice"' 'job="rel"' 'note="building the release bundle"'
valid "refusal line with a note" "${err}"
git-locks extend --job rel --ttl 500 >/dev/null 2>&1
out="$(git-locks show --job rel 2>&1)"
jfields "extend keeps the note" "${out}" 'note="building the release bundle"'
git-locks claim --job rel-child --holder alice --parent rel dist/b.js >/dev/null 2>&1
out="$(git-locks show --job rel 2>&1)"
jfields "a child admission keeps the parent's note through the family bump" "${out}" 'note="building the release bundle"'
out="$(git-locks show --job rel-child 2>&1)"
rc=0
[[ "${out}" != *'"note"'* ]] || rc=1
check "the child, claimed without a note, has none" "${rc}" "0"

out="$(printf 'job: bt\nholder: alice\nnote: from a batch\npaths:\nbt.md\n' | git-locks batch 2>&1)"
check "batch accepts a note: line" "$?" "0"
jfields "and the claim line carries it" "${out}" 'note="from a batch"'
out="$(git-locks with --job w --holder alice --note 'inside with' w.md -- git-locks check w.md 2>/dev/null)"
check "with --note runs the command" "$?" "1"
jfields "and the lock it held carried the note" "${out}" 'state="held"' 'note="inside with"'

out="$(git-locks claim --job nl --holder alice --note $'two\nlines' nl.md 2>&1)"
check "a note with a newline is refused" "$?" "2"
git-locks check nl.md >/dev/null 2>&1
check "and left no lock" "$?" "0"
out="$(git-locks claim --job plain --holder alice plain.md 2>&1)"
rc=0
[[ "${out}" != *'"note"'* ]] || rc=1
check "a claim without --note has no note key" "${rc}" "0"
out="$(git-locks check plain.md 2>&1)"
rc=0
[[ "${out}" != *'"note"'* ]] || rc=1
check "nor does its check line" "${rc}" "0"
out="$(git-locks claim --job empty --holder alice --note '' e.md 2>&1)"
check "an empty --note is accepted as no note" "$?" "0"
rc=0
[[ "${out}" != *'"note"'* ]] || rc=1
check "and prints no note key" "${rc}" "0"
out="$(git-locks claim --job q --holder alice --note 'say "hi"' q.md 2>&1)"
jfields "a note is JSON-escaped" "${out}" 'note="say \"hi\""'
valid "claim line with a quoted note" "${out}"

# ---------------------------------------------------------------- #6: prefix locks

R="$(mkrepo)"
cd "${R}" || exit 2
out="$(git-locks claim --job build --holder alice dist/ 2>&1)"
check "a claim on dist/ exits 0" "$?" "0"
jfields "and the claim line keeps the trailing slash: the path is a prefix" "${out}" 'paths=["dist/"]'
err="$(git-locks claim --job other --holder bob dist/a.js 2>&1 >/dev/null)"
check "a claim on dist/a.js by another job is refused: dist/ covers it" "$?" "1"
jfields "the refusal names the holder, the job and the prefix that covers the path" "${err}" 'path="dist/a.js"' 'holder="alice"' 'job="build"' 'via="dist/"'
valid "refusal line with via" "${err}"
git-locks show --job other >/dev/null 2>&1
check "and nothing landed for the loser" "$?" "1"
out="$(git-locks check dist/a.js 2>&1)"
check "check dist/a.js is held" "$?" "1"
jfields "and says which prefix holds it" "${out}" 'state="held"' 'job="build"' 'via="dist/"'
valid "check line with via" "${out}"
out="$(git-locks check dist/ 2>&1)"
check "check dist/ is held, by the prefix lock itself" "$?" "1"
rc=0
[[ "${out}" != *'"via"'* ]] || rc=1
check "with no via: the path asked about is the lock's own" "${rc}" "0"
git-locks check dist >/dev/null 2>&1
check "check dist (no slash) is free: a prefix covers what is under it, not the directory entry itself" "$?" "0"
git-locks check other/a.js >/dev/null 2>&1
check "a path elsewhere is free" "$?" "0"
out="$(git-locks claim --job build --holder alice dist/ dist/a.js 2>&1)"
check "the same job may claim under its own prefix" "$?" "0"
git-locks release --job build >/dev/null 2>&1

# The other direction: a prefix claim over a held path.
git-locks claim --job a --holder alice src/x.md >/dev/null 2>&1
err="$(git-locks claim --job b --holder bob src/ 2>&1 >/dev/null)"
check "a claim on src/ while src/x.md is held by another job is refused" "$?" "1"
jfields "the refusal names the held path under the prefix" "${err}" 'path="src/"' 'job="a"' 'via="src/x.md"'
out="$(git-locks check src/ 2>&1)"
check "check src/ is held" "$?" "1"
jfields "via the held path under it" "${out}" 'via="src/x.md"'
git-locks claim --job c --holder carol s/ >/dev/null 2>&1
check "s/ is not a prefix of src/x.md: a sibling prefix claims" "$?" "0"
git-locks claim --job d --holder dan srcs/y.md >/dev/null 2>&1
check "srcs/y.md is not under src/: it claims" "$?" "0"
git-locks release --job a --job c --job d >/dev/null 2>&1

# Nested prefixes conflict both ways, across jobs.
git-locks claim --job outer --holder alice a/ >/dev/null 2>&1
err="$(git-locks claim --job inner --holder bob a/b/ 2>&1 >/dev/null)"
check "a/b/ under a held a/ is refused" "$?" "1"
jfields "via a/" "${err}" 'via="a/"'
git-locks release --job outer >/dev/null 2>&1
git-locks claim --job inner --holder bob a/b/ >/dev/null 2>&1
err="$(git-locks claim --job outer --holder alice a/ 2>&1 >/dev/null)"
check "a/ over a held a/b/ is refused" "$?" "1"
jfields "via a/b/" "${err}" 'via="a/b/"'
git-locks release --job inner >/dev/null 2>&1

# Expired locks in the way are evicted, in either direction.
GIT_LOCKS_NOW=1000 git-locks claim --job old --holder alice --ttl 10 src/y.md >/dev/null 2>&1
GIT_LOCKS_NOW=2000 git-locks claim --job sweeper --holder bob src/ >/dev/null 2>&1
check "a prefix claim over an expired lock under it succeeds" "$?" "0"
GIT_LOCKS_NOW=2000 git-locks show --job old >/dev/null 2>&1
check "and the expired lock was evicted" "$?" "1"
GIT_LOCKS_NOW=2000 git-locks release --job sweeper >/dev/null 2>&1
GIT_LOCKS_NOW=1000 git-locks claim --job oldp --holder alice --ttl 10 lib/ >/dev/null 2>&1
GIT_LOCKS_NOW=2000 git-locks claim --job leaf --holder bob lib/z.md >/dev/null 2>&1
check "a claim under an expired prefix succeeds" "$?" "0"
GIT_LOCKS_NOW=2000 git-locks show --job oldp >/dev/null 2>&1
check "and the expired prefix was evicted" "$?" "1"
GIT_LOCKS_NOW=2000 git-locks release --job leaf >/dev/null 2>&1

# Normalisation keeps the marker and nothing else.
git-locks claim --job n --holder alice 'dir//' >/dev/null 2>&1
git-locks check 'dir/' >/dev/null 2>&1
check "dir// is the prefix dir/" "$?" "1"
git-locks check './dir/./' >/dev/null 2>&1
check "./dir/./ is the prefix dir/" "$?" "1"
out="$(git-locks list 2>&1)"
jfields "list shows the prefix with its slash" "${out}" 'paths=["dir/"]'
git-locks release --job n >/dev/null 2>&1
out="$(git-locks claim --job root --holder alice '/' 2>&1)"
check "a bare slash is an empty path, refused" "$?" "2"
# An empty argument is a usage error with the JSON reason on every supported bash (4.0 to 4.3 treat an
# empty array expanded under set -u as unbound, so a split that yields no fields must not reach one).
err="$(git-locks claim --job empty-path --holder alice '' 2>&1 >/dev/null)"
check "an empty path is refused as usage" "$?" "2"
contains "and the refusal says it is empty" "${err}" '"detail":"an empty path"'
err="$(git-locks check '' 2>&1 >/dev/null)"
check "check refuses an empty path as usage" "$?" "2"
contains "and check says it is empty" "${err}" '"detail":"an empty path"'

# with, the case in the issue: with --job build dist/ -- make protects everything under dist/.
out="$(git-locks with --job build --holder alice dist/ -- git-locks check dist/a.js 2>/dev/null)"
check "under with --job build dist/, dist/a.js is held" "$?" "1"
jfields "via dist/" "${out}" 'via="dist/"'
git-locks check dist/a.js >/dev/null 2>&1
check "and free once with returns" "$?" "0"

# A batch of two claims under one directory moves that directory's token once.
out="$(printf 'job: b1\nholder: alice\npaths:\nd/one.md\n\njob: b2\nholder: alice\npaths:\nd/two.md\n' | git-locks batch 2>&1)"
check "a batch of two claims in one directory succeeds" "$?" "0"
lines n "${out}"
check "with two claim lines" "${n}" "2"
git-locks release --job b1 --job b2 >/dev/null 2>&1

# The race, forced both ways. First: a prefix claim reads, pauses before commit; a path under it lands meanwhile.
open_events 1000000
spawn "${OUT_PRE}" "${ERR_PRE}" env GIT_LOCKS_PAUSE_BEFORE_COMMIT="${GATE}" git-locks claim --job pre --holder alice r/
# Only once it has read, planned and paused before its transaction does the competitor run.
announced "the prefix claim is paused before its transaction" ready
git-locks claim --job leaf2 --holder bob r/f.md >/dev/null 2>&1
check "the path claim lands while the prefix claim is paused" "$?" "0"
: >"${GATE}"
finish_bg rc
check "the paused prefix claim is refused: its transaction failed and the re-plan saw the path" "${rc}" "1"
err="$(cat "${ERR_PRE}")"
jfields "and it says via which path" "${err}" 'via="r/f.md"'
git-locks show --job pre >/dev/null 2>&1
check "no prefix lock landed" "$?" "1"
git-locks release --job leaf2 >/dev/null 2>&1
# Second: a path claim pauses before commit; a prefix over it lands meanwhile.
open_events 1000000
spawn "${OUT_LEAF3}" "${ERR_LEAF3}" env GIT_LOCKS_PAUSE_BEFORE_COMMIT="${GATE}" git-locks claim --job leaf3 --holder bob r2/f.md
announced "the path claim is paused before its transaction" ready
git-locks claim --job pre2 --holder alice r2/ >/dev/null 2>&1
check "the prefix claim lands while the path claim is paused" "$?" "0"
: >"${GATE}"
finish_bg rc
check "the paused path claim is refused: the prefix landed first" "${rc}" "1"
err="$(cat "${ERR_LEAF3}")"
jfields "via the prefix" "${err}" 'via="r2/"'
git-locks release --job pre2 >/dev/null 2>&1

out="$(git-locks doctor 2>&1)"
check "doctor is healthy with prefix locks and directory tokens in the store" "$?" "0"

# Directory tokens are bookkeeping, not locks: one per directory level ever touched, left in place by release.
R="$(mkrepo)"
cd "${R}" || exit 2
git-locks claim --job t --holder alice a/b/c.md >/dev/null 2>&1
n="$(dir_tokens "${R}")"
check "a claim two directories deep leaves two directory tokens (a/ and a/b/)" "${n}" "2"
git-locks claim --job t2 --holder bob a/b/d.md >/dev/null 2>&1
n="$(dir_tokens "${R}")"
check "a second claim in the same directories adds none" "${n}" "2"
git-locks release --job t --job t2 >/dev/null 2>&1
n="$(dir_tokens "${R}")"
check "release leaves them: they record the last claim that touched the directory, not a lock" "${n}" "2"
git-locks check a/b/c.md >/dev/null 2>&1
check "and the paths are free" "$?" "0"

# ---------------------------------------------------------------- a batch cannot straddle a prefix boundary across jobs

R="$(mkrepo)"
cd "${R}" || exit 2
out="$(printf 'job: bp1\nholder: alice\npaths:\ndist/\n\njob: bp2\nholder: bob\npaths:\ndist/a.js\n' | git-locks batch 2>&1 >/dev/null)"
check "a batch claiming dist/ for one job and dist/a.js for another is refused" "$?" "1"
jfields "as a duplicate, naming the path and the record that covers it" "${out}" 'reason="duplicate"' 'path="dist/a.js"' 'via="dist/"'
valid "the batch overlap refusal" "${out}"
got="$(refs "${R}")"
check "and nothing at all landed" "${got}" ""
out="$(printf 'job: bp1\nholder: alice\npaths:\ndist/a.js\n\njob: bp2\nholder: bob\npaths:\ndist/\n' | git-locks batch 2>&1 >/dev/null)"
check "the other order is refused too" "$?" "1"
jfields "naming the prefix and the path it covers" "${out}" 'reason="duplicate"' 'path="dist/"' 'via="dist/a.js"'
got="$(refs "${R}")"
check "and nothing landed then either" "${got}" ""
out="$(printf 'job: deep\nholder: alice\npaths:\na/b/\n\njob: deeper\nholder: bob\npaths:\na/b/c/d.md\n' | git-locks batch 2>&1 >/dev/null)"
check "two levels down is still an overlap" "$?" "1"
out="$(printf 'job: same\nholder: alice\npaths:\ndist/\ndist/a.js\n' | git-locks batch 2>&1)"
check "one job may hold a prefix and a path under it in one batch" "$?" "0"
git-locks release --job same >/dev/null 2>&1
out="$(printf 'job: s1\nholder: alice\npaths:\nsrc/\n\njob: s2\nholder: bob\npaths:\nsrcs/\n' | git-locks batch 2>&1)"
check "sibling prefixes in one batch are not an overlap" "$?" "0"
lines n "${out}"
check "and both records claimed" "${n}" "2"

python3 "${HERE}/cooperating-workers.py"
check "runnable cooperating-worker demo and isolated stress cases" "$?" 0
# ---------------------------------------------------------------- #38: the membership observation study's own harness
# The full study exits 1 while it exposes a production failure (#45), so it is not run here. These cases check
# that the harness can still tell its verdicts apart: 0 PASS, 1 FAIL, 2 the experiment itself broke.

STUDY="${HERE}/observation/study.py"
OBS="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-observation.XXXXXX")"
out="$(python3 "${STUDY}" --calibrate-only --output "${OBS}/calibration" 2>&1)"
check "the study's oracle and discarded-read controls calibrate" "$?" "0"
contains "and calibration says it did not evaluate production safety" "${out}" '"production_safety": "NOT_EVALUATED"'
# A fault the harness did not anticipate must not exit 1, the code that reports a production safety failure.
out="$(python3 -c '
import random, runpy, sys
def fault(*_):
    raise IndexError("injected harness fault")
random.Random = fault
study, output = sys.argv[1:3]
sys.argv = [study, "--calibrate-only", "--output", output]
runpy.run_path(study, run_name="__main__")
' "${STUDY}" "${OBS}/fault" 2>&1)"
check "an unanticipated fault inside the study exits 2, not the FAIL verdict's 1" "$?" "2"
contains "and names itself a study error" "${out}" "STUDY ERROR"
# #70: every retained-evidence directory against its manifest, one "Verified <n> paths in <target>" line each.
out="$(python3 "${HERE}/observation/verify-evidence.py" 2>&1)"
check "every retained-evidence directory matches its manifest" "$?" "0"
printf '%s\n' "${out}"
python3 "${HERE}/child-setpgid-evidence.py" >/dev/null
check "the child setpgid study states its evidence and publishes no machine-local paths (#139)" "$?" "0"
# Family replacement coverage shares this suite's isolated HOME and helpers.
# shellcheck source=test/family-replacement.sh
source "${HERE}/family-replacement.sh"
# ---------------------------------------------------------------- malformed authoritative records fail before decisions
# Removing snapshot validation must turn these structured errors into an unsafe
# observation or mutation. Literal records are independent of the CLI writer.
R="$(mkrepo)"
cd "${R}" || exit 2
store="${R}/records.git"
export GIT_LOCKS_STORE="${store}"
git-locks claim --job held --holder alice x.md >/dev/null
path_oid="$(printf x.md | fixture_git --git-dir="${store}" hash-object --stdin)"
lock_record=$'schema: git-locks/1\njob: held\nholder: alice\nclaimed: 1000000\nexpires: 1014400\nfamily: 0\nacquisition: original\npaths:\nx.md'
meta_record=$'schema: git-locks-sem/1\nsemaphore: gpu\ncapacity: 2\ncreated: 1000000'
slot_record=$'schema: git-locks-slot/1\nsemaphore: gpu\njob: held\nholder: alice\nclaimed: 1000000\nexpires: 1014400\nacquisition: original'
bad_oid="$(printf 'not a record\n' | fixture_git --git-dir="${store}" hash-object -w --stdin)"
fixture_git --git-dir="${store}" update-ref refs/locks/jobs/held "${bad_oid}"
fixture_git --git-dir="${store}" update-ref "refs/locks/paths/${path_oid}" "${bad_oid}"
before="$(fixture_git --git-dir="${store}" for-each-ref --format='%(refname) %(objectname)')"
commands=(check list show ttl claim batch release extend sweep with sem)
for verb in "${commands[@]}"; do
  case "${verb}" in
    check) args=(check x.md) ;;
    list | sweep) args=("${verb}") ;;
    show | ttl | release) args=("${verb}" --job held) ;;
    claim) args=(claim --job taker --holder bob x.md) ;;
    batch) args=(batch) ;;
    extend) args=(extend --job held --ttl 10) ;;
    with) args=(with --job taker --holder bob x.md -- touch "${R}/ran") ;;
    sem) args=(sem create gpu --capacity 1) ;;
    *) exit 2 ;;
  esac
  out="$(printf 'job: taker\nholder: bob\npaths:\nx.md\n' | git-locks "${args[@]}" 2>"${ERR_PRE}")"
  check "${verb} rejects malformed authority with exit 2" "$?" 2
  check "${verb} emits no success or path output" "${out}" ''
  err="$(cat "${ERR_PRE}")"
  jfields "${verb} reports store-read" "${err}" 'event="error"' 'reason="store-read"'
  valid "${verb} malformed-record error" "${err}"
  after="$(fixture_git --git-dir="${store}" for-each-ref --format='%(refname) %(objectname)')"
  check "${verb} leaves authoritative refs unchanged" "${after}" "${before}"
done
ran=''
if [[ -e "${R}/ran" ]]; then ran=yes; fi
check 'with does not execute after corrupt admission' "${ran}" ''
out="$(git-locks doctor 2>&1)"
check 'doctor still diagnoses an undecodable lock' "$?" 1
contains 'doctor preserves record-decodes finding' "${out}" '"check":"record-decodes"'

# An unreadable legacy store still needs migration, before any recovery backup.
legacy_recovery_store="${R}/legacy-recovery.git"
git init -q --bare "${legacy_recovery_store}"
legacy_recovery_oid="$(printf 'opaque legacy token\000\n' | git --git-dir="${legacy_recovery_store}" hash-object -w --stdin)"
git --git-dir="${legacy_recovery_store}" update-ref refs/locks/dirs/invalid+legacy "${legacy_recovery_oid}"
out="$(GIT_LOCKS_STORE="${legacy_recovery_store}" git-locks recover --offline --backup "${R}/legacy-backup" 2>&1)"
check 'recover refuses unreadable legacy authority with exit 2' "$?" 2
jfields 'recover directs unreadable legacy authority to migration' "${out}" 'reason="store-read"' \
  'detail="legacy per-ref state: stop all writers, then run git locks migrate --offline"'

# A fixed adversarial corpus checks missing, duplicate, unsafe arithmetic, and
# role-confused fields. Case order is deterministic, seed 33, no random sleeps.
corruptions=('' '-1' '1+1' '08x' '9223372036854775808' '18446744073709551616' 'a[0]' '1.5')
case_count=0
fuzz_state=33
for role in lock meta slot; do
  case "${role}" in
    lock)
      template="${lock_record}"
      numeric=(claimed expires family)
      required=(schema job holder claimed expires acquisition)
      target=refs/locks/jobs/held
      ;;
    meta)
      template="${meta_record}"
      numeric=(capacity created)
      required=(schema semaphore capacity created)
      target=refs/locks/sem/gpu/meta
      ;;
    slot)
      template="${slot_record}"
      numeric=(claimed expires)
      required=(schema semaphore job holder claimed expires acquisition)
      target=refs/locks/sem/gpu/slots/held
      ;;
    *) exit 2 ;;
  esac
  good_oid="$(printf '%s\n' "${lock_record}" | fixture_git --git-dir="${store}" hash-object -w --stdin)"
  fixture_git --git-dir="${store}" update-ref refs/locks/jobs/held "${good_oid}"
  fixture_git --git-dir="${store}" update-ref "refs/locks/paths/${path_oid}" "${good_oid}"
  cases=('not a record' "${template/schema: /schema: wrong-}")
  if [[ "${role}" == lock ]]; then
    cases+=("${template/$'paths:\nx.md'/paths:}" "${template/x.md//absolute}" "${template/x.md/../escape}")
  fi
  for key in "${required[@]}"; do
    value="${template#*"${key}: "}"
    value="${value%%$'\n'*}"
    cases+=("${template/"${key}: ${value}"/"${key}: "}")
    cases+=("${template/"${key}: ${value}"/}")
    cases+=("${key}: other"$'\n'"${template}")
  done
  for key in "${numeric[@]}"; do
    value="${template#*"${key}: "}"
    value="${value%%$'\n'*}"
    for corrupt in "${corruptions[@]}"; do
      cases+=("${template/"${key}: ${value}"/"${key}: ${corrupt}"}")
    done
  done
  # Seeded mutations produce digit-prefixed junk, which must never reach
  # shell arithmetic. The expected outcome is independent of parsed values.
  for ((sample = 0; sample < 12; sample++)); do
    fuzz_state=$(((fuzz_state * 1103515245 + 12345) % 2147483648))
    key="${numeric[$((fuzz_state % ${#numeric[@]}))]}"
    value="${template#*"${key}: "}"
    value="${value%%$'\n'*}"
    cases+=("${template/"${key}: ${value}"/"${key}: ${fuzz_state}x"}")
  done
  for record in "${cases[@]}"; do
    bad_oid="$(printf '%s\n' "${record}" | fixture_git --git-dir="${store}" hash-object -w --stdin)"
    fixture_git --git-dir="${store}" update-ref "${target}" "${bad_oid}"
    out="$(git-locks check x.md 2>"${ERR_PRE}")"
    rc=$?
    err="$(cat "${ERR_PRE}")"
    case_count=$((case_count + 1))
    diagnostic="$(git-locks doctor 2>"${ERR_PRE}")"
    doctor_rc=$?
    if [[ "${role}" == lock ]]; then finding_kind='record-decodes'; else finding_kind='sem-record'; fi
    contains "doctor identifies corrupt ${role} case ${case_count}" "${diagnostic}" "\"check\":\"${finding_kind}\""
    doctor_err="$(cat "${ERR_PRE}")"
    check "doctor diagnoses ${role} case ${case_count} safely" "${doctor_rc}:${doctor_err}" '1:'
    error_kind=''
    if [[ "${err}" == *'"reason":"store-read"'* ]]; then error_kind='store-read'; fi
    check "corrupt ${role} case ${case_count} fails closed" "${rc}:${out}:${error_kind}" '2::store-read'
  done
  fixture_git --git-dir="${store}" update-ref -d "${target}"
done
printf '  info record corruption corpus: %s cases, fixed seed 33\n' "${case_count}"
# Legacy decimal spellings stay readable and serialize as decimal JSON.
legacy="${lock_record/claimed: 1000000/claimed: 01000000}"
legacy="${legacy/expires: 1014400/expires: 01014400}"
legacy="${legacy/family: 0/family: 000}"
good_oid="$(printf '%s\n' "${legacy}" | fixture_git --git-dir="${store}" hash-object -w --stdin)"
fixture_git --git-dir="${store}" update-ref refs/locks/jobs/held "${good_oid}"
fixture_git --git-dir="${store}" update-ref "refs/locks/paths/${path_oid}" "${good_oid}"
out="$(git-locks show --job held 2>&1)"
check 'legacy leading-zero timestamps remain readable' "$?" 0
jfields 'legacy timestamps emit decimal JSON numbers' "${out}" 'claimed=1000000' 'expires=1014400' 'remaining=14400'
valid 'legacy timestamp output' "${out}"
fixture_git --git-dir="${store}" update-ref refs/locks/sem/gpu/gen "${bad_oid}"
for capacity in 02 9223372036854775807; do
  legacy="${meta_record/capacity: 2/capacity: ${capacity}}"
  good_oid="$(printf '%s\n' "${legacy}" | fixture_git --git-dir="${store}" hash-object -w --stdin)"
  fixture_git --git-dir="${store}" update-ref refs/locks/sem/gpu/meta "${good_oid}"
  out="$(git-locks sem show gpu 2>&1)"
  check "stored capacity ${capacity} remains readable" "$?" 0
  valid "stored capacity ${capacity} output" "${out}"
done
fixture_git --git-dir="${store}" update-ref -d refs/locks/sem/gpu/meta
fixture_git --git-dir="${store}" update-ref -d refs/locks/sem/gpu/gen

# A valid maximum generation can be read, but advancing it must fail before
# the child or a wrapped negative generation reaches any authoritative ref.
record="${lock_record/family: 0/family: 9223372036854775807}"
good_oid="$(printf '%s\n' "${record}" | fixture_git --git-dir="${store}" hash-object -w --stdin)"
fixture_git --git-dir="${store}" update-ref refs/locks/jobs/held "${good_oid}"
fixture_git --git-dir="${store}" update-ref "refs/locks/paths/${path_oid}" "${good_oid}"
before="$(fixture_git --git-dir="${store}" for-each-ref --format='%(refname) %(objectname)')"
out="$(git-locks claim --job child --holder alice --parent held child.md 2>"${ERR_PRE}")"
check 'child admission refuses an exhausted family generation' "$?" 2
check 'exhausted family admission prints no success' "${out}" ''
err="$(cat "${ERR_PRE}")"
jfields 'exhausted family admission is a store-read error' "${err}" 'event="error"' 'reason="store-read"'
after="$(fixture_git --git-dir="${store}" for-each-ref --format='%(refname) %(objectname)')"
check 'exhausted family admission preserves all refs' "${after}" "${before}"

# Directory and semaphore generations can contain arbitrary text, even when
# all locks have gone. They must not be treated as active lock records.
fixture_git --git-dir="${store}" update-ref -d refs/locks/jobs/held
fixture_git --git-dir="${store}" update-ref -d "refs/locks/paths/${path_oid}"
fixture_git --git-dir="${store}" update-ref refs/locks/dirs/opaque "${bad_oid}"
fixture_git --git-dir="${store}" update-ref refs/locks/sem/gpu/gen "${bad_oid}"
good_oid="$(printf '%s\n' "${meta_record}" | fixture_git --git-dir="${store}" hash-object -w --stdin)"
fixture_git --git-dir="${store}" update-ref refs/locks/sem/gpu/meta "${good_oid}"
out="$(git-locks check x.md 2>&1)"
check 'opaque generation records do not block a free path' "$?" 0
jfields 'free path stays free beside opaque tokens' "${out}" 'state="free"'

# A blank line among a record's paths is an empty stored path, and the
# diagnosis says so rather than calling it some other malformed path.
record="${lock_record/$'paths:\nx.md'/$'paths:\nx.md\n\ny.md'}"
bad_oid="$(printf '%s\n' "${record}" | fixture_git --git-dir="${store}" hash-object -w --stdin)"
fixture_git --git-dir="${store}" update-ref refs/locks/jobs/held "${bad_oid}"
out="$(git-locks check x.md 2>&1)"
check 'an empty stored path fails closed' "$?" 2
contains 'an empty stored path is named as empty' "${out}" 'empty stored path'
fixture_git --git-dir="${store}" update-ref -d refs/locks/jobs/held
unset GIT_LOCKS_STORE

# ---------------------------------------------------------------- a slot for a job named meta is a slot, not metadata
# Job and semaphore names share one grammar, so `meta` is a valid job id and
# refs/locks/sem/<name>/slots/meta is a slot ref. Matching sem/*/meta with a
# glob that crosses / reads it as the semaphore's metadata instead.
R="$(mkrepo)"
cd "${R}" || exit 2
export GIT_LOCKS_STORE="${R}/meta-slot.git"
git-locks sem create gpu --capacity 2 >/dev/null
out="$(git-locks sem acquire gpu --job meta --holder alice 2>&1)"
check 'a job named meta takes a slot' "$?" 0
out="$(git-locks check x.md 2>&1)"
check 'a slot for job meta does not read as semaphore metadata' "$?" 0
jfields 'the path stays free beside a slot for job meta' "${out}" 'state="free"'
out="$(git-locks sem list 2>&1)"
check 'sem list succeeds beside a slot for job meta' "$?" 0
lines n "${out}"
check 'sem list names one semaphore, not its slots directory' "${n}" 1
jfields 'sem list reports the real semaphore with its slot' "${out}" 'semaphore="gpu"' 'capacity=2' 'live=1'
valid 'sem list beside a slot for job meta' "${out}"
out="$(git-locks doctor 2>&1)"
check 'doctor finds a slot for job meta healthy' "$?" 0
fan_out="${GIT_LOCKS_STORE}/objects/ab"
mkdir -p "${fan_out}"
chmod a-w "${fan_out}"
out="$(git-locks doctor 2>&1)"
rc=$?
chmod u+w "${fan_out}"
check 'Doctor keeps read-only fan-out separate from structural health' "${rc}" 0
# Root can write despite the mode bits, so skip the inferred permission assertion for root.
if ((EUID != 0)); then
  contains 'Doctor names the unwritable object fan-out directory' "${out}" '"check":"access","subject":"objects/ab"'
fi
unset GIT_LOCKS_STORE

# Inherited hook state must not redirect the explicit reservation store.
R="$(mkrepo)"
cd "${R}" || exit 2
export GIT_LOCKS_STORE="${R}/isolated-store.git"
git init -q --bare "${R}/foreign.git"
out="$(GIT_COMMON_DIR="${R}/foreign.git" git-locks claim --job isolated --holder alice isolated.md 2>&1)"
check 'claim ignores an inherited common directory for its explicit store' "$?" 0
out="$(git-locks show --job isolated 2>&1)"
check 'the intended store independently owns the claim' "$?" 0
jfields 'the intended store preserves the original owner' "${out}" 'holder="alice"'
got="$(git --git-dir="${R}/foreign.git" for-each-ref --format='%(refname)')"
check 'the inherited common directory acquires no reservation refs' "${got}" ''
unset GIT_LOCKS_STORE

# An intact job record is not sufficient when its path index has disappeared.
R="$(mkrepo)"
cd "${R}" || exit 2
export GIT_LOCKS_STORE="${R}/integrity-store.git"
git-locks claim --job held --holder alice held.md >/dev/null
path_oid="$(printf held.md | git hash-object --stdin)"
fixture_git --git-dir="${GIT_LOCKS_STORE}" update-ref -d "refs/locks/paths/${path_oid}"
out="$(git-locks check held.md 2>&1)"
check 'a missing path index fails closed instead of reporting free' "$?" 2
jfields 'a missing path index is a store-read error' "${out}" 'event="error"' 'reason="store-read"'
unset GIT_LOCKS_STORE

# Dangling symbolic roots are omitted by Git's ordinary ref enumeration.
R="$(mkrepo)"
cd "${R}" || exit 2
export GIT_LOCKS_STORE="${R}/dangling-store.git"
git init -q --bare "${GIT_LOCKS_STORE}"
git --git-dir="${GIT_LOCKS_STORE}" symbolic-ref refs/locks/state refs/private/missing
out="$(git-locks check x.md 2>&1)"
check 'a dangling symbolic root never means an empty store' "$?" 2
jfields 'a dangling root is a structured read error' "${out}" 'event="error"' 'reason="store-read"'
out="$(git-locks claim --job redirected --holder alice x.md 2>&1)"
check 'claim refuses a dangling symbolic root' "$?" 2
got="$(git --git-dir="${GIT_LOCKS_STORE}" for-each-ref --format='%(refname)' refs/private/)"
check 'claim does not publish through the dangling target' "${got}" ''
unset GIT_LOCKS_STORE

# Offline migration must reject legacy names that cannot be read in a state tree.
R="$(mkrepo)"
export GIT_LOCKS_STORE="${R}/legacy.git"
git init -q --bare "${GIT_LOCKS_STORE}"
oid="$(printf 'historical directory token\n' | git --git-dir="${GIT_LOCKS_STORE}" hash-object -w --stdin)"
git --git-dir="${GIT_LOCKS_STORE}" update-ref refs/locks/dirs/a+b "${oid}"
git --git-dir="${GIT_LOCKS_STORE}" update-ref refs/locks/dirs/valid "${oid}"
before="$(git --git-dir="${GIT_LOCKS_STORE}" for-each-ref --format='%(refname) %(objectname)')"
objects_before="$(git --git-dir="${GIT_LOCKS_STORE}" count-objects -v)"
out="$(git-locks migrate --offline 2>"${R}/migration.err")"
check 'offline migration refuses an invalid legacy entry name' "$?" 2
check 'refused offline migration prints no success' "${out}" ''
err="$(cat "${R}/migration.err")"
jfields 'invalid legacy entry name is a store-read error' "${err}" 'event="error"' 'reason="store-read"'
after="$(git --git-dir="${GIT_LOCKS_STORE}" for-each-ref --format='%(refname) %(objectname)')"
check 'refused offline migration preserves all refs' "${after}" "${before}"
objects_after="$(git --git-dir="${GIT_LOCKS_STORE}" count-objects -v)"
check 'refused offline migration writes no Git objects' "${objects_after}" "${objects_before}"
unset GIT_LOCKS_STORE

printf '\n%d passed, %d failed\n' "${PASS}" "${FAIL}"
if ((FAIL > 0)); then
  printf 'failed: %s\n' "${FAILED[@]}"
  exit 1
fi
