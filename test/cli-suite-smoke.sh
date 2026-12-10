#!/usr/bin/env bash
run_cli_suite_smoke() {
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

  # ---------------------------------------------------------------- #11: bin/git-locks is built from lib/, byte for byte

  BUILT="$(mktemp "${TMPDIR:-/tmp}/git-locks-built.XXXXXX")"
  (cd "${HERE}/.." && bash scripts/build.sh "${BUILT}") >/dev/null 2>&1
  check "scripts/build.sh assembles the script from lib/ and the schema" "$?" "0"
  cmp -s "${BUILT}" "${HERE}/../bin/git-locks"
  check "the committed bin/git-locks is exactly what lib/ builds (run make build after editing lib/)" "$?" "0"
  libs=("${HERE}/../lib/"*.sh)
  check "lib/ has more than one module" "$((${#libs[@]} > 1))" "1"
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  # shellcheck source=test/cli-harness.sh
  source "$(dirname "${BASH_SOURCE[0]}")/cli-harness.sh" || exit 1
  run_cli_suite_smoke
  finish_cli_suite
fi
