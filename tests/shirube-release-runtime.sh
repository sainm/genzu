#!/usr/bin/env bash
# Acceptance of the reference application's behavior, not an AI evaluation.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
samples=${GENZU_SHIRUBE_DIR:-"$here/../../genzu-samples"}
commit=d38a623de7ee6dfa9e052cd9c8de5a34613c77fd
if ! git -C "$samples" cat-file -e "$commit^{commit}"; then
  printf 'A genzu-samples checkout with %s is required; set GENZU_SHIRUBE_DIR.\n' "$commit" >&2
  exit 1
fi
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
git -C "$samples" archive "$commit" samples/shirube | tar -xf - -C "$tmp"
project="$tmp/samples/shirube"
target="$project/shirube-web/src/test/java/dev/genzu/shirube/ShirubeOptionalFindingRuntimeTest.java"
cp -- "$here/fixtures/ShirubeOptionalFindingRuntimeTest.java" "$target"
maven_args=()
if [[ ${MAVEN_OFFLINE:-0} == 1 ]]; then
  maven_args+=(-o)
fi
if [[ -n ${MAVEN_REPO_LOCAL:-} ]]; then
  maven_args+=("-Dmaven.repo.local=$MAVEN_REPO_LOCAL")
fi
"${MAVEN_BIN:-mvn}" "${maven_args[@]}" -B -f "$project/pom.xml" -pl shirube-web -am \
  -Dtest=ShirubeOptionalFindingRuntimeTest -Dsurefire.failIfNoSpecifiedTests=false test
