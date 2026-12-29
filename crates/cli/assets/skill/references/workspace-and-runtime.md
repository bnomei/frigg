# Workspace And Runtime

## Setup And Scope

- `workspace` describes the repository it uses in `repository`, with:
  - `repository_id`
  - `display_name`
  - `root_path`
  - adoption state
  - watcher state
  - optional storage state
- It also lists the other repositories you can name. The table shows where.

What an omitted `repository_id` means depends on whether your client has a session:

| | With a session | Without a session |
| --- | --- | --- |
| Which clients | Stdio, and HTTP with MCP `2025-11-25` or older | HTTP with MCP `2026-07-28` |
| Omitted `repository_id` | Session default, then the other adopted repositories. With none adopted, a sensible one such as the only startup repository | The only open repository. An error with the list of open ones when there are several |
| Absolute `path` | Resolved in the session's repositories | Names the open repository that contains it |
| Known repositories | `repositories`, each with the fields above | `open_repositories`: the id and root of up to ten open ones, and `open_repository_total`. For one that is missing, call `workspace` with its path |
| Who sees an opened repository | This session | Every client without a session |
| `handle_expires` | `session` | `source_change` |

The host chooses the MCP version. `handle_expires` in any search answer shows which column applies.
Passing `repository_id` works in both.

## Workspace Tool

Use `workspace` when no repository or the wrong one is used, or when an answer says that a repository is not open.

Important `workspace` inputs:
- `path`: opens the repository that contains it. Open each repository once
- `repository_id`: shows an open repository
- `close_key`: closes the repository that the key belongs to
- `set_default`: in a session, makes the repository the default of later calls
- `resolve_mode`
  - `git_root`: prefer the enclosing Git root
  - `direct`: use the direct directory

Important `workspace` outputs:
- `repository`
- `close_key`: present when this call opened a repository that can be closed. Repositories that the
  server was started with stay open and have none
- `closing`: what a `close_key` did. `open_for_other_clients` is success: another client still uses it
- `session_default`: the repository this call uses
- `repositories`, or without a session `open_repositories` and `open_repository_total`
- `runtime` — includes `tool_surface_profile` (`core`|`extended`), **`tools_exposed`**, and **`watch_status`** (`reason`, `lease_count`, optional `repository_id` / `detail`, dual-class **`refresh_queue_depth`**, **`pending_dirty_path_count`**, **`oldest_pending_age_ms`**)
- `freshness` — **primary agent decision**: independent `snapshot`, `continuous`, `post_edit`,
  dirty scope, changed paths, and per-tool/path capabilities
- legacy `recommended_action`, `gate_hint`, and `fresh_enough_for` — derived compatibility fields
  retained for at least two minor releases; do not treat them as authoritative
- `index_hint` — present only while the index of the repository is being written. Keep working.
  `search_text` already searches all files. Symbol search, navigation and `search_hybrid` answer from
  what is done: when their `message` says that the index is being written, repeat the same call in a
  moment before you conclude anything from what is missing
- `precise_hint` — present only while precise navigation data is being generated. Keep working, but
  treat definitions, references, implementations and calls as heuristic or incomplete until it is gone
- `precise_left_out` — names languages that the repository has too much code of. Do not wait: navigation
  in them stays heuristic, so check what it finds, and what it does not find, with `search_text`
- `semantic_hint` — present only while the first embeddings are being created. Keep working.
  `search_hybrid` ranks without them until then, and uses them as soon as they are done
- `lexical_ready` / `semantic_ready` — optional substrate flags only; not full health scorecards; do not install generators mid-task from these alone

**Freshness rule:** a clean `snapshot=ready` is usable on HTTP and stdio regardless of watch state.
For dirty known paths, only a leased `continuous=debouncing|refreshing` can emit
`post_edit=wait_for_refresh`. `mode_off`, `no_lease`, `retry_backoff`, `blocked`, and
`notify_degraded` have `can_converge_by_waiting=false`: use live-disk reads for touched paths,
not a wait. `active` without queued work is also not a wait instruction. Queue fields are
dual-class only (`manifest_fast` + `semantic_followup`).

**Tool surface honesty / live SSOT:**
- Process: `runtime.tools_exposed` or live `tools/list` for **this** server
- Machine catalog: MCP resource `frigg://policy/tool-surface.json` (`live: true`, `active_tools`, core vs extended) — generated from `PUBLIC_TOOL_NAMES` + profile manifests
- Code: `PUBLIC_TOOL_NAMES` / `manifest_for_tool_surface_profile` in the Frigg crate

