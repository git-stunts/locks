#!/usr/bin/env bash
# git-locks — declare the paths you are about to write, as refs in a store.
#
# @GIT_LOCKS_SYNOPSES@
#
# Works inside or outside a git repository: the default store is keyed on the
# repository's main git dir when there is one, else on the directory itself.
#
# Output is JSON Lines by default: one object per result on stdout, written as
# each result is known, refusals and errors as objects on stderr; every line
# conforms to schema/git-locks.schema.json, which `git locks schema` prints
# as one line. There is no plain-text mode. The one exception, stated: a command
# wrapped by `with` owns stdout; git-locks reports around it on stderr.
#
# Where the locks live: NOT in the working repository by default. The store is
# a bare repository at $GIT_LOCKS_HOME/locks/<absolute path of the subject's main repo>
# ($GIT_LOCKS_HOME defaults to ~/.git-stunts), created on first use, so a
# project's own refs stay clean. Override with GIT_LOCKS_STORE=<path> or
# GIT_LOCKS_STORE=self (the subject's own common git dir, shared by its
# worktrees), or persistently with `git config locks.store <path|self>`.
# Precedence: environment, then config, then the default.
# Relative selectors and GIT_LOCKS_HOME use the shared main-repository anchor,
# never a worker's subdirectory. See docs/store-initialization.md for layouts.
#
# Immutable reservation blobs are indexed by jobs, paths, and semaphore slots
# inside a Git tree. refs/locks/state is the sole mutable authority. Commands
# read one root, plan against its complete state, build a successor in a private
# Git index, and publish only if the root is unchanged. Contenders replan.
# Legacy per-ref stores require an explicit offline migration with all old
# clients stopped. See docs/state-protocol.md.
#
# Exit codes: 0 done (or free), 1 refused / held, 2 usage or a store error.
# Test controls require the explicit opt-in GIT_LOCKS_TEST_HOOKS=1.
# GIT_LOCKS_NOW=<epoch seconds> fixes the lease clock (tests).
# GIT_LOCKS_CLOCK=<file> is a clock the test moves: every time read uses the
# file's decimal epoch, and every wait (--wait retries and deadlines) waits for
# the file to reach the next instant, which it first writes to <file>.ready when
# that is a FIFO. It excludes GIT_LOCKS_NOW.
# GIT_LOCKS_PAUSE_BEFORE_COMMIT=<file> makes every transaction wait for that
# file to exist before committing; GIT_LOCKS_PAUSE_AFTER_READ=<file> makes
# every store read wait after loading. Each gate pass first writes <file>.ready,
# one line when the test made it a FIFO (blocking until the test reads it);
# a FIFO gate then waits for its release with no cap, otherwise up to 30 s.
# GIT_LOCKS_TRACE=<file> appends one line per store read. Tests force
# interleavings and count reads with them. GIT_LOCKS_DOCTOR_APPEND=<file> adds
# its lines to the doctor output recover classifies.
# Capture the options Bash received from the caller before enabling our own.
if [[ ${1-} == with ]]; then
  # cmd_with consumes this private argument before parsing the public ones.
  set -- with ":${SHELLOPTS}:" "${@:2}"
fi
set -uo pipefail
if ((BASH_VERSINFO[0] < 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] < 4))); then
  # Older Bash treats empty arrays as unset under nounset. Reject before any
  # store access; the fixed JSON line does not need the later Bash 4.4 helpers.
  printf '%s\n' '{"event":"error","reason":"usage","detail":"Bash 4.4 or newer is required"}' >&2
  exit 2
fi
export LC_ALL=C # string offsets below are byte offsets: cat-file --batch sizes are bytes

NS='refs/locks'
DEFAULT_TTL=14400
SCHEMA='git-locks/1'
SEM_SCHEMA='git-locks-sem/1'
SLOT_SCHEMA='git-locks-slot/1'
WEIGHTED_SLOT_SCHEMA='git-locks-slot/2'
SLOT_COUNT_MAX=4294967295
VERSION='0.9.0'
RETRIES=200   # a plan refused for a stale expectation is re-read and re-planned this many times
NOW_CACHED='' # the clock, read once per snapshot by now()

