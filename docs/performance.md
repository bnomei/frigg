# Frigg performance SOP

Make the same answer cheaper. Start with Rust, then Blood, then Python. Check all three when changing shared parsing, indexing, storage or serving code. Run independent experiments on separate machines so builds do not compete with measurements.

## Pick a workload and freeze the answers

Use the [proving ground](../scripts/proving_ground/README.md) and its [pinned checkouts](../scripts/proving_ground/corpora.json). Keep source checkouts, binaries, profiles and recordings out of Git. The harness resets its clones. Never point it at a working repository.

| Target | Primary workload | Control |
| --- | --- | --- |
| Rust | Ruff, full index and a cross-file edit | bat, small and unchanged |
| Blood | Blood compiler, full index and a changed declaration | BloodDB, mixed languages |
| Python | ComfyUI, member lookup and type inference | Django, imports and aliases |
| Shared server | Concurrent searches during edits and branch switches | Single-client replay, then 15 minutes idle |

Record the base commit, toolchain, CPU, thread count, corpus revision and provider settings. Build with `cargo build --release --locked -p frigg` and save the executable outside `target/` before editing. Use the same build profile and environment for each candidate. Isolate `HOME` and `PATH` as the harness does so installed generators cannot silently replace the built-ins.

## Run a bounded loop

1. Choose one metric: time to the first usable index, full index time, edit-to-correct-answer latency, warm query latency or process memory. Profile a release run on the real workload. Count work, allocations or bytes when wall time alone cannot explain the cost.
2. Remove one source of work. Keep ranking weights, tie-breaks, limits, fallback behavior and memory budgets fixed. Do not skip files or suppress diagnostics to improve timings.
3. Run the affected package tests. For resolver changes compare the live SCIP documents by path on fresh, edited and restored trees. An [incremental index](../crates/cli/src/mcp/server/precise_graph/own_index.rs) can retain superseded bytes in `index.scip`. Compare ordered MCP answers, including locations, scores, totals and completeness. Investigate drift before timing. Never add an accepted difference to make a performance change pass.
4. Alternate base and candidate order for at least ten pairs on an otherwise idle machine. Reset only disposable indexes between fresh runs. Time `init` and `index` separately and together, then `index --changed` after a real edit and with no edit. Report medians and spread. For queries report p95 as well. For memory record peak RSS, post-churn RSS and RSS after idle eviction separately from SQLite file size.
5. Commit a change only when its gain repeats beyond noise and the controls show no material regression. Drop losing changes and record why. Re-profile the winner before choosing another target. At two hours, stop if gains have flattened. Continue only for a measured lead and stop experimenting by three hours. A negative result is useful; do not ship an unproven patch.

## Check the combined build

Use `BASE` for the saved release executable. Start with one corpus while iterating. Before merging, compare the quick tier, the affected larger repositories and the local semantic lane. `--drift` also prints work counters and rounded score differences. The quick tier does not cover Blood, Goose or Rattle. Select those corpora explicitly with a baseline that supports them.

Prepare [external SCIP fixtures](../scripts/proving_ground/README.md#ask-from-many-sessions-at-once) once with `uv run scripts/proving_ground/proving.py scip`. Without them the comparison skips the external SCIP phase and the default stress check cannot run.

```sh
P=scripts/proving_ground/proving.py
BIN=target/release/frigg
uv run "$P" check --base "$BASE" --candidate "$BIN" --drift
uv run "$P" check --base "$BASE" --candidate "$BIN" --corpus ruff --corpus anomalyco/blood --corpus ComfyUI --jobs 1
uv run "$P" check --base "$BASE" --candidate "$BIN" --corpus aardappel/goose --corpus anthropics/rattle --jobs 1
uv run "$P" check --base "$BASE" --candidate "$BIN" --semantic --fresh-only --corpus gson --corpus cligen --corpus frp
uv run "$P" places --binary "$BIN" --corpus bat
uv run "$P" stress --binary "$BIN"
```

For [timings](../scripts/proving_ground/README.md#time-a-patch), use `bench` and `bench-report`. Check the sample counts: time and memory limits can end a run early. The full-index measurement times `index` **after** `init`, not both commands together. Measure their combined wall time separately.

For shared changes, `proving.py gate --base <recording-directory>` takes a saved recording, **not** the `BASE` executable. It runs formatting, Clippy, all-target tests on stable and Rust 1.92, the [release Futura suite](futura-operator.md#frigg-futura-bench), a release build, stress, places and answer comparisons. Run doctests and the supported platform checks separately. Check the complete patch against the original base again; isolated speedups need not add up.

Report the workload, median and range, secondary costs, answer comparison, rejected experiments and remaining risk with each patch. Show changed answers separately for approval if a useful idea needs a behavior change.
