# ---------------------------------------------------------------- the store

STORE=''
STORE_SOURCE=''  # the selector that chose STORE: env, config or default
STORE_SELF=false # true when STORE is the same text as the subject's common Git directory
STORE_INDEX=''   # only state_tree may select the private index used by store Git

# --existing-store pins Git operations to the inherited cwd.

store_git() (store_git_exec "$@") # isolate store plumbing; subject discovery and wrapped commands keep the caller's environment

store_git_exec() { # replaces the calling subshell with store Git, so the subshell's PID is Git's
  local name
  for name in "${!GIT_@}"; do
    case "${name}" in GIT_LOCKS_*) ;; *) unset "${name}" ;; esac
  done
  export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
  export GIT_NO_REPLACE_OBJECTS=1 GIT_NO_LAZY_FETCH=1 GIT_ALLOW_PROTOCOL='' GIT_TERMINAL_PROMPT=0
  [[ -z "${STORE_INDEX}" ]] || export GIT_INDEX_FILE="${STORE_INDEX}"
  exec git "$@"
}

outside_repository() { # accept only Git's ordinary absence, never a failed repository discovery
  [[ -z "${GIT_DIR+x}${GIT_COMMON_DIR+x}${GIT_WORK_TREE+x}" ]] || return 1
  case "$1" in
    'fatal: not a git repository (or any of the parent directories): .git') ;;
    'fatal: not a git repository (or any parent up to mount point '*$'\n''Stopping at filesystem boundary (GIT_DISCOVERY_ACROSS_FILESYSTEM not set).') ;;
    *) return 1 ;;
  esac
  # Git can report ordinary absence when HEAD or other repository metadata is
  # damaged. Never choose a new directory-based authority beside that metadata.
  local dir
  dir="$(pwd -P && printf x)" || return 1
  dir="${dir%x}"
  dir="${dir%$'\n'}"
  [[ "${dir}" != *$'\n'* ]] || return 1
  while :; do
    [[ ! -e "${dir}/.git" && ! -L "${dir}/.git" ]] || return 1
    if [[ -e "${dir}/HEAD" || -L "${dir}/HEAD" ]]; then
      [[ ! -e "${dir}/objects" && ! -e "${dir}/refs" && ! -e "${dir}/config" ]] || return 1
    fi
    [[ "${dir}" != / ]] || break
    dir="${dir%/*}"
    [[ -n "${dir}" ]] || dir=/
  done
}

resolve_store() { # no-init (0/1); select STORE and initialize only when allowed
  local no_init="${1:-0}"
  local common='' sel key rc home_root source=env
  # The sentinel preserves trailing newlines in paths, so they can be refused
  # instead of silently selecting a different path after command substitution.
  common="$(git rev-parse --path-format=absolute --git-common-dir 2>&1 && printf x)"
  rc=$?
  if ((rc == 0)); then
    common="${common%x}"
    common="${common%$'\n'}"
    [[ "${common}" == /* && "${common}" != *$'\n'* ]] || store_error 'invalid subject repository path'
  else
    if ((rc != 128)) || ! outside_repository "${common}"; then
      store_error "cannot discover the subject repository: ${common}"
    fi
    common=''
  fi
  sel="${GIT_LOCKS_STORE:-}"
  if [[ -z "${sel}" ]]; then
    source=config
    sel="$(git config --get locks.store 2>&1 && printf x)"
    rc=$?
    if ((rc == 0)); then
      sel="${sel%x}"
      sel="${sel%$'\n'}"
    else
      [[ ${rc} == 1 && -z "${sel}" ]] || store_error "cannot read locks.store: ${sel}"
    fi
  fi
  [[ "${sel}" != *$'\n'* ]] || store_error 'the store selector must not contain a newline'
  if [[ -n "${common}" ]]; then
    # The shared anchor is the same as the default store's identity. Ordinary
    # and linked worktrees use the main repository top level; bare/separate
    # metadata layouts use the common Git directory itself.
    key="${common%/.git}"
  else
    key="$(pwd -P && printf x)" || store_error 'cannot resolve the working directory'
    key="${key%x}"
    key="${key%$'\n'}"
  fi
  case "${sel}" in
    '')
      source=default
      if [[ -n "${GIT_LOCKS_HOME:-}" ]]; then
        home_root="${GIT_LOCKS_HOME}"
      else
        [[ -n "${HOME:-}" ]] || store_error 'default store requires HOME or GIT_LOCKS_HOME; alternatively select a store with GIT_LOCKS_STORE or locks.store'
        home_root="${HOME}/.git-stunts"
      fi
      [[ "${home_root}" == /* ]] || home_root="${key}/${home_root}"
      STORE="${home_root}/locks${key}"
      ;;
    self)
      [[ -n "${common}" ]] || fail 'GIT_LOCKS_STORE=self needs a git repository; this directory is not in one' 2
      STORE="${common}"
      ;;
    /*) STORE="${sel}" ;;
    *) STORE="${key}/${sel}" ;;
  esac
  [[ "${STORE}" != *$'\n'* ]] || store_error 'the store path must not contain a newline'
  valid_utf8 "${STORE}" || fail 'the store path must be valid UTF-8' 2
  # A trailing slash must not turn a missing destination into mv's directory form.
  while [[ "${STORE}" != / && "${STORE}" == */ ]]; do STORE="${STORE%/}"; done
  STORE_SOURCE="${source}"
  STORE_SELF=false
  [[ -z "${common}" || "${STORE}" != "${common}" ]] || STORE_SELF=true
  if [[ ! -e "${STORE}" && ! -L "${STORE}" ]]; then
    if ((no_init)); then
      store_missing
    fi
    create_store || exit 2
  fi
  validate_store "${common}"
}

