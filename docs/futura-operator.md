# Futura operator runbook

Use this runbook to check how agents choose tools, verify claims and recover
from missing or stale results. See the [search skill](../skills/frigg-first-code-search/SKILL.md)
for the agent instructions, the [reference](reference.md) for tool parameters and
the [operator runbook](operator-runbook.md) for server, index and watch diagnostics.

Frigg provides source discovery, navigation and bounded reads. Use host tools to
edit files, build, run tests and work with Git. Check `tools/list` in the client
doing the work: a parent agent's connection does not establish that a child has one.

---

## Path-class and positive fallback matrix

Use this when deciding “Frigg, direct read, or shell?”

### Path classes (indexed surfaces)

Frigg classifies repository-relative paths roughly as:

| `path_class` | Typical paths | Prefer |
| --- | --- | --- |
| `runtime` | `src/**`, `crates/*/src/**`, `app/**`, supported root source files | Search and read with Frigg for implementation questions |
| `support` | `tests/**`, `examples/**`, `vendor/**`, `node_modules/**`, `generated/**`, `resources/views/**` | Frigg when indexed; shell for unindexed files or build artifacts |
| `project` | manifests (`Cargo.toml`, …), configs, docs/skills when **not** gitignored | Frigg search when indexed; `read_file` when path known |
| *unindexed / generated* | `target/**`, `.frigg/**`, `.git/**`, gitignored trees | Shell / direct disk — not Frigg search |

