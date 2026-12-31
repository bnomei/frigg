# Frigg reference

[Quickstart](../README.md#quickstart) · [Client setup](#4-add-client-configuration) · [Repository lifetime](#open-and-close-repositories) · [CLI](#cli-reference) · [MCP tools](#mcp-tool-surface) · [Configuration](#configuration) · [Troubleshooting](#troubleshooting)

## Quickstart

### 1. Install Frigg

Fast path on macOS or GNU/glibc Linux:

```bash
curl -fsSL https://raw.githubusercontent.com/bnomei/frigg/main/scripts/install.sh | sh
```

The installer downloads the matching GitHub Release archive, verifies its `.sha256`, and installs the `frigg` binary to `$HOME/.local/bin` unless `FRIGG_INSTALL_DIR` is set. When `FRIGG_VERSION` is unset, it resolves the latest GitHub Release.

Other install surfaces:

| Channel | Command |
| --- | --- |
| GitHub Release installer | `curl -fsSL https://raw.githubusercontent.com/bnomei/frigg/main/scripts/install.sh \| sh` |
| Cargo prebuilt binary | `cargo binstall frigg` |
| Cargo source fallback | `cargo install frigg` |
| npm wrapper | `npx @bnomei/frigg --version` |
| Docker image | `docker run --rm ghcr.io/bnomei/frigg:latest --version` |
| Scoop | `scoop bucket add frigg https://github.com/bnomei/scoop-frigg && scoop install frigg` |

Prebuilt binaries need no Python runtime or local C compiler. Frigg downloads model files only if you enable local embeddings.

Build from a local checkout:

```bash
git clone https://github.com/bnomei/frigg.git
cd frigg
cargo build --release -p frigg
target/release/frigg --version
```

Frigg's source currently requires Rust 1.92 or newer.

### 2. Index a repository

Run these commands from the repository you want Frigg to index:

```bash
frigg init
frigg index
```

Expected successful output includes:

```text
ok init: complete status=ok
ok index: lexical status=ready
ok index: complete status=ok
```

The server can search from the `lexical` line onward. Navigation indexes can take longer. `workspace` shows a `precise_hint` while the server builds them.

From outside the repository, pass an explicit root:

```bash
frigg init --workspace-root /absolute/path/to/repo
frigg index --workspace-root /absolute/path/to/repo
```

### 3. Choose and start the MCP transport

Frigg supports stdio and HTTP MCP transports. Use this rule before choosing a client config:

| Workflow | Transport |
| --- | --- |
| One local MCP client, no subagents, and the client should own the Frigg process | Stdio |
| More than one client, subagents, shared workflows, or long-running use | HTTP |

Stdio works, but it is a convenience transport for one local client. It is not the best match for Frigg once work becomes shared, long-running, or agentic. A stdio config makes the MCP client spawn and own a Frigg process. Another client or subagent usually means another Frigg process with its own lifecycle, session state, in-memory caches, and access to `.frigg/storage.sqlite3`.

HTTP gives Frigg a shared runtime:

- One endpoint for all clients and subagents. Codex, Claude, Cursor, and worker agents can connect to the same `127.0.0.1:37444/mcp` service instead of each spawning their own Frigg process.
- Warm process state. Repository registry state, runtime task tracking, search/navigation caches, compiled safe-regex caches, and precise graph caches can live in one service process across client sessions.
- Better freshness behavior. `frigg serve` is the long-lived service path, and built-in watch refreshes are designed around that shape. Stdio defaults to an ephemeral profile with watch disabled unless you explicitly opt in.
- Lower local contention. One service coordinates access to `.frigg/storage.sqlite3`; several stdio processes can duplicate work and make SQLite lock contention harder to understand.
- Clearer operations. A single HTTP service has one lifecycle, one log stream, one endpoint, loopback-by-default binding, and optional bearer auth for non-loopback use.

Use stdio only when one local MCP client should launch Frigg directly and no subagent or second client will share the same repository. Use HTTP for normal Frigg use. Stdio is a **valid different contract**, not broken product: when watch is off (stdio transport default), treat post-edit freshness via path-scoped live reads — do not blame ranking or hybrid for stdio-without-watch staleness. Managed `frigg adopt` **writes** HTTP-only MCP server entries (`type: http`); existing hand-written stdio `command` entries are left alone unless you pass `--force`.

For HTTP shared-service mode, run:

```bash
frigg serve
```

By default, `frigg serve` listens on loopback HTTP:

```text
http://127.0.0.1:37444/mcp
```

Keep this process running while clients use Frigg. A server can start without startup roots, and MCP clients can attach repositories later. To preload known repositories at startup:

```bash
frigg serve \
  --workspace-root /absolute/path/to/repo-a \
  --workspace-root /absolute/path/to/repo-b
```

`frigg serve` is the HTTP service path. Do not use it in a stdio MCP config.

### 4. Add client configuration

Use `frigg adopt` to add managed Frigg instructions and MCP config entries to a project. Name the client you use and let Frigg pick its files:

```bash
frigg adopt --client claude --dry-run
frigg adopt --client claude
```

`--client` accepts `claude`, `codex`, `amp`, `cursor`, and `copilot`, is repeatable, and is additive with `--target` and `--skill-provider`. Each client expands to the files it actually reads, plus a copy of the `frigg-first-code-search` skill where the host supports one:

| Client | Managed files | Skill copy | MCP |
| --- | --- | --- | --- |
| `claude` | `CLAUDE.md` | `~/.claude/skills` | from the installed plugin |
| `codex` | `AGENTS.md` | `~/.codex/skills` | `codex mcp add` |
| `amp` | `AGENTS.md` | Amp skills dir | from the bundled skill `mcp.json` |
| `cursor` | `.cursor/rules/frigg.mdc`, `.cursor/mcp.json` | `.cursor/skills` or `~/.cursor/skills` | `.cursor/mcp.json` |
| `copilot` | `.github/copilot-instructions.md` | `.github/skills` or `~/.copilot/skills` | editor-managed |

`--client claude` deliberately does not add `--target mcp-project` or `--target hook`: the Claude skill copy is a skills-directory plugin that already carries both. Combining it with `--all` re-adds the MCP entry and adopt will warn about the duplicate.

To choose files directly instead, `--target` accepts `agents-md`, `claude-md`, `copilot`, `cursor`, `mcp-project`, `mcp-cursor`, and opt-in `hook`:

```bash
frigg adopt --target agents-md --target mcp-project
```

Use `--all` to update every supported non-hook target, `--check` for a CI drift check, `--uninstall` to remove Frigg-managed entries, and `--force` to replace a diverged Frigg MCP JSON entry.

The opt-in `hook` target installs a Claude Code `PreToolUse` hook that reacts when an agent reaches for `Grep`, `Glob`, a whole-file `Read`, or a shell search/read command. `--hook-mode` chooses how firmly it steers:

| Mode | Behavior |
| --- | --- |
| `nudge` (default) | Attaches advisory context naming the Frigg tool that replaces the call. Never blocks, never auto-approves. |
| `ask` | Turns the call into a permission prompt with the same reason. Never `deny`: Frigg cannot serve every case the matcher catches, so you stay able to approve. |

```bash
frigg adopt --target hook --hook-mode ask
```

`--hook-mode` applies to the `hook` target only. The Claude plugin installed by `--client claude` bundles the advisory hook, so pair it with `--target hook` if you want the mode-aware one; adopt warns when a mode you asked for cannot reach the install it would apply to.

Managed markdown defaults to a lightweight Frigg-first pointer to the `frigg-first-code-search` skill. To embed a compact routing policy instead, run:

```bash
frigg adopt --target agents-md --policy expanded
```

The server itself provides the `frigg-first-code-search` skill, in the version that fits it, to clients that load [skills over MCP](https://modelcontextprotocol.io/extensions/skills/overview). opencode loads it, Copilot CLI does with `--experimental`, and Claude Code does in interactive sessions, but not with `claude -p` or the Agent SDK. These clients put the name of the server before the skill, such as `frigg:frigg-first-code-search`, and list an installed copy beside it.

Most clients do not load skills over MCP yet, so `frigg adopt` installs the skill as files. It writes the copy that is built into the `frigg` binary to an existing Amp, Claude, Codex, Cursor, or Copilot skill directory:

```bash
frigg adopt --target agents-md --skill-provider amp
frigg adopt --target agents-md --skill-provider claude
frigg adopt --target agents-md --skill-provider codex
```

`--skill-provider` is additive: Frigg still applies the selected adopt targets, then installs the skill when the provider's parent skill directory exists. It never creates that directory, except `~/.claude/skills` when `~/.claude` exists. Uninstalling the skill also requires the matching `--skill-provider`; plain `--uninstall` removes only managed docs and MCP entries.

The bundled skill includes an Amp-compatible `mcp.json` with a filtered Frigg tool list. Amp users therefore do not need `--target mcp-project` in addition to `--skill-provider amp`; keep `frigg serve` running for the bundled loopback HTTP endpoint.

The managed MCP JSON entries use loopback HTTP, so keep `frigg serve` running while clients use Frigg.

Use `frigg adopt --check` in CI to detect managed-file drift. After updating Frigg, re-run adoption to update the installed skill, reload the client, and confirm the live MCP `tools/list` before relying on a newly added tool.

Manual HTTP configuration for clients that accept JSON:

```json
{
  "mcpServers": {
    "frigg": {
      "transport": "streamable_http",
      "url": "http://127.0.0.1:37444/mcp"
    }
  }
}
```

Manual CLI examples:

```bash
claude mcp add --transport http frigg http://127.0.0.1:37444/mcp
codex mcp add frigg --url http://127.0.0.1:37444/mcp
```

Manual stdio configuration for a single local client:

```json
{
  "mcpServers": {
    "frigg": {
      "command": "frigg",
      "args": ["--workspace-root", "/absolute/path/to/repo"]
    }
  }
}
```

This uses stdio because there is no `serve` subcommand and no `--mcp-http-port`. The MCP client owns the Frigg process lifetime. Use this only for one local client with no subagents; switch to HTTP as soon as another client or subagent needs the same Frigg runtime.

### 5. Use Frigg from an MCP client

The normal MCP loop is:

1. Omit `repository_id` in normal single-repo work. Frigg uses the session default, the only open repository, or auto-adopts a sensible default when possible.
2. Call `workspace` only when you want compact workspace status or need to [open a repository](#open-and-close-repositories).
3. Use `list_files` when you would otherwise run `rg --files`, `find`, or `fd`.
4. Use `workspace` when you need the default repository, known repositories, or runtime task state.
5. Use `search_hybrid` for broad discovery when you do not have an exact string, symbol, or path anchor.
6. Use `search_text` for literal, safe-regex, and `rg`-shaped matches.
7. Use `search_symbol` for known identifiers.
8. Use `search_batch` when you have several search hypotheses and want concurrent probes merged in one call.
9. Use `read_match` when a search or navigation result returned `result_handle` plus `match_id`.
10. Use `read_file` when you already know the canonical repository-relative path.
11. For navigation or impact, copy a row's `target_ref` unchanged into `target`; this preserves the exact selected result. Direct symbol/location inputs remain available for ad-hoc and compatibility calls.
12. Use navigation and structure tools for definitions, references, implementations, calls, outlines, syntax trees, and structural queries. Prefer `impact_bundle` when one target needs combined impact.

Shell replacement map:

| Shell habit | Frigg tool |
| --- | --- |
| `rg --files` | `list_files` |
| `rg -n "text"` | `search_text` |
| `rg -n "foo\|bar"` | `search_text` with `pattern_type=regex` |
| `rg -n "text" path/` | `search_text` with `path_regex` |
| identifier/API/type/class/function lookup | `search_symbol` |
| `cat path` | `read_file` |
| `sed -n '10,80p' path` | `read_file` with `start_line`, `end_line`, or `line_count` |
| follow definitions/references/calls | navigation tools |

`search_text` is the Frigg surface for the same class of code scans agents often run with `rg`: known literals, safe regexes, grouped alternation, `path_regex` narrowing, context windows, per-file limits (`max_count_per_file`), and "which files contain this?" probes with `files_with_matches`. Frigg searches inside its own process, on all threads, and returns repository-scoped matches, canonical paths, `result_handle`, and per-row `match_id` values.

For example, this `rg` scan:

```bash
rg -n 'PathBuf::from\(&.*path\)|Path::new\(&.*path\)|current_dir\(' crates
```

maps to:

```json
{
  "query": "PathBuf::from\\(&.*path\\)|Path::new\\(&.*path\\)|current_dir\\(",
  "pattern_type": "regex",
  "path_regex": "^crates/.*\\.rs$",
  "context_lines": 1,
  "limit": 100
}
```

Use shell only for git state and diffs, non-code files, build/test output, generated or unindexed files, explicit live-disk verification, ripgrep-specific flags outside `search_text`, or unavailable Frigg results. When shell finds relevant code, return to Frigg for `read_match`, `read_file`, symbols, or navigation when possible.

### Open and close repositories

What clients share depends on the transport and on their MCP version:

| Client | Open repositories | Result handles |
| --- | --- | --- |
| Stdio, any version | Belong to the process, which serves one client | Last for 5 minutes, up to 64 results |
| HTTP, MCP `2025-11-25` or older | Belong to the client's session | Last for 5 minutes, up to 64 results per session |
| HTTP, MCP `2026-07-28` | Shared by all clients of this version | Last until the file changes, no call has used the repository for 15 minutes, the repository closes, or the server restarts |

For all clients, a repository that no call has used for 15 minutes gives its caches back, which can be hundreds of megabytes. Edits and index runs do not count as use. While a session has the repository open, its watcher goes on and the index stays up to date. The next call loads the caches again and takes up to about a second longer in a large repository.

MCP `2026-07-28` has no sessions, so every HTTP request stands alone:

- A call that names no repository uses the only open one. When several are open, it fails and lists up to ten of them. An absolute `path` names the repository that contains it.
- `workspace` with a `path` opens a repository for all of these clients and returns a `close_key`. Open a repository once, use its `repository_id` after that, and pass the `close_key` to `workspace` at the end. The repository closes when every client that opened it has closed it.
- Repositories from `--workspace-root` stay open and have no `close_key`. Neither has the Git repository that the server was started in, which opens when a call needs a repository and no client has opened one.
- After 15 minutes without a call, a repository also loses its watcher, because nobody has to close it. The next call starts the watcher again.
- A search stops when its client closes the connection.

### Bounded-result truth and continuation

Every bounded collection now carries a `completeness` envelope. Read it before treating an
empty or short page as absence:

- `unit` says what one returned row represents; `returned` is the number of rows in this
  **page**; `total`, when present, is the exact cardinality for the normalized request and mode.
  A missing `total` means Frigg could not prove exhaustive coverage—it is never a lower bound.
- `complete=true` means the collection is exhaustive: it has an exact total and no continuation,
  truncation, or incomplete reason. A final continuation page may therefore be complete even
  when its page-local `returned` is smaller than the request-wide `total`.
- `truncated=true` means a deliberate bound omitted otherwise qualifying rows. Inspect typed
  `truncation_reasons` such as `page_limit`, `per_file_limit`, `top_k_limit`, `child_limit`, or
  `merge_page_limit`. `incomplete_reasons` instead explain coverage Frigg cannot prove, such as
  diagnostics, unreadable candidates, ranked discovery, or partial/heuristic navigation.
- A non-empty opaque `completeness.continuation` is the canonical way to fetch the next
  exhaustive page. It is v2, bound to the session if there is one, the request, the tool and the
  repository snapshot, and must be sent
  back as `continuation`; a changed request or repository produces structured scope or stale
  recovery. Do not combine it with a legacy `resume_from` cursor. Valid legacy cursors remain
  accepted during the compatibility window, but Frigg emits v2 continuation as canonical output.

For example, use the returned v2 token without changing behavior-affecting inputs:

```json
{
  "query": "ResultCompleteness",
  "path_regex": "^crates/",
  "limit": 20,
  "continuation": "<opaque token from completeness.continuation>"
}
```

`search_text.total_matches` remains the exact **raw occurrence** count when coverage is
complete. It is intentionally separate from `completeness.total`, whose `unit` follows the row
shape: occurrence rows normally, file rows for `files_with_matches=true` or
`collapse_by_file=true`, and capped occurrence rows after `max_count_per_file` is applied.
`count_only=true` intentionally returns no `matches[]`; read `total_matches` and
`completeness` instead. Similarly, `find_references.total_matches` is the known pre-page
active-mode reference total, not the length of the current page.

`search_hybrid` is ranked discovery rather than exhaustive retrieval: its completeness truth is
`total` absent, `complete=false`, `incomplete_reasons` including `ranked_discovery`, and no
exhaustive continuation. Treat a top-k truncation as a ranked candidate list, then pivot to
exact text, symbol, or navigation tools for proof. `search_batch` exposes completeness for each
`probe_summary` row and for the merged result; `impact_bundle` does the same for each included
section and its aggregate, so child limits or incomplete coverage cannot be hidden.

Example prompts:

- "Where is authentication bootstrapped?"
- "Show me implementations of `ProviderInterface`."
- "Who calls `handleWebhook`?"
- "Which files are relevant to the checkout flow?"

See the [search skill](../skills/frigg-first-code-search/) for examples and the [operator runbook](operator-runbook.md) for diagnosis.

### Executable follow-ups

Follow-up actions are authoritative in `next_actions`. Execute the named existing MCP tool with
the exact `arguments` object; Frigg has no generic executor or automatic chaining endpoint. Use
role, order, and dependencies to choose a legal sequence, subject to host authorization. Compact
and full responses carry identical executable action data. Stale or mixed proof handles require
rerunning the typed origin producer and selecting a fresh `match_id`; never reuse the old match.
`suggested_next` is a deprecated lossy projection kept for at least two minor releases.

### Workspace freshness and transports

`workspace.freshness` is the authoritative freshness contract. It separates:

- `snapshot.state`: whether the indexed snapshot is usable (`ready` is independent of watch activity);
- `continuous`: watch state plus `can_converge_by_waiting`;
- `post_edit.strategy`: the safe next step after edits.
- `dirty_scope` and `changed_paths_since_snapshot`: whether the snapshot differs and which known paths need special handling;
- `tool_capabilities`: per-tool freshness rows with the source basis, availability, path scope, and any required recovery.

For a clean `ready` snapshot, use indexed Frigg tools on both HTTP and stdio; do not wait for a
watch. For known dirty paths, use `wait_for_refresh` only when a leased watch is actually
`debouncing` or `refreshing`. In `mode_off`, `no_lease`, `retry_backoff`, `blocked`, or
`notify_degraded`, waiting is not a recovery: use live-disk reads for touched paths while keeping
the snapshot for unaffected paths. If a watcher sees `.frigg/` or its database disappear, it
queues one database rebuild after the usual debounce delay. If a session still has the repository
open, the next watched source edit also restores missing built-in navigation indexes that were
active. Until then, navigation can return heuristic answers. If recovery fails, fix the reported
problem and run `frigg index` from the CLI. MCP exposes no public reindex tool.
When a requested tool or path has a capability row, use that row as the more specific decision
instead of inferring safety from the aggregate state alone.

```json
// HTTP: shared runtime and leased watch can refresh queued edits.
{ "freshness": { "snapshot": { "state": "ready" }, "continuous":
  { "state": "refreshing", "can_converge_by_waiting": true }, "post_edit":
  { "strategy": "wait_for_refresh" } } }

// Stdio is valid for a local client; its default watch is often off.
{ "freshness": { "snapshot": { "state": "ready" }, "continuous":
  { "state": "mode_off", "can_converge_by_waiting": false }, "post_edit":
  { "strategy": "use_live_disk_for_touched_files" } } }
```

Use the exact callable `next_actions` returned by recovery where present; `suggested_next` and
legacy workspace fields are compatibility projections retained for at least two minor releases.
After changing a touched path, do not use an old `read_match` proof pair: rerun its producer and
use the new `result_handle` + `match_id`.

### Follow a result with `target_ref`

For navigation, the preferred flow is **search → copy a row's `target_ref` → call navigation or
impact**. A target is an opaque identity, so send it unchanged rather than reconstructing a name
or coordinate. For example, a search or navigation row can include this result-match target:

```json
{
  "target_ref": {
    "kind": "result_match",
    "result_handle": "rh_01",
    "match_id": "m_01",
    "target_scope": "018f3f9c4a1b7e28a9c2d4e6f8012345"
  }
}
```

Use it unchanged with any navigation consumer:

```json
{
  "target": {
    "kind": "result_match",
    "result_handle": "rh_01",
    "match_id": "m_01",
    "target_scope": "018f3f9c4a1b7e28a9c2d4e6f8012345"
  }
}
```

This works for `go_to_definition`, `find_references`, `find_declarations`,
`find_implementations`, `incoming_calls`, `outgoing_calls`, and `impact_bundle`. The optional
top-level `repository_id` is only an assertion: it may match the target's repository, but a
different value returns `TARGET_REPOSITORY_MISMATCH`. Do not combine `target` with `symbol`,
`path`, `line`, or `column`; that returns `CONFLICTING_TARGET_INPUT`. Without `target`, those
direct inputs keep their existing ad-hoc/compatibility behavior and ambiguity handling.

`result_match` is scoped to its observed source anchor and to the session that got it, or
[without sessions](#open-and-close-repositories) to the running server. Its `target_scope` is an
opaque correlation value, **not an authentication credential**. A target from another session
returns `TARGET_SCOPE_MISMATCH`; stale handles or proof anchors must be
reissued by rerunning the producer and selecting a fresh row. Frigg does not retain historical
source for target navigation.

Every handle-bound row, including a symbol row, emits the `result_match` target above. Frigg also
accepts this repository/corpus-scoped stable target when a caller already has a stable symbol
identity:

```json
{
  "target": {
    "kind": "stable_symbol",
    "repository_id": "repo_01",
    "stable_symbol_id": "sym_01",
    "snapshot_token": "snapshot_01"
  }
}
```

This target stays in its embedded repository even when multiple repositories expose the same
symbol. It resolves only against that repository's current symbol corpus. If the corpus changed,
refresh the symbol search and use its new target (`STALE_TARGET_SNAPSHOT`); an absent repository
or symbol returns `REPOSITORY_NOT_FOUND` or `TARGET_NOT_FOUND`.

`impact_bundle` accepts exactly one of legacy non-empty `symbol` or `target`. With a supplied
target, Frigg resolves it once and passes that selected identity to the child impact computations;
it does not rerank names or choose a first match. Legacy `symbol` requests remain valid, but
same-rank candidates surface normal disambiguation instead of silently picking one.

### Build an evidence trail

Frigg returns handles, recovery hints, and citation-ready source windows so an agent can move from discovery to proof without reconstructing file coordinates by hand:

- Multi-hypothesis probes: `search_batch` (concurrent merge of several search probes).
- Impact navigation: `impact_bundle` when one symbol needs defs/refs/calls together.
- Revision-bound proof pairs: a `result_handle` + `match_id` only works together and proves the source revision observed when that pair was issued. `read_match` rejects changed, deleted, or unverifiable source with `STALE_PROOF_ANCHOR`; it never substitutes current bytes as historical proof.
- Structured zero-hit / recovery fields, explicit `STALE_HANDLE`, `MIXED_HANDLE`, and `STALE_PROOF_ANCHOR` failures, plus workspace freshness gates (dirty paths, path-scoped live-disk when needed).
- Citation-friendly reads: `presentation_mode=citation` on `read_file` / `read_match` (`LINE|content`).
- Local routing stats: start the HTTP service with `FRIGG_ROUTING_STATS=1 frigg serve`, then run `frigg stats` or read `frigg://stats/routing`.

If a proof pair returns `STALE_PROOF_ANCHOR`, rerun the originating search or navigation tool and use the newly issued pair. Use `read_file` only when current live content is what you need; it cannot refresh historical proof. Keep each `match_id` paired with the `result_handle` from the same call, and never retry an old handle after editing a source path.

Use `search_batch` when several independent hypotheses should run together. It accepts two to eight text, symbol, or hybrid probes, executes them concurrently, and returns deduplicated matches plus a result handle when matches exist:

```json
{
  "probes": [
    { "id": "type", "kind": "symbol", "query": "PaymentService" },
    { "id": "config", "kind": "text", "query": "payment.provider" },
    { "id": "flow", "kind": "hybrid", "query": "where payment processing starts" }
  ],
  "limit": 20
}
```

Batch merge is fixed: responses report `merge_strategy="reciprocal_rank_fusion"` and
`merge_algorithm_version`; there is no selectable merge strategy in the public schema. Every
merged row carries `evidence` (probe id, kind, and one-based child rank), `consensus_count`,
`rrf_score`, and derived `match_strength`. Read that evidence rather than comparing raw scores
from different search kinds: rows order by consensus, then equal-weight reciprocal-rank fusion,
then derived text/symbol/hybrid strength and stable coordinates. `probe_summary[].trust` labels
the child substrate independently of `probe_summary[].completeness`; aggregate `completeness`
also preserves child and merge-page omissions. Reuse an opaque batch `continuation` only with the
same normalized request and snapshots. The old `merge="rank_by_probe_hit_strength"` spelling is
accepted only as a two-minor-release compatibility input, normalizes to RRF, and emits a
`compatibility_note`; new requests must omit it.

`impact_bundle` is target-first. Prefer a copied `target_ref`; legacy common-name `symbol`
requests can return structured ambiguity and then run no child section. Read `sections[]` as the
authoritative envelope: each section has `section`, `execution`, `trust`, `completeness`, rows,
and row-bound `proof_targets`. `execution` distinguishes `included`, `omitted_by_policy`, and
`not_run_target_unresolved`; it is not truncation or an exact zero. `trust` is independently
`resolved_target`, `exact_literal_text`, or `navigation { mode }`. `proof_targets[].action_id`
selects the exact canonical `next_actions[]` replay for that section row. `include_test_mentions=true`
searches test directories and test files for literal substrings. For example, `ByApp` also
matches `ByAppName`. Use `search_text` with `word=true` to check whole names or to find inline
tests in other files. Use `outgoing_calls` separately to see what the selected symbol calls.

Use `impact_bundle` when you already know the symbol and need its references, callers, and implementations in one response:

```json
{
  "symbol": "PaymentService",
  "path_class": "runtime",
  "include_implementations": true
}
```

Follow either result with `read_match` and request `presentation_mode=citation` when the final answer needs `LINE|content` evidence.

Related contracts and operator guidance:

- [Search skill](../skills/frigg-first-code-search/)
- [Optional harness templates](../policy-pack/frigg-harness/)
- [Runtime and policy diagnostics](operator-runbook.md)

## CLI reference

| Command | Purpose |
| --- | --- |
| `frigg` | Start the MCP server over stdio when no subcommand and no HTTP port are provided. |
| `frigg serve` | Start the shared MCP service over loopback HTTP by default. |
| `frigg adopt` | Add or remove managed Frigg entries in agent docs and MCP configs. |
| `frigg init` | Create `.frigg/storage.sqlite3` and the data for precise navigation, without filling the search index. |
| `frigg index` | Scan files, refresh the local search index, and refresh semantic rows when semantic runtime is enabled. |
| `frigg index --changed` | Recheck files changed since the last index. |
| `frigg hash` | Print the stable CI cache fingerprint as `frigg-hash=<hex>`. |
| `frigg cache make` | Create portable `frigg-cache.zip` from local SQLite, semantic, and SCIP state. |
| `frigg cache load` | Validate and load `frigg-cache.zip` into the current checkout. |
| `frigg context` | Summarize context-efficiency JSONL logs when logging is enabled. |
| `frigg stats` | Show local opt-in routing stats when `FRIGG_ROUTING_STATS` is enabled on the MCP process. |

`frigg reindex` remains a compatibility alias for `frigg index`.

## MCP tool surface

Frigg exposes the `extended` MCP tool surface by default. On default builds (without `--features playbook`), **core and extended expose the same public tools**. Set `FRIGG_MCP_TOOL_SURFACE_PROFILE=core` when you need to hide playbook tools on a binary built with `--features playbook`.

Core tool groups (product surface):

- Workspace status, opening and closing repositories: `workspace`.
- File listing: `list_files`.
- Source reads: `read_file`, `read_match`.
- Discovery: `search_text`, `search_hybrid`, `search_symbol`, `search_batch`.
- In-file follow-up: `explore` (probe/zoom/refine after you already have a file anchor).
- Navigation: `find_references`, `go_to_definition`, `find_declarations`, `find_implementations`, `incoming_calls`, `outgoing_calls`, `impact_bundle`.
- Structure: `document_symbols`, `inspect_syntax_tree`, `search_structural`.

Playbook tools are **dev/trace tooling**, not default product surface. They require compiling with `--features playbook` (not in default features) and the extended profile:

- `playbook_run`
- `playbook_replay`
- `playbook_compose_citations`

Read tools default to text-first output. Request `presentation_mode=json` only when the caller needs structured fields such as path, byte ranges, or context-efficiency metadata. Use `presentation_mode=citation` for `LINE|content` lines when writing user-facing citations. Search and navigation tools default to compact responses; request `response_mode=full` when diagnostics or selection notes matter.

Hybrid results report which ranking channels contributed. `graph_mode` describes graph-derived ranking evidence; it does not claim precise navigation or call edges. Compact `ranking_note` output states when ranking is lexical-only because semantic search did not contribute. Request `response_mode=full` to diagnose why. Use definitions, references, and call tools when you need navigation proof.

## Configuration

Precedence is `CLI flag > environment variable > default`.

| Flag / environment variable | Default | Meaning |
| --- | --- | --- |
| `--workspace-root` | Utility commands use the current directory; `serve` can start empty | Repository root Frigg may read and index. Repeatable. |
| `--max-file-bytes` / `FRIGG_MAX_FILE_BYTES` | `2097152` | Maximum file size Frigg reads. |
| `--full-scip-ingest` / `FRIGG_FULL_SCIP_INGEST` | `true` | Ingest full SCIP artifacts when present. |
| `--mcp-http-port` | `37444` for `frigg serve` | HTTP port. |
| `--mcp-http-host` | `127.0.0.1` when HTTP is enabled | HTTP bind host. |
| `--allow-remote-http` | `false` | Required for non-loopback HTTP binds. |
| `--mcp-http-auth-token` / `FRIGG_MCP_HTTP_AUTH_TOKEN` | unset | Bearer token for HTTP MCP requests. Required for non-loopback binds. |
| `--watch-mode` / `FRIGG_WATCH_MODE` | `auto` | Watch mode: `auto`, `on`, or `off`. |
| `--watch-debounce-ms` / `FRIGG_WATCH_DEBOUNCE_MS` | `2000` | Delay before a watch-triggered refresh starts. |
| `--watch-retry-ms` / `FRIGG_WATCH_RETRY_MS` | `5000` | Retry delay after a failed watch refresh. |
| `--watch-manifest-fast-concurrency` / `FRIGG_WATCH_MANIFEST_FAST_CONCURRENCY` | `1` | Maximum concurrent manifest-fast watch refreshes. |
| `--watch-semantic-followup-concurrency` / `FRIGG_WATCH_SEMANTIC_FOLLOWUP_CONCURRENCY` | `1` | Maximum concurrent semantic-followup watch refreshes. |
| `--lexical-backend` / `FRIGG_LEXICAL_BACKEND` | `auto` | Lexical backend. `auto` and `native` search inside Frigg on all threads. `ripgrep` runs `rg` instead, which is slower. `rg` opens the files by itself, so a file that turns into a link to the outside during a search can show text from there. |
| `--ripgrep-executable` / `FRIGG_RIPGREP_EXECUTABLE` | PATH lookup | `rg` executable used by the ripgrep backend. |
| `FRIGG_MCP_TOOL_SURFACE_PROFILE` | `extended` | MCP surface profile: `extended` or `core`. |
| `FRIGG_SQLITE_BUSY_TIMEOUT_MS` | `30000` | SQLite wait timeout for transient writer contention. |
| `FRIGG_CONTEXT_EFFICIENCY_LOG` | `false` | Append compact context-efficiency rows to `.frigg/context.jsonl`. |
| `FRIGG_ROUTING_STATS` | `false` | Record process-local MCP tool, zero-hit, recovery, handle-failure, and workspace-gate counters. No cloud telemetry. |
| `--semantic-runtime-enabled` / `FRIGG_SEMANTIC_RUNTIME_ENABLED` | `false` | Enable semantic indexing and recall. |
| `--semantic-runtime-provider` / `FRIGG_SEMANTIC_RUNTIME_PROVIDER` | `local` when semantic runtime is enabled | Semantic provider: `openai`, `openai_compat`, `google`, or `local`. |
| `--semantic-runtime-model` / `FRIGG_SEMANTIC_RUNTIME_MODEL` | provider default | Embedding model override. |
| `--semantic-runtime-strict-mode` / `FRIGG_SEMANTIC_RUNTIME_STRICT_MODE` | `false` | Convert semantic provider failures into user-visible errors instead of graceful fallback. |
| `--semantic-runtime-openai-compat-endpoint` / `FRIGG_SEMANTIC_RUNTIME_OPENAI_COMPAT_ENDPOINT` | (required for `openai_compat`) | Full embeddings POST URL for OpenAI-compatible servers. |

Built-in watch mode runs behind `frigg serve` and refreshes a repository while an MCP session has adopted it, or for 15 minutes after the last request without a session. It updates `.frigg/storage.sqlite3`; it does not create a separate sidecar index. Frigg opens this database by its path and trusts what is in it, so whoever can change or replace `.frigg` or the database can make `search_hybrid` show text from elsewhere.

## Semantic search

Semantic retrieval is off by default. When enabled, it improves natural-language recall, but Frigg still grounds answers in local lexical, path, graph, symbol, structural, and source evidence.

Local provider:

```bash
export FRIGG_SEMANTIC_RUNTIME_ENABLED=true
export FRIGG_SEMANTIC_RUNTIME_PROVIDER=local
frigg index
frigg serve
```

The local provider uses `all-MiniLM-L6-v2` by default and does not require an API key. MiniLM is a general-purpose model. For exact API names, use `search_symbol` or `search_text`.

When `provider=local`, Frigg prepares missing local model artifacts automatically during startup. If preparation fails, startup fails with `local_model_prepare_failed`. If a cached file is damaged, semantic search reports its path and `frigg index` downloads it again. Set `FRIGG_SEMANTIC_MODEL_CACHE` to choose the cache root. If `HF_HOME` overrides the intended location, unset it.

Document embeddings include a compact `path` + `language` envelope around each source chunk (body text stored for excerpts stays pure source). After Frigg upgrades that change this template, run a **full** `frigg index` (not only changed-path refresh) so every semantic row re-embeds under the new envelope.

OpenAI provider:

```bash
export FRIGG_SEMANTIC_RUNTIME_ENABLED=true
export FRIGG_SEMANTIC_RUNTIME_PROVIDER=openai
export OPENAI_API_KEY=<API_KEY>
frigg index
```

Google provider (credential peer):

```bash
export FRIGG_SEMANTIC_RUNTIME_ENABLED=true
export FRIGG_SEMANTIC_RUNTIME_PROVIDER=google
export GEMINI_API_KEY=<API_KEY>
frigg index
```

Use `google` when **`GEMINI_API_KEY` is already present** in the environment (Gemini-centric shops). Frigg keeps Google as a **supported peer** for key coverage — not as the preferred cloud default over OpenAI. OpenAI-only installs need not configure Google.

OpenAI-compatible provider (vLLM, LM Studio, Azure-compatible, gateways):

```bash
export FRIGG_SEMANTIC_RUNTIME_ENABLED=true
export FRIGG_SEMANTIC_RUNTIME_PROVIDER=openai_compat
export FRIGG_SEMANTIC_RUNTIME_OPENAI_COMPAT_ENDPOINT=http://127.0.0.1:1234/v1/embeddings
export FRIGG_OPENAI_COMPAT_API_KEY=<API_KEY_OR_DUMMY>
# optional: export FRIGG_SEMANTIC_RUNTIME_MODEL=<backend-model-id>
frigg index
```

`openai_compat` uses the OpenAI embeddings HTTP wire format against a **full** embeddings POST URL. Storage partition identity is `provider=openai_compat` + model (not `openai`). Bearer auth prefers `FRIGG_OPENAI_COMPAT_API_KEY` and falls back to `OPENAI_API_KEY`.

Provider defaults:

Defaults: `local` -> `all-MiniLM-L6-v2`, `openai` / `openai_compat` -> `text-embedding-3-small`, `google` -> `gemini-embedding-001`.

| Provider | Default model | Credential | Endpoint |
| --- | --- | --- | --- |
| `local` | `all-MiniLM-L6-v2` (offline smoke / zero-key) | none | in-process |
| `openai` | `text-embedding-3-small` | `OPENAI_API_KEY` | fixed `api.openai.com` |
| `openai_compat` | `text-embedding-3-small` (override for your backend) | `FRIGG_OPENAI_COMPAT_API_KEY` (or `OPENAI_API_KEY`) | **required** full POST URL |
| `google` | `gemini-embedding-001` (credential peer, not preferred-quality default) | `GEMINI_API_KEY` | Google Generative Language API |

The MCP resource `frigg://policy/semantic-models.json` lists each model's native width and configuration. Frigg compares shorter vectors such as MiniLM's 384 dimensions as if padded with zeros to 1,536 dimensions. This adds no information. The catalog presets describe provider and model settings, not CLI flags. See the [operator runbook](operator-runbook.md) for details.

After enabling semantic search for an existing repository, or after changing the semantic provider or model, run one semantic index pass with `frigg index`.

Zero-cloud semantic behavior applies only when `provider=local`.

## Precise navigation with SCIP

Frigg builds a SCIP index for each supported language using the repository's source files and manifests. The built-in indexers do not compile the project, run macros or execute build scripts. Frigg stores the results under `.frigg/`, for example `.frigg/rust/index.scip`. Navigation follows these links and falls back to heuristics for unresolved names. The built-in indexes do not contribute to `search_hybrid` ranking.

To supply an index, put a SCIP protobuf (`.scip`) or JSON (`.json`) file in `.frigg/scip/`. An index there takes priority over the built-in index for the same language and can also contribute to hybrid ranking. `frigg init`, `frigg index` and MCP workspace setup can run external generators discovered in the project or on `PATH`. Unlike built-in indexers, these tools may execute project code.

- Rust, Go, TypeScript, PHP and Python use the built-in indexer when no matching external tool is installed. JavaScript needs an external index for precise navigation. The built-in TypeScript index covers `.ts`, `.tsx`, `.mts` and `.cts`.
- PHP covers Blade templates. When `composer.json` declares Laravel, the resolver recognizes common factories, queries, relations, collections and facades even without `vendor/`.
- For platform-specific Go declarations, Frigg prefers the source file's platform and otherwise defaults to Linux.
- Java and Kotlin share `.frigg/jvm/` and the `"kotlin"` setting. Frigg uses an installed `scip-java` for Gradle projects with Kotlin sources and its built-in index for Java-only projects.
- In Roc, `go_to_definition` can report a local module as `outside_repository` even when its members resolve. In `Cli.weave`, select `weave` and check the import and package manifest before treating `Cli` as external. Older Roc syntax can also leave call lists incomplete. Use `search_text` to check for other callers before a refactor.

To disable generation for a language, add `rust`, `go`, `typescript`, `kotlin`, `php`, `python`, `lua`, `roc`, `nim`, `goose`, `blood` or `rattle` to `disabled_generators`.

Frigg skips its own Java and Kotlin index if it estimates that the run will need more than 1.5 GB of memory. The estimate depends on the number and size of the files. When `workspace` reports this in `precise_left_out`, navigation stays heuristic until you add a SCIP file to `.frigg/scip/` or exclude enough directories with `generation_excludes`.

Optional repository-local precise configuration lives at `.frigg/precise.json`:

```json
{
  "precise": {
    "disabled_generators": ["python"],
    "generation_excludes": ["vendor/**", "generated/**"],
    "ingest_excludes": ["**/python-tests.scip"],
    "generator_extra_args": {
      "python": ["--target-only", "src/app"]
    }
  }
}
```

Use `workspace` to adopt a repository and inspect runtime task state. CLI `frigg index` remains the explicit maintenance path when you want a repository refresh outside normal auto-readiness behavior.

Useful SCIP starting points:

- [Sourcegraph indexers](https://sourcegraph.com/docs/code-search/code-navigation/references/indexers)
- Rust: built in, or [rust-analyzer](https://github.com/rust-lang/rust-analyzer)
- Go: built in, or [scip-go](https://github.com/sourcegraph/scip-go)
- Lua, Roc, Nim, Goose, Blood and Rattle: built in
- PHP: built in, or [scip-php](https://github.com/davidrjenni/scip-php)
- Laravel: [scip-laravel](https://github.com/bnomei/scip-laravel)
- TypeScript: built in, or [scip-typescript](https://github.com/sourcegraph/scip-typescript)
- JavaScript: [scip-typescript](https://github.com/sourcegraph/scip-typescript)
- Python: built in, or [scip-python](https://github.com/sourcegraph/scip-python)
- Java and Kotlin: built in, or [scip-java](https://sourcegraph.github.io/scip-java/docs/getting-started.html)

### Rattle

Use `rattle` or `rt` to filter `.rt` files. `search_symbol` accepts qualified names such as `ledger::Book::post`. Navigation follows program modules, imports, aliases and local scopes.

Across crates, Frigg reads literal `rattle_library` and `rattle_binary` targets and local dependency labels from `BUILD.bazel` or `BUILD`. For rules loaded from `//bazel:rules.bzl`, it follows the default `//library/core` dependency unless a library sets `uses_core = False`. Frigg never runs Bazel. Computed dependencies and ambiguous imports can leave a name unresolved.

If a module is a symlink, Frigg resolves its children relative to the link and indexes the source once. The link and its target must both pass the repository’s filters, and the target must be an indexed `.rt` file inside the repository.

For an explicit call such as `Logged::read_entries`, Frigg follows a known override. If it cannot determine the receiver type, it links to the method declared on `Logged`. Use `find_implementations` there to inspect the possible overrides.

`find_references` includes direct parameter reads in `requires`, `ensures`, `total_if`, `panics_only_if`, `canceled` and `always io`. In `(text : List ℕ) × Valid extension text`, `text` is a proof variable and `extension` can refer to a function parameter. A binding in the function body cannot take ownership of those reads. When a proof introduces a scope Frigg cannot resolve, the parameter’s references can be partial. Use `search_text` to check the proof. Frigg neither checks proofs nor indexes standalone AnTT symbols.

Use `inspect_syntax_tree` to see the boundary between a contract and executable code. For example, `search_structural` with `language: "rattle"` and `(contract_clause body: (proof_block) @condition)` finds the proof blocks of contracts. `(prove_statement) @proof` finds inline proofs. `(call_expression) @call` finds program calls without treating proof text as calls.

The [Rattle grammar](../crates/grammars/rattle/UPSTREAM) extends the MIT-licensed Rust grammar with rules based on the [Rattle language documentation and examples](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56).

## GitHub Actions

Use a pinned Frigg release in CI:

```yaml
name: Frigg

on:
  pull_request:
  push:
    branches: [main]

env:
  FRIGG_VERSION: 0.11.0
  FRIGG_INSTALL_DIR: ${{ github.workspace }}/.frigg-bin

jobs:
  frigg:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7

      - name: Install Frigg
        run: |
          curl -fsSL https://raw.githubusercontent.com/bnomei/frigg/main/scripts/install.sh \
            | FRIGG_VERSION="${FRIGG_VERSION}" FRIGG_INSTALL_DIR="${FRIGG_INSTALL_DIR}" sh

      - run: frigg init
      - run: frigg index
```

For larger repositories and cloud agents, publish a portable index with each GitHub Release. A
fresh checkout can download the fixed `frigg-cache.zip`, run `frigg cache load`, and then
`frigg index --changed` to reconcile the release snapshot. See the
[portable release cache guide](portable-cache.md) and Frigg's own
[release workflow](../.github/workflows/release.yml) for a complete setup.

For branch and pull-request jobs, `.frigg/` can still be cached as regenerable build output. Restore
first, then run `frigg init` and `frigg index --changed`. Save the cache only from trusted events:

```yaml
name: Frigg

on:
  pull_request:
  push:
    branches: [main]

env:
  FRIGG_VERSION: 0.11.0
  FRIGG_INSTALL_DIR: ${{ github.workspace }}/.frigg-bin

jobs:
  frigg:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7

      - name: Install Frigg
        run: |
          curl -fsSL https://raw.githubusercontent.com/bnomei/frigg/main/scripts/install.sh \
            | FRIGG_VERSION="${FRIGG_VERSION}" FRIGG_INSTALL_DIR="${FRIGG_INSTALL_DIR}" sh

      - name: Compute Frigg cache hash
        id: frigg_hash
        run: frigg hash

      - name: Restore Frigg state
        id: frigg_cache
        uses: actions/cache/restore@v6
        with:
          path: .frigg/
          key: frigg-${{ runner.os }}-${{ runner.arch }}-${{ env.FRIGG_VERSION }}-${{ steps.frigg_hash.outputs.frigg-hash }}-${{ github.sha }}
          restore-keys: |
            frigg-${{ runner.os }}-${{ runner.arch }}-${{ env.FRIGG_VERSION }}-${{ steps.frigg_hash.outputs.frigg-hash }}-

      - run: frigg init
      - run: frigg index --changed

      - name: Save Frigg state
        if: github.event_name == 'push' && github.ref == 'refs/heads/main'
        uses: actions/cache/save@v6
        with:
          path: .frigg/
          key: frigg-${{ runner.os }}-${{ runner.arch }}-${{ env.FRIGG_VERSION }}-${{ steps.frigg_hash.outputs.frigg-hash }}-${{ github.sha }}
```

Treat `.frigg/` as cacheable runtime state, not as source and not as a secret store.

## Safety and boundaries

- Frigg reads and indexes files only inside configured workspace roots.
- Frigg honors root `.gitignore` and `.ignore` files and hard-excludes `.frigg`, `.git`, and `target`.
- Put secrets and generated private artifacts in ignored paths before indexing. Frigg stores indexed source-derived state locally.
- Normal indexing does not edit project source files.
- `workspace` may refresh lexical and semantic state under `.frigg/` and waits up to the attach timeout when adopting a target. When the index takes longer, it shows an `index_hint`, and symbol search and navigation can lack results until it is done. It does not wait for precise generators or embeddings. It shows a `precise_hint` while a generator runs, `precise_left_out` for a language that has too much code for one, and a `semantic_hint` while the first embeddings are created.
- Explicit maintenance remains available through CLI commands such as `frigg init` and `frigg index`.
- OpenAI and Google semantic providers call their external embedding APIs. Optional OpenAI-compatible providers call their configured external embedding APIs as well. The local provider does not require an API key.
- External indexers can execute tools from the repository or `PATH` and write `.frigg/scip/` artifacts. Check generator progress with `workspace` or the CLI.
- Non-loopback HTTP serving requires `--allow-remote-http` and `--mcp-http-auth-token`.

## Project layout

- The [CLI](../crates/cli/src/) owns the [MCP server](../crates/cli/src/mcp/), [indexing](../crates/cli/src/indexer/), [SQLite storage](../crates/cli/src/storage/), [watcher](../crates/cli/src/watch/) and [search and ranking](../crates/cli/src/searcher/).
- The [parser](../crates/syntax/) uses [language grammars](../crates/grammars/). [Blade](../crates/blade-syntax/) has its own parser.
- [Language resolvers](../crates/) share the [SCIP format and resolver interface](../crates/frigg-scip-codec/) and [incremental index state](../crates/frigg-scip/).
- [Local embeddings](../crates/frigg-embed/) run in process. [Provider adapters](../crates/cli/src/embeddings/) select the configured backend.
- The [proving ground](../scripts/proving_ground/) compares search and navigation results across real projects. [Showcases](../showcases/) contain the questions.

## Development

Rust requirements and package metadata live in [Cargo.toml](../Cargo.toml). Common local commands:

```bash
just fmt
just test
just build
just build-release
```

Equivalent CI-grade checks:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
cargo test --locked --workspace --doc
cargo bench --locked -p frigg --no-run
sh scripts/test-install.sh
```

Run a development server from source:

```bash
just serve
```

Index a repository from source:

```bash
just init /absolute/path/to/repo
just index /absolute/path/to/repo
```

## Troubleshooting

HTTP reports `404 Not Found: Session not found` after idle time, sleep/resume, or restart:

- Clients of MCP `2025-11-25` and older have a session. Later versions have none and never get
  this error. Restarting the process or container loses the sessions;
  rmcp also expires sessions after five minutes without a request, unless the client keeps the
  session's `GET` stream open. HTTP liveness probes do not keep MCP sessions alive. A healthy
  `/healthz` does not imply an existing session is valid.
- Compare `x-frigg-instance-id` on HTTP responses (including `/healthz`) before and after the
  failure. It changes when the HTTP server starts again. An unchanged ID with a session 404
  indicates a missing session in the same server instance, not a process restart.
- Session 404s retain rmcp's status/body and include `x-frigg-session-recovery: initialize`.
  The warning log provides the same guidance without logging the session ID or bearer token.
  These headers are diagnostics, not an alternative recovery protocol.
- The [MCP transport specification](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports#session-management)
  requires clients to initialize again **without** the stale `Mcp-Session-Id`, complete the
  handshake, and use the newly issued ID. In Amp, reload/reconnect the MCP servers after a
  Frigg restart if automatic recovery does not happen. Reattach repositories with `workspace`
  and rerun searches to obtain new result handles; the default repository and proof handles
  do not survive reconnection. Do not blindly replay interrupted mutating tool calls.
- Keep orb setup/resume service startup idempotent to avoid unnecessary restarts. Accepting an
  unknown session ID is not a safe workaround: adopted repositories, watch leases, and result
  handles belong to the session that was lost. Disabling idle cleanup would retain abandoned
  sessions and their leases indefinitely.

To test the transport with a temporary source build (no local embedding runtime required):

```bash
cargo test --locked -p frigg --no-default-features --test streamable_http
# Optional real idle-expiry reproduction: takes just over five minutes.
cargo test --locked -p frigg --no-default-features --test streamable_http -- --ignored
cargo build --locked -p frigg --no-default-features --bin frigg
```

Use `target/debug/frigg` with the existing service arguments in a disposable test deployment.
This build omits local embeddings; omit `--no-default-features` if testing those too. Capture
the instance header, initialize and call a tool, restart only the test Frigg service, then call
through the existing client again. Expect a stale-session 404 followed by a fresh handshake
and successful tool calls if the client implements recovery. Otherwise reconnect the client
and confirm recovery manually. These diagnostics do not themselves reconnect Amp. Build in
the target container image for matching architecture and libc rather than replacing a shared
service binary with an incompatible host build.

No repositories appear in a client:

1. For HTTP, confirm `frigg serve` is running. For stdio, confirm the MCP client launches `frigg` with the intended `--workspace-root`.
2. Call `workspace`.
3. If needed, call `workspace` with the repository path.
4. Check the `workspace` response for the default and known repositories.

Search misses a recent change:

1. Call `workspace` and inspect `freshness.snapshot`, `freshness.continuous`, and
   `freshness.post_edit`.
2. For `wait_for_refresh`, wait briefly and recheck; for any non-waitable dirty state, direct-read
   only the touched paths.
3. For non-ready snapshot storage, run CLI `frigg index`; it is operator-only, not an MCP call.

Semantic recall is unavailable or weak:

1. Confirm `FRIGG_SEMANTIC_RUNTIME_ENABLED=true`.
2. Confirm the provider and credentials for `openai`, `openai_compat`, or `google`. For `openai_compat`, also confirm the full embeddings POST URL.
3. For `local`, check `FRIGG_SEMANTIC_MODEL_CACHE` and unset `HF_HOME` if model loading reports a cache mismatch.
4. Run a full `frigg index` after provider or model changes.

SQLite reports `database is locked`:

1. Stop duplicate Frigg processes that are writing the same `.frigg/storage.sqlite3`.
2. Increase `FRIGG_SQLITE_BUSY_TIMEOUT_MS` for test-heavy local workflows.
3. Disable watch with `--watch-mode off` if another process already maintains the index.

If `.frigg/storage.sqlite3` is missing but its `-wal`, `-shm` or `-journal` file remains,
Frigg refuses to recreate the database. Stop all processes using this index before moving
the remaining SQLite files aside. Then run `frigg index`.

A repository fails with `failed to register watcher` and has more directories than the system lets a program watch:

1. Raise the limit, on Linux with `sysctl fs.inotify.max_user_watches`. Frigg tries again after a minute.
2. Or start Frigg with `--watch-mode off`.

Non-loopback HTTP bind fails:

1. Pass `--allow-remote-http`.
2. Set `--mcp-http-auth-token` or `FRIGG_MCP_HTTP_AUTH_TOKEN`.
3. Prefer loopback unless a remote client genuinely needs access.

See also the [CLI flags](../crates/cli/src/cli_args.rs), [public MCP types](../crates/cli/src/mcp/types.rs), [HTTP runtime](../crates/cli/src/http_runtime.rs) and [CI checks](../.github/workflows/ci.yml).
