SHELL := /usr/bin/env bash
# lib/*.sh are fragments of one script and only lint as the whole they build into (bin/git-locks).
SCRIPTS := bin/git-locks test/test.sh test/family-replacement.sh test/literal-paths.sh test/unicode-locale.sh test/unicode-locale-calibration.sh test/observation/git-shim.sh test/directory-token-churn.sh test/unicode-missing-locale.sh examples/cooperating-workers/demo.sh examples/cooperating-workers/worker.sh scripts/hooks/pre-commit scripts/hooks/pre-push scripts/hooks/lint-host.sh scripts/build.sh scripts/benchmark-directory-tokens.sh scripts/require-docker.sh scripts/docker-entry.sh
PREFIX ?= $(HOME)/.local
# The Rust crate builds and tests only in the shared flyingrobots guarded runner (docs/development.md).
DEVRUN ?= $(HOME)/git/devcontainers/bin/devrun
RUST_COMMIT ?= HEAD

.PHONY: build lint lint-host lint-container test test-container test-docker rust-test rust-dev rust-container study-observation test-observation-calibration install uninstall

build: # assemble bin/git-locks from lib/*.sh and schema/git-locks.schema.json; commit the result with the lib change
	bash scripts/build.sh

lint:
	python3 scripts/docker-run.py make lint-container

lint-host: # host shellcheck and shfmt without Docker, as the git hooks run them; CI lint-container is authoritative
	bash scripts/hooks/lint-host.sh

lint-container:
	node scripts/require-docker.mjs
	shellcheck -S style -o all $(SCRIPTS)
	shfmt -d -i 2 -ci -bn $(SCRIPTS)
	python3 test/test-shards.py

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
	bash test/test.sh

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
	python3 test/build-help.py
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
	python3 test/store-environment.py
	python3 test/input-contract.py
	python3 test/store-integrity.py
	python3 test/release-guards.py
	python3 test/capacity.py
	bash test/literal-paths.sh
	bash test/directory-token-churn.sh
	python3 test/observation/study.py --output /work/artifacts/observation-$$(date +%s)-$$$$

rust-test: # the crate's gates at a pinned commit (merge-gate evidence), in the guarded runner
	$(DEVRUN) locks . --commit $(RUST_COMMIT) --fetch -- make rust-container

rust-dev: # the same gates on uncommitted work (unpinned), in the guarded runner
	$(DEVRUN) locks . --worktree -- make rust-container

rust-container: # inside the guarded runner or the CI rust image only; build output goes to CARGO_TARGET_DIR
	cargo fmt --all --check
	cargo clippy --locked --workspace --all-targets -- -D warnings
	cargo test --locked --workspace

# The study deliberately returns 1 if it exposes a production invariant hole.
# Choose a fresh output directory; retained receipts are never overwritten.
OBSERVATION_OUT ?= /work/artifacts/git-locks-observation

study-observation:
	python3 scripts/docker-run.py python3 test/observation/study.py --output "$(OBSERVATION_OUT)"

test-observation-calibration:
	python3 scripts/docker-run.py python3 test/observation/study.py --calibrate-only --output "$(OBSERVATION_OUT)-calibration"

install:
	mkdir -p $(PREFIX)/bin
	rm -f $(PREFIX)/bin/git-locks
	install -m 0755 bin/git-locks $(PREFIX)/bin/git-locks

uninstall:
	rm -f $(PREFIX)/bin/git-locks
