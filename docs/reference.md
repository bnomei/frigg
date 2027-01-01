# Frigg reference

[Install and run](../README.md#install-and-run) · [Guides](README.md) · [Client setup](#4-add-client-configuration) · [Repository lifetime](#open-and-close-repositories) · [CLI](#cli-reference) · [MCP tools](#mcp-tool-surface) · [Configuration](#configuration) · [Troubleshooting](#troubleshooting)

## Quickstart

### 1. Install Frigg

To install from the default branch, use Rust 1.92 or newer:

```bash
cargo install --locked --git https://github.com/bnomei/frigg.git frigg
```

For the latest published release on macOS or GNU/glibc Linux:

```bash
curl -fsSL https://raw.githubusercontent.com/bnomei/frigg/main/scripts/install.sh | sh
```

The installer downloads the matching GitHub Release archive, verifies its `.sha256`, and installs the `frigg` binary to `$HOME/.local/bin` unless `FRIGG_INSTALL_DIR` is set. When `FRIGG_VERSION` is unset, it resolves the latest GitHub Release.

Other release channels:

| Channel | Command |
| --- | --- |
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

### 2. Index a repository

Run this from the root of a trusted Git checkout. Frigg creates `.frigg/storage.sqlite3` if needed, so `frigg init` is optional. [External indexers](#precise-navigation-with-scip) can run project code.

```bash
frigg index
```

Expected successful output includes:

```text
ok index: lexical status=ready
ok index: complete status=ok
```

The server can search from the `lexical` line onward. Navigation indexes can take longer. `workspace` shows a `precise_hint` while the server builds them.

From outside the repository, pass an explicit root:

```bash
frigg index --workspace-root /absolute/path/to/repo
```

### 3. Choose and start the MCP transport

Use **HTTP** for multiple clients, subagents or long-running work. One process shares caches, coordinates SQLite writes and watches active repositories for edits. From the checkout, start it with:

```bash
frigg serve --workspace-root "$PWD"
```

Keep the process running and connect clients to `http://127.0.0.1:37444/mcp`. Repeat `--workspace-root` to preload several repositories, or omit it and [open repositories from the client](#open-and-close-repositories).

Use **stdio** when a single client should own the process. Configure it to launch `frigg --workspace-root /absolute/path/to/repo` without `serve`. Watching defaults to off, so [read edited paths directly](#workspace-freshness-and-transports) or refresh the index.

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

Managed MCP JSON entries use loopback HTTP. Frigg leaves hand-written stdio entries alone unless you pass `--force`.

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

### 5. Use Frigg from an MCP client

For a worked example, [trace a setting and check a rename](agent-workflows.md).
Start with the most specific clue you have. In a single repository, normally omit `repository_id`.
Use `workspace` to [open a repository](#open-and-close-repositories) or check scope and freshness
if results look wrong. For a broad question, try `search_hybrid`, then verify a concrete hit.
Use `search_batch` for several independent clues.

| Shell habit | Frigg tool |
| --- | --- |
| `rg --files` | `list_files` |
| `rg -n "text"` | `search_text` (literal by default) |
| `rg -n "foo\|bar"` | `search_text` with `pattern_type=regex` |
| `rg -n "text" path/` | `search_text` with `path_regex` |
| identifier/API/type/class/function lookup | `search_symbol` |
| `cat path` | `read_file` |
| `sed -n '10,80p' path` | `read_file` with `start_line`, `end_line`, or `line_count` |
| inspect a hit | `read_match` with the result's `result_handle` and the row's `match_id` |
| follow definitions/references/calls | [Copy the row's `target_ref`](#follow-a-result-with-target_ref) into `target` |

`search_symbol` tries runtime code first and widens to all files only on a miss. Set `path_class=any`
to include tests alongside runtime matches, or restrict to `runtime`, `project` or `support`.
These classes are heuristic. `list_files` defaults to all classes.

For `list_files` and `search_text`, a basename `glob` such as `Cargo.toml` matches at any depth.
Use `path_regex` for repository-relative paths and `include_hidden=true` for hidden paths allowed
by repository policy. On a miss, check the selected paths before widening the search.
`zero_hit_reason=scope_excluded_all_candidates` means filters excluded matching candidates;
`indexed_search_complete` alone says nothing about matches outside the scope.

`search_text` supports safe regexes, `word=true`, `context_lines`, `max_count_per_file` and
`files_with_matches`. For example, this `rg` scan:

```bash
rg -n 'PathBuf::from\(&.*path\)|Path::new\(&.*path\)|current_dir\(' crates
```

can be narrowed to Rust files with one line of context:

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

Open a repository with `workspace(path=...)` and reuse its `repository_id`. If the response includes a `close_key`, keep it private and pass it to `workspace(close_key=...)` when done. Closing a repository leaves its disk index intact. In a session, opening the same repository again reuses the key and closing it affects only that session.

After 15 minutes without a call using a repository, Frigg can release its caches. Edits and indexing do not reset this timer. An active session can keep the watcher running. The next call reloads the caches.

MCP `2026-07-28` has no sessions, so every HTTP request stands alone:

- A call that names no repository uses the only open one. When several are open, it fails and lists up to ten of them. An absolute `path` names the repository that contains it.
- Each explicit opening of a client-managed repository gets a separate key. `closing.state` stays `open_for_other_clients` until the last opening closes. Reusing a key sets `closing.key_already_used` and never closes another opening.
- Repositories from `--workspace-root` stay open and have no `close_key`. The same applies to the server's working Git repository if Frigg opens it implicitly when no repository is open.
- After 15 minutes of inactivity, Frigg can also release the shared watcher. The next call acquires it again.
- A search stops when its client closes the connection.

### Bounded-result truth and continuation

Read `completeness` before treating an empty or short page as absence:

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
- When `completeness.continuation` is present, send that opaque v2 token as `continuation` to
  the same tool with the same request, repository snapshot and session (if any). Do not combine
  it with `resume_from`. On scope mismatch or expiry, restart the request. A missing token does
  **not** imply completeness: for example, a recovered outline can still report
  `diagnostic_coverage` on the last page.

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
`count_only=true` returns no `matches[]` and cannot be combined with `files_with_matches=true`.
Read `total_matches` and `completeness` instead. Similarly, `find_references.total_matches`
counts rows in the active mode before paging, not just the current page.

`search_hybrid` returns ranked candidates, never an inventory: `complete=false`,
`incomplete_reasons` includes `ranked_discovery`, and there is no `total` or continuation.
For `search_batch` and `impact_bundle`, check the individual probes or sections as well as
the aggregate. Paging the merged batch cannot recover rows omitted by a child limit.

### Executable follow-ups

Choose an entry in `next_actions` and call its `tool` with the exact `arguments` object, subject
to host authorization. Respect the action's role, order and dependencies. Frigg has no generic
executor or automatic chaining endpoint. Compact and full responses both carry executable actions;
`suggested_next` is a lossy compatibility field.

### Workspace freshness and transports

`workspace.freshness` is the authoritative freshness contract. It separates:

- `snapshot.state`: whether the indexed snapshot is usable (`ready` is independent of watch activity);
- `continuous`: watch state plus `can_converge_by_waiting`;
- `post_edit.strategy`: the safe next step after edits;
- `dirty_scope` and `changed_paths_since_snapshot`: whether the snapshot differs and which known paths need special handling;
- `tool_capabilities`: per-tool freshness rows with the source basis, availability, path scope, and any required recovery.

For a clean `ready` snapshot, use indexed Frigg tools on both HTTP and stdio; do not wait for a
watch. For known dirty paths, use `wait_for_refresh` only when a leased watch is actually
`debouncing` or `refreshing`. In `mode_off`, `no_lease`, `retry_backoff`, `blocked`, or
`notify_degraded`, waiting is not a recovery. Follow `use_live_disk_for_touched_files` by reading
edited files directly and using the snapshot for unaffected paths.

If a watcher sees `.frigg/` or its database disappear, it
queues one database rebuild after the usual debounce delay. If a session still has the repository
open, the next watched source edit also restores missing built-in navigation indexes that were
active. Until then, navigation can return heuristic answers. If recovery fails, fix the reported
problem and run `frigg index` from the CLI. MCP exposes no public reindex tool.
When a requested tool or path has a capability row, use that row as the more specific decision
instead of inferring safety from the aggregate state alone.

A ready search snapshot does not guarantee ready [SCIP navigation](#precise-navigation-with-scip).
`workspace` can return `index_hint` while symbol results are incomplete and `precise_hint` while
navigation data is being written. If a navigation response reports a pending write
(`metadata.precise_absence_reason=precise_data_is_being_written` in full mode), repeat the
original call after generation rather than continuing an old page.

### Follow a result with `target_ref`

Choose a `search_symbol` or `document_symbols` row by path, kind, container and signature.
Outlines can omit fields and locals. For those, try `search_text` with `word=true` and select
the intended occurrence. Copy the row's entire `target_ref` unchanged into `target`, for example
in `go_to_definition`:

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
`path`, `line`, or `column` (`CONFLICTING_TARGET_INPUT`).

Without a target, use a `symbol` or a repository-relative `path` with a **1-based `line` and
byte `column`** on the name itself. A `path` with just a `symbol` guides selection; a declaration
in another file of the same language can still match. For line-only `go_to_definition`, check
`ambiguous_location` and `location_warning`. A guessed column in whitespace can select the
enclosing function. `impact_bundle` accepts either `target` or a non-empty `symbol`, not coordinates.

A copied target preserves the selected hit, but the name there may not resolve. On
`TARGET_ANCHOR_INSUFFICIENT`, select a more specific hit. Before counting uses, check
`target_selection.symbol_query`, the returned declaration and `target_selection.status`:

| Status | What to do |
| --- | --- |
| `resolved` | Follow the selected symbol, not another match with the same spelling. |
| `disambiguation_required` | Compare `target_selection.candidates`. Even **one** candidate can be tentative, for example when a receiver type is unknown. Confirm it in source and use its `go_to_definition` action or its repository, path, line and column. |
| `unresolved` | `UNRESOLVED_NAME` does not mean the name is absent. Check the spelling, imports and any suggested searches for generated code or build inputs. |
| `outside_repository` | Frigg found no local declaration for this binding. If it identifies the external package, `find_references` and `incoming_calls` can still list local uses. Check coverage and the [Roc caveat](#precise-navigation-with-scip) before ruling out a local definition. |
| `implicit_parameter` | A compiler-supplied block parameter, such as implicit `it` in Goose, has no written declaration. Do not substitute a nearby local. |

`result_match` is scoped to its observed source anchor and to the session that got it, or
[without sessions](#open-and-close-repositories) to the running server. Its `target_scope` is an
opaque correlation value, **not an authentication credential**. A target from another session
returns `TARGET_SCOPE_MISMATCH`; stale handles or proof anchors must be
reissued by rerunning the producer and selecting a fresh row. Frigg does not retain historical
source for target navigation.

A readable match need not have a `target_ref`: for example, a heuristic PHP route or translation
string can be read but has no symbol to follow. Do not manufacture a target from its handle.
Clients that already have a stable symbol ID and the matching corpus snapshot can instead send:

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

### References, calls and coverage

Use `go_to_definition` for the body, `find_declarations` when a declaration differs from the
definition, and `find_implementations` for implementations or overrides.

- `find_references` includes the definition by default. Set `include_definition=false` for other
  uses and inspect `match_kind`. Passing a function as a callback is a use, not an invocation.
- `incoming_calls` lists call sites, not unique callers. `outgoing_calls` lists callees and
  reports `trust=provisional` even in precise mode. Check `availability.status` and
  `availability.reason` before interpreting an empty list. Verify the invocation and receiver in source.
- When the symbol is known, a call row's `target_ref` follows the caller on incoming edges and
  the callee on outgoing edges. `read_match` shows the invocation when `call_path`, `call_line` and `call_column` are
  available. In TypeScript, `enclosing_anonymous_callback` marks the callback containing the
  call; `source_symbol` then names its lexical owner, not the direct caller.

Read `mode` alongside [completeness](#bounded-result-truth-and-continuation). A total counts
rows in that mode, not every possible runtime use. `precise` describes indexed links;
`precise_partial` can reflect missing index coverage or unresolved sites. `heuristic_no_precise`
gives leads, and `unavailable_no_precise` cannot establish absence. A partial list can mix
`precision=precise` and `precision=heuristic` rows. Count the latter as possibilities, not
confirmed uses. In full responses, `metadata.open_places_with_this_name` and `metadata.open_calls`
can flag unresolved sites; do not add them to the match count.

Before a rename or deletion, check `find_references` even if there are no callers. Blood variant
patterns and brace constructions are references, not direct calls; parenthesized constructor
invocations can appear in both lists. Check interface callers separately from concrete methods.
Use `search_text` for registrations, aliases, templates and exported or native linking names.

### Build an evidence trail

`read_match` requires a `result_handle` and a `match_id` from the same result. It checks the
source revision observed when the pair was issued. Rows without `match_id` still count but have
no verified text snapshot, as can happen with binary hits.
On `STALE_HANDLE`, `MIXED_HANDLE` or `STALE_PROOF_ANCHOR`, rerun the original search or
navigation request and select a fresh pair. `read_file` reads current content, not historical proof.

`search_batch` runs two to eight probes concurrently. Give each a unique, non-empty `id`:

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

Set `repository_id` on the batch or override it per probe. Only text and symbol probes accept
`path_regex`. Only text accepts `glob`, `include_hidden` and `pattern_type`; only symbol accepts
`path_class`. Unsupported filters reject the whole batch before any probe runs.

The merge groups hits by repository, path, line and column. It orders rows by `consensus_count`,
then `rrf_score` (fixed `merge_strategy="reciprocal_rank_fusion"`), `match_strength` and stable
coordinates. Check `evidence` for each contributing probe's ID, kind and one-based rank, and
`probe_summary` for each probe's `trust` and `completeness`, including misses.

`impact_bundle` resolves one `target` and returns the symbol, references **excluding the
definition**, and incoming calls. Implementations are included for traits, interfaces and
protocols; set `include_implementations=true` to request them for other kinds. Use `outgoing_calls`
separately. With a bare `symbol`, `path_class` scopes target selection, not the uses returned.

- Read `sections[]` before summary counts. Only `execution=included` has `trust` and
  `completeness`. Neither `omitted_by_policy` nor `not_run_target_unresolved` means zero matches.
  If the target is ambiguous or unresolved, select a declaration before retrying.
- `trust.kind` distinguishes `resolved_target`, `navigation` (check `mode`) and
  `exact_literal_text`. `include_test_mentions=true` searches test directories and named test
  files for literal substrings: `ByApp` also matches `ByAppName`. This is not test coverage.
  Use `search_text` with `word=true` for whole names or inline tests in other files.
- Use `next_actions` to page the **child tool**, not the bundle. Match `proof_targets[].action_id`
  to an action's `id` for a `read_match` call. `proof_targets_truncated=true` limits these
  shortcuts, not the rows: use the section's `result_handle` and a row's `match_id` directly.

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
| `frigg status` | Inspect local storage without starting a server or modifying workspace state. Use `--json` for machine-readable output. |
| `frigg context` | Summarize context-efficiency JSONL logs when logging is enabled. |
| `frigg stats` | Read live routing stats from an HTTP server started with `FRIGG_ROUTING_STATS=1 frigg serve`. Also available at `frigg://stats/routing`. |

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

`read_file` and `read_match` default to text. Set `presentation_mode=json` for content and
metadata or `presentation_mode=citation` for `LINE|content`. Line windows join lines with LF
and omit the last terminator. To preserve original line endings, use `read_file` without line
bounds in text or JSON mode. `explore` accepts text or citation output only for `zoom`.

Search, navigation and outline tools default to compact responses; request `response_mode=full`
for diagnostics where supported. `inspect_syntax_tree` and `search_structural` are always
structured. Inspect a real example at the token, then query its node kinds. Structural results
group captures by match by default; use `primary_capture` to choose the anchor or
`result_mode=captures` for one row per capture. `include_follow_up_structural=true` requests
replayable structural suggestions on these tools, outlines and individual navigation tools.

In `search_hybrid`, `ranking_note` can report `lexical_only` when semantic search did not
contribute. Graph signals may still affect ranking. `graph_mode` does not establish precise
navigation or call edges; verify those with navigation tools and source reads.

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

Semantic retrieval is off by default. Enable it for both indexing and serving to include embedding matches in `search_hybrid`:

```bash
export FRIGG_SEMANTIC_RUNTIME_ENABLED=true
export FRIGG_SEMANTIC_RUNTIME_PROVIDER=local
frigg index
frigg serve --workspace-root "$PWD"
```

The local provider uses `all-MiniLM-L6-v2` by default and does not require an API key. MiniLM is a general-purpose model. For exact API names, use `search_symbol` or `search_text`.

When `provider=local`, Frigg prepares missing local model artifacts automatically during startup. If preparation fails, startup fails with `local_model_prepare_failed`. Unset `HF_HOME` before starting Frigg. Use `FRIGG_SEMANTIC_MODEL_CACHE` to choose the cache root. If a cached file is damaged, `frigg index` downloads it again.

Zero-cloud semantic behavior applies only when `provider=local`. The first model download needs network access. Other providers receive queries and source chunks, including path and language. Frigg keeps the original source text for excerpts.

To change providers, set `FRIGG_SEMANTIC_RUNTIME_PROVIDER` and the matching credential in the environment of both processes. The default is `local` -> `all-MiniLM-L6-v2`.

| Provider | Default model | Credential | Endpoint |
| --- | --- | --- | --- |
| `local` | `all-MiniLM-L6-v2` | none | in-process |
| `openai` | `text-embedding-3-small` | `OPENAI_API_KEY` | fixed `api.openai.com` |
| `openai_compat` | `text-embedding-3-small` (override for your backend) | `FRIGG_OPENAI_COMPAT_API_KEY` (or `OPENAI_API_KEY`) | **required** full POST URL |
| `google` | `gemini-embedding-001` | `GEMINI_API_KEY` | Google Generative Language API |

For `openai_compat`, set `FRIGG_SEMANTIC_RUNTIME_OPENAI_COMPAT_ENDPOINT` to the full URL, for example `http://127.0.0.1:1234/v1/embeddings`. Set `FRIGG_SEMANTIC_RUNTIME_MODEL` to the model your server exposes. Frigg stores its vectors separately from `openai`, even for identical model names.

The MCP resource `frigg://policy/semantic-models.json` lists each model's native width and configuration. Frigg compares shorter vectors such as MiniLM's 384 dimensions as if padded with zeros to 1,536 dimensions. This adds no information. The catalog presets describe provider and model settings, not CLI flags. See the [operator runbook](operator-runbook.md) for details.

After enabling semantic search for an existing repository, or after changing the semantic provider or model, run one semantic index pass with `frigg index`. Also run a full index after upgrades that change the chunk template. `--changed` alone can leave unchanged files with old embeddings.

## Precise navigation with SCIP

Frigg ships [12 built-in SCIP resolvers](../crates/cli/src/languages/resolvers.rs) for
[14 source languages](../crates/cli/src/languages/registry.rs). You don't need to install
a separate indexer. The resolvers link definitions to their uses by reading source files and
manifests without compiling the project or executing project code. They store navigation data under
`.frigg/`, for example `.frigg/rust/index.scip`, separately from `search_hybrid` ranking.
When links are missing, navigation may fall back to heuristics or leave the target unresolved.
Check [coverage and row precision](#references-calls-and-coverage) before ruling out uses.

These languages support symbol search, file outlines, structural queries and built-in navigation.
The generator key selects a resolver, not necessarily a single language.

| Source language | Generator key | External tool Frigg can run for a matching project |
| --- | --- | --- |
| Rust | `rust` | [rust-analyzer](https://github.com/rust-lang/rust-analyzer) |
| Go | `go` | [scip-go](https://github.com/sourcegraph/scip-go) |
| TypeScript (`.ts`, `.tsx`, `.mts`, `.cts`) | `typescript` | [scip-typescript](https://github.com/sourcegraph/scip-typescript) |
| PHP and Blade (`.blade.php`) | `php` | [scip-php](https://github.com/davidrjenni/scip-php) or [scip-laravel](https://github.com/bnomei/scip-laravel) |
| Python (`.py`, `.pyi`) | `python` | [scip-python](https://github.com/sourcegraph/scip-python) |
| Java and Kotlin (`.java`, `.kt`, `.kts`) | `kotlin` | [scip-java](https://sourcegraph.github.io/scip-java/docs/getting-started.html) for Gradle projects with Kotlin sources |
| Lua, Roc, Nim (`.nim`, `.nims`), Blood, Goose and [Rattle](#rattle) | `lua`, `roc`, `nim`, `blood`, `goose`, `rattle` | None automatically |

`frigg init`, `frigg index` and MCP workspace setup can run external generators discovered in
the project or on `PATH`. **External generators may execute project code.** Frigg prefers a
tool that passes its probe for a matching project; otherwise it can use the built-in resolver.
Java-only projects use the built-in JVM resolver under `.frigg/jvm/` even with `scip-java` installed.

To supply an [external index](https://sourcegraph.com/docs/code-search/code-navigation/references/indexers),
put a SCIP protobuf (`.scip`) or JSON (`.json`) file directly in `.frigg/scip/`. Matching external
coverage takes precedence over the **whole built-in resolver**, not just individual files. A
partial external index can therefore leave gaps. External indexes can also contribute to hybrid
ranking. JavaScript needs an external index such as `scip-typescript` for precise links; adding
one does not enable JavaScript outlines or structural queries.

- The built-in PHP resolver recognizes common Laravel factories, queries, relations, collections and facades when `composer.json` declares Laravel, even without `vendor/`.
- For platform-specific Go declarations, the built-in resolver prefers the source file's platform and otherwise normally selects Linux.
- In Roc, `go_to_definition` can report a local module as `outside_repository` even when its members resolve. In `Cli.weave`, select `weave` and check the import and package manifest before treating `Cli` as external. Older Roc syntax can also leave call lists incomplete. Use `search_text` to check for other callers before a refactor.

Built-in resolvers treat source files larger than 2 MiB as unreadable, independently of
`--max-file-bytes`. Frigg skips the built-in Java and Kotlin index if estimated memory exceeds
1.5 GiB. If `workspace` reports this in `precise_left_out`, reduce the inputs with
`generation_excludes` or supply an external SCIP file.

In the optional `.frigg/precise.json`, `disabled_generators` turns off generation by key, not
ingestion of supplied indexes. `generation_excludes` filters inputs; `ingest_excludes` filters
index files for navigation. Both use repository-relative gitignore patterns. `generator_extra_args`
maps generator keys to argument lists for external tools. Run `frigg index` to refresh explicitly.

```json
{
  "precise": {
    "disabled_generators": ["go"],
    "generation_excludes": ["vendor/**", "generated/**"],
    "ingest_excludes": ["**/python-tests.scip"]
  }
}
```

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

| When changing… | Start here |
| --- | --- |
| Search results and freshness | The [CLI crate](../crates/cli/src/) connects the [MCP server](../crates/cli/src/mcp/) to [search and ranking](../crates/cli/src/searcher/), the [indexer](../crates/cli/src/indexer/), [SQLite storage](../crates/cli/src/storage/) and the [watcher](../crates/cli/src/watch/). |
| Source languages | The [language registry](../crates/cli/src/languages/registry.rs) maps paths and filters to 14 languages. The [resolver registry](../crates/cli/src/languages/resolvers.rs) selects 12 SCIP builders: Java shares Kotlin's builder and Blade shares PHP's. |
| Parsing and structural search | [Grammar conversion](../crates/grammar-convert/) produces tables when updating [grammars](../crates/grammars/). At runtime the [Rust parser](../crates/syntax/) reads [those tables](../crates/syntax-tables/). [Blade](../crates/blade-syntax/) has a separate parser. The CLI enables its `queries` feature for structural search. |
| Definitions and calls | The `frigg-scip-*` language crates use [incremental indexing](../crates/frigg-scip/) and the [SCIP codec and resolver interface](../crates/frigg-scip-codec/). [MCP navigation](../crates/cli/src/mcp/server/navigation_precise.rs) selects targets and [distinguishes calls from other references](../crates/cli/src/mcp/server/navigation_precise/calls.rs). |
| Embeddings | The [provider adapters](../crates/cli/src/embeddings/) select a backend and manage local downloads and validation. [frigg-embed](../crates/frigg-embed/) tokenizes text and runs MiniLM on the CPU. |

## Development

The [workspace manifest](../Cargo.toml) sets the Rust version. `just test` runs only the CLI package. Run the package that owns the change too, for example:

```bash
cargo test --locked -p frigg-blade-syntax --features queries
cargo test --locked -p frigg-embed
cargo test --locked -p frigg-scip-rust
cargo test --locked -p frigg --lib runtime_gate_tests::precise_generation
```

For changes across crates, run the [workspace checks](../.github/workflows/ci.yml):

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
cargo test --locked --workspace --doc
cargo check --locked -p frigg --no-default-features
```

The last check omits the local embedding provider. For timing and answer comparisons across real projects, follow the [performance guide](performance.md) and [proving ground](../scripts/proving_ground/). The [showcases](../showcases/) contain the questions.

To try a development build, index a checkout and start the HTTP server:

```bash
just index /absolute/path/to/repo
just serve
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