[Path classification](../crates/cli/src/path_class.rs) is a heuristic, not an
ignore rule. Check [search scope](#default-path_regex-for-implementation-questions)
before concluding that a file or symbol is missing.

### Positive fallback matrix

| Class | Always shell / host | Frigg or direct-read | Never shell as trust patch |
| --- | --- | --- | --- |
| **Git** | `git status`, `git diff`, commit, branch, merge | — | — |
| **Build / test / package manager** | command **output** and logs | — | — |
| **Generated / ignored dirs** | `target/**`, build out, ignored trees | — | — |
| **Live-disk after write** | When freshness is not proven: **touched paths only** | Frigg after watch / reindex ready | Repo-wide `rg` “to verify” |
| **Authored manifests / config** | — | Prefer Frigg `search_text` / `read_file` when indexed; direct read if path known or unindexed | Whole-repo shell grep for a known file path |
| **Project docs / fixtures** | — | Frigg when indexed; direct read when path known or gitignored | Shell-confirming an explainable Frigg zero on indexed source |
| **Newly created files** | — | Direct read until watch confirms ingestion; then Frigg | Assuming index is fresh without `workspace` when search looks wrong |
| **Indexed runtime source** | Only if Frigg unregistered / unavailable | `search_*`, nav, `read_match` / `read_file` | Parallel shell grep in the same turn as Frigg; “confirm” scoped zero without stale/unindexed reason |
| **References / call graph** | — | `find_references`, `incoming_calls`, … when anchor exists | Shell `rg` as the primary reference pass when Frigg is healthy |

```text
BAD:  Frigg search_text zero under path_regex=^crates/ → shell rg to “double-check”
GOOD: trust scope/index diagnostics (or workspace gate) → broaden scope / adopt / wait / live-read touched paths only

BAD:  hybrid rank-1 → answer
GOOD: hybrid → search_symbol / search_text → read_match

BAD:  parallel shell grep + Frigg on indexed src in one turn
GOOD: search_batch or parallel Frigg probes only
```

---

## Proof vs citation vs evidence packet

For navigation or `impact_bundle`, copy the selected row's `target_ref` unchanged
into `target`. Do not mix it with a symbol or location. For proof, read the source.

### Proof read (internal understanding)

```text
search_* / nav hit
  → read_match(result_handle, match_id)   # same response only
  → read_file(path, start_line, end_line) when no handle
```

- Text mode omits line prefixes. Bounded windows join lines with LF and omit the final terminator. For original line endings, use a whole-file `read_file` on UTF-8 text.
- `match_id` is valid **only** with its own `result_handle` from the **same** call.
- In `impact_bundle`, use the **section's** handle. `proof_targets_truncated` means some `next_actions` shortcuts were omitted, not that rows were dropped. Check each section's `execution`, `trust` and `completeness` separately.
- Do not answer or edit from hybrid rank alone; exact pivot + proof window first.

### Citation read

```text
read_file(path, start_line, end_line, presentation_mode=json)
  → use start_line / end_line in the citation fence

read_match(result_handle, match_id, presentation_mode=citation)
  → LINE|content with 1-based line numbers
```

Both `read_file` and `read_match` support `text`, `json` and `citation`.

### Evidence packet (review / security / multi-claim)

For multi-finding reports, give each claim a path and line range. Assemble the
packet yourself: `frigg://policy/evidence-packet.json` is a template, not a tool.

```json
{
  "claims": [
    {
      "claim": "catalog_entries registers callable operations",
      "tool": "search_symbol",
      "path": "src/catalog/mod.rs",
      "start_line": 40,
      "end_line": 72,
      "match_id": "symbols:m1",
      "result_handle": "..."
    }
  ]
}
```

Prefer Frigg handles over shell transcripts as witnesses.

| Need | Branch |
| --- | --- |
| Understand behavior before edit | Proof (`read_match` → `read_file`) |
| Cite lines to the user | Citation (`presentation_mode=json` or `citation`) |
| Multi-claim review / security report | Evidence packet of path/line witnesses |

---

## Workspace gate, not preamble

Skip preflight when results are from the expected checkout and the index is ready.
For an unexpected zero, wrong root or uncertain freshness, check `workspace` with
`{}` or the known `repository_id`. [Open by path](operator-runbook.md#select-the-repository)
only when needed. Reuse the ID and keep any `close_key` private. Each sessionless
opening that returns a key needs its own close call.

Check `index_hint` first: during indexing, symbol search and navigation can be incomplete
even with `freshness.snapshot.state=ready`. Otherwise follow `freshness.post_edit.strategy`.
The older `recommended_action`, `gate_hint` and `fresh_enough_for` fields summarize freshness.
Read the three state axes before choosing a recovery, then inspect `dirty_scope`,
`changed_paths_since_snapshot`, and any matching `tool_capabilities` row. Capability rows state
the source basis, availability, path scope, and required recovery for a particular tool/path, so
they override an aggregate inference when they are present:

| Authoritative state | Action |
| --- | --- |
| `snapshot.state=ready`, `dirty_scope=clean` | Use the snapshot on HTTP **or** stdio. Do not wait. |
| Ready, dirty, leased `debouncing` / `refreshing` | `wait_for_refresh`: wait briefly, then recheck `workspace` by ID. |
| Ready, dirty, `continuous.can_converge_by_waiting=false` | Read touched paths directly. If `dirty_scope=unknown_repository_dirtiness`, do not assume any other path is fresh. |
| `snapshot.state=missing`, `uninitialized` or `error` | Opening the repository by path can create a missing index. If it remains unusable, run `frigg index`. |
| `snapshot.state=detached` | Select or open the repository. |
| `snapshot.state=unavailable` | Restore Frigg/service state before retrying. |

When recovery includes `next_actions`, call the named MCP tool with its exact
arguments. After an edit, rerun the original search or navigation call before using
`read_match` as proof. See [watch and storage recovery](operator-runbook.md#watch-and-storage-recovery)
if the index stays stale.

---

## `.gitignore` behavior

Frigg follows `.gitignore` and `.ignore`. A nested checkout opened as its own root
uses its own ignore rules. An ordinary subdirectory inherits its parent's rules.

### What operators must know

1. **Ignored paths are absent from indexed search.** A file can exist on disk
   and still never appear in `search_text` / `search_symbol` / `list_files` hits.
2. **Check exceptions.** This repository's [`.gitignore`](../.gitignore) excludes
   `/docs/*` but allows `performance.md`, `portable-cache.md` and `reference.md`.
   The two operator runbooks still match the exclusion. Inspect the rule even for a
   tracked file with `git check-ignore -v --no-index docs/futura-operator.md`.
3. **When to direct-read:** known path on disk that is ignored or not yet
   ingested; small config/manifest by path; post-create before watch.
4. **When not to shell-grep the whole repo:** indexed runtime source while Frigg
   is healthy — use scoped Frigg tools instead.
5. **How to include research paths intentionally:**
   - stop ignoring the path (adjust `.gitignore` / `.ignore`), **or**
   - move content under an indexed tree, **or**
   - keep it ignored and **direct-read** / shell only for those paths.
6. **Hidden is not ignored.** Set `include_hidden=true` on `list_files` or
   `search_text` to include hidden paths. Ignore rules still apply, and `.git/`
   and `.frigg/` stay excluded.

```text
Default to path_regex under runtime roots for code questions.
Search docs or research notes only when the task is about docs.
If the path is ignored by .gitignore, use direct read or adjust ignore rules.
```

---

## Default `path_regex` for implementation questions

Prefer **repo runtime roots**, not unscoped whole-tree probes:

| Layout | Prefer |
| --- | --- |
| Typical app (`src/`) | `path_regex='^src/'` (or tighter, e.g. `^src/catalog/`) |
| This Frigg monorepo | `path_regex='^crates/'` (often `^crates/cli/src/`) |
| Multi-root / framework | Real runtime dirs (`app/`, `lib/`, `packages/*/src/`, …) |

Without `path_class`, `search_symbol` searches runtime first and widens only
when there is no runtime match. Use `path_class=any` to include tests alongside
runtime matches. For `search_text`, use `path_regex` or `glob`, not `path_class`.

In `search_batch`, put filters on individual probes. Text accepts `path_regex`,
`glob`, `include_hidden` and `pattern_type`; symbol accepts `path_regex` and
`path_class`. Hybrid takes none of these. An unsupported filter rejects the
whole batch before any probe runs.

---

## `frigg adopt`: default vs `--policy expanded`

Preview [client-specific setup](reference.md#4-add-client-configuration) with
`frigg adopt --client amp --dry-run`, substituting your client. Check for skipped
skill copies and any separate MCP registration step. To select project files directly:

```bash
# Preview
frigg adopt --target agents-md --target mcp-project --dry-run

# Default: lightweight AGENTS pointer → skill owns detail
frigg adopt --target agents-md --target mcp-project

# Opt-in: compact in-repo routing policy (picker + shell→Frigg one-liners)
frigg adopt --target agents-md --policy expanded
```

| Policy | Asset | Content |
| --- | --- | --- |
| **Default** (omit `--policy`) | `crates/cli/assets/frigg-directive.md` | Lightweight Frigg-first pointer to `frigg-first-code-search` skill; no full scenario tables |
| **`expanded`** | `crates/cli/assets/frigg-directive-expanded.md` | Compact picker + shell→Frigg one-liners + short fallback boundary; still points at skill for full cards |

Use `--check` for CI drift checks, `--uninstall` to remove managed entries and
`--force` to replace a diverged MCP entry. The `hook` target is opt-in, not part
of `--all`.

Managed MCP JSON entries use **loopback HTTP only** (`type: http`, default
`http://127.0.0.1:37444/mcp`) — keep `frigg serve` running for shared clients.
`frigg adopt` does **not** write stdio `command` Frigg entries for managed MCP
targets (stdio remains available for manual single-client configs).

Loopback HTTP enables watch by default. Stdio defaults to `off`; explicit
`--watch-mode auto` or `--watch-mode on` enables it. On either transport, check
`workspace` for the repository's actual watch lease and freshness.

## Local routing stats

Opt-in, process-local only (no cloud telemetry):

```bash
FRIGG_ROUTING_STATS=1 frigg serve
# MCP resource: frigg://stats/routing
# Or query the running HTTP server from another terminal:
frigg stats
frigg stats --json
```

The counters cover tool calls by name, zero-hit recoveries, recoveries issued,
handle failures and workspace gate uses. They are shared across sessions in the
server process and reset on restart. They do not count an agent's shell commands.

---

## `frigg-futura-bench`

The [harness](../crates/cli/tests/futura_bench.rs) exercises the in-process MCP
handlers, not the HTTP wire protocol. It uses a Frigg-shaped repository, a
synthetic fixture and PHP, TypeScript and Python examples. Set
`FUTURA_BENCH_DOGFOOD_ROOT` only for a trusted Frigg checkout where the suite
can write `.frigg/`. Install `rg` for the comparison baseline.

```bash
cargo test -p frigg --features futura-bench --test futura_bench -- --nocapture
cargo futura-bench  # release, including the latency gate
```

The [release gate](../crates/cli/tests/futura_bench/slo.rs) requires warm
`search_text` p95 **at or below 250 ms** on the small synthetic fixture. Debug
requires p95 below two seconds. The ratio to a fresh `rg` subprocess is
informational, not a pass condition. This is not a large-repository benchmark.

The [CI job](../.github/workflows/ci.yml) uploads the release run's JSON summary
(`FUTURA_BENCH_OUT`) and Markdown snapshot (`FUTURA_SLO_OUT`). To write a local
snapshot, run `scripts/futura_slo_probe.sh [OUTPUT_MD]`. Omitting the path
overwrites `crates/cli/assets/futura-slo-snapshot.md`.

### After tool, recovery or policy changes

1. Check skill routing with `cargo test -p frigg --test futura_routing_scorecard`.
2. Check mixed and stale handles with `cargo test -p frigg --test tool_handlers handles_futura`.
3. Review zero-hit recovery, hybrid-to-source follow-ups and representative language results.
   Extend the [fixtures and checks](../crates/cli/tests/futura_bench/) for changed behavior.
4. Run the debug and release commands above. For comparisons on real repositories,
   follow the [performance SOP](performance.md).