usage_text() {
  cat <<'EOF'
@GIT_LOCKS_USAGE@

claim    lock the paths for the job, atomically; re-claiming with the same job replaces its path set and
         its record, but is refused while the job has stored descendants (renew a parent with extend);
         --parent makes it a child: the parent must be live, held by the same holder and not the job itself
         or one of its descendants, and the child is released or swept with it. The claim line carries the
         record id of this acquisition.
         --note is one line saying why, carried on every line that names the lock: a refusal reads
         'held by alice: building the release bundle' instead of just 'held by alice'. A path ending
         in / is a prefix: dist/ covers every path under it and is covered by any lock under it
batch    read lock records on stdin (blank-line separated: job:, holder:, ttl:, parent:, note:, paths: then
         one path per line) and claim them all in one transaction, or none
release  drop the named jobs' locks and all their descendants, in one transaction; --acquisition releases
         only if the job's current record belongs to that acquisition (an id that survives extend), --record
         only if the record oid is exactly that one
check    who holds each path, with the seconds left; exit 1 if any is held. A path covered by a prefix
         lock, or a prefix with a lock under it, is held via that other path
list     every lock, live or expired, with its paths and the seconds left;
         --no-init reports a missing store with exit 1 and creates nothing
sweep    delete expired locks, each with its descendants
store    print the store this directory resolves to; --objects adds its loose, packed and unreachable
         object counts and its size in KiB
show     one lock in full; exit 1 if there is none
ttl      the seconds a lock has left; exit 1 if there is none
extend   move a live lock's expiry to now + ttl, keeping its paths and family; expired locks are refused.
         --acquisition guards against a replaced owner; without it, renewal addresses the current job
with     acquire paths and all requested semaphore claims in one publication, verify, run, then release
         the still-owned acquisitions. --existing-store binds to the named bare repository at the current directory.
         A live job or slot with that name is refused. --wait retries the whole
         admission once a second. The command owns stdin/stdout/stderr; lifecycle JSON goes to stderr.
         Return the command's status after healthy cleanup, 125 on lost ownership or lifecycle failure,
         or 130/143 on INT/TERM. Signals reach the command's group; after two seconds it is killed.
         with does not renew or fence writes at expiry; give --ttl the command's worst case.
sem      count slot units against a named capacity; a slot expires like a lock
         acquire publishes with one compare-and-swap of the store root
         requests fail if they would put the semaphore over capacity
doctor   read-only invariant check of the store: one finding line per problem, then a doctor line with the
         basis (refs and records read, the clock) and the verdict; exit 1 on findings, 2 when the store
         cannot be read (an unreadable store is never healthy). Diagnosis only: nothing is repaired
schema   print the JSON Schema every output line conforms to
migrate  import a legacy per-ref store into one immutable state tree. Stop every
         old reader and writer first; --offline asserts that this has been done.
recover  offline repair of damage that grants nothing: expired malformed records, the path index, stale
         lock files (docs/decisions/offline-recovery.md). Damage that is ambiguous is refused before the
         backup, writing nothing; a concurrent-writer refusal after the backup may already have removed
         lock files and written objects, but publishes no root.
         Stop every client first; --offline asserts it. Before writing, it copies the store to the new
         --backup directory, verifies the copy and writes <dir>.receipt.json; exit 0 repaired or clean
gc       offline maintenance of a dedicated store (docs/decisions/storage-lifecycle.md): retire the dirs/
         entries that alone keep a record, then git gc --prune=now. Stop every client first; --offline
         asserts it. Refuses self mode, a lock file, an unreadable or unhealthy store, and too little free
         space before any write; prints the object counts before and after

output:  JSON Lines, always: one object per result on stdout, written as each result is known;
         refusals and errors are objects on stderr; help is a usage object; schema is the schema on one
         line. A command wrapped by with owns stdout.
store:   GIT_LOCKS_STORE=<path|self>, else `git config locks.store`,
         else ${GIT_LOCKS_HOME:-~/.git-stunts}/locks/<main repo path>
         Relative paths use the shared main-repository anchor, not the current subdirectory.
tests:   GIT_LOCKS_TEST_HOOKS=1 enables GIT_LOCKS_NOW, GIT_LOCKS_CLOCK, GIT_LOCKS_TRACE, GIT_LOCKS_PAUSE_* and
         GIT_LOCKS_DOCTOR_APPEND (a file of lines recover reads as extra doctor output).
         Test controls without this opt-in are errors; use only with isolated test stores.
         A GIT_LOCKS_PAUSE_* gate writes one line to <file>.ready when that is a FIFO.
clock:   GIT_LOCKS_NOW=<nonnegative decimal epoch> (test mode only; empty is invalid)
         GIT_LOCKS_CLOCK=<file holding a decimal epoch> (test mode only; excludes GIT_LOCKS_NOW):
         every time read uses the file; waits wait for it to advance and announce the instant
         they wait for on <file>.ready when that is a FIFO
numbers: decimal digits only, at most 9223372036854775807; TTL is positive,
         wait may be zero; expiry and wait-deadline sums must fit the same range
exit:    0 done or free, 1 refused or held, 2 usage or a store error
EOF
}

