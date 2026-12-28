#!/usr/bin/env bash
# Copies the standard library of Goose from the commit that library/UPSTREAM names, or from another
# one, and lists its files in src/library.rs.
#
#   crates/frigg-scip-goose/update-library.sh [<commit>]
#
# Needs git and rustfmt. Raise the VERSION in src/lib.rs when the library changed.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
library="$here/library"
source="$(mktemp -d)"
trap 'rm -rf "$source"' EXIT

field() { sed -n "s/^$1: //p" "$library/UPSTREAM"; }

directory="$(field directory)"
git init --quiet "$source"
git -C "$source" remote add origin "$(field repository)"
git -C "$source" fetch --quiet --depth 1 --filter=blob:none origin "${1:-$(field commit)}"
git -C "$source" checkout --quiet FETCH_HEAD -- "$directory" LICENSE

rm "$library"/*.goose
cp "$source/$directory"/*.goose "$source/LICENSE" "$library/"
sed -i.old "s/^commit: .*/commit: $(git -C "$source" rev-parse FETCH_HEAD)/" "$library/UPSTREAM"
rm "$library/UPSTREAM.old"

{
  echo '//! The standard library of Goose, which `update-library.sh` copies from the compiler.'
  echo
  echo 'pub const FILES: &[(&str, &str)] = &['
  for file in "$library"/*.goose; do
    name="$(basename "$file")"
    echo "    (\"<library>/$name\", include_str!(\"../library/$name\")),"
  done
  echo '];'
} >"$here/src/library.rs"
rustfmt --edition 2024 "$here/src/library.rs"
