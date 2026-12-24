# ---------------------------------------------------------------- store, main

cmd_store() {
  local _j1 objects=''
  if (($# == 1)) && [[ "$1" == --objects ]]; then
    objects_json_v objects # opt-in: counting reads every object, which in self mode is the whole project
    objects=",\"objects\":${objects}"
  else
    (($# == 0)) || usage
  fi
  json_str _j1 "${STORE}"
  printf '{"store":%s,"source":"%s","self":%s%s}\n' "${_j1}" "${STORE_SOURCE}" "${STORE_SELF}" "${objects}"
}

command_args() { # cmd args...: refuse a malformed command; parsers set globals, and nothing here reads the store
  local cmd="$1"
  shift
  case "${cmd}" in
    claim) claim_args "$@" ;;
    release) release_args "$@" ;;
    extend) extend_args "$@" ;;
    show | ttl) job_arg "$@" ;;
    sem) sem_args "$@" ;;
    check)
      (($# > 0)) || usage
      paths_valid "$@"
      ;;
    batch)
      (($# == 0)) || usage
      batch_args # stdin holds the records
      ;;
    sweep | doctor) (($# == 0)) || usage ;;
    store) (($# == 0)) || { (($# == 1)) && [[ "$1" == --objects ]]; } || usage ;;
    migrate) migrate_args "$@" ;;
    recover) recover_args "$@" ;;
    gc) gc_args "$@" ;;
    *) ;; # list is parsed above; with checks every argument itself before it resolves the store
  esac
}

scan_command_help() {
  local with_option='' a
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
    claim | batch | release | check | list | sweep | store | show | ttl | extend | with | sem | doctor | migrate | recover | gc) ;;
    *) usage ;;
  esac
  scan_command_help "$@"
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
  command_args "${cmd}" "$@"                             # every argument error comes before the store is discovered, created or read
  case "${cmd}" in recover | gc) no_init=1 ;; *) ;; esac # the offline assertion holds, and a missing store is never created
  [[ "${cmd}" == with ]] || resolve_store "${no_init}"
  # The first read is in this shell, so subshells inherit it instead of re-reading.
  if [[ "${cmd}" == sem && "${SA_VERB}" == acquire ]]; then
    GIT_ADMISSION_BUDGET=1 ensure_snapshot
  else
    case "${cmd}" in store | migrate | with | recover | gc) ;; *) ensure_snapshot ;; esac
  fi
  "cmd_${cmd}" "$@"
}

main "$@"
