#!/usr/bin/env bash
# Run the release Futura suite and refresh the `slo_search_text_vs_rg` Markdown
# snapshot via FUTURA_SLO_OUT. Warm `search_text` p95 on the small fixture must
# not exceed 250 ms. The baseline requires `rg` on PATH; the ratio is informational.
#
# Usage:
#   scripts/futura_slo_probe.sh [OUTPUT_MD]
#   scripts/futura_slo_probe.sh crates/cli/assets/futura-slo-snapshot.md
#   cargo futura-bench   # equivalent release bench (alias)

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/crates/cli/assets/futura-slo-snapshot.md}"

cd "$ROOT"
export FUTURA_SLO_OUT="$OUT"

echo "Running head-to-head probe (release futura_bench)..."
echo "FUTURA_SLO_OUT=$FUTURA_SLO_OUT"

cargo test -p frigg --features futura-bench --test futura_bench --release -- --nocapture

echo "Wrote/updated: $OUT"
