# Agent instructions

`CONTRIBUTING.md` is the contributor guide and applies to agents in full. These rules add to it.

## Verification before a pull request is ready

- The git hooks run on the host without Docker. Never skip them, and never add Docker to them.
- Before you mark a pull request that changes code ready for review, run `make check-fast` (or `make push-verified`) on a clean checkout of its head commit. Cite the passing receipt in the pull request: the commit SHA from `.test-results/check-fast/<commit>.json` and the `test-tier` total line. A receipt for another commit, or a run on a dirty checkout, which writes no receipt, does not count.
- Work-in-progress pushes need no fast-tier receipt.
- If Docker or the reference runner is unavailable or busy, report the fast-tier verification as pending. Never report it as passing.
- The fast tier is feedback. The complete tier in CI (the required `lint-and-test` check) remains the merge gate; a fast-tier pass never substitutes for it.

See [test tiers](docs/testing.md#test-tiers).
