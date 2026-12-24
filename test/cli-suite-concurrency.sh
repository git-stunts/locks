#!/usr/bin/env bash
run_cli_suite_concurrency() {
  OUT_WAITER="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"
  OUT_WAITER2="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"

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
  ln -s loop-b loop-a
  ln -s loop-a loop-b
  err="$(git-locks with --job launch-loop --holder hw b.md -- ./loop-a 2>&1 >/dev/null)"
  check "with exits 126 when the command is a symlink loop" "$?" "126"
  contains "with reports the symlink loop as a launcher diagnostic" "${err}" 'git-locks: ./loop-a: Too many levels of symbolic links'
  git-locks check b.md >/dev/null 2>&1
  check "with releases when the launcher cannot run the command" "$?" "0"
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
  BROKEN="$(broken_read_shim)" || exit 2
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
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  # shellcheck source=test/cli-harness.sh
  source "$(dirname "${BASH_SOURCE[0]}")/cli-harness.sh" || exit 1
  run_cli_suite_concurrency
  finish_cli_suite
fi
