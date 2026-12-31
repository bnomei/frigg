---
name: "frigg-first-code-search"
description: "Default to Frigg MCP instead of shell rg/grep/find/fd/cat/sed for source-code discovery, search, navigation, and proof reads in attached repos. Scenario-first routing: pick the flow, then the tool. Shell remains correct for git, build/test output, generated/unindexed paths, explicit live-disk checks, and when Frigg is unavailable."
version: "2026-07-08"
---

# Frigg First Code Search

Frigg is the default for code discovery, file listing, navigation, exact code search, and bounded source reads.

Before using shell `rg`, `grep`, `find`, `fd`, `cat`, or `sed` for code exploration, use the matching Frigg MCP tool in attached or attachable code repositories.

Shell tools are fallback only for git state and diffs, non-code files, build/test output, generated or unindexed files, explicit live-disk verification, or when Frigg is unavailable.

Do not run parallel shell grep in the same turn as Frigg search on indexed source.

## Pick your scenario first

Start with the most specific anchor you have. If you already know the path and lines, call `read_file` directly. When you need relationships, copy the chosen row’s `target_ref` into the next tool’s `target` unchanged. For proof, read the actual lines.

Compact intent map (same routing, shorter):

```text
Known string or regex -> search_text
Known function/type/API name -> search_symbol
Vague "where is X?" -> search_hybrid, then exact search
Several guesses -> search_batch or parallel search_text
Need proof -> read_match, then read_file
Need impact -> copy a row's target_ref into impact_bundle(target) or navigation; impact_bundle(symbol) remains a legacy/ad-hoc route
Wrong repo, stale index, surprising zero -> workspace
Git/build/generated/unindexed/Frigg missing -> shell fallback
```

Use the current session’s live tools. A parent agent's successful search does not prove a child has Frigg. Check `tools/list`, `runtime.tools_exposed` or a successful call in this session. If registration failed, report that once and use the fallback. Neither `bridge_health` nor `subagent_mcp_status` exists. A missing optional tool does not mean all of Frigg is unavailable.

## Decision table

| Question | First call and what to inspect |
| --- | --- |
| Where does this behavior live? | `search_hybrid` for the concept. Verify a concrete identifier, literal or file from a hit. |
| Which of several spellings or clues fits? | `search_batch` for independent probes. Inspect each probe, including misses. |
| Where is this exact error, setting or route? | `search_text` for the distinctive part. Check the surrounding branch. |
| Which definition do I mean? | `search_symbol` for the name. Compare kind, enclosing type, package and path before choosing. |
| Which paths are indexed? | `list_files` under the expected root. |
| What does this file define? | `document_symbols` for its outline. `explore` can probe, refine or zoom within an anchored file. |
| What does a hit actually say? | `read_match` for the selected row or `read_file` for a known range. |
| What does this occurrence resolve to? | `go_to_definition` at the token. Use `find_declarations` separately when a signature or declaration differs from the body. |
| Who uses this? | `find_references` for uses, `incoming_calls` for direct callers, `find_implementations` for implementations and overrides. |
| What does this code call? | `outgoing_calls` gives provisional edges. Check the caller body and receiver. |
| What breaks if I change it? | `impact_bundle` on one selected target. Read section status before counts. |
| Which code has this syntax shape? | `inspect_syntax_tree` on a real example, then `search_structural` using the returned node kinds. |
| Am I searching the right checkout and revision? | `workspace` if scope or freshness is uncertain. |

## Full shell → Frigg card

| Shell habit | Frigg call |
| --- | --- |
| `rg -n PATTERN` | `search_text(query=PATTERN)` defaults to literal search. |
| Regex or alternation | `search_text` with `pattern_type=regex`. |
| `rg -w` or case-sensitive identifier | Set `word=true` or `case_sensitive=true` as needed. |
| `rg PATTERN src/` | `search_text` with `path_regex='^src/'`. Use the actual repository root, e.g. `^crates/`. |
| `rg -C 3` | `search_text` with `context_lines=3`. |
| `rg -l` or `rg -c` | Set `files_with_matches=true` or `count_only=true`. For counts read `total_matches`, even when `matches` is empty. |
| `rg --files`, `fd`, `find` | `list_files` with a basename `glob` and optionally `path_regex`. |
| `cat` or `sed -n '10,80p'` | `read_file` with `path` and a bounded `start_line` and `end_line`. |