usage_json() { # VAR: the usage object
  local text _j1
  text="$(usage_text)"
  json_str _j1 "${text}"
  printf -v "$1" '{"event":"usage","usage":%s}' "${_j1}"
}

usage() { # a usage error: the usage object on stderr, exit 2
  local line
  usage_json line
  printf '%s\n' "${line}" >&2
  exit 2
}

sub_usage() { # subcommand -> its usage as a usage object on stdout
  local text _j1
  text="$(sub_usage_text "$1")"
  json_str _j1 "${text}"
  printf '{"event":"usage","usage":%s}\n' "${_j1}"
}

# Canonical synopses. scripts/generate-help.py derives the header and full usage
# at build time. Keep each case as one literal printf with a final newline.
sub_usage_text() {
  case "$1" in
    claim) printf 'usage: git locks claim --job <id> --holder <name> [--ttl <seconds>] [--parent <id>] [--note <text>] <path>...\n' ;;
    batch) printf 'usage: git locks batch < records\n' ;;
    release) printf 'usage: git locks release --job <id> [--record <oid>] [--acquisition <id>] [--job <id>...]\n' ;;
    check) printf 'usage: git locks check <path>...\n' ;;
    list) printf 'usage: git locks list [--no-init]\n' ;;
    sweep) printf 'usage: git locks sweep\n' ;;
    store) printf 'usage: git locks store [--objects]\n' ;;
    show) printf 'usage: git locks show --job <id>\n' ;;
    ttl) printf 'usage: git locks ttl --job <id>\n' ;;
    extend) printf 'usage: git locks extend --job <id> --ttl <seconds> [--acquisition <id>]\n' ;;
    with) printf 'usage: git locks with --job <id> --holder <name> [--existing-store <path>] [--ttl <seconds>] [--wait <seconds>] [--sem <name[*count]>]... [--parent <id>] [--note <text>] [<path>...] -- <command>...\n' ;;
    doctor) printf 'usage: git locks doctor\n' ;;
    migrate) printf 'usage: git locks migrate --offline\n' ;;
    recover) printf 'usage: git locks recover --offline --backup <dir>\n' ;;
    gc) printf 'usage: git locks gc --offline\n' ;;
    sem) printf 'usage: git locks sem create <name> --capacity <n> | acquire <name> --job <id> --holder <name> [--ttl <s>] [--wait <s>] | release <name> --job <id> [--record <oid>] [--acquisition <id>] | show <name> | list | delete <name>\n' ;;
    version) printf 'usage: git locks version\n' ;;
    schema) printf 'usage: git locks schema\n' ;;
    help) printf 'usage: git locks help\n' ;;
    *) usage_text ;;
  esac
}
