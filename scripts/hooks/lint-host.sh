#!/usr/bin/env bash
# Host lint for the git hooks: shellcheck with every optional check, and shfmt, over the SCRIPTS
# list in the checkout's own Makefile. No Docker; the Docker lint and tests run in CI.
set -euo pipefail
unset SHELLCHECK_OPTS
# shellcheck source=scripts/hooks/lint-versions.sh
source "$(dirname "${BASH_SOURCE[0]}")/lint-versions.sh"
sc_version=$(shellcheck --version | sed -n 's/^version: //p')
fmt_version=$(shfmt --version)
if [[ ${sc_version} != "${required_shellcheck}" || ${fmt_version#v} != "${required_shfmt}" ]]; then
  printf 'lint-host: require ShellCheck %s and shfmt %s, found ShellCheck %s and shfmt %s\n' "${required_shellcheck}" "${required_shfmt}" "${sc_version:-unknown}" "${fmt_version:-unknown}" >&2
  exit 1
fi
list=$(sed -n 's/^SCRIPTS := //p' Makefile)
read -r -a scripts <<<"${list}"
((${#scripts[@]})) || {
  echo 'lint-host: no SCRIPTS list in Makefile' >&2
  exit 1
}
shellcheck --norc -S style -o all "${scripts[@]}"
shfmt -d -i 2 -ci -bn "${scripts[@]}"