Both `glob='Cargo.toml'` and `glob='**/Cargo.toml'` match root and nested manifests. Add `path_regex='^.+/'` for nested files only, or use `path_regex='^Cargo\.toml$'` for the root only. Set `include_hidden=true` for hidden paths. Ignored and generated files may be outside the index.

## Trace a failure or unfamiliar feature

1. Start from an exact message, test name, route or stack frame. For behavior alone, use hybrid discovery. **BAD: hybrid -> grep**. Follow the strongest relevant hit’s `next_actions[].tool` with its exact `arguments`. If every hit is generated data, try `search_symbol` with one domain term instead of following a data fragment.
2. Give `search_batch` 2–8 independent probes, each with its own `id`, `kind` and `query`: `{"probes":[{"id":"msg","kind":"text","query":"cache full"},{"id":"fn","kind":"symbol","query":"evict"}]}`. The `reciprocal_rank_fusion` merge favors consensus. Read each `probe_summary` before deciding which clue matched.
3. Check the body, caller and condition that connect the symptom to the behavior. When hits are implementations but you need the contract, follow the base type or search for the shared method in the core package. For a generated name, inspect its configuration, schema or registration site before assuming an external dependency.
4. If the first result is a test, use it to find the runtime entry point. Compare `path_class=runtime` with the unrestricted package paths before excluding anything: a path class is a heuristic. For coverage, look separately in tests and fixtures.

`next_actions` are suggestions to call the named tools directly. The lossy `suggested_next` projection is deprecated for at least two minor releases. There is no generic action executor.

## Check impact before editing

Select the declaration by path, kind and owner. Prefer its `target_ref` over a bare name. For a missing local or field, use `search_text` with `word=true`. Without a `target_ref`, pass the file `path` and the name’s 1-based `line` and byte `column` to `go_to_definition`. A column in whitespace can select the enclosing function. Check the selected name before counting uses, and check `ambiguous_location` and `location_warning` for line-only lookups.

- For a broad change use `impact_bundle(target=...)`. In `sections`, distinguish whether the section ran, how trustworthy it is and whether it is complete. An unresolved target can leave every section unrun. Follow each relevant `proof_targets[].action_id` to its `next_actions` entry.
- For one relationship use the corresponding navigation tool directly. Pass `include_definition=false` to count other references. If `incoming_calls` is empty, check `find_references` for callbacks passed to schedulers and handlers registered elsewhere.
- In Blood, brace constructions and matching patterns are references, not direct calls. Use `find_references` on the variant and read the surrounding expression to tell construction from a pattern such as `is .Mouse { .. }`.
- For an `extern` or exported function, use `search_text` on the literal linking name. Check bindings and build scripts even when the graph shows no callers.
- Follow an alias and its function separately. An alias can have only test callers while production code calls the function. For interfaces, inspect the implementation selected by the runtime wiring. Compare implementation paths with `list_files` under the package root to separate shipped classes from test doubles.
- `include_test_mentions=true` finds substrings in test paths. For inline tests in runtime files, check `incoming_calls` or use `search_text` with `word=true`. Read the test and its annotations for skipped cases or expected failures such as `@pytest.mark.xfail` before claiming coverage.
- Check outgoing calls separately. Even after source confirmation, the tool’s `trust=provisional` describes the graph edge.

For structural questions inspect a representative file at a line **and** column first. Validate the query against that example and a nearby counterexample before widening scope. If available, `include_follow_up_structural=true` requests a replayable suggestion. Use text or symbol search for ordinary names.

