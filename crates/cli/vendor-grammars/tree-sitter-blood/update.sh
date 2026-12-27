#!/usr/bin/env bash
# Regenerates the vendored Blood parser from the grammar inside anomalyco/blood.
#
#   crates/cli/vendor-grammars/tree-sitter-blood/update.sh [commit]
#
# Without a commit it rebuilds the one pinned in UPSTREAM. Needs git and npx. The generate command is
# the one upstream's sync-tree-sitter workflow runs. The anomalyco/tree-sitter-blood mirror is not used
# because it lags behind the language.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repository="https://github.com/anomalyco/blood"
commit="${1:-$(sed -n 's/^commit: //p' "$here/UPSTREAM")}"
cli="tree-sitter-cli@0.25.3"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
git -C "$work" init --quiet
git -C "$work" fetch --quiet --depth 1 --filter=blob:none "$repository" "$commit"
commit="$(git -C "$work" rev-parse FETCH_HEAD)"
git -C "$work" -c "remote.origin.url=$repository" -c remote.origin.promisor=true \
  checkout --quiet "$commit" -- LICENSE editors/tree-sitter

(cd "$work/editors/tree-sitter" && npx --yes "$cli" generate --abi 15)

mkdir -p "$here/src/tree_sitter"
cp "$work/LICENSE" "$here/LICENSE"
cp "$work"/editors/tree-sitter/src/{parser.c,scanner.c} "$here/src/"
cp "$work"/editors/tree-sitter/src/tree_sitter/*.h "$here/src/tree_sitter/"
printf 'repository: %s\npath: editors/tree-sitter\ncommit: %s\ngenerator: %s\n' \
  "$repository" "$commit" "$cli" >"$here/UPSTREAM"
echo "Vendored Blood grammar $commit. Now run: cargo test -p frigg blood"
