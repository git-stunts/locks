SHELL := /usr/bin/env bash
# lib/*.sh are fragments of one script and only lint as the whole they build into (bin/git-locks).
SCRIPTS := scripts/doctor-dev.sh test/doctor-dev.sh bin/git-locks test/candidate.sh test/test.sh test/cli-harness.sh test/cli-suite-smoke.sh test/cli-suite-claims.sh test/cli-suite-concurrency.sh test/cli-suite-integrity.sh test/family-replacement.sh test/literal-paths.sh test/unicode-locale.sh test/unicode-locale-calibration.sh test/observation/git-shim.sh test/directory-token-churn.sh test/unicode-missing-locale.sh examples/cooperating-workers/demo.sh examples/cooperating-workers/worker.sh scripts/hooks/pre-commit scripts/hooks/pre-push scripts/hooks/lint-host.sh scripts/build.sh scripts/benchmark-directory-tokens.sh scripts/require-docker.sh scripts/docker-entry.sh scripts/release-intent.sh
PREFIX ?= $(HOME)/.local
# The Rust crate builds and tests only in the shared flyingrobots guarded runner (docs/development.md).
DEVRUN ?= $(HOME)/git/devcontainers/bin/devrun
RUST_COMMIT ?= HEAD
PARITY_IMPL ?= both
PARITY_SCHEDULES ?= 0
# Each hosted matrix cell has an isolated checkout and a fixed artifact layout.
PARITY_RUN_DIR = $(if $(filter 1,$(PARITY_FIXED_OUTPUT)),,/run-$(shell python3 -c 'from uuid import uuid4; print(uuid4().hex)'))

.PHONY: doctor-dev build lint lint-host lint-container lint-python lint-test-clocks test test-container test-docker check-fast check-fast-container push-verified rust-test rust-dev rust-container parity-linux parity-linux-floor study-observation test-observation-calibration install uninstall

build: # assemble bin/git-locks from lib/*.sh and schema/git-locks.schema.json; commit the result with the lib change
	bash scripts/build.sh

doctor-dev: SHELL := /bin/sh
doctor-dev: export PREFIX := $(PREFIX)
doctor-dev:
	@if command -v bash >/dev/null 2>&1; then exec bash scripts/doctor-dev.sh; fi; \
	if [ -x /bin/bash ]; then exec /bin/bash scripts/doctor-dev.sh; fi; \
	printf "%-13s %-42s %-15s %s\n" bash missing 4.4 fail; exit 1

lint:
	python3 scripts/docker-run.py make lint-container

lint-host: # host shellcheck and shfmt without Docker, as the git hooks run them; CI lint-container is authoritative
	bash scripts/hooks/lint-host.sh

lint-container: lint-python
	$(MAKE) lint-test-clocks
	node scripts/require-docker.mjs
	shellcheck -S style -o all $(SCRIPTS)
	shfmt -d -i 2 -ci -bn $(SCRIPTS)
	python3 test/test-shards.py

# ruff check over every tracked Python file outside scripts/vendor/ (ruff.toml), in the guarded worker only. The
# toolchain image pins ruff by version and per-architecture SHA-256; without it the target fails naming ruff.
lint-python:
	node scripts/require-docker.mjs
	@command -v ruff >/dev/null || { echo 'lint-python: ruff is not on PATH; the guarded toolchain image (scripts/docker/Dockerfile) pins it. The Python lint never skips and never runs on the host.' >&2; exit 1; }
	ruff check

lint-test-clocks:
	python3 scripts/test-clock-lint-test.py
	python3 scripts/lint-test-clocks.py

test test-docker:
	python3 scripts/docker-run.py make test-container

# CI runs each shard as its own job, and the required lint-and-test check passes only when the Docker lint and
# every shard pass. The shards are balanced by suite durations measured in CI (seconds, in the comments); test.sh
# alone sets the floor. test-container runs every shard in order, so make test still runs every suite. To
# rebalance, move recipe lines between shards (docs/testing.md#ci-shards); test/test-shards.py, run by
# lint-container, fails when a suite is in no shard or in more than one, or when ci.yml does not run every shard.
TEST_SHARDS := test-shard-1 test-shard-2 test-shard-3 test-shard-4
.PHONY: $(TEST_SHARDS)

test-container: $(TEST_SHARDS)

test-shard-1: # about 188 s
	node scripts/require-docker.mjs
	python3 test/docker-boundary.py
	python3 test/docker-resources.py
	python3 test/docker-slots.py
	python3 test/acquisition-identity.py
	bash test/cli-suite-smoke.sh
	bash test/cli-suite-claims.sh
	bash test/cli-suite-concurrency.sh
	bash test/cli-suite-integrity.sh

test-shard-2: # about 188 s
	node scripts/require-docker.mjs
	python3 test/state-coherence.py
	python3 test/root-refs.py
	python3 test/test-hooks.py
	python3 test/store-hooks.py
	python3 test/store-selection.py
	python3 test/store-home.py
	python3 test/planning-graph.py
	python3 test/doctor-findings.py
	python3 test/doctor-operational.py
	python3 test/renewal.py
	python3 test/sem-acquire-guards.py
	python3 test/output-contract.py
	python3 test/evidence-verifier.py

test-shard-3: # about 188 s
	node scripts/require-docker.mjs
	python3 test/test-clock.py
	python3 test/nul-streams.py
	python3 test/help-synopses.py
	python3 test/output-doc-tables.py
	python3 test/build-help.py
	bash test/doctor-dev.sh
	python3 test/install.py
	python3 test/git-floor-docs.py
	python3 scripts/roadmap.py --check
	python3 test/store-recovery.py
	python3 test/store-maintenance.py
	python3 test/sem-verb-options.py
	python3 test/wrapper-lifecycle.py
	bash test/unicode-locale.sh
	bash test/unicode-locale-calibration.sh
	python3 test/root-cas-calibration.py

