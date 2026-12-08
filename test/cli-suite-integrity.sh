#!/usr/bin/env bash
run_cli_suite_integrity() {
  OUT_SWEEP="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"
  OUT_PRE="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"
  ERR_PRE="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"
  OUT_LEAF3="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"
  ERR_LEAF3="$(mktemp "${TMPDIR:-/tmp}/git-locks-out.XXXXXX")"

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
  BROKEN="$(broken_read_shim)" || exit 2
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
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  # shellcheck source=test/cli-harness.sh
  source "$(dirname "${BASH_SOURCE[0]}")/cli-harness.sh" || exit 1
  run_cli_suite_integrity
  finish_cli_suite
fi