**Not authoritative:** Phase 0 / systems inventory freezes, host schema caches, non-public `#[tool]` handlers. Lifecycle tools such as `workspace_index` / `workspace_attach` are not public and never appear in `tools_exposed` / `active_tools`.

### Tools described by the skill are missing in the host

Compare three distinct surfaces before attributing missing tools to the model or server:

1. The host's callable tool definitions for this session.
2. The **installed** skill's `mcp.json` `includeTools` (not just the latest repository copy).
   Amp inline `mcpServers` takes precedence over a sibling `mcp.json`; inspect it if present.
   A skill that the host loaded from the Frigg server itself has no `mcp.json` and filters nothing.
3. The connected server's `workspace.runtime.tools_exposed` or MCP `tools/list`.

A nine-tool install containing text/read/outline tools but no symbol, batch, or navigation tools
can be an outdated allowlist. The bundled Amp filter is checked against the core server manifest.
If the server advertises the missing names but the installed filter excludes them, update the
installed skill/filter rather than changing search parameters or restarting the server.

For a local Amp install, preview the refresh with
`frigg adopt --skill-provider amp --dry-run`. The skill is built into the `frigg` binary, so
update a binary that is older than the server first.
Check the destination: an explicitly loaded project skill can differ from the installer's preferred
global destination. Apply only to the intended install. Server-managed global skills must be
updated in their owning skills repository, not the read-only cache. Preserve the configured MCP
endpoint and credentials; do not blindly replace a remote URL with the bundle's loopback default.
The adopter replaces the skill tree rather than merging customized MCP configuration. For a
custom endpoint, merge the intended `includeTools` changes into the existing configuration, or
safeguard and restore its connection settings after updating the skill and before reloading the host.

After an approved config refresh, reload skills and reconnect/reload MCP in the host, then compare
the callable tools again. If the filter allows a tool but the server omits it, check the running
binary/version and endpoint. If both allow it but the host omits it, investigate host registration.
`Session not found` (MCP `2025-11-25` or older) prevents server comparison: reconnect the expired session through the host;
it does not prove that the server has fewer tools. Do not restart shared services as a diagnostic.

**`post_edit=run_cli_index` means that the repository has no usable index.** Call
`workspace(path=<repo root>)`: it writes a missing index. If the snapshot is still not ready, it is
broken: run CLI `frigg index`. There is no MCP tool `workspace_reindex`, and shell-grepping the repo
is no trust patch.

Frigg indexes a repository when a client opens it by its path, when `workspace` is the first call
over stdio, or when `frigg index` runs. No other call writes the first index. Without one,
`search_text`, `list_files`, `search_symbol` and `read_file` are complete, but `search_hybrid` ranks
worse, and references, implementations and calls are heuristic and can lack rows. Such an answer
says "This repository has no index" and has the `workspace` call in `next_actions`. Make that call,
then repeat the first one before you conclude anything from what is missing.

### Closing repositories

A repository stays open until every client that opened it has closed it:

1. `workspace(path=<repo root>)` → keep `repository.repository_id` and `close_key`
2. Work with that `repository_id`
3. `workspace(close_key=...)` when the task is done

A key works once; using it again changes nothing. In a session, closing affects only that session,
and the end of the session closes everything it opened. Without a session, each
`workspace(path=...)` call is one more opening with its own key, and nothing else closes the
repository. A forgotten one makes calls of other clients fail when they name no repository.

A repository that no call has used for 15 minutes stays open but loses its watcher and caches. The
next call restores both and takes longer; you need to do nothing. Without a session, handles of
earlier results end then too; ask again for new ones.

Use CLI `frigg init` and `frigg index` for explicit maintenance refreshes.

## Precise Generation

Frigg auto-detects and runs supported precise generators during attach/index when the tools are installed and the repo shape matches.

Current auto-generation families:
- Rust
- Go
- TypeScript / JavaScript
- Python
- PHP
- Kotlin on Gradle/KTS workspaces with Kotlin source files

Manual `.frigg/scip/` drops are still valid when:
- the generator is installed in a layout Frigg does not probe
- the repo needs a manual workflow
- you want to pre-populate artifacts yourself

Repository-local precise config lives at `.frigg/precise.json`. Use it for:
- disabling one generator for one repo
- adding `generator_extra_args`
- excluding paths from filtered generation workspaces
- excluding paths from ingest

## Semantic Runtime

