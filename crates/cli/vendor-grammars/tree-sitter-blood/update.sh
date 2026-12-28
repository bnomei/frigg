#!/usr/bin/env bash
# Regenerates crates/grammars/blood from the grammar inside anomalyco/blood.
#
#   crates/cli/vendor-grammars/tree-sitter-blood/update.sh [commit]
#
# Without a commit it rebuilds the one pinned in crates/grammars/blood/UPSTREAM. Needs git, cargo and npx.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
"$root/crates/grammars/update.sh" blood "$@"
echo "Updated the Blood grammar. Now run: cargo test -p frigg blood"
