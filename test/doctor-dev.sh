#!/usr/bin/env bash
# Stub programs expand their own arguments. Negative cases inspect function return codes explicitly.
# shellcheck disable=SC2016,SC2310
set -eu
shopt -s inherit_errexit
source scripts/require-docker.sh
root=${PWD}
scratch=$(mktemp -d)
mkdir -p "${scratch}/bin" "${scratch}/home" "${scratch}/prefix/bin"
cd "${scratch}/home"
stub() {
  printf '#!/bin/sh\n%s\n' "$2" >"${scratch}/bin/$1"
  chmod +x "${scratch}/bin/$1"
}
stub bash 'echo "GNU bash, version ${BASH_SAMPLE-4.4}.0(1)-release"'
stub git 'echo "git version ${GIT_SAMPLE-2.39.0}"'
stub python3 'case "$1" in --version) echo "Python ${PY_SAMPLE-3.7}";; -IB) case "$3" in *disk_usage*) echo "${HOST_FREE-52428800}"; exit 0;; esac; test "${PY_CAPABLE-yes}" = yes;; *) exit 2;; esac'
stub ps 'test "$1" = -o && echo "${PS_SAMPLE-1 -1}"'
stub df 'echo "Filesystem 1024-blocks Used Available Capacity Mounted on"; echo "//server/Team Share 99999999 1 ${HOST_FREE-52428800} 1% /Volumes/Team 1 2 52428800 1% /Archive"'
stub docker 'case "$*" in
  "info --format {{.ServerVersion}}") test "${DAEMON-up}" = up && echo 27.0;;
  "container inspect "*) echo "${OWNER_SAMPLE-1} aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";;
  "exec aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa python3 -IB -c "*disk_usage*" /") test "${BACKEND-known}" = known && echo "${VM_FREE-52428800}";;
  *) exit 2;;
esac'
stub shellcheck 'if [ "${SHELLCHECK_OPTS-}" = --help ]; then echo usage; else echo "version: ${SC_SAMPLE-0.9.0}"; fi'
stub shfmt 'echo "v${FMT_SAMPLE-3.6.0}"'
doctor() {
  env -u GIT_LOCKS_DOCKER_SLOT HOME="${scratch}/home" PREFIX="${DOCTOR_PREFIX-${scratch}/prefix}" PATH="${scratch}/bin:${BIN_PATH-${scratch}/prefix/bin}" LC_ALL=C /bin/bash "${root}/scripts/doctor-dev.sh"
}
before=$(ls -a)
report=$(doctor)
row() {
  printf '%s\n' "${report}" | grep -E "^$1[[:space:]].*$2$" >/dev/null || {
    echo "${report}" >&2
    exit 1
  }
}
for name in bash git ps python3 docker host-space docker-space prefix-bin shellcheck shfmt; do row "${name}" ok; done
report=$(SHELLCHECK_OPTS=--help doctor)
row shellcheck ok
if report=$(SC_SAMPLE=0.11.0 FMT_SAMPLE=3.14.1 doctor); then exit 1; fi
row shellcheck '0.11.0[[:space:]]+0.9.0[[:space:]]+fail'
row shfmt '3.14.1[[:space:]]+3.6.0[[:space:]]+fail'
report=$(DOCTOR_PREFIX="${scratch}/prefix///" BIN_PATH="${scratch}/prefix/bin//" TMPDIR=/dev/null doctor)
row prefix-bin ok
row host-space ok
row docker-space ok
ln -s "${scratch}/prefix/bin" "${scratch}/prefix-alias"
report=$(DOCTOR_PREFIX="${scratch}/prefix/." BIN_PATH="${scratch}/prefix-alias" doctor)
row prefix-bin ok
after=$(ls -a)
[[ ${after} == "${before}" ]]
report=$(BASH_SAMPLE=5.2 GIT_SAMPLE=2.100.1 PY_SAMPLE=3.13 HOST_FREE=52428801 VM_FREE=52428801 doctor)
if report=$(BASH_SAMPLE=4.3 GIT_SAMPLE=2.38.9 PY_SAMPLE=3.6 HOST_FREE=52428799 VM_FREE=52428799 BIN_PATH=/other PS_SAMPLE=1 doctor); then exit 1; fi
for name in bash git python3 host-space docker-space prefix-bin ps; do row "${name}" fail; done
if report=$(GIT_SAMPLE=nonsense DAEMON=down doctor); then exit 1; fi
row git '.*nonsense.*fail'
row docker fail
if report=$(BACKEND=unknown doctor); then exit 1; fi
row docker-space '.*unknown.*fail'
if report=$(OWNER_SAMPLE=other PY_CAPABLE=no doctor); then exit 1; fi
row docker-space '.*unknown.*fail'
row python3 fail
make_bin=$(command -v make)
report=$(cd "${root}" && PATH="${scratch}/bin:/bin" "${make_bin}" PREFIX= doctor-dev)
row prefix-bin '/bin[[:space:]]+on PATH[[:space:]]+ok'
spaced_prefix="${scratch}/Git Locks"
(cd "${root}" && make PREFIX="${spaced_prefix}" install)
[[ -x "${spaced_prefix}/bin/git-locks" ]]
report=$(DOCTOR_PREFIX="${spaced_prefix}" BIN_PATH="${spaced_prefix}/bin" doctor)
row prefix-bin ok
(cd "${root}" && make PREFIX="${spaced_prefix}" uninstall)
[[ ! -e "${spaced_prefix}/bin/git-locks" ]]
mv "${scratch}/bin/docker" "${scratch}/docker"
if report=$(doctor); then exit 1; fi
row docker '.*missing.*fail'
# Compare the actual floor columns with the install requirements, including a mutated README.
report=$(PATH="${scratch}/bin:${scratch}/prefix/bin" PREFIX="${scratch}/prefix" /bin/bash "${root}/scripts/doctor-dev.sh" || :)
floors_match() {
  for tool in Bash Git; do
    floor=$(awk -v tool="${tool,,}" '$1 == tool {print $(NF-1)}' <<<"${report}")
    grep -Fq "**${tool} ${floor}+**" "$1" || return 1
  done
}
floors_match "${root}/README.md"
sed 's/\*\*Git 2\.39+\*\*/**Git 2.38+**/' "${root}/README.md" >"${scratch}/changed"
if floors_match "${scratch}/changed"; then exit 1; fi
mv "${scratch}/bin/bash" "${scratch}/bash"
if report=$(cd "${root}" && PATH="${scratch}/bin" "${make_bin}" doctor-dev); then exit 1; fi
row bash '.*missing.*fail'
for name in git ps python3 host-space shellcheck shfmt; do row "${name}" ok; done
for name in docker docker-space prefix-bin; do row "${name}" fail; done

echo "Guarded Linux worker, installed tools:"
(cd "${root}" && make doctor-dev) || :
