#!/bin/sh
# Run the diagnostics even when one of the tools under test is missing.
export LC_ALL=C
failures=0
row() {
  found=$(printf '%s' "$2" | command -p tr '\n\r\t' '   ')
  printf '%-13s %-42s %-15s %s\n' "$1" "${found:-unknown}" "$3" "$4"
  if [ "$4" = fail ]; then failures=$((failures + 1)); fi
}
version() {
  name=$1 floor=$2 pattern=$3 status=fail
  if ! command -v "${name}" >/dev/null; then
    row "${name}" missing "${floor}" fail
    return
  fi
  if output=$("${name}" --version 2>&1); then
    parsed=$(printf '%s\n' "${output}" | command -p sed -nE "1s/${pattern}/\1.\2/p")
    if [ -n "${parsed}" ]; then
      if command -p awk -v v="${parsed}" -v f="${floor}" 'BEGIN {
        split(v,a,"[.]"); split(f,b,"[.]");
        exit !(a[1]+0 > b[1]+0 || (a[1]+0 == b[1]+0 && a[2]+0 >= b[2]+0))
      }'; then status=ok; fi
      output=${parsed}
      if [ "${name}" = python3 ] && [ "${status}" = ok ] && ! python3 -IB -c 'import fcntl, subprocess' 2>/dev/null; then
        status=fail
        output="${output} (runner imports unavailable)"
      fi
    fi
  fi
  row "${name}" "${output}" "${floor}" "${status}"
}
# Query available bytes directly so device and mount names never enter the calculation.
space() {
  name=$1 path=$2 status=fail found=unknown
  shift 2
  if available=$("$@" python3 -IB -c 'import shutil, sys; print(shutil.disk_usage(sys.argv[1]).free // 1024)' "${path}" 2>/dev/null) && printf '%s\n' "${available}" | command -p grep -Eq '^[0-9]{1,18}$'; then
    found="${available} KiB"
    if [ "${available}" -ge 52428800 ]; then status=ok; fi
  fi
  row "${name}" "${found}" '50 GiB' "${status}"
}
printf '%-13s %-42s %-15s %s\n' prerequisite found required result
version bash 4.4 '^GNU bash, version ([0-9]{1,9})\.([0-9]{1,9})([.( [:space:]]|$).*'
version git 2.39 '^git version ([0-9]{1,9})\.([0-9]{1,9})([.[:space:]]|$).*'
version python3 3.7 '^Python ([0-9]{1,9})\.([0-9]{1,9})([.[:space:]]|$).*'
ps_status=fail
if ! command -v ps >/dev/null; then
  groups=missing
elif groups=$(ps -o pgid= -o tpgid= -p "$$" 2>/dev/null) && printf '%s\n' "${groups}" | command -p grep -Eq '^[[:space:]]*[0-9]+[[:space:]]+-?[0-9]+[[:space:]]*$'; then
  ps_status=ok
fi
row ps "${groups}" pgid+tpgid "${ps_status}"
docker_status=fail
if ! command -v docker >/dev/null; then
  daemon=missing
elif daemon=$(docker info --format '{{.ServerVersion}}' 2>/dev/null) && [ -n "${daemon}" ]; then
  docker_status=ok
else
  daemon=unavailable
fi
row docker "${daemon}" daemon "${docker_status}"
space host-space "$0"
worker=git-locks-tests
if [ -n "${GIT_LOCKS_DOCKER_SLOT+x}" ]; then worker=${worker}-${GIT_LOCKS_DOCKER_SLOT}; fi
if [ "${docker_status}" = ok ] && printf '%s\n' "${worker}" | command -p grep -Eq '^git-locks-tests(-[1-9])?$' \
  && identity=$(docker container inspect --format '{{index .Config.Labels "git-stunts.locks.tests"}} {{.Id}}' "${worker}" 2>/dev/null) \
  && [ "${identity%% *}" = 1 ] && printf '%s\n' "${identity#* }" | command -p grep -Eq '^[0-9a-f]{64}$'; then
  space docker-space / docker exec "${identity#* }"
else
  row docker-space unknown '50 GiB' fail
fi
physical_directory() (
  case $1 in
    /*) directory=$1 ;;
    *) directory=./$1 ;;
  esac
  CDPATH="" cd -P "${directory}" 2>/dev/null && printf '%s.' "${PWD}"
)
prefix=${PREFIX-${HOME}/.local}
prefix_bin=${prefix%"${prefix##*[!/]}"}/bin
physical_bin=$(physical_directory "${prefix_bin}") || physical_bin=''
path_status=fail
remaining=${PATH}:
while [ -n "${remaining}" ]; do
  entry=${remaining%%:*}
  if [ "${entry%"${entry##*[!/]}"}" = "${prefix_bin}" ] || { [ -n "${physical_bin}" ] && entry_dir=$(physical_directory "${entry:-.}") && [ "${entry_dir}" = "${physical_bin}" ]; }; then
    path_status=ok
    break
  fi
  remaining=${remaining#*:}
done
row prefix-bin "${prefix_bin}" 'on PATH' "${path_status}"
script_dir=$(command -p dirname "$0") || exit 1
# shellcheck source=scripts/hooks/lint-versions.sh
. "${script_dir}/hooks/lint-versions.sh"
unset SHELLCHECK_OPTS
for tool in shellcheck shfmt; do
  case "${tool}" in
    shellcheck) required=${required_shellcheck} ;;
    *) required=${required_shfmt} ;;
  esac
  if ! command -v "${tool}" >/dev/null; then
    row "${tool}" missing "${required}" fail
  elif output=$("${tool}" --version 2>/dev/null) && [ -n "${output}" ]; then
    case "${tool}" in
      shellcheck) output=$(printf '%s\n' "${output}" | command -p sed -n 's/^version: //p') ;;
      *) output=${output#v} ;;
    esac
    if [ "${output}" = "${required}" ]; then status=ok; else status=fail; fi
    row "${tool}" "${output}" "${required}" "${status}"
  else
    row "${tool}" unavailable "${required}" fail
  fi
done
printf '%d prerequisite(s) failed\n' "${failures}"
[ "${failures}" -eq 0 ]