Semantic retrieval is optional and runtime-configured. When enabled, it participates in reindex and watch-driven refresh, so it can call the embedding provider automatically over time.

For explicit semantic troubleshooting only, inspect `workspace.runtime`.

## Practical Guidance

- `workspace` is a **gate, not a preamble**: call it when adoption is uncertain, paths look wrong, zeros are surprising, multi-repo default may be wrong, or post-edit freshness matters. Skip it when the first search already hits expected paths and the index is ready.
- If a tool says it cannot resolve a repository, call `workspace` with `path=<repo root or any file inside it>`.
- Use `workspace` to see the default repository and runtime tasks when debugging wrong-repo or freshness issues.
- After edits: inspect authoritative `freshness`. Use `wait_for_refresh` only for leased
  debouncing/refreshing work; otherwise use **path-scoped** live reads for touched files only —
  never treat live-disk as a license for repo-wide shell grep.
- A v2 `completeness.continuation` is bound to the issuing tool, normalized request, repository
  scope, repository snapshot, and the session if there is one. Replay it only as `continuation` on the same request;
  never combine it with legacy `resume_from`. If freshness changes, expect structured
  `STALE_CONTINUATION` recovery and rerun the original request rather than mixing pages.
- Do not reuse a pre-edit `result_handle` / `read_match` pair for touched paths after a freshness transition; re-run the originating search/navigation tool for a new pair. `read_match` also fail-closes with `STALE_PROOF_ANCHOR` (and no bytes) if its revision-bound source changed, was deleted, or cannot be verified. Watch may drop only dirty-path anchors; reindex and unknown dirty sets wipe the repo's session handles.
- `read_file` is the explicit current-live-content path. It is appropriate when historical proof is not needed, but it does not refresh a stale proof pair.
- Branch on `freshness.post_edit`: `use_snapshot` → Frigg; `use_live_disk_for_touched_files` →
  touched paths only; `wait_for_refresh` → brief wait then recheck; `run_cli_index` →
  `workspace(path=<repo root>)`, then CLI `frigg index` if it is still not ready. Prefer exact returned `next_actions` where available.
- Health vocab: prefer `recommended_action` + recovery zeros; use `lexical_ready`/`semantic_ready` only as secondary substrate signals (never full generator scorecards mid-task).
- Progressive disclosure: skill scenarios are agent SSOT; `frigg://policy/*` resources are machine/host secondary surfaces — keep aligned but not a second full skill.
- **Transport dual mode (hosts choose):**
  - **HTTP** (`frigg serve`, adopt-managed `type: http` → `http://127.0.0.1:37444/mcp`): full freshness contract — watch leases, shared caches, several clients on one repository.
  - **Stdio** (client spawns `frigg`): valid single-client/ephemeral contract; transport default is **`WatchMode::Off`** (often `watch_status.reason=mode_off`). Explicit Auto/On can enable watch on stdio. Not broken product — do not claim HTTP-style post-edit freshness or blame ranking for stdio-without-watch staleness. Use `runtime.profile` + `watch_status` together.
  - Prefer HTTP as soon as a second client or subagent shares the repo. Managed adopt **writes** HTTP MCP server entries (`type: http`); hand-written stdio `command` entries stay diverged unless `--force`.
- Harness-specific MCP registration/schema flukes and tool-order preferences are outside Frigg's product contract (**FUT-003**); trust `runtime.tools_exposed` / live `tools/list` over stale host schema caches.
- **Subagent / Task bridge:** Parent can call Frigg while a child spawn intermittently has no Frigg on live `tools/list` (often `Tool not found` on a known Frigg tool) even when host schema files exist. That is **intermittent host registration**, not “subagents never have MCPs” and not hybrid/ranking failure. Invented/phantom names or extended-only tools missing while other Frigg tools work are surface honesty, not inheritance.
  - **Probe-on-spawn:** before Frigg-first routing in a new Task/subagent, confirm Frigg via live host `tools/list` (or a successful Frigg call) — not on-disk descriptors and not the parent session’s tool list. If missing → shell fallback + note harness gap once; do not claim Frigg-first compliance for that spawn.
  - Prefer **HTTP `frigg serve`** when several *registered* clients/subagents should share one runtime. HTTP does not invent child registration.
  - Do **not** invent Frigg `bridge_health` / `subagent_mcp_status` tools — if registration failed, the call never reaches Frigg. Do **not** make Frigg CI depend on host Task MCP inheritance.
- Use CLI `frigg index` only intentionally, usually when you explicitly want to refresh repository-derived data.
