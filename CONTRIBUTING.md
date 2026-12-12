# Contributing

- Tests are the spec. Write the failing case in `test/test.sh` first, show it red, then change the module under `lib/` and run `make build`; `bin/git-locks` is the build product and is committed beside the `lib/` change (the suite refuses a stale one).
- `make lint` must pass with zero output: shellcheck with every optional check enabled, and shfmt with the repository's settings (`-i 2 -ci -bn`). Do not add a `# shellcheck disable` without a comment saying why.
- `make lint` also runs `ruff check` (target `lint-python`) over every tracked Python file outside `scripts/vendor/`, in the guarded worker only, with ruff's default rules as `ruff.toml` configures them. The toolchain image pins ruff by version and per-architecture SHA-256 in `scripts/docker/Dockerfile`, and `ruff.toml` requires the same version; change both together. Without ruff the target fails naming it; it never skips and never runs on the host. Each explicit rule ignore or path exclusion in `ruff.toml` carries a comment such as `# F401: Imports register fixtures` or `# scripts/vendor: Third-party source`. If two settings use the same subject, qualify each reason with its setting, such as `# [exclude] F401: Generated fixture directory` and `# [lint.ignore] F401: Imports register fixtures`. A per-file reason names the pattern and rule together, for example `# test/*.py E402: Guard runs before test imports`. A replacement rule selection (`lint.select` or legacy `select`), file selection (`include`), or inherited configuration (`extend`) names that key in its reason comment. An inline `# noqa: <code>` carries its reason after a ` - `.
- Tests use `GIT_LOCKS_NOW` or `GIT_LOCKS_CLOCK` and synchronize on readiness or process exit. Leave wall-clock reads, sleeps, and per-process time bounds out of test sources, including comments and embedded programs. `make lint` and the pre-commit hook enforce the rule. The Docker workload watchdog and outer CI job limit catch hangs.
- Production runtime: Bash and Git only. Test tooling uses Python, Node, and the vendored docker-guard inside Docker. Run `make test` or `python3 scripts/docker-run.py <focused command>`; all suites and benchmarks reject direct host execution. See [test isolation and evidence export](docs/testing.md). Never bind-mount a checkout or copy its `.git` into the worker.
- Issues are the task records. File each one from a template in `.github/ISSUE_TEMPLATE/` (feature, bug, decision, research, investigation, spike, task); they are copies of the canonical [Taskalisk](https://github.com/flyingrobots/taskalisk) templates, differing only in the repository name and in pointing at this guide, so propose other template changes there. The first fenced `yaml` block of the body is `issue-dag/2` frontmatter: `.id` names the issue itself as `git-stunts/locks#N` once GitHub assigns the number, and `.blocked_by` lists the direct blockers, the issues that must close before this one is correct, always as `owner/repo#N`, never a bare `#N`. Leave out a prerequisite that a listed blocker already depends on, and name it in the Prerequisites section as implied through that blocker; `taskalisk doctor` warns about the redundant edge otherwise. One issue is one independently mergeable outcome; `.size_hours` above 8 usually means two issues. `taskalisk doctor` checks the blocks and `taskalisk plan --human` compiles them into the dependency graph and ranks the ready work. An issue whose work comes from a roadmap card names it in the `roadmap_card` note key. Every issue also belongs to one GitHub milestone; add it to that milestone's umbrella issue (a `.kind: container` whose `.children` lists the milestone's issues), and keep its `.blocked_by` entries in the same or an earlier milestone.
- Keep `README.md` and `CHANGELOG.md` current in the same commit as the change they describe.
- `.gitattributes` merges `CHANGELOG.md` with Git's `union` driver, so merging `main` into a branch keeps both sides' entries instead of stopping on a conflict. GitHub's own conflict check does not apply merge drivers: a pull request can still show a `CHANGELOG.md` conflict until `main` is merged into it locally. After a union merge, check the section for a duplicated or misplaced line.
- Commits use conventional-commit subjects (`feat:`, `fix:`, `test:`, `docs:`, `chore:`). No history rewriting on `main`.
- Before enabling the hooks, make sure Bash, Python 3, ShellCheck 0.9.0, and shfmt 3.6.0 are on your PATH. Run `bash --version`, `python3 --version`, `shellcheck --version`, and `shfmt --version` to check availability. Run `make lint-host` from the repository root to check the required versions and lint the same script list with the same flags as CI. The repository invokes ShellCheck with its own options and ignores user-supplied `SHELLCHECK_OPTS` and ShellCheck rc files. The guarded `lint-container` target also checks Python, test clocks, and CI shard registration.
- Configure the hooks once: `git config --local core.hooksPath scripts/hooks`. Both hooks run on the host without Docker: pre-commit lints with shellcheck and shfmt, and pre-push adds the roadmap check, then prints one line naming `make check-fast` as the next step. The fast tier, `make check-fast`, runs the `Makefile`'s `FAST_TIER` suites in the guarded Docker worker within 120 seconds on the reference runner; it prints one `PASS` or `FAIL` line with a duration for each suite it runs and one `SKIP <suite> (complete tier only)` line for each suite it omits, and for a clean checkout it writes a receipt naming the tested commit (`.test-results/check-fast/<commit>.json`). `make push-verified` runs it for the committed head, then pushes. The complete tier (`make test`, every suite) runs in CI as parallel shards that the required `lint-and-test` check gates, and only that check gates a merge; the ordinary CI workflow and git hooks do not run the fast tier. The [on-request hosted workflow](#request-a-hosted-fast-tier-receipt) can produce the same receipt. A new suite goes into one of the `Makefile`'s `test-shard-N` targets, and into `FAST_TIER` too only if it is quick; [test tiers](docs/testing.md#test-tiers) and [CI shards](docs/testing.md#ci-shards) give the rules. Cargo checks and cross-implementation parity join the complete tier as required CI jobs, never the fast tier.
- If `git config --show-origin --get core.hooksPath` shows an absolute path into the main checkout, linked worktrees will run the hooks from that checkout. Set `git config --local core.hooksPath scripts/hooks` to use each worktree’s checked-out hooks. The relative setting is shared by the repository and is resolved from the worktree where these hooks run.
- Before you mark a pull request that changes code ready for review, obtain a passing fast-tier receipt for its head commit and cite the receipt (the commit SHA and its `test-tier` total line) in the pull request. Work-in-progress pushes need no receipt. A receipt for another commit, or for a dirty checkout, does not count. If runner availability prevents you from obtaining a passing receipt, report fast-tier verification as pending. Report a pass only with a passing receipt for that head. Full CI remains the merge gate.
- Test and script entry points under `test/` and `scripts/` are executable exactly when they start with `#!`; `test/test-shards.py` checks it.
- Bash rules learned the hard way, each with a commit behind it:
  - `$(…)` and the tail of a pipeline run in subshells. Nothing set there survives: a memoised cache, an invalidation flag, an array. Helpers that must remember something write into a named variable with `printf -v VAR` and are never called inside `$(…)`; `path_ref VAR path` and `json_str VAR value` are the pattern.
  - A helper that writes into the caller's variable must not declare a local of the same name, or `printf -v` fills the local and the caller sees nothing (`write_blob` and the test helper `lines` both did this once).
  - Load the store snapshot once in the parent shell before dispatch; a subshell inherits it, a subshell cannot refresh it for the parent. Invalidate explicitly after any `$(transact …)`.
  - Never install this tool as a symlink into a checkout you edit. `make install` copies for that reason: a half-fixed branch went live under another project's pre-commit hook on 2026-09-15.
  - Every git spawn is a test: `test/test.sh` counts them with a shim. Keep one process per protocol per command.
  - A fork per record is a fork per record. `$(field …)` inside a render loop costs a process each time and forgets the parse; the `_v` helpers (`field_v`, `record_paths_v`, `now_v`, `json_paths_v`) exist so hot paths never fork. `list` on 500 locks went from 6.75 s to 0.58 s by using them.
  - `${text:pos:len}` on a large string copies from `pos` every call; a loop over it is quadratic. Read structured output with `read -N` instead (the snapshot's `cat-file --batch` parse).


## Merge review

Before merging to `main`, link the [author self-review](docs/decisions/merge-review.md#author-self-review),
successful complete `lint-and-test` for the current head and base, and the
resolution of each finding. [Safety-critical changes](docs/decisions/merge-review.md#safety-critical-paths)
also require substantive independent review of the exact head. Request CodeRabbit review for every PR. If CodeRabbit is unavailable,
use a fresh local Codex or Baker Street review. Post each outcome as a PR comment,
address findings, and repeat review until approval. Link the owner approval record for explicitly owner-scoped
decisions and for changes to live repository protection. The
[merge-review decision](docs/decisions/merge-review.md) describes freshness,
what counts as evidence, and the settings to be implemented in #141.

## Request a hosted fast-tier receipt

Run `make check-fast` locally, or request the same receipt on a GitHub-hosted
runner. The hosted workflow accepts the exact current head of an open pull
request from this repository to `main`. Replace 123 with the pull request number.

```sh
pr=123
head=$(gh api "repos/git-stunts/locks/pulls/$pr" --jq .head.sha)
gh workflow run hosted-fast.yml --repo git-stunts/locks --ref main \
  -f pull-request="$pr" -f head="$head"
```

Download the `fast-receipt-<head>` artifact from that run. It contains
`<head>.json`. Compare its `commit` with the current pull request head before
citing it. The required complete-tier check remains `lint-and-test`.