test-shard-4: # about 190 s
	node scripts/require-docker.mjs
	python3 test/utf8-json.py
	python3 test/time-arithmetic.py
	python3 test/store-failures.py
	python3 test/store-bootstrap.py
	python3 test/frozen-name-grammar.py
	python3 test/store-environment.py
	python3 test/input-contract.py
	python3 test/store-integrity.py
	python3 test/release-guards.py
	python3 test/release-verify.py
	python3 test/release-intent.py
	python3 test/workflow-pins.py
	python3 test/parity-results.py
	python3 test/capacity.py
	bash test/literal-paths.sh
	bash test/directory-token-churn.sh
	python3 test/observation/receipt-controls.py
	python3 test/observation/study.py --output /work/artifacts/observation-$$(date +%s)-$$$$

# Two tiers (docs/testing.md#test-tiers). The complete tier is test-container, every shard above: CI runs it as the
# required lint-and-test check, and it is the only merge gate. The fast tier is FAST_TIER, suites of the complete tier
# chosen to finish within 120 seconds on the reference runner; make check-fast runs it, printing a duration for each
# suite it runs and a SKIP line for each complete-tier suite it omits. No CI job and no git hook runs the fast tier.
# The CLI smoke suite runs the quick usage refusals and build checks. The other CLI suites stay complete-tier only.
# test/test-shards.py fails when a FAST_TIER suite is not in the complete tier, or the fast tier is wired to CI or a hook.
FAST_TIER := test/doctor-dev.sh test/cli-suite-smoke.sh test/docker-boundary.py test/docker-resources.py test/docker-slots.py test/acquisition-identity.py test/state-coherence.py test/root-refs.py test/test-hooks.py test/store-hooks.py test/store-selection.py test/store-home.py test/planning-graph.py test/doctor-findings.py test/doctor-operational.py test/renewal.py test/sem-acquire-guards.py test/evidence-verifier.py test/nul-streams.py test/help-synopses.py test/build-help.py test/git-floor-docs.py test/sem-verb-options.py test/unicode-locale.sh test/unicode-locale-calibration.sh test/root-cas-calibration.py test/store-failures.py test/store-bootstrap.py test/store-environment.py test/release-guards.py

check-fast: # on the host: check-fast-container in the guarded worker, with a receipt for a clean commit
	python3 scripts/check-fast.py

push-verified: # the fast tier for the clean checked-out commit (or its receipt), then git push $(PUSH_ARGS)
	python3 scripts/check-fast.py --require-commit
	git push $(PUSH_ARGS)

check-fast-container:
	node scripts/require-docker.mjs
	python3 scripts/test-tier.py $(FAST_TIER)

rust-test: # the crate's gates at a pinned commit (merge-gate evidence), in the guarded runner
	$(DEVRUN) locks . --commit $(RUST_COMMIT) --fetch -- make rust-container

rust-dev: # the same gates on uncommitted work (unpinned), in the guarded runner
	$(DEVRUN) locks . --worktree -- make rust-container

rust-container: # inside the guarded runner or the CI rust image only; build output goes to CARGO_TARGET_DIR
	cargo fmt --all --check
	cargo clippy --locked --workspace --all-targets -- -D warnings
	cargo test --locked --workspace
	python3 test/publication-guard-artifact.py

parity-linux: # the shared contract suites on the worker's Git
	git diff --quiet HEAD --
	python3 scripts/docker-run.py python3 scripts/linux-parity.py --revision "$$(git rev-parse --verify HEAD^{commit})" --git-profile worker --output "/work/artifacts/parity-worker$(PARITY_RUN_DIR)" --implementation "$(PARITY_IMPL)" $(if $(filter 1,$(PARITY_SCHEDULES)),--schedules)

parity-linux-floor: # the same suites on the pinned upstream Git floor
	git diff --quiet HEAD --
	python3 scripts/docker-run.py python3 scripts/git-compatibility.py parity --release 2.39.0 --output "/work/artifacts/parity-floor$(PARITY_RUN_DIR)" --revision "$$(git rev-parse --verify HEAD^{commit})" --implementation "$(PARITY_IMPL)" $(if $(filter 1,$(PARITY_SCHEDULES)),--schedules)

# The study deliberately returns 1 if it exposes a production invariant hole.
# Choose a fresh output directory; retained receipts are never overwritten.
OBSERVATION_OUT ?= /work/artifacts/git-locks-observation

study-observation:
	python3 scripts/docker-run.py python3 test/observation/study.py --output "$(OBSERVATION_OUT)"

test-observation-calibration:
	python3 scripts/docker-run.py python3 test/observation/study.py --calibrate-only --output "$(OBSERVATION_OUT)-calibration"

install uninstall: export PREFIX := $(PREFIX)
install:
	@set -e; \
	bindir="$$PREFIX/bin"; \
	mkdir -p -- "$$bindir"; \
	stage=$$(mktemp -d "$$bindir/.git-locks.XXXXXX"); \
	trap 'rm -rf -- "$$stage"' EXIT; \
	install -m 0755 bin/git-locks "$$stage/git-locks"; \
	mv -f -- "$$stage/git-locks" "$$bindir/"

uninstall:
	rm -f "$$PREFIX/bin/git-locks"
