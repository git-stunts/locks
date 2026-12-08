#!/usr/bin/env bash
# Probe a main push, or check the remote tag again immediately before publication.
set -euo pipefail

read_remote_tag() {
  local status=0
  git ls-remote --exit-code --refs origin "refs/tags/${1}" >/dev/null || status=$?
  case "${status}" in
    0)
      echo "${1} already exists; nothing to release"
      tag_present=true
      ;;
    2) tag_present=false ;;
    *)
      echo "could not check the remote tag ${1} (git exit ${status})" >&2
      exit 2
      ;;
  esac
}

if [[ ${1:-} == tag-is-absent ]]; then
  read_remote_tag "${2}"
  [[ ${tag_present} == false ]]
  exit
fi

source_sha=${GITHUB_SHA:?}
repository=${GITHUB_REPOSITORY:?}
output=${GITHUB_OUTPUT:?}
checkout=$(git rev-parse --verify HEAD)
if [[ ${checkout} != "${source_sha}" ]]; then
  echo "release checkout does not match ${source_sha}" >&2
  exit 1
fi
version="$(git show "${source_sha}:bin/git-locks" | sed -n "s/^VERSION='\(.*\)'$/\1/p")"
if ! [[ "${version}" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "invalid VERSION in bin/git-locks at ${source_sha}" >&2
  exit 1
fi
tag="v${version}"

read_remote_tag "${tag}"
if [[ ${tag_present} == true ]]; then
  echo 'needed=false' >>"${output}"
  exit 0
fi
# Require a successful list read. A denied or partly successful lookup
# cannot establish that the tag has no release.
releases="$(gh api --paginate "repos/${repository}/releases?per_page=100" --jq '.[].tag_name')"
if grep -Fxq -- "${tag}" <<<"${releases}"; then
  echo "${tag} already has a release; nothing to release"
  echo 'needed=false' >>"${output}"
elif [[ $? -eq 1 ]]; then
  echo "Release candidate ${tag} at ${source_sha}"
  printf 'needed=true\nversion=%s\nsource=%s\ntag=%s\n' "${version}" "${source_sha}" "${tag}" >>"${output}"
else
  echo "could not check the release list for ${tag}" >&2
  exit 1
fi
