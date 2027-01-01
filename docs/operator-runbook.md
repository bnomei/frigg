# Frigg operator runbook

## First checks

1. Check `tools/list` **in the client that failed**. If `workspace` is missing, [check the connection and tool registration](#connection-and-tool-registration) before rebuilding anything.
2. Call `workspace` with `{}`. Verify `repository.root_path` and `repository.repository_id`. If the root is wrong or no repository is selected, [select the repository](#select-the-repository).
3. For stale results, check `index_hint` and [follow `freshness.post_edit.strategy`](#after-an-edit). For missing callers or definitions, check [navigation coverage](#navigation-coverage). If exact search works but natural-language queries miss results, check [hybrid search](#hybrid-search).

Use the diagnostic that matches the question:

| Question | Check |
| --- | --- |
| Is the HTTP process responding? | `GET /healthz` on the server that hosts `/mcp`. A successful response says nothing about a particular index. |
| Which tools and tasks does that process have? | `GET /status` reports `frigg_version`, `runtime.tools_exposed` and `runtime.tool_surface_profile`. Look for the repository ID in `runtime.active_tasks` and `runtime.recent_tasks` when present. The `repositories` list covers startup roots only. |
| Which repository will this client use? | MCP `workspace` reports the selected repository, its storage and watch lease, and freshness. It can open a repository and start indexing. |
| What is on disk? | Run `frigg status --json` from the repository root. Read `repositories[].storage.index_state`, `db_path` and any `error`. This does not start a server or take a watch lease. `watch.configured_mode` is not live watch status. |

If `frigg status --json` says `uninitialized` after a successful index, check `workspace` for the same root before rebuilding. The CLI status check looks up the path-derived ID. An index stored under a positional ID such as `repo-001` can still be `ready` in MCP, which reuses the database's sole repository partition.

## Connection and tool registration

`frigg serve` listens at `http://127.0.0.1:37444/mcp` by default. Check the host, port and `/mcp` path on connection errors. If bearer authentication is configured, it also applies to the diagnostic endpoints. Compare `x-frigg-instance-id` across responses if you suspect a restart or different server processes.

**HTTP, MCP `2026-07-28`:** Requests stand alone. Use `server/discover` to check `supportedVersions`. Do not send `initialize` or `Mcp-Session-Id`. For example, to list tools on a default loopback server without authentication:

```bash
curl -sS http://127.0.0.1:37444/mcp \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -H 'Mcp-Protocol-Version: 2026-07-28' \
  -H 'Mcp-Method: tools/list' \
  --data '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{
    "io.modelcontextprotocol/protocolVersion":"2026-07-28",
    "io.modelcontextprotocol/clientCapabilities":{}
  }}}'
```

For `tools/call`, change both method values, set `Mcp-Name` to the tool name and add `name` and `arguments` alongside `_meta` in `params`. See the [sessionless HTTP examples](../crates/cli/tests/sessionless_http.rs).

**HTTP with a session:** A `404` with `x-frigg-session-recovery: initialize` means the old session is gone. Initialize without the old `Mcp-Session-Id`, reopen the repositories, and rerun searches to get new handles. Do not replay the failed call blindly.

**Tool not found:** A parent agent's tools and cached schema files do not establish that a child agent has a live connection. If only the child lacks Frigg, check the host's MCP registration for that child. Sharing an HTTP process does not register tools in each client. If only one name is missing, compare `tools/list` with `/status` and `frigg://policy/tool-surface.json`. Playbook tools require both a build with `playbook` and the `extended` profile. If the tools are present but the client prefers grep, check the client's routing policy.

## Select the repository

Pass these arguments to `workspace`. Replace `/srv/app` with a path on the server, `ID` with `repository.repository_id` and `KEY` with `close_key` from the response.

| Arguments | Effect |
| --- | --- |
| `{}` | Show the current selection and available roots. Frigg can select a single root or use the server's working directory when no root has been chosen. |
| `{"path":"/srv/app"}` | Open the Git repository containing this file or directory. Add `"resolve_mode":"direct"` to select the directory itself. Check the returned root and save any `close_key`. |
| `{"repository_id":"ID"}` | Select an open repository. Use the ID for subsequent status and repository-scoped calls instead of opening the path repeatedly. |
| `{"close_key":"KEY"}` | Release that opening on the same server and, if applicable, in the same session. Send the key alone. `closing.state` is `closed` or `open_for_other_clients`. `closing.key_already_used: true` means the call changed nothing. |

If Frigg rejects a path outside the authorized roots, check `authorized_roots` in the error and start the server with `--workspace-root` for the intended repository. Repeat the flag for multiple roots. Roots configured this way and the Git root of the server's working directory stay open without a close key.

- **Sessionless HTTP:** Clients share open roots, not a persistent default. `open_repositories` lists up to ten IDs and paths; `open_repository_total` counts all of them. A search without an ID uses the only open root. With several open, `workspace` with `{}` lists them without selecting one, and an unscoped search fails. Pass `repository_id` even if an earlier request selected that repository. Each path opening that returns a key needs its own close call.
- **Stdio or an HTTP session:** Check `repositories` and `session_default`. Selecting a repository normally sets the default for later calls. Pass `"set_default":false` to preserve an existing default. Stdio serves one client per process, including for MCP `2026-07-28`.

Opening a trusted repository can update `.frigg/` and run installed indexers. Frigg allows up to 10 seconds for initial index work, then lets it continue in the background. It publishes lexical results before precise generation finishes. When embeddings are enabled, the background embedding pass waits for precise generation. The client need not wait for either stage to read source.

## After an edit

**Check `index_hint` first.** While the index is being written, `freshness.snapshot.state` can already be `ready`. `search_text` can search the files, but symbol search and navigation may miss results and hybrid ranking may change. Check `workspace` again by ID rather than starting another index run.

Otherwise use `freshness.post_edit.strategy`. The top-level `recommended_action`, `gate_hint` and `fresh_enough_for` summarize this information for older clients.

| Strategy | Action |
| --- | --- |
| `use_snapshot` | Use the indexed results. Check any separate navigation or embedding hints. |
| `use_live_disk_for_touched_files` | Read edited paths with `read_file`. Do not wait for an idle or disabled watcher. For a repository-wide refresh, run `frigg index --changed` at the root. |
| `wait_for_refresh` | A leased watcher has pending or running work. Wait briefly, then check `workspace` by ID. If this persists, [check the watch logs](#watch-and-storage-recovery). |
| `run_cli_index` | Inspect `repository.storage.error`. If the index is missing, opening the path can create it. If it remains missing, uninitialized or broken, run `frigg index` at the root. `frigg init` alone does not fill the search index. |
| `adopt_repo` | Select an open ID or open the repository by path. |
| `frigg_unavailable` | Restore the service connection and check the repository path and storage access before retrying. |

`freshness.snapshot.state` describes the stored index, not whether watch is running. `freshness.dirty_scope` distinguishes `clean`, `known_changed_paths` and `unknown_repository_dirtiness`. In the last case an empty or absent `freshness.changed_paths_since_snapshot` does **not** mean clean. Treat index results across the repository as potentially stale.

For a particular tool, check `freshness.tool_capabilities[]` for `source_basis`, `availability`, `path_scope` and any `required_recovery`. A live read cannot validate an old match location. On `STALE_HANDLE`, `MIXED_HANDLE` or `STALE_PROOF_ANCHOR`, rerun the original search and use the new `result_handle` and `match_id` together. Session-based handles last up to five minutes, with at most 64 cached results. Sessionless matches can expire on source changes, idle cleanup, repository close or server restart.

## Watch and storage recovery

Loopback HTTP enables watch by default. Stdio defaults to `off`; explicitly setting `--watch-mode auto` or `--watch-mode on` enables it. Remote HTTP needs `on`. Use `--watch-mode off` if another process maintains the index.

Check `repository.watch.active` and `repository.watch.lease_count` for the selected root. The process-wide `watch_active` flag alone does not establish that this root is watched. Sessions keep their leases while the repository is open. After 15 minutes without a tool call using the repository, Frigg can release its caches and the shared sessionless watcher. The next sessionless call using the root reacquires the watcher. Background work can delay cleanup but does not reset that timer.

Wait for edits only when `freshness.continuous.can_converge_by_waiting` is true and the strategy says to wait. This requires a leased watcher in `debouncing` or `refreshing`. `active` can mean idle. In `mode_off`, `no_lease`, `retry_backoff`, `blocked` or `notify_degraded`, read touched paths directly. For watch events in server logs, start the service with `frigg serve --verbose`.

| Symptom | What to check or do |
| --- | --- |
| Results lag during edits | The watcher waits for a quiet period (2,000 ms by default; `--watch-debounce-ms` or `FRIGG_WATCH_DEBOUNCE_MS`) before refreshing the manifest for changed files. Edits during a run can queue another pass. A successful refresh can queue a separate semantic pass. |
| Watch refresh reports `retry` or logs `built-in watch mode refresh failed; retry scheduled` | Inspect the error, refresh class and retry delay. Retries start at 5,000 ms (`--watch-retry-ms` or `FRIGG_WATCH_RETRY_MS`) and double up to 16 times the base delay. |
| `failed to register watcher` due to directory count | Check the system watch limit (`fs.inotify.max_user_watches` on Linux). Raise it and retry in a minute, or disable watch and refresh manually. |
| `.frigg/` or `storage.sqlite3` disappears | The watcher schedules one full rebuild after debounce. If it fails with `no_index`, it waits for another change rather than retrying on a timer. Correct the cause and run `frigg index`. |
| `storage_schema_incompatible` | This also blocks timed retries. Compare CLI and service versions. `frigg index` rebuilds an older index. For a database written by a newer version or another program, identify the writer and preserve the database before replacing it. |
| `database is locked` | Check competing Frigg processes, tests and refreshes writing `.frigg/storage.sqlite3`. SQLite waits up to `FRIGG_SQLITE_BUSY_TIMEOUT_MS` (default 30,000 ms). Avoid duplicate writers before increasing the timeout. |
| Database missing but `storage.sqlite3-wal`, `storage.sqlite3-shm` or `storage.sqlite3-journal` remains | Stop all processes using that index, move the remaining SQLite files aside, then run `frigg index`. |

## Navigation coverage

Frigg's [12 built-in SCIP resolvers](../crates/cli/src/languages/resolvers.rs) cover [14 source languages](../crates/cli/src/languages/registry.rs) without building the project. Java and Kotlin share the `kotlin` generator key and `.frigg/jvm/`. PHP and Blade share `php` and `.frigg/php/`. The other keys are `rust`, `go`, `typescript`, `python`, `lua`, `roc`, `nim`, `goose`, `blood` and `rattle`.

When coverage differs between machines, check the inputs in this order:

1. Look for `.scip` or SCIP `.json` files directly in `.frigg/scip/`. A matching file can suppress the **whole** built-in resolver, even when the file covers only part of the project. Check for stale artifacts and `precise.ingest_excludes` in [`.frigg/precise.json`](reference.md#precise-navigation-with-scip).
2. Check `frigg --verbose index` for the selected tool. For matching projects Frigg prefers an external generator that passes its probe. It can find tools inside the project as well as on `PATH`. `precise.disabled_generators` disables generation for the key, **not** just the external tool. It does not prevent ingestion of supplied files.
3. Check `workspace` for `precise_hint` during generation. `precise_left_out` can report that the estimated Java/Kotlin index exceeds the 1.5 GiB budget. Reduce the input with `precise.generation_excludes` or supply a SCIP file. Built-in resolvers also treat source files larger than 2 MiB as unreadable, even if you raise `--max-file-bytes`.

Pass a chosen search row's `target_ref` unchanged as `target` to navigation. Check `target_selection.status`, `mode` and `completeness` separately. A page can be complete even when the underlying index covers only part of the code.

| Mode | Interpretation |
| --- | --- |
| `precise` | The lookup used precise data. Check that the selected target is the one you intended. |
| `precise_partial` | Coverage is incomplete. Verify missing areas against source and check the index for that language. |
| `heuristic_no_precise` | Frigg inferred matches from source. Check them with `read_file`, `search_symbol` or `search_structural`. |
| `unavailable_no_precise` | The lookup lacks usable precise data. Do not interpret an empty result as proof that there are no references or callers. |

For call hierarchy, check `availability` when present. `outgoing_calls` marks callees `provisional` even if the caller resolved precisely. Verify the call sites before relying on them. In TypeScript, `enclosing_anonymous_callback` locates the callback that made the call; `source_symbol` names its enclosing owner. The resolver scans JavaScript and templates for possible uses of TypeScript names, not precise links there.

Some missing definitions are expected. For instance, `implicit_parameter` on a Goose block's `it` means there is no written declaration. For [Rattle](reference.md#rattle), Frigg reads static build rules and program references, not computed Bazel dependencies or standalone proof symbols. Check the source with `search_text` before treating a missing link as evidence of absence.

For generator failures, run `frigg --verbose index` and inspect each generator's tool, output path, artifact count and bytes, duration, failure class, detail and suggested next step. A generator can time out, fail or be missing without failing the whole command. Check the tool's environment and output, then rerun `frigg index`. External tools can execute repository code or write files; install and run them only for trusted projects.

Watch restores missing built-in indexes separately from SQLite. While a session keeps a repository open, Frigg remembers previously active indexes even after idle cache cleanup. A watched source edit can restore them, subject to memory, exclusions and external coverage. A database rebuild or lookup alone does not trigger this recovery, and recovery does not launch external generators.

## Hybrid search

`search_hybrid` ranks candidates. Its compact `ranking_note` indicates when semantic results did not contribute or graph evidence influenced ranking. To diagnose weak recall, repeat the query with `"response_mode":"full"`. Check `metadata.semantic_requested`, `metadata.semantic_status`, `metadata.semantic_reason` and `metadata.channels.semantic`.

| Semantic status | Interpretation and action |
| --- | --- |
| `ok` | Retrieval ran. Compare `metadata.semantic_hit_count` with `metadata.semantic_match_count`: hits need not reach the returned results. |
| `disabled` | Check whether the runtime is enabled and whether the request disabled semantic recall. A channel status of `filtered` also appears as `disabled` in the summary; check the filters and channel reason. |
| `unavailable` | Check provider configuration and stored embeddings. While `workspace` returns `semantic_hint`, the first embeddings are still being created and ranking proceeds without them. |
| `degraded` | Semantic evidence may be partial. Check credentials, rate limits, provider errors and index freshness. Use exact text or symbol search in the meantime. |

`semantic_status=strict_failure` is an error, not a channel status. Repair the provider or turn off `FRIGG_SEMANTIC_RUNTIME_STRICT_MODE` if fallback is acceptable. A failed background embedding pass does not undo successful lexical indexing.

### Hybrid graph channel vs navigation graph

`metadata.channels.graph_precise.pipeline` is `hybrid_ephemeral`: ranking expands candidates using stored path projections or temporary file analysis. A match's `graph_mode` can be `projection`, `heuristic_symbol_graph`, `heuristic_implementation` or `unknown`. Mixed evidence reports the less certain recognized source. This is not a call hierarchy. Resolve the symbol with `search_symbol` or `go_to_definition`, then check `find_references` or `incoming_calls` and read the source. Ranking projections and navigation data can go stale independently.

### Semantic models and presets

Semantic search is off by default. Set `FRIGG_SEMANTIC_RUNTIME_ENABLED=true` for both indexing and serving. Without an explicit provider, Frigg uses local MiniLM; the presence of a cloud API key does not select a provider. Remote providers receive the text to embed.

The MCP resource `frigg://policy/semantic-models.json` (`frigg.policy.semantic_models.v1`) lists model defaults, dimensions, credentials and limits. Its presets document settings under `expands_to`; they are not CLI flags or quality scores. For language support, use `frigg://policy/support-matrix.json`.

| Preset | Provider and model | Requirements |
| --- | --- | --- |
| `offline-small` | `local`, `all-MiniLM-L6-v2` | No key. Frigg prepares the model on first use. MiniLM is general-purpose; confirm identifiers with exact search. |
| `cloud-openai` | `openai`, `text-embedding-3-small` | `OPENAI_API_KEY` |
| `cloud-google` | `google`, `gemini-embedding-001` | `GEMINI_API_KEY` |
| `openai-compat-selfhost` | `openai_compat`, backend model ID (default `text-embedding-3-small`) | Full embeddings POST URL and a bearer token. |

For `local_model_prepare_failed`, check the download and cache permissions. Set `FRIGG_SEMANTIC_MODEL_CACHE` to select the cache directory. If `HF_HOME` interferes with model loading, unset it and retry.

For an OpenAI-compatible endpoint, supply `FRIGG_OPENAI_COMPAT_API_KEY` through the process environment. Otherwise Frigg falls back to `OPENAI_API_KEY`; avoid sending that key to an unintended endpoint. Replace the example URL and model ID with the backend's values:

```bash
export FRIGG_SEMANTIC_RUNTIME_ENABLED=true
export FRIGG_SEMANTIC_RUNTIME_PROVIDER=openai_compat
export FRIGG_SEMANTIC_RUNTIME_OPENAI_COMPAT_ENDPOINT=http://127.0.0.1:1234/v1/embeddings
export FRIGG_SEMANTIC_RUNTIME_MODEL=my-embedding-model
frigg index
```

Run a full `frigg index` after enabling semantic search, changing provider or model, or upgrading the `path:` and `language:` headers Frigg adds to documents before embedding. `--changed` can leave untouched chunks using the old format. Stored excerpts remain source text. Restart the service with the same semantic settings.

### What “dimensions” and “padding” mean

Frigg stores each vector at its native width in SQLite's `semantic_chunk_embedding` table. `native_dimensions` is the returned or requested width (384 for MiniLM, 1,536 requested for Gemini). `projection_dimensions` is the maximum supported width, 1,536. For shorter vectors, `pad_to_projection` means missing coordinates count as zeros during comparison. This preserves cosine similarity; it does not add information.

Search compares vectors within a `(repository_id, provider, model)` partition. The endpoint URL is not part of that key. If a replacement backend produces incompatible vectors, use a distinct model ID rather than mixing them under the old name.

There is no separate vector index to repair. `frigg index --validate-embeddings` checks after indexing that every chunk has a usable embedding. Empty, non-finite, all-zero and oversized vectors are rejected. Check the reported chunk and provider output.

## Maintainer guidance

### When to grow the public MCP surface

Prefer a skill that combines existing search, navigation and read tools. Fix ranking or policy errors internally and verify them with evaluations for the affected languages. Add a public tool only when a sequence of calls cannot share the required handles or recovery budget. Follow [the `impact_bundle` pattern](../crates/cli/src/mcp/server/navigation_tools/impact_bundle.rs): compose existing implementations rather than duplicating them for each workflow.

### When to split large modules

- Split when unrelated changes repeatedly collide, not at a line-count threshold. For example, separate hybrid result presentation from exact-match assistance. Extract pure helpers and tests first while working on the behavior.
- Keep [`PUBLIC_TOOL_NAMES`](../crates/cli/src/mcp/types.rs), the [`#[tool]` registrations](../crates/cli/src/mcp/server.rs) and [profile filtering](../crates/cli/src/mcp/tool_surface.rs) easy to trace. Keep routing thin and update [freshness classifications](../crates/cli/src/mcp/server/workspace_freshness.rs) for new tools.
- Keep [search policy](../crates/cli/src/searcher/policy/) organized by ranking stage. Document which stage owns a rule before adding another directory. Split out a crate only when it provides a concrete benefit across the workspace.
