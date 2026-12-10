#!/usr/bin/env bash
run_cli_suite_claims() {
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
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  # shellcheck source=test/cli-harness.sh
  source "$(dirname "${BASH_SOURCE[0]}")/cli-harness.sh" || exit 1
  run_cli_suite_claims
  finish_cli_suite
fi