## Read evidence and interpret empty results

Use `read_match` only with a `result_handle` and a row’s `match_id` from the same result. Hits without an ID count toward the total but lack a verified text snapshot. If archives crowd out source hits, use the suggested filtered search. On expiry or a changed snapshot, rerun the search for a fresh pair.

In Amp, print the default `read_file` or `read_match` result directly as text. Request `presentation_mode="json"` before accessing `.content`, the path or the line range. Use `presentation_mode="citation"` for numbered lines.

For `explore`, leave `presentation_mode` unset on `probe` and `refine`. Only `zoom` accepts `text` or `citation`. Amp returns the structured window first. For numbered lines, use `(await explore({...args, operation: "zoom", presentation_mode: "citation"}).raw()).content[0].text`.

For UTF-8 fixtures where line endings matter, use `read_file` without line bounds. A line window joins lines with LF and omits the last terminator, even when the window covers the whole file.

Before claiming absence or reporting a total:

- Check the repository, language, path filters, ignore rules and literal versus regex mode. If there are no hits, remove one restriction at a time. `scope_excluded_all_candidates` means the filter removed candidates. A runtime-only zero cannot rule out project or support files.
- Read `completeness.unit`. `returned` counts this page; `total`, when supplied, counts the normalized request. `search_text.total_matches` counts raw occurrences, which can differ from collapsed rows. A missing total is unknown.
- Follow `completeness.continuation` only when supplied. Replay the same request with that opaque `continuation` in the same repository, snapshot and session. Do not mix it with `resume_from`. Inspect truncation and incomplete reasons, including each child of a batch or bundle.
- Hybrid results are ranked candidates, never an exhaustive inventory. A complete page in `heuristic_no_precise` or `unavailable_no_precise` mode does not establish semantic coverage. Check exact uses and state the remaining limit. Distinguish an unavailable tool or failed request from an empty answer.

## Workspace and freshness

Skip preflight when hits are from the expected checkout and the snapshot is ready. `workspace()` reports state. For another checkout, call `workspace(path=...)` once and reuse its `repository_id`. Keep any `close_key` in private client state. Close with `workspace(close_key=...)` before a handoff that would lose it. Each stateless open issues a separate key; reopening cannot close an earlier one.

- `snapshot=ready` and `dirty_scope=clean`: use the snapshot immediately on HTTP or stdio.
- For known edits with a leased watcher debouncing or refreshing, follow `wait_for_refresh`, then recheck. If `can_converge_by_waiting=false`, use live disk for touched paths and the snapshot for untouched ones. `mode_off`, `no_lease`, backoff or a blocked watcher are reasons to avoid waiting. Default stdio often has watching off. Shared HTTP can share a watcher across clients.
- `run_cli_index`: opening the root creates a missing index. If it is still unusable, run `frigg index` from that checkout and repeat the original call. A successful text search alone does not establish that navigation is indexed.
- For a detached repository, open its root. If the service is unavailable or a tool fails its contract, use another functioning Frigg route or the narrow shell fallback. Report the limitation once.

## Technical review evidence packet

For each finding, connect a concrete claim to the implementation and a caller or test that demonstrates the consequence. Record the tool, path, start and end lines, and the paired handle and match ID when available. Cite stable source locations to the reader. Separate confirmed behavior from inferred edges and untested cases. Assemble this packet yourself; the MCP resource `frigg://policy/evidence-packet.json` describes its shape.

## Deep references

- [Discovery and evidence](references/discovery-and-evidence.md) for search filters, handles and proof reads.
- [Navigation and structure](references/navigation-and-structure.md) for targeting, call edges and syntax queries.
- [Workflows](references/workflows.md) for longer investigations.
- [Workspace and runtime](references/workspace-and-runtime.md) for adoption and freshness diagnostics.
- [Extended tools](references/extended-tools.md) only when the live session exposes them. Check `frigg://policy/tool-surface.json` for the machine-readable surface.
