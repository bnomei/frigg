#!/usr/bin/env bash
# Regenerates crates/grammars/blood from the grammar inside anomalyco/blood, and fetches `std.sig`, the
# public declarations of the standard library, from a Blood release.
#
#   crates/cli/vendor-grammars/tree-sitter-blood/update.sh [commit [release]]
#
# Without arguments it rebuilds what crates/grammars/blood/UPSTREAM and the UPSTREAM file here pin.
# Needs git, cargo, npx, curl and sha256sum.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../../../.." && pwd)"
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
echo "Updated the Blood grammar, and std.sig from $release. Now raise the version in crates/cli/src/languages/blood/scip.rs and run: cargo test -p frigg blood"
