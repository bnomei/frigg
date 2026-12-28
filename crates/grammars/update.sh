#!/usr/bin/env bash
# Regenerates grammar crates from the C parsers that their UPSTREAM files name.
#
#   crates/grammars/update.sh                       every grammar, at its pinned commit
#   crates/grammars/update.sh <language>            one grammar, at its pinned commit
#   crates/grammars/update.sh <language> <commit>   one grammar, moved to another commit
#
# Needs git and cargo, and npx for a grammar whose UPSTREAM names a generator, because that repository
# does not contain its parser.c.
#
# External scanners are translated by hand. When upstream's scanner is no longer the one that scanner.rs
# was translated from, this prints what changed and fails. Carry the change over to scanner.rs, then set
# `scanner-commit` in UPSTREAM to the new commit.
#
# When UPSTREAM has a line `grammar`, grammar.js is ours, made from the file of upstream named there. The
# parser is then generated from ours, and a change upstream is carried over by hand like one of the
# scanner. To change such a grammar, edit grammar.js and run this without a commit.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

field() { sed -n "s/^$2: //p" "$here/$1/UPSTREAM"; }

fetch() { git -C "$1" fetch --quiet --depth 1 --filter=blob:none origin "$2"; }

update() {
  local language="$1" crate="$here/$1" source="$work/$1"
  local commit="${2:-$(field "$1" commit)}" generator directory grammar scanner translated from to
  generator="$(field "$language" generator)"
  grammar="$(field "$language" grammar)"
  scanner="$(field "$language" scanner)"

  git init --quiet "$source"
  git -C "$source" remote add origin "$(field "$language" repository)"
  fetch "$source" "$commit"
  commit="$(git -C "$source" rev-parse FETCH_HEAD)"

  if [[ -n "$generator" ]]; then
    while read -r directory; do
      git -C "$source" checkout --quiet "$commit" -- "$directory"
      if [[ -n "$grammar" ]]; then
        [[ -e "$source/$directory/tree-sitter.json" ]] ||
          git -C "$source" checkout --quiet "$commit" -- tree-sitter.json
        cp "$crate/grammar.js" "$source/$directory/"
      fi
      (cd "$source/$directory" && npx --yes "$generator" generate --abi 15)
    done < <(field "$language" directory)
  fi
  while read -r from to; do
    [[ -n "$generator" ]] || git -C "$source" checkout --quiet "$commit" -- "$from"
    cargo run --quiet --release --manifest-path "$here/../../Cargo.toml" -p frigg-grammar-convert -- \
      "$source/$from" "$crate/$to"
  done < <(field "$language" parser)
  while read -r from to; do
    git -C "$source" checkout --quiet "$commit" -- "$from"
    cp "$source/$from" "$crate/$to"
  done < <(field "$language" copy)
  sed -i.old "s/^commit: .*/commit: $commit/" "$crate/UPSTREAM" && rm "$crate/UPSTREAM.old"

  if [[ -n "$scanner" ]]; then
    translated="$(field "$language" scanner-commit)"
    [[ "$translated" == "$commit" ]] || fetch "$source" "$translated"
    if ! git -C "$source" --no-pager diff --exit-code "$translated" "$commit" -- "$scanner" \
      ${grammar:+"$grammar"}; then
      echo "$language: upstream changed $scanner${grammar:+ or $grammar}. Carry it over to" \
        "$crate/src/scanner.rs${grammar:+ or $crate/grammar.js}, then set scanner-commit in UPSTREAM" \
        "to $commit." >&2
      return 1
    fi
  fi
}

if [[ $# -gt 0 ]]; then
  update "$@"
else
  for upstream in "$here"/*/UPSTREAM; do
    update "$(basename "$(dirname "$upstream")")"
  done
fi
