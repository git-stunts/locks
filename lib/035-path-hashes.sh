# ------------------------------------------------------- batched path identity

hash_paths() { # path... -> PATH_HASH for every path, in one git process: each path becomes a file, hash-object hashes them all
  local dir p i=0 files=() todo=() out h rc git_cwd=()
  local -A queued=()
  for p in "$@"; do
    [[ -n "${PATH_HASH[${p}]+x}" ]] && continue
    [[ -n "${queued[${p}]+x}" ]] && continue
    queued["${p}"]=1
    todo+=("${p}")
  done
  ((${#todo[@]} > 0)) || return 0
  dir="$(mktemp -d "${TMPDIR:-/tmp}/git-locks-hashes.XXXXXX" 2>&1)" || store_error "cannot create temporary path-hashing storage: ${dir}"
  for p in "${todo[@]}"; do
    if ! { printf '%s' "${p}" >"${dir}/${i}"; } 2>/dev/null; then
      rm -rf -- "${dir}"
      store_error 'cannot write temporary path-hashing input'
    fi
    if [[ "${STORE:-}" == . ]]; then
      files+=("${dir}/${i}")
    else
      files+=("${i}")
    fi
    i=$((i + 1))
  done
  # Bound mode uses absolute names under /tmp and keeps the inherited cwd.
  # Normal mode keeps numeric names in the caller-selected scratch directory:
  # numbers avoid command-line limits and quoting arbitrary directory names.
  # --no-filters hashes the same bytes as path_ref.
  [[ "${STORE:-}" == . ]] || git_cwd=(-C "${dir}")
  if ((GIT_ADMISSION_BUDGET)); then
    # Validation may discover a new path after acquisition. Finish the name
    # list first and keep all three Git streams independent of producer pipes.
    if ! out="$({ printf '%s\n' "${files[@]}" >"${dir}/names"; } 2>&1)"; then
      rm -rf -- "${dir}"
      store_error "cannot prepare path-hashing input: ${out}"
    fi
    out="$({ capture_text g "${git_cwd[@]}" hash-object --no-filters --stdin-paths <"${dir}/names"; } 2>&1)"
    rc=$?
  else
    out="$(printf '%s\n' "${files[@]}" | g "${git_cwd[@]}" hash-object --no-filters --stdin-paths 2>&1)"
    rc=$?
  fi
  rm -rf -- "${dir}" || store_error 'cannot remove temporary path-hashing input'
  ((rc == 0)) || store_error "hash-object exited ${rc}: ${out}"
  i=0
  while IFS= read -r h; do
    [[ -z "${h}" ]] && continue
    valid_oid "${h}" || store_error "hash-object line does not parse: ${h}"
    ((i < ${#todo[@]})) || store_error 'hash-object returned too many path hashes'
    PATH_HASH["${todo[${i}]}"]="${h}"
    i=$((i + 1))
  done <<<"${out}"
  ((i == ${#todo[@]})) || store_error "hash-object returned ${i} hashes for ${#todo[@]} paths"
}