store_missing() {
  local ancestor="${STORE}" component component_path detail _j1
  local -a missing_components=()
  # Bash reports the lookup error without truncating it after a long path.
  # The command substitution confines the directory change to a subshell.
  if detail="$(LC_ALL=C builtin cd -P -- "${STORE}" 2>&1)"; then
    store_error 'selected store appeared during inventory lookup'
  fi
  case "${detail}" in
    *": No such file or directory") ;;
    *) store_error "cannot search the selected store path: ${detail}" ;;
  esac
  # An unreachable descendant of a broken symlink, a file, or an
  # unsearchable directory is an invalid inventory, not an absent store.
  while [[ ! -e "${ancestor}" && ! -L "${ancestor}" ]]; do
    missing_components+=("${ancestor##*/}")
    ancestor="${ancestor%/*}"
    ancestor="${ancestor:-/}"
  done
  [[ "${ancestor}" != "${STORE}" ]] || store_error 'selected store appeared during inventory lookup'
  [[ -d "${ancestor}" && -x "${ancestor}" ]] \
    || store_error "cannot search the selected store path: ${ancestor}"
  # Lookup stops at the first missing parent. Probe each untraversed name
  # against the current filesystem without creating any of the parents.
  for component in "${missing_components[@]}"; do
    component_path="${ancestor%/}/${component}"
    # An unrelated symlink proves its own name fits. Its destination is
    # outside the selected path, including if it appears during the probe.
    if [[ ! -L "${component_path}" ]] \
      && ! detail="$(LC_ALL=C builtin cd -P -- "${component_path}" 2>&1)" \
      && [[ "${detail}" == *": File name too long" && ! -L "${component_path}" ]]; then
      store_error "cannot search the selected store path: ${detail}"
    fi
  done
  json_str _j1 "${STORE}"
  printf '{"event":"store-missing","store":%s}\n' "${_j1}" >&2
  exit 1
}

bind_existing_store() {
  # Ordinary selectors resolve to absolute paths. Bound Git commands use the inherited cwd.
  STORE=.
  STORE_SOURCE="$1"
  bound_store_current
  bound_store_layout || exit "$?"
  validate_store ''
}

