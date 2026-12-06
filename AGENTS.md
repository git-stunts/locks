# Agent instructions

`CONTRIBUTING.md` is the contributor guide and applies to agents in full. These rules add to it.

## Verification before a pull request is ready

- The git hooks run on the host without Docker. Never skip them, and never add Docker to them.
- Before you mark a pull request that changes code ready for review, obtain a passing fast-tier receipt for a clean checkout of its head commit. Run `make check-fast` (or `make push-verified`), or [request a hosted receipt](CONTRIBUTING.md#request-a-hosted-fast-tier-receipt). Cite the passing receipt in the pull request: the commit SHA from `.test-results/check-fast/<commit>.json` and the `test-tier` total line. A receipt for another commit, or a run on a dirty checkout, which writes no receipt, does not count.
- Work-in-progress pushes need no fast-tier receipt.
- When runner availability prevents a passing receipt from either path, report fast-tier verification as pending. Report a pass only with a passing receipt for that head.
- The fast tier is feedback. The complete tier in CI (the required `lint-and-test` check) remains the merge gate; a fast-tier pass never substitutes for it.

See [test tiers](docs/testing.md#test-tiers).
