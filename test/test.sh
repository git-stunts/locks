#!/usr/bin/env bash
# Bare parity entry runs the same cases as the four sharded CLI suites.
# shellcheck source=test/cli-harness.sh
source "$(dirname "${BASH_SOURCE[0]}")/cli-harness.sh" || exit 1

# shellcheck source=test/cli-suite-smoke.sh
source "${HERE}/cli-suite-smoke.sh"
# shellcheck source=test/cli-suite-claims.sh
source "${HERE}/cli-suite-claims.sh"
# shellcheck source=test/cli-suite-concurrency.sh
source "${HERE}/cli-suite-concurrency.sh"
# shellcheck source=test/cli-suite-integrity.sh
source "${HERE}/cli-suite-integrity.sh"

run_cli_suite_smoke
run_cli_suite_claims
run_cli_suite_concurrency
run_cli_suite_integrity
finish_cli_suite
