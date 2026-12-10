#!/usr/bin/env bash
# Probe a main push, or check again with publication credentials before tagging.
set -euo pipefail

repository=${GITHUB_REPOSITORY:?}

read_existing_release() {
  local status=0 tag=${1} releases
  git ls-remote --exit-code --refs origin "refs/tags/${tag}" >/dev/null || status=$?
  case "${status}" in
    0)
      echo "${tag} already exists; nothing to release"
      already_exists=true
      return
      ;;
    2) ;;
    *)
      echo "could not check the remote tag ${tag} (git exit ${status})" >&2
      exit 2
      ;;
  esac

  # Require a successful list read. A denied or partly successful lookup
  # cannot establish that the tag has no release.
  releases="$(gh api --paginate "repos/${repository}/releases?per_page=100" --jq '.[].tag_name')" || exit 2
  if grep -Fxq -- "${tag}" <<<"${releases}"; then
    echo "${tag} already has a release; nothing to release"
    already_exists=true
  elif [[ $? -eq 1 ]]; then
    already_exists=false
  else
    echo "could not check the release list for ${tag}" >&2
    exit 2
  fi
}

# Exit 1 for a known existing tag or release, and 2 for a failed lookup.
if [[ ${1:-} == release-is-absent ]]; then
  read_existing_release "${2}"
  [[ ${already_exists} == false ]]
  exit
fi

source_sha=${GITHUB_SHA:?}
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

read_existing_release "${tag}"
if [[ ${already_exists} == true ]]; then
  echo 'needed=false' >>"${output}"
else
  echo "Release candidate ${tag} at ${source_sha}"
  printf 'needed=true\nversion=%s\nsource=%s\ntag=%s\n' "${version}" "${source_sha}" "${tag}" >>"${output}"
fi
