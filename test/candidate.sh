# shellcheck shell=bash
# shellcheck source=scripts/require-docker.sh
source "${BASH_SOURCE[0]%/*}/../scripts/require-docker.sh" || exit 1

select_test_cli() { # default executable -> LOCKS_TEST_CLI
  LOCKS_TEST_CLI="${LOCKS_TEST_CANDIDATE:-$1}"
  [[ "${LOCKS_TEST_CLI}" == /* ]] || LOCKS_TEST_CLI="${PWD}/${LOCKS_TEST_CLI}"
  if [[ ! -f "${LOCKS_TEST_CLI}" || ! -x "${LOCKS_TEST_CLI}" ]]; then
    printf 'test candidate is not an executable file: %s\n' "${LOCKS_TEST_CLI}" >&2
    return 1
  fi
}
