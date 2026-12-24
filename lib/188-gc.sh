# ------------------------------------------------------ offline maintenance
# docs/decisions/storage-lifecycle.md: pruning runs only with every client
# stopped, and --offline is the operator's assertion of that; the tool cannot
# detect a running client. Order: refuse self mode and lock files, read and
# validate the whole store, require a healthy doctor and room to repack, then
# measure, retire the dirs/ entries that alone keep an object (one publication
# against the root that was read), run git gc --prune=now, check the result
# and measure again. Every failure is one error line and exit 2.

GC_PID='' # the running git gc, so a signal can end it before maintenance exits

gc_args() { # the arguments of gc; runs before the store is resolved, so nothing is read without --offline
  local offline=0
  while (($# > 0)); do
    case "$1" in
      --offline) offline=1 ;;
      *) fail "gc: unknown argument $1; usage: git locks gc --offline" 2 ;;
    esac
    shift
  done
  ((offline)) || fail 'maintenance requires stopped clients: git locks gc --offline' 2
}

count_lines_v() { # VAR COMMAND...: the number of lines COMMAND prints; store-read when it fails
  local _cl_n _cl_scratch _cl_err=''
  _cl_scratch="$(mktemp "${TMPDIR:-/tmp}/git-locks-count.XXXXXX" 2>/dev/null)" || store_error 'cannot create a temporary file'
  # Git's own diagnostic goes into the one error line, never onto stderr beside it.
  if ! _cl_n="$("${@:2}" 2>"${_cl_scratch}" | wc -l)"; then
    IFS= read -r -d '' _cl_err <"${_cl_scratch}"
    rm -f -- "${_cl_scratch}"
    while [[ "${_cl_err}" == *$'\n' ]]; do _cl_err="${_cl_err%$'\n'}"; done
    store_error "git ${3} failed while counting objects: ${_cl_err}"
  fi
  rm -f -- "${_cl_scratch}"
  _cl_n="${_cl_n//[[:space:]]/}"
  decimal_uint "$1" "${_cl_n}" || store_error "cannot count objects: '${_cl_n}'"
}

objects_json_v() { # VAR: the store's object counts and size as the objects JSON object
  local _oj_rows _oj_line _oj_var _oj_total _oj_reach
  local _oj_loose='' _oj_packed='' _oj_size='' _oj_pack_size='' _oj_garbage='' _oj_garbage_size=''
  _oj_rows="$(g count-objects -v 2>&1)" || store_error "count-objects failed: ${_oj_rows}"
  while IFS= read -r _oj_line; do
    case "${_oj_line%%: *}" in
      count) _oj_var=_oj_loose ;;
      in-pack) _oj_var=_oj_packed ;;
      size) _oj_var=_oj_size ;;
      size-pack) _oj_var=_oj_pack_size ;;
      garbage) _oj_var=_oj_garbage ;;
      size-garbage) _oj_var=_oj_garbage_size ;;
      *) continue ;;
    esac
    decimal_uint "${_oj_var}" "${_oj_line#*: }" || store_error "count-objects line does not parse: ${_oj_line}"
  done <<<"${_oj_rows}"
  [[ -n "${_oj_loose}" && -n "${_oj_packed}" && -n "${_oj_size}" && -n "${_oj_pack_size}" && -n "${_oj_garbage}" && -n "${_oj_garbage_size}" ]] \
    || store_error "count-objects did not report every count: ${_oj_rows}"
  # Distinct objects, against those a ref, a reflog or the index reaches: what a prune horizon of now removes.
  count_lines_v _oj_total g cat-file --batch-all-objects --batch-check='%(objectname)'
  if [[ ${2:-} == maintained ]]; then
    # Only the published state belongs in a maintained store. A reflog or
    # index can keep historical objects that an ordinary store count reaches.
    _oj_reach=0
    if [[ -n "${STATE_OID}" ]]; then
      count_lines_v _oj_reach g rev-list --objects "${STATE_OID}"
    fi
  else
    count_lines_v _oj_reach g rev-list --objects --all --reflog --indexed-objects
  fi
  ((_oj_reach <= _oj_total)) || store_error "the store reaches ${_oj_reach} objects but holds ${_oj_total}"
  if [[ ${2:-} == maintained ]] && ((_oj_loose != 0 || _oj_total != _oj_reach || _oj_packed != _oj_reach || _oj_garbage != 0)); then
    store_write_error "maintenance growth bound failed: ${_oj_loose} loose objects, ${_oj_packed} packed copies for ${_oj_reach} reachable objects, ${_oj_garbage} garbage files, $((_oj_total - _oj_reach)) objects unreachable from the published root; inspect reflogs, kept packs and store-local gc configuration"
  fi
  printf -v "$1" '{"loose":%s,"packed":%s,"unreachable":%s,"kib":%s}' "${_oj_loose}" "${_oj_packed}" \
    "$((_oj_total - _oj_reach))" "$((_oj_size + _oj_pack_size + _oj_garbage_size))"
}