bound_store_check_entries() {
  local entry
  for entry in "$@"; do
    [[ ! -L "${entry}" ]] || store_error '--existing-store requires Git metadata without symbolic links'
    [[ -d "${entry}" ]] || continue
    if [[ ! -r "${entry}" || ! -x "${entry}" ]]; then
      [[ ! -L "${entry}" ]] || store_error '--existing-store requires Git metadata without symbolic links'
      [[ -e "${entry}" ]] || continue
      store_error '--existing-store cannot inspect Git metadata'
    fi
    bound_store_check_entries "${entry}"/*
  done
}

bound_store_layout() (
  local entry linked
  local native_scan=0
  if find -P . -prune -ignore_readdir_race >/dev/null 2>&1; then native_scan=1; fi
  if ((native_scan == 0)); then
    set +f
    unset GLOBIGNORE
    shopt -u failglob
    shopt -s dotglob nullglob
  fi
  for entry in ./HEAD ./config ./config.worktree ./packed-refs ./shallow; do
    [[ ! -L "${entry}" ]] || store_error '--existing-store requires Git metadata without symbolic links'
  done
  # Inspect the metadata Git will read, including loose objects, and pack indexes.
  # Physical traversal leaves links untouched and works with pathname expansion disabled.
  for entry in ./refs ./objects ./logs ./info; do
    [[ -e "${entry}" || -L "${entry}" ]] || continue
    # Concurrent Git publications rename temporary entries during directory traversal.
    if ((native_scan == 0)); then
      bound_store_check_entries "${entry}"
      continue
    fi
    linked="$(find -P "${entry}" -ignore_readdir_race -type l -print -quit)" || store_error '--existing-store cannot inspect Git metadata'
    [[ -z "${linked}" ]] || store_error '--existing-store requires Git metadata without symbolic links'
  done
  for entry in ./commondir ./objects/info/alternates; do
    [[ ! -e "${entry}" && ! -L "${entry}" ]] || store_error '--existing-store requires a standalone Git object store'
  done
)

bound_store_current() {
  [[ "${STORE}" != . || "${STORE_SOURCE}" -ef . ]] \
    || store_error 'the existing store directory changed or differs from the working directory'
}

bound_store_ref_storage() { # the binding holds for Git's files backend; a URI can also name another repository
  local storage='' rc=0
  storage="$(g config --local --get extensions.refStorage 2>/dev/null)" || rc=$?
  ((rc <= 1)) || store_error '--existing-store cannot read the ref storage format'
  rc=0
  g config --local --get extensions.objectStorage >/dev/null 2>&1 || rc=$?
  ((rc == 1)) || store_error '--existing-store requires the default object storage'
  [[ (-z "${storage}" || "${storage}" == files) && ! -e ./reftable && ! -L ./reftable ]] \
    || store_error '--existing-store requires the files ref storage format'
}

validate_store() { # common Git dir, or empty outside a repository
  local result
  if [[ "${STORE}" == . ]]; then
    bound_store_ref_storage
    [[ -f ./HEAD && -d ./objects ]] || store_error '--existing-store requires an existing bare repository as the working directory'
  else
    [[ -d "${STORE}" && -f "${STORE}/HEAD" && -d "${STORE}/objects" ]] || store_error "not a Git lock store: ${STORE}; choose a missing path or an existing bare repository"
  fi
  result="$(g rev-parse --is-bare-repository 2>&1)" || store_error "cannot open the lock store at ${STORE}: ${result}"
  if [[ "${STORE}" == . ]]; then
    [[ "${result}" == true ]] || store_error '--existing-store requires a bare repository as the working directory'
  else
    [[ "${STORE}" == "$1" || "${result}" == true ]] || store_error 'the lock store must be bare; use self to share the subject repository'
  fi
}

create_store() ( # private initialization; publish a complete directory on this filesystem
  local store_parent="${STORE%/*}" prepared='' result nested
  result="$(mkdir -p -- "${store_parent}" 2>&1)" || store_write_error "cannot create the lock store parent: ${result}"
  prepared="$(mktemp -d "${store_parent}/.git-locks.init.XXXXXXXX" 2>&1)" || store_write_error "cannot prepare the lock store: ${prepared}"
  trap 'rm -rf -- "${prepared}"' EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  # No templates: a user template may contain hooks or refs, neither of which
  # belongs in a newly allocated reservation store.
  result="$(store_git -c core.hooksPath=/dev/null -c core.fsmonitor=false init -q --bare --object-format=sha1 --template= "${prepared}" 2>&1)" || store_write_error "cannot initialize the lock store: ${result}"
  # Another initializer may already have published while Git was preparing ours.
  [[ -e "${STORE}" || -L "${STORE}" ]] && return 0
  # GNU and BSD mv support -n. If another initializer wins between the check and
  # rename, mv may place our unique directory INSIDE its completed store. Remove
  # only that owned directory, then the caller validates the winning store.
  result="$(mv -n -- "${prepared}" "${STORE}" 2>&1)" || store_write_error "cannot publish the lock store: ${result}"
  nested="${STORE}/${prepared##*/}"
  if [[ ! -e "${prepared}" && -d "${nested}" ]]; then
    result="$(rm -rf -- "${nested}" 2>&1)" || store_write_error "cannot remove the unused initialization directory: ${result}"
  fi
)

g() {
  local runner=store_git
  ((GIT_ADMISSION_BUDGET == 0)) || runner=admission_git_within_budget
  store_git_with_options "${runner}" "$@"
}

bound_store_volume_path_v() { # VAR: macOS resolves this name to the working directory wherever that directory is
  local _bs_path
  _bs_path="$(/usr/bin/stat -f '/.vol/%d/%i' . 2>/dev/null)" || return 1
  [[ -n "${_bs_path}" && "${_bs_path}" -ef . ]] || return 1
  printf -v "$1" '%s' "${_bs_path}"
}

store_git_with_options() {
  local runner="$1" directory="${STORE}" bound=''
  shift
  # Git turns a relative lock file into an absolute path when it prepares a
  # ref update, and commits through that path. Where the kernel names the
  # working directory itself, that path cannot reach a replacement.
  if [[ "${STORE}" == . ]]; then
    if [[ /proc/self/cwd -ef . ]]; then
      directory=/proc/self/cwd
    elif bound_store_volume_path_v bound; then
      # Git cannot walk to a /.vol name as its own directory, but it takes the
      # absolute prefix from PWD while PWD names the working directory. Git
      # compares the two by pathname first, so this narrows the race only.
      local -x PWD="${bound}"
    fi
  fi
  "${runner}" -c core.hooksPath=/dev/null -c core.fsmonitor=false --git-dir="${directory}" "$@"
}
