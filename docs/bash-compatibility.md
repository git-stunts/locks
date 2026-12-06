# Bash compatibility check

The CLI requires Bash 4.4 or newer. Earlier Bash versions treat empty arrays as unset under `set -u`. The startup guard returns a JSON usage error and exit code 2 before store access.

CI downloads the GNU Bash 4.3 and 4.4 release archives with exact byte limits and SHA-256 checks. It builds each interpreter in the existing Docker test worker, then tests the unsupported-version refusal and the supported reservation lifecycle. It does not simulate `BASH_VERSINFO` or use the worker's default Bash as evidence for the minimum version.

Run the same check with:

```sh
python3 scripts/bash-compatibility.py fetch
python3 scripts/docker-run.py python3 scripts/bash-compatibility.py test --full
```

`--suite-target test-shard-N` with `--full` runs one shard of `make test-container` through Bash 4.4 instead of all of it. `--save-interpreters DIR` copies the two interpreters built from source into the new directory `DIR` after the checks pass. In CI the `bash-interpreters` job builds both interpreters once with `--save-interpreters /work/artifacts/bash-interpreters` and uploads them as the `bash-interpreters` artifact; then one `bash-compatibility` job per shard of `TEST_SHARDS` ([CI shards](testing.md#ci-shards)) downloads them and runs `test --interpreters bash-interpreters --full --suite-target <shard>`, which repeats the focused checks below with those interpreters before its shard.

The fetch step reuses verified archives in `bash-compat-input/`. Keep these local inputs untracked so the Docker source copier can include them. Each archive is at most 10 MiB; the two archives total less than 20 MiB. Fetching has a 120-second deadline plus a 10-second socket timeout. Compilation runs offline with the worker's existing CPU, memory, temporary-storage, log, and process-time limits. Source and object trees are removed after each interpreter build. No compiler output is added to an image.

For repeated local checks, `test --interpreters PATH` reuses explicitly supplied binaries named `bash-4.3` and `bash-4.4`. Use binaries from a verified local build. The test checks their actual version strings; this option does not authenticate their provenance. CI always builds from pinned source archives, once per run in the `bash-interpreters` job, and its shards reuse only that job's artifact from the same run. Archive identity, extraction limits, and download limits remain enforced with Python optimization enabled. A regression check supplies corrupt cached inputs to both normal Python and `python -O`.

Under Bash 4.3, every command the CLI dispatches, including `help`, `version`, `schema`, no command and an unknown command, must exit 2 with exactly that one JSON error line on stderr, nothing on stdout, no store created and no wrapped child run. The test reads the dispatched command words from `lib/990-main.sh`, so a new command is covered without editing the list. Before the real run, a control run substitutes the pre-4.4 check (`BASH_VERSINFO[0] < 4`) into a copy of `bin/git-locks` and requires the refusal test to fail against it because `help` exits 0 under Bash 4.3; a refusal test that cannot fail is reported as a CI failure. The tests set no wall-clock deadlines; the CI job's timeout bounds a hang.

Focused coverage under Bash 4.4 includes claims, conflicts, renewal, release, batch input, semaphore capacity, wrapped-command output and cleanup, and doctor. With `--full`, a PATH selector also routes the normal `bin/git-locks` entry to Bash 4.4 for the full suite and counts those invocations. Test and build scripts retain the worker's normal Bash because the benchmark harness requires Bash 5. Tests that explicitly select another interpreter or construct another CLI copy retain that behavior. The selector does not change production source or its assembled bytes.

This Linux check does not establish native macOS compatibility or support for older Git versions; [Git compatibility](git-compatibility.md) covers the Git floor. Full-suite checks on the normal toolchain remain separate release gates.
