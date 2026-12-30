#!/usr/bin/env bash
# Regenerate the Blood parser and fetch `std.sig`, the public standard library
# declarations from an anomalyco/blood release.
#
#   crates/frigg-scip-blood/std/update.sh [commit [release]]
#
# The grammar commit defaults to crates/grammars/blood/UPSTREAM. The release
# defaults to the local UPSTREAM pin; changing it records a new archive digest.
# Requires git, cargo, npx, curl and sha256sum.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../../.." && pwd)"
pinned() { sed -n "s/^$1: //p" "$here/UPSTREAM"; }
repository="$(pinned repository)"
release="${2:-$(pinned release)}"

"$root/crates/grammars/update.sh" blood ${1:+"$1"}

# Upstream generates the signatures when it builds a release and does not commit them.
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
curl -fsSL "$repository/releases/download/$release/api-sigs.tar.gz" -o "$work/api-sigs.tar.gz"
commit="$(git ls-remote "$repository" "refs/tags/$release" | cut -f1)"
checksum="$(sha256sum "$work/api-sigs.tar.gz" | cut -d' ' -f1)"
if [ "$release" = "$(pinned release)" ] && [ "$checksum" != "$(pinned api-sigs-sha256)" ]; then
  echo "api-sigs.tar.gz of $release is not the file that UPSTREAM pins" >&2
  exit 1
fi
tar -xzf "$work/api-sigs.tar.gz" -C "$work"
find "$work" -name std.sig -exec cp {} "$here/std.sig" \;
cat >"$here/UPSTREAM" <<PINNED
repository: $repository
release: $release
commit: $commit
api-sigs-sha256: $checksum
PINNED
echo "Updated the Blood grammar and std.sig from $release. Bump the resolver version in crates/frigg-scip-blood/src/scip.rs and run: cargo test -p frigg-scip-blood && cargo test -p frigg blood"