gc_retire_v() { # VAR: plan the removal of every dirs/ entry whose object no other root entry names; VAR = how many
  # A directory token is not authority: the root's compare-and-swap already orders every publication, and a
  # claim that finds no token creates one. An entry whose object the root names elsewhere frees nothing, so it
  # stays; the rest are the only reason their records survive.
  local _gr_ref _gr_n=0
  local -A _gr_named=()
  for _gr_ref in "${!REF_OID[@]}"; do
    [[ "${_gr_ref}" == "${NS}"/dirs/* ]] || _gr_named["${REF_OID[${_gr_ref}]}"]=1
  done
  plan_reset
  for _gr_ref in "${!REF_OID[@]}"; do
    [[ "${_gr_ref}" == "${NS}"/dirs/* && -z "${_gr_named[${REF_OID[${_gr_ref}]}]+x}" ]] || continue
    plan_set "${_gr_ref}" "${REF_OID[${_gr_ref}]}" '' || store_write_error "${PLAN_CONFLICT}"
    _gr_n=$((_gr_n + 1))
  done
  printf -v "$1" '%s' "${_gr_n}"
}

gc_cancel() { # INT or TERM: end a running git gc, then fail closed
  local pid
  trap '' INT TERM
  # Every background job, not only GC_PID: a signal between starting git gc and recording its PID still ends it.
  for pid in ${GC_PID} $(jobs -p); do kill -TERM "${pid}" 2>/dev/null; done
  wait 2>/dev/null
  store_write_error 'maintenance was cancelled by a signal; the store keeps its published root and may still hold unreachable objects: run git locks doctor, then git locks gc --offline again'
}

gc_run() { # git gc with a prune horizon of now, in the background so a signal ends it
  local scratch rc size detail='' suffix='' limit=1024
  scratch="$(mktemp "${TMPDIR:-/tmp}/git-locks-gc.XXXXXX" 2>/dev/null)" || store_write_error 'cannot create a temporary file'
  # The subshell becomes Git, so the PID is Git's. A kept or largest pack would keep unreachable objects.
  (
    store_git_exec -c core.hooksPath=/dev/null -c core.fsmonitor=false -c gc.keepLargestPack=false \
      -c gc.bigPackThreshold=0 --git-dir="${STORE}" gc --prune=now --quiet
  ) </dev/null >"${scratch}" 2>&1 &
  GC_PID=$!
  wait "${GC_PID}"
  rc=$?
  GC_PID=''
  if ((rc != 0)); then
    # Size counts raw bytes even when a NUL ends the text that Bash can display.
    size="$(wc -c <"${scratch}")"
    IFS= read -r -d '' -n "${limit}" detail <"${scratch}"
    if ((size > limit)); then suffix=' [truncated]'; fi
    while [[ "${detail}" == *$'\n' ]]; do detail="${detail%$'\n'}"; done
  fi
  rm -f -- "${scratch}"
  ((rc == 0)) || store_write_error "git gc exited ${rc}; the store keeps its published root: ${detail}${suffix}"
}

gc_check_object_directory() {
  local parent name relative path entry layout bucket
  # Compare the paths Git will use with the dedicated store before any write.
  layout="$(g rev-parse --path-format=absolute --git-common-dir --git-path objects 2>/dev/null && printf x)" \
    || store_error 'cannot resolve the GC object directory'
  [[ "${layout}" == "${RV_DIR}"$'\n'"${RV_DIR}/objects"$'\n'x ]] \
    || fail 'gc requires a dedicated object directory: Git resolves a different store layout' 2
  for relative in objects objects/pack objects/info objects/info/alternates; do
    path="${RV_DIR}/${relative}"
    parent="${path%/*}"
    name="${relative##*/}"
    if [[ "${name}" != alternates && -L "${path}" ]]; then
      fail "gc requires a dedicated object directory: ${relative} is a symbolic link" 2
    fi
    if [[ ! -e "${path}" ]]; then
      # Bash file tests cannot distinguish ENOENT from an inspection error.
      # Confirm absence in the parent before accepting a missing component.
      entry="$(find -H "${parent}" -mindepth 1 -maxdepth 1 -name "${name}" -print 2>/dev/null)" \
        || store_error "cannot inspect the GC object layout at ${path}"
      [[ -z "${entry}" ]] || store_error "cannot inspect the GC object layout at ${path}"
      [[ "${name}" != pack ]] || continue # an unpacked store still needs its alternates check
      return 0
    fi
    if [[ "${name}" == alternates ]]; then
      [[ -f "${path}" ]] || store_error "cannot inspect the GC object layout at ${path}"
      [[ ! -s "${path}" ]] || fail 'gc requires a dedicated object directory: objects/info/alternates is configured' 2
    else
      [[ -d "${path}" && -x "${path}" ]] || store_error "cannot inspect the GC object layout at ${path}"
      if [[ "${relative}" == objects ]]; then
        entry="$(LC_ALL=C find "${path}" -mindepth 1 -maxdepth 1 -name '[0-9a-fA-F][0-9a-fA-F]' -type l -print -quit 2>/dev/null)" \
          || store_error "cannot inspect the GC object layout at ${path}"
        [[ -z "${entry}" ]] || fail 'gc requires a dedicated object directory: a loose-object directory is a symbolic link' 2
        # Ask the filesystem to resolve the canonical names Git opens as well.
        for ((bucket = 0; bucket < 256; bucket++)); do
          printf -v name '%02x' "${bucket}"
          [[ ! -L "${path}/${name}" ]] || fail 'gc requires a dedicated object directory: a loose-object directory is a symbolic link' 2
        done
      fi
    fi
  done
}

cmd_gc() {
  local locks first before after retired next input _j1 root=null need avail
  trap gc_cancel INT TERM
  store_physical
  if ((RV_SELF)); then # self, or any other name of the subject's own Git directory
    fail "gc refuses self mode: the store is the project's own Git directory, whose other refs and objects it must not prune; maintain a dedicated store" 2
  fi
  gc_check_object_directory
  # A store the tool creates holds no other ref. Another ref means another repository's history (for example a
  # project's bare repository selected from outside it, which RV_SELF cannot see), whose objects gc must not prune.
  local refs other
  refs="$(g for-each-ref --format='%(refname)' 2>&1)" || store_error "for-each-ref failed: ${refs}"
  while IFS= read -r other; do
    [[ -z "${other}" || "${other}" == "${NS}"/* ]] || fail "gc maintains only a dedicated lock store, and this store holds ${other}, outside ${NS}/: its other refs and objects are not the tool's to prune" 2
  done <<<"${refs}"
  # A lock file is a writer that is running or was killed; recover, not maintenance, decides about it.
  recover_lock_scan locks
  if [[ -n "${locks}" ]]; then
    first="${locks%%$'\n'*}"
    store_write_error "a lock file remains in the store (${first%% *}): a client is running or was killed; with every client stopped, run git locks recover --offline --backup <dir>"
  fi
  # The whole store is read and validated before anything is written: an unknown entry or schema is store-read.
  SNAP_LOADED=0
  snapshot
  recover_healthy || store_error 'git locks doctor reports findings; maintenance runs only on a healthy store: run git locks doctor'
  if ! space_kib_v need avail "${RV_DIR}/objects" "${RV_DIR}/"; then
    store_write_error "cannot measure the objects (du: '${need}') or the free space (df: '${avail}'); nothing was written"
  fi
  ((need <= avail)) || store_write_error "repacking needs up to ${need} KiB and the store's filesystem has ${avail} KiB free; nothing was written"
  objects_json_v before
  next="${STATE_OID}"
  gc_retire_v retired
  if ((retired > 0)); then
    next="$(state_tree 2>&1)" || store_write_error "could not build the maintained state tree: ${next}"
    valid_oid "${next}" || store_write_error 'invalid maintained state object id'
    test_gate "${GIT_LOCKS_PAUSE_BEFORE_COMMIT:-}" # tests race the publication here
    publication_input_v input "${next}"
    if ! TRANSACT_ERR="$(printf '%s' "${input}" | g -c core.filesRefLockTimeout=0 -c core.packedRefsTimeout=0 update-ref --no-deref --stdin 2>&1)"; then
      publication_conflict && store_write_error "the root moved before maintenance published: a client is running; nothing was pruned: ${TRANSACT_ERR}"
      store_write_error "could not publish the maintained root; nothing was pruned: ${TRANSACT_ERR}"
    fi
  fi
  gc_run
  SNAP_LOADED=0
  snapshot
  [[ "${STATE_OID}" == "${next}" ]] || store_write_error 'the root moved during maintenance: a client is running; run git locks doctor'
  recover_healthy || store_error 'after maintenance git locks doctor reports findings: run git locks doctor'
  objects_json_v after maintained
  trap - INT TERM
  json_str _j1 "${STORE}"
  [[ -z "${next}" ]] || root="\"${next}\""
  printf '{"event":"maintained","store":%s,"root":%s,"retired":%s,"before":%s,"after":%s}\n' \
    "${_j1}" "${root}" "${retired}" "${before}" "${after}"
}
