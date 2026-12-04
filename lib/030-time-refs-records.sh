# ---------------------------------------------------------------- time, refs, records

CLOCK_PROBLEM='' # why the test clock file could not be read

clock_file_v() { # VAR: the test clock file's epoch; 1 with CLOCK_PROBLEM set when it is unreadable or not one decimal epoch
  local _cf_text=''
  if [[ ! -f "${GIT_LOCKS_CLOCK}" || ! -r "${GIT_LOCKS_CLOCK}" ]]; then
    CLOCK_PROBLEM="GIT_LOCKS_CLOCK must name a readable regular file: '${GIT_LOCKS_CLOCK}'"
    return 1
  fi
  # One read of the whole file: tests replace it by rename, so a read never sees a partial write.
  # read stops at a NUL and then succeeds; a NUL-free file ends at EOF, which read reports as 1.
  if ! { IFS= read -r -d '' _cf_text <"${GIT_LOCKS_CLOCK}"; } 2>/dev/null \
    && decimal_uint "$1" "${_cf_text%$'\n'}"; then
    return 0
  fi
  CLOCK_PROBLEM='GIT_LOCKS_CLOCK must hold one decimal epoch from 0 through 9223372036854775807'
  return 1
}

clock_backwards() { # the wait clock moved backwards between samples: a clock error naming that clock
  if test_clock_enabled; then
    clock_error 'test clock moved backwards while waiting'
  else
    clock_error 'system clock moved backwards while waiting'
  fi
}

system_now_v() { # VAR: one validated sample of the wait clock (the system clock, or the test clock file); errors return to the caller for cleanup
  if test_clock_enabled; then
    clock_file_v "$1" && return 0
    clock_error "${CLOCK_PROBLEM}"
    return 2
  fi
  local _sn_clock
  _sn_clock="$(date +%s 2>&1)" || {
    clock_error "could not read the system clock: ${_sn_clock}"
    return 2
  }
  decimal_uint "$1" "${_sn_clock}" || {
    clock_error 'system clock must return a nonnegative signed 64-bit decimal epoch'
    return 2
  }
}

clock_pause() { # seconds: let that many seconds pass on the wait clock; 2 on a clock error
  test_clock_enabled || {
    sleep "$1"
    return 0
  }
  # Test clock: announce the instant we wait for on <clock>.ready when the test made it a FIFO
  # (the write blocks until the test reads it), then re-read the file until it reaches that
  # instant. A clock moved backwards is a clock error here, before the caller attempts again.
  local _cp_start _cp_now _cp_target
  system_now_v _cp_start || return 2
  time_sum_v _cp_target "${_cp_start}" "$1" || _cp_target="${INTEGER_MAX}"
  [[ ! -p "${GIT_LOCKS_CLOCK}.ready" ]] || printf '%s\n' "${_cp_target}" >"${GIT_LOCKS_CLOCK}.ready"
  while ((${W_SIGNAL:-0} == 0)); do # a wrapper's INT or TERM ends the pause as it ends sleep
    system_now_v _cp_now || return 2
    if ((_cp_now < _cp_start)); then
      clock_backwards
      return 2
    fi
    ((_cp_now < _cp_target)) || return 0
    sleep 0.01 # a product-side poll of the file: the test, not this interval, decides when time passes
  done
  return 0
}

now_v() { # VAR: one validated clock value per snapshot (GIT_LOCKS_NOW, else the wait clock); replanning refreshes it
  if [[ -z "${NOW_CACHED}" ]]; then
    if test_hooks_enabled && [[ -n "${GIT_LOCKS_NOW+x}" ]]; then
      NOW_CACHED="${GIT_LOCKS_NOW}"
    else
      system_now_v NOW_CACHED || exit 2
    fi
  fi
  printf -v "$1" '%s' "${NOW_CACHED}"
}

now() {
  local v
  now_v v
  printf '%s' "${v}"
}

ttl_in_range() { # canonical-ttl: before the store is read, refuse a TTL whose expiry would pass the range at this clock
  local _tr_at _tr_expires
  now_v _tr_at # cached until the first snapshot, which reads the lease clock again; planning repeats the check
  expiry_v _tr_expires "${_tr_at}" "$1"
}

WAIT_START=''    # wait_deadline: the wait clock when the arguments were checked
WAIT_DEADLINE='' # wait_deadline: the last second in which a pass or replan may start

wait_deadline() {                   # canonical-wait: before the store is read, sample the wait clock once into WAIT_START and WAIT_DEADLINE, or exit 2
  system_now_v WAIT_START || exit 2 # the wait clock (real time, or GIT_LOCKS_CLOCK), independent of GIT_LOCKS_NOW
  time_sum_v WAIT_DEADLINE "${WAIT_START}" "$1" || {
    path_error "--wait exceeds the available deadline range ($((INTEGER_MAX - WAIT_START)) seconds at this clock)"
    exit 2
  }
}

