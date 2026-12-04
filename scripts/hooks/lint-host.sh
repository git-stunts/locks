#!/usr/bin/env bash
# Host lint for the git hooks: shellcheck with every optional check, and shfmt, over the SCRIPTS
# list in the checkout's own Makefile. No Docker; the Docker lint and tests run in CI.
set -euo pipefail
list=$(sed -n 's/^SCRIPTS := //p' Makefile)
read -r -a scripts <<<"${list}"
((${#scripts[@]})) || {
  echo 'lint-host: no SCRIPTS list in Makefile' >&2
  exit 1
}
shellcheck -S style -o all "${scripts[@]}"
shfmt -d -i 2 -ci -bn "${scripts[@]}"
