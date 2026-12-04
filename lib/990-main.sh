# ---------------------------------------------------------------- store, main

cmd_store() {
  local _j1
  (($# == 0)) || usage
  json_str _j1 "${STORE}"
  printf '{"store":%s}\n' "${_j1}"
}

main() {
  (($# > 0)) || usage
  local cmd="$1" a line no_init=0 clock
  shift
  case "${cmd}" in
    help | --help | -h)
      usage_json line
      printf '%s\n' "${line}"
      exit 0
      ;;
    schema)
      cmd_schema "$@"
      exit 0
      ;;
    version | --version)
      (($# == 0)) || usage
      printf '{"name":"git-locks","version":"%s"}\n' "${VERSION}"
      exit 0
      ;;
    claim | batch | release | check | list | sweep | store | show | ttl | extend | with | sem | doctor | migrate) ;;
    *) usage ;;
  esac
  local with_option=''
  for a in "$@"; do
    if [[ "${with_option}" == --existing-store ]]; then
      with_option=''
      continue
    fi
    [[ "${a}" == '--' ]] && break # what follows belongs to the wrapped command
    if [[ "${a}" == '--help' || "${a}" == '-h' ]]; then
      sub_usage "${cmd}"
      exit 0
    fi
    if [[ "${cmd}" == with ]]; then
      if [[ -n "${with_option}" ]]; then
        with_option=''
      else
        case "${a}" in
          --job | --holder | --ttl | --wait | --parent | --sem | --note | --existing-store) with_option="${a}" ;;
          *) ;;
        esac
      fi
    fi
  done
  if [[ "${cmd}" == list ]]; then
    if (($# == 1)) && [[ "$1" == --no-init ]]; then
      no_init=1
      shift
    fi
    (($# == 0)) || usage
  fi
  [[ "${cmd}" == doctor ]] && DIAGNOSTIC_READ=1
  validate_test_hooks # fail before store discovery, initialization, or instrumentation writes
  if [[ -n "${GIT_LOCKS_CLOCK+x}" ]]; then
    [[ -z "${GIT_LOCKS_NOW+x}" ]] || fail 'GIT_LOCKS_CLOCK and GIT_LOCKS_NOW are mutually exclusive; set one test clock' 2
    clock_file_v clock || fail "${CLOCK_PROBLEM}" 2
  fi
  if [[ -n "${GIT_LOCKS_NOW+x}" ]]; then
    decimal_uint GIT_LOCKS_NOW "${GIT_LOCKS_NOW}" || fail 'GIT_LOCKS_NOW must be a decimal epoch from 0 through 9223372036854775807' 2
  fi
  [[ "${cmd}" == with ]] || resolve_store "${no_init}"
  case "${cmd}" in store | migrate | with) ;; *) ensure_snapshot ;; esac # once, in this shell: subshells inherit it instead of re-reading
  "cmd_${cmd}" "$@"
}

main "$@"