paths_valid() { # path...: before the store is read, refuse the first operand normalize_path refuses (exit 2)
  local _pv_p
  for _pv_p in "$@"; do
    normalize_path "${_pv_p}" >/dev/null || exit 2
  done
}

declare -A PATH_HASH=() # path -> git's hash of the path string, memoised per invocation

path_ref() { # VAR path: set VAR to the path's ref; the hash is memoised in this shell (never call inside $(…))
  local h
  if [[ -z "${PATH_HASH[$2]+x}" ]]; then
    h="$(printf '%s' "$2" | g hash-object --stdin 2>&1)" || store_error "could not hash a path: ${h}"
    valid_oid "${h}" || store_error "hash-object returned an invalid path id: ${h}"
    PATH_HASH["$2"]="${h}"
  fi
  printf -v "$1" '%s/paths/%s' "${NS}" "${PATH_HASH[$2]}"
}

job_ref() { printf '%s/jobs/%s' "${NS}" "$1"; }

valid_job() { [[ "$1" =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]]; }

valid_holder() { [[ -n "$1" && "$1" != *$'\n'* && "$1" != *$'\r'* ]] && valid_utf8 "$1"; } # one UTF-8 line, stored without normalization

valid_note() { [[ "$1" != *$'\n'* && "$1" != *$'\r'* ]] && valid_utf8 "$1"; } # one UTF-8 line; empty means no note

valid_ttl() { # VAR value: VAR = the value as a decimal number of seconds; 1 unless it is digits only and positive (010 is ten, never octal eight)
  decimal_uint "$1" "$2" && [[ "${!1}" != 0 ]]
}

valid_oid() { [[ "$1" =~ ^[0-9a-f]{40}([0-9a-f]{24})?$ ]]; }

path_error() { # detail -> a usage error line on stderr (the caller returns 2)
  local _j1
  json_str _j1 "$1"
  printf '{"event":"error","reason":"usage","detail":%s}\n' "${_j1}" >&2
}

normalize_path() { # -> prints the lexical form, or returns 2 with the reason on stderr
  # Policy, stated: leading ./, empty segments (//) and single-dot segments are
  # removed; absolute paths and .. segments are refused; case, symlinks and hard
  # links are NOT resolved. A trailing / is kept: dir/ is a prefix that covers
  # every path under it; dir is the directory entry itself, a different key.
  local p="$1" part parts=() raw_parts=() IFS='/' prefix=''
  valid_utf8 "${p}" || {
    path_error 'a path must be valid UTF-8'
    return 2
  }
  [[ "${p}" == */ ]] && prefix='/'
  [[ "${p}" == /* ]] && {
    path_error "${p}: paths are repo-relative"
    return 2
  }
  [[ "${p}" == *$'\n'* ]] && {
    path_error 'a path with a newline is not supported'
    return 2
  }
  [[ -n "${p}" ]] || { # before the split: bash < 4.4 calls an empty array unbound under set -u
    path_error 'an empty path'
    return 2
  }
  read -r -a raw_parts <<<"${p}" # split on / without globbing: * ? [ ] are bytes of the name
  for part in "${raw_parts[@]}"; do
    [[ -z "${part}" || "${part}" == '.' ]] && continue
    [[ "${part}" == '..' ]] && {
      path_error "${p}: no .. components"
      return 2
    }
    parts+=("${part}")
  done
  ((${#parts[@]} > 0)) || {
    path_error 'an empty path'
    return 2
  }
  printf '%s%s' "${parts[*]}" "${prefix}"
}

is_prefix() { [[ "$1" == */ ]]; } # a normalised path that names everything under it

covers() { # a b -> 0 when a is a prefix lock holding b (never itself)
  is_prefix "$1" && [[ "$2" == "$1"?* ]]
}

ancestors_v() { # VAR path: set VAR to the prefixes above a normalised path, shortest first, newline separated (a/b/c.md -> a/ a/b/; a/b/ -> a/; c.md -> nothing)
  local _an_p="$2" _an_acc='' _an_out='' _an_seg
  _an_p="${_an_p%/}"
  if [[ "${_an_p}" != */* ]]; then
    printf -v "$1" ''
    return 0
  fi
  _an_p="${_an_p%/*}"
  while [[ -n "${_an_p}" ]]; do
    _an_seg="${_an_p%%/*}"
    if [[ "${_an_seg}" == "${_an_p}" ]]; then _an_p=''; else _an_p="${_an_p#*/}"; fi
    _an_acc+="${_an_seg}/"
    _an_out+="${_an_acc}"$'\n'
  done
  printf -v "$1" '%s' "${_an_out%$'\n'}"
}

dir_ref() { # VAR prefix: the directory token ref for a prefix; every claim that touches the directory moves it, so a
  local _dr # prefix claim's scan of what is under it and a path claim's check of what is above it cannot both be stale
  path_ref _dr "$2" || return 1
  printf -v "$1" '%s/dirs/%s' "${NS}" "${_dr##*/}"
}
