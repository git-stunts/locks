# ---------------------------------------------------------------- record validation
# Validate the authority attached to a ref, not every blob: directory and
# semaphore generation tokens are opaque. Doctor uses the same decoder but
# reports findings instead of refusing the snapshot.

RECORD_ERROR=''
record_invalid() {
  RECORD_ERROR="$1"
  return 1
}

validate_record() { # oid lock|meta|slot: parsed values are safe before arithmetic
  local oid="$1" role="$2" schema key value numbers paths p
  parse_record "${oid}"
  RECORD_ERROR="${R_INVALID[${oid}]:-}"
  [[ -z "${RECORD_ERROR}" ]] || return 1
  case "${role}" in
    lock)
      schema="${SCHEMA}"
      numbers='claimed expires family'
      ;;
    meta)
      schema="${SEM_SCHEMA}"
      numbers='capacity created'
      ;;
    slot)
      schema="${SLOT_SCHEMA}"
      numbers='claimed expires'
      if [[ "${R_FIELD["${oid} schema"]:-}" == "${WEIGHTED_SLOT_SCHEMA}" ]]; then
        schema="${WEIGHTED_SLOT_SCHEMA}"
        numbers+=' count'
      elif [[ -n "${R_FIELD["${oid} count"]+x}" ]]; then
        record_invalid 'an unweighted slot record declares a count'
        return 1
      fi
      ;;
    *)
      record_invalid 'unknown record role'
      return 1
      ;;
  esac
  [[ "${R_FIELD["${oid} schema"]:-}" == "${schema}" ]] || {
    record_invalid "expected schema ${schema}"
    return 1
  }
  for key in ${numbers}; do
    value="${R_FIELD["${oid} ${key}"]:-}"
    # Lock records from 0.2.x and earlier omit family. They also omit acquisition, which
    # was added in 0.3.1, so this zero default does not admit them: they fail on acquisition
    # below. The offline recovery decision allows removing them once expired
    # (docs/decisions/offline-recovery.md).
    [[ "${role}" == lock && "${key}" == family && -z "${R_FIELD["${oid} family"]+x}" ]] && value=0
    decimal_uint value "${value}" || {
      record_invalid "invalid ${key}"
      return 1
    }
    [[ "${key}" != capacity || "${value}" != 0 ]] || {
      record_invalid 'capacity must be positive'
      return 1
    }
    if [[ "${key}" == count ]] && ((value < 2 || value > SLOT_COUNT_MAX)); then
      record_invalid 'invalid weighted slot count'
      return 1
    fi
    R_FIELD["${oid} ${key}"]="${value}"
  done
  if [[ "${role}" != lock ]]; then
    valid_job "${R_FIELD["${oid} semaphore"]:-}" || {
      record_invalid 'invalid semaphore'
      return 1
    }
  fi
  if [[ "${role}" != meta ]]; then
    valid_job "${R_FIELD["${oid} job"]:-}" || {
      record_invalid 'invalid job'
      return 1
    }
    valid_holder "${R_FIELD["${oid} holder"]:-}" || {
      record_invalid 'invalid holder'
      return 1
    }
    valid_holder "${R_FIELD["${oid} acquisition"]:-}" || {
      record_invalid 'invalid acquisition'
      return 1
    }
  fi
  if [[ "${role}" == lock ]]; then
    value="${R_FIELD["${oid} parent"]:-}"
    [[ -z "${value}" ]] || valid_job "${value}" || {
      record_invalid 'invalid parent'
      return 1
    }
    valid_note "${R_FIELD["${oid} note"]:-}" || {
      record_invalid 'invalid note'
      return 1
    }
    paths="${R_PATHS[${oid}]:-}"
    [[ -n "${paths}" ]] || {
      record_invalid 'no paths'
      return 1
    }
    while IFS= read -r p; do
      [[ -n "${p}" ]] || {
        record_invalid 'empty stored path'
        return 1
      }
      # Stored paths must already be lexical keys; do not glob or normalize
      # them against the reader's working directory.
      case "/${p}/" in
        //* | *//*/* | */./* | */../*)
          record_invalid 'invalid stored path'
          return 1
          ;;
        *) ;;
      esac
    done <<<"${paths}"
  elif [[ -n "${R_PATHS[${oid}]:-}" ]]; then
    record_invalid 'unexpected paths'
    return 1
  fi
  return 0
}

validate_snapshot() {
  local ref oid role rest name job
  local -A checked=()
  for ref in "${!REF_OID[@]}"; do
    oid="${REF_OID[${ref}]}"
    case "${ref}" in
      "${NS}"/jobs/* | "${NS}"/paths/*) role=lock ;;
      "${NS}"/dirs/*) continue ;; # opaque historical directory tokens are not authority
      "${NS}"/sem/*)
        # Split at the first / after the name: a glob such as sem/*/meta
        # would also match the slot ref of a job named meta.
        rest="${ref#"${NS}"/sem/}"
        case "${rest#*/}" in
          meta) role=meta ;;
          slots/*) role=slot ;;
          gen) continue ;;
          *) store_error "${ref}: unknown semaphore entry" ;;
        esac
        ;;
      *) store_error "${ref}: unknown state entry" ;;
    esac
    if [[ -z "${checked["${oid} ${role}"]+x}" ]]; then
      validate_record "${oid}" "${role}" || store_error "${ref}: record ${oid}: ${RECORD_ERROR}"
      checked["${oid} ${role}"]=1
    fi
    case "${ref}" in
      "${NS}"/jobs/*)
        [[ "${R_FIELD["${oid} job"]}" == "${ref#"${NS}"/jobs/}" ]] || store_error "${ref}: record names a different job"
        ;;
      "${NS}"/sem/*)
        rest="${ref#"${NS}"/sem/}"
        name="${rest%%/*}"
        [[ "${R_FIELD["${oid} semaphore"]}" == "${name}" ]] || store_error "${ref}: record names a different semaphore"
        if [[ "${role}" == slot ]]; then
          job="${rest#*/slots/}"
          [[ "${R_FIELD["${oid} job"]}" == "${job}" ]] || store_error "${ref}: record names a different job"
        fi
        ;;
      *) ;;
    esac
  done
  validate_relations
}
