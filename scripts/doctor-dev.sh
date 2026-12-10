#!/bin/bash
# Use the system Bash to diagnose even a missing or older bash on PATH.
export LC_ALL=C
failures=0
row() {
  local found=$2
  found=${found//$'\n'/ }
  found=${found//$'\r'/ }
  found=${found//$'\t'/ }
  printf '%-13s %-42s %-15s %s\n' "$1" "${found:-unknown}" "$3" "$4"
  if [[ $4 == fail ]]; then failures=$((failures + 1)); fi
}
version() {
  local name=$1 floor=$2 pattern=$3 output major minor status=fail
  if ! command -v "${name}" >/dev/null; then
    row "${name}" missing "${floor}" fail
    return
  fi
  if output=$("${name}" --version 2>&1) && [[ ${output} =~ ${pattern} ]]; then
    major=${BASH_REMATCH[1]}
    minor=${BASH_REMATCH[2]:-0}
    if ((10#${major} > ${floor%%.*} || (10#${major} == ${floor%%.*} && 10#${minor} >= ${floor#*.}))); then status=ok; fi
    if [[ ${name} == python3 && ${status} == ok ]] && ! python3 -IB -c 'import fcntl, subprocess' 2>/dev/null; then
      status=fail
      output+=" (runner imports unavailable)"
    else
      output=${major}.${minor}
    fi
  fi
  row "${name}" "${output}" "${floor}" "${status}"
}
# POSIX df -Pk reports available KiB in field four on GNU and BSD.
space() {
  local name=$1 output available status=fail found=unknown
  local fields='^[[:space:]]*[^[:space:]]+[[:space:]]+[0-9]+[[:space:]]+[0-9]+[[:space:]]+([0-9]{1,18})[[:space:]]+[^[:space:]]'
  shift
  if output=$("$@" 2>/dev/null); then
    if [[ ${output##*$'\n'} =~ ${fields} ]]; then
      available=${BASH_REMATCH[1]}
      found="${available} KiB"
      if ((10#${available} >= 50 * 1024 * 1024)); then status=ok; fi
    fi
  fi
  row "${name}" "${found}" '50 GiB' "${status}"
}
printf '%-13s %-42s %-15s %s\n' prerequisite found required result
version bash 4.4 '^GNU bash, version ([0-9]{1,9})\.([0-9]{1,9})([.( [:space:]]|$)'
version git 2.39 '^git version ([0-9]{1,9})\.([0-9]{1,9})([.[:space:]]|$)'
version python3 3.7 '^Python ([0-9]{1,9})\.([0-9]{1,9})([.[:space:]]|$)'
ps_status=fail
if ! command -v ps >/dev/null; then
  groups=missing
elif groups=$(ps -o pgid= -o tpgid= -p "$$" 2>/dev/null) && [[ ${groups} =~ ^[[:space:]]*[0-9]+[[:space:]]+-?[0-9]+[[:space:]]*$ ]]; then
  ps_status=ok
fi
row ps "${groups}" pgid+tpgid "${ps_status}"
docker_status=fail
if ! command -v docker >/dev/null; then
  daemon=missing
elif daemon=$(docker info --format '{{.ServerVersion}}' 2>/dev/null) && [[ -n ${daemon} ]]; then
  docker_status=ok
else
  daemon=unavailable
fi
row docker "${daemon}" daemon "${docker_status}"
space host-space df -Pk "${BASH_SOURCE[0]}"
worker=git-locks-tests
if [[ -n ${GIT_LOCKS_DOCKER_SLOT+x} ]]; then worker+=-${GIT_LOCKS_DOCKER_SLOT}; fi
if [[ ${docker_status} == ok && ${worker} =~ ^git-locks-tests(-[1-9])?$ ]] \
  && identity=$(docker container inspect --format '{{index .Config.Labels "git-stunts.locks.tests"}} {{.Id}}' "${worker}" 2>/dev/null) \
  && [[ ${identity} =~ ^1[[:space:]]([0-9a-f]{64})$ ]]; then
  space docker-space docker exec "${BASH_REMATCH[1]}" df -Pk /
else
  row docker-space unknown '50 GiB' fail
fi
prefix=${PREFIX:-${HOME}/.local}
prefix_bin=${prefix%"${prefix##*[!/]}"}/bin
path_status=fail
remaining=${PATH}:
while [[ -n ${remaining} ]]; do
  entry=${remaining%%:*}
  if [[ ${entry%"${entry##*[!/]}"} == "${prefix_bin}" ]]; then
    path_status=ok
    break
  fi
  remaining=${remaining#*:}
done
row prefix-bin "${prefix_bin}" 'on PATH' "${path_status}"
for tool in shellcheck shfmt; do
  if ! command -v "${tool}" >/dev/null; then
    row "${tool}" missing 'host hooks' fail
  elif output=$("${tool}" --version 2>/dev/null) && [[ -n ${output} ]]; then
    if [[ ${output} =~ version:[[:space:]]+([^[:space:]]+) ]]; then output=${BASH_REMATCH[1]}; fi
    row "${tool}" "${output}" 'host hooks' ok
  else
    row "${tool}" unavailable 'host hooks' fail
  fi
done
printf '%d prerequisite(s) failed\n' "${failures}"
((failures == 0))
