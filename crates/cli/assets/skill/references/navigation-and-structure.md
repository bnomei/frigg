# Navigation And Structure

## General Rules

- Navigation tools can resolve by `symbol` or by source location.
- Source locations use canonical repository-relative `path` plus 1-based `line` and `column`.
- A `symbol` with a `path` means what has exactly this name in that file, or else in its language. It
  can also be a field or a variable.
- If several symbols fit, `target_selection.status` is `disambiguation_required` and `candidates` lists
  them. Repeat the call with `path`, `line` and `column` of the one you mean.
- Read the top-level `mode` first:
  - `precise`
  - `precise_partial`
  - `heuristic_no_precise`
  - `unavailable_no_precise`

Treat `heuristic_no_precise` as useful but weaker. Treat `unavailable_no_precise` as an honest “not enough precise data” signal, not as proof that nothing exists.

After an edit, Frigg writes its precise data again. Answers do not wait for that: until it is there,
they are heuristic and can be empty. The `message` then says that the data is still being written,
and `metadata.precise_absence_reason` is `precise_data_is_being_written`. Repeat the same call in a
moment before you conclude anything from what is missing.

At a place where the name comes from a dependency or the language, navigation tools return no rows and
the `error_code` `OUTSIDE_REPOSITORY`. With `mode` `precise` that is the whole answer: a symbol of the
repository with the same name is another one. If Frigg knows which package declares the name,
`find_references` and `incoming_calls` list its uses in the repository, and
`target_selection.status` is `outside_repository`. Otherwise `search_text` finds where it is written.

The `error_code` `UNRESOLVED_NAME` means that Frigg does not know what the name at the place means, and
that no symbol in an outline fits. A field, a parameter or a variable can still have the name.
`search_text` finds where it is written.

At `Self` in Rust, navigation tools answer about the type or trait that it stands for. `find_references`
does not list the places of `Self` among the references of the type. In `impl Play for &Dot`, nothing
declares the type of `Self`. Then the `error_code` is `UNRESOLVED_NAME`, the `message` names the type
`&Dot`, and `next_actions` finds `Dot` if the repository declares it.

## Navigation completeness is separate from navigation precision

Bounded navigation collections expose `completeness`: `unit`, page-local `returned`,
exact-or-absent `total`, `complete`, `truncated`, typed reasons, and optional v2
`continuation`. A complete page proves the returned active-mode collection was exhausted; it does
**not** upgrade `mode` from `precise_partial`, `heuristic_no_precise`, or
`unavailable_no_precise` to precise semantic coverage. Read both fields before making a claim.

Use `completeness.continuation` only by replaying the same tool and normalized request with
`continuation=<opaque token>`. It is bound to the request and the repository snapshot, so changed inputs
or source state fail as scope mismatch or stale. Navigation tools use v2 continuation as output;
do not combine it with any legacy cursor form.

Compact-first rule:
- navigation and outline tools default to compact responses
- compact mode keeps the important top-level contract fields such as `mode`, `availability`, and the result rows themselves
- ask for `response_mode=full` only when you need `metadata` or `note`
- compact responses still return `result_handle` plus per-row `match_id` values so you can reopen one hit with `read_match`
- `inspect_syntax_tree` and `search_structural` are always structured; they do not currently accept `response_mode`

`include_follow_up_structural=true` is an opt-in across the structure-aware surfaces below. When enabled, Frigg attaches typed `follow_up_structural` suggestions that replay into `search_structural`. These are best-effort AST follow-ups, not echoes of the original query. Phase 1 is `inspect_syntax_tree` plus `search_structural`; phase 2 is `document_symbols`, `find_references`, `go_to_definition`, `find_declarations`, `find_implementations`, `incoming_calls`, and `outgoing_calls`. `search_hybrid` and `search_symbol` do not expose this payload.

## `find_references`

Important inputs:
- `symbol`
- `repository_id`
- `path`
- `line`
- `column`
- `include_definition`
- `include_follow_up_structural`
- `limit`

Important outputs:
- `total_matches`
- `matches`
- `completeness`
- `result_handle`
- `mode`
- `metadata` and `note` only when `response_mode=full`

Each reference hit carries `match_kind`, so distinguish:
- `definition`
- `declaration`
- `reference`

When opted in, each match may also carry `follow_up_structural` suggestions for replayable structural narrowing. Canonical `next_actions[].tool` and exact `next_actions[].arguments` remain authoritative across compact and full modes.

Use `include_definition=false` when you want caller or usage sites without the defining row mixed in.

`total_matches` is the exact known pre-page total for the active navigation mode, not the length
of `matches` on this page. If coverage cannot establish that total, use the exact-or-absent total
and reasons in `completeness` rather than inferring one from rows.

## `go_to_definition`, `find_declarations`, `find_implementations`

Use these when you have a concrete symbol or a concrete cursor location.

### Agent routing (definition-first)

| Need | Tool |
| --- | --- |
| Where is this **implemented** / body anchor? | **`go_to_definition(symbol=…)`** (default after `search_symbol`) |
| True **declaration** vs definition matters (C/C++ headers, TS ambient, PHP interface, re-exports)? | `find_declarations(symbol=…)` **only then** |
| Trait/interface **impls**? | `find_implementations` |

Both def and decl tools remain for **IDE/LSP parity** and future precise declaration edges. Agents should **not** call them serially by default or treat near-duplicate rows as two independent anchors. Shared resolution stack; product posture is definition-first.

Common inputs:
- `symbol`
- `repository_id`
- `path`
- `line`
- `column`
- `include_follow_up_structural`
- `limit`

Common outputs:
- `matches`
- `completeness`
- `result_handle`
- `mode`
- `ambiguous_location` / `location_warning` when path+line was used **without** `symbol` and `column` on a line with several names (do not edit from those defs until re-resolved with one of them)
- `metadata` and `note` only when `response_mode=full`

**Path+line trap:** Prefer `search_symbol` → `go_to_definition(symbol=…)`. On dense lines, path+line alone can jump to the wrong identity. When `ambiguous_location=true` (or `location_warning` is set), retry with `symbol` (and pass `column` only when the symbol hit includes one). Do not invent `column: 1` to “fix” dense lines — prefer `symbol=` always.

Inspect per-match precision hints when present:
- `precision`
- `fallback_reason`
- `relation`
- `follow_up_structural`

If a location-based jump underfills or is flagged ambiguous, try:
- `search_symbol` then `go_to_definition(symbol=…)`
- `document_symbols`
- `find_references`
- a tighter source location on the actual token (path+line+column **and** symbol when known)

For `find_implementations`, be more cautious on generic traits or blanket impl patterns. `heuristic_no_precise` can still be useful, but it is weaker evidence than a concrete precise implementation edge.

## `incoming_calls` and `outgoing_calls`

Call hierarchy is the most precise-data-sensitive part of Frigg.

Important outputs:
- `matches`
- `completeness`
- `result_handle`
- `mode`
- `availability`
- **`outgoing_calls` only:** `trust` (always `provisional` today) and always-on compact `trust_note` — not stripped in compact mode
- `metadata` and full-mode `note` only when `response_mode=full`

When opted in, each match may also include `follow_up_structural`.

Read `availability` before treating empty matches as meaningful. If `availability.status` says the result is unavailable without precise data, say that explicitly.

Trust guidance:
- `incoming_calls` is often good enough to map believable entry paths
- `outgoing_calls` is **provisional** on the wire (`trust=provisional` + `trust_note`); confirm callees with `read_file`, `find_references`, or `search_structural` before asserting blast radius. Do not treat a long callee list as verified structure.

## `document_symbols`

Use `document_symbols` for a hierarchical file outline.

Best use cases:
- overloaded names
- large files
- finding the enclosing class / impl / function before a follow-up jump

Important inputs:
- `path`
- `repository_id`
- `top_level_only`
- `include_follow_up_structural`
- `response_mode`

Important outputs:
- `symbols`
- `completeness`
- `result_handle`
- `metadata` and `note` only when `response_mode=full`

Use `top_level_only=true` for a cheap first outline when you only need the file’s main entrypoints before deciding whether deeper navigation is worth the extra tokens.

When opted in, each returned symbol item may include `follow_up_structural` suggestions you can replay with `search_structural`.

## `inspect_syntax_tree`

Use `inspect_syntax_tree` before `search_structural` whenever the node shape is unclear.

Important inputs:
- `path`
- `repository_id`
- `line`
- `column`
- `max_ancestors`
- `max_children`
- `include_follow_up_structural`

Important outputs:
- `language`
- `focus`
- `ancestors`
- `children`
- `ancestors_completeness`
- `children_completeness`
- `follow_up_structural`

This is the safest way to learn the real Tree-sitter node kinds before writing a structural query.

Practical caution:
- it is cursor-sensitive
- if the focus lands on punctuation or an unexpected wrapper node, move the cursor onto the identifier or call token and retry

## `search_structural`

Use `search_structural` when syntax shape matters more than ranking or symbol metadata.

Important inputs:
- `query`
- `language`
- `repository_id`
- `path_regex`
- `limit`
- `result_mode`
- `primary_capture`
- `include_follow_up_structural`

Important outputs:
- `matches`
- `result_mode`
- `completeness`
- `metadata`
- `note`

When opted in, each structural match may also include `follow_up_structural`.

Practical rules:
- grouped match rows are the default; use `result_mode=captures` when you need raw capture rows
- use `primary_capture` when your query includes helper captures but you want one specific capture to anchor the visible row
- read `anchor_capture_name`, `anchor_selection`, and `captures` before assuming the visible row tells the whole structural story
- the query must be a valid Tree-sitter query for the target language grammar
- Blade queries use the same syntax without fields (`name:`), `MISSING`, and predicates other than `#eq?`, `#match?`, `#any-of?` and their negations; the error names an unsupported part
- if Frigg reports an impossible pattern or invalid query, inspect the AST first
- use `path_regex` to keep structural scans bounded
- for complex proof queries, `search_structural` is often more reliable than call-graph inference

Example flow:
- Query: `(function_item name: (identifier) @name) @match`
- Default grouped result: one row per function, typically anchored to `@match`
- If you want the function name token as the visible row: set `primary_capture=name`
- If you want every capture as its own row to debug the query: set `result_mode=captures`

## `impact_bundle`

`impact_bundle` composes symbol lookup, references, incoming calls, and policy-selected
implementations. `sections[]` is authoritative: every section has the closed `section` name,
`execution` (`included`, `omitted_by_policy`, or `not_run_target_unresolved`), independent
`trust`, `completeness`, rows, and row-bound `proof_targets`. Do not turn a policy omission or an
unresolved target into truncation, an exact zero, or semantic coverage. Trust is independently
`resolved_target { resolution_source }`, `exact_literal_text`, or `navigation { mode }`.
The top-level `completeness` only conjoins included sections; legacy per-list fields and summary
counts remain compatibility projections. `top_paths_truncated` is only a summary-shaping signal.

For an exact prior result, send its `target_ref` as `target` instead of reducing it to a symbol
name. `impact_bundle` accepts exactly one of non-empty legacy `symbol` or `target`:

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

The supplied target resolves once and is given directly to each child computation; Frigg does not
rerank a symbol name or silently choose a first match. Legacy `impact_bundle(symbol=...)` remains
valid, but same-rank results return structured disambiguation and every child section is
`not_run_target_unresolved`. Do not combine `target` with `symbol`,
`path`, `line`, or `column` (`CONFLICTING_TARGET_INPUT`). A matching top-level `repository_id` is
an allowed assertion; a different one returns `TARGET_REPOSITORY_MISMATCH`.

`proof_targets[]` deterministically indexes actual returned rows by section and carries the
canonical `action_id`; locate that id in `next_actions[]` and invoke its named existing tool with
the exact arguments. Test mentions are not default evidence: set `include_test_mentions=true` to
run one exact-literal search under `test`/`tests`; a zero result stays an included zero section
without a row-bound proof action. `impact_bundle` never adds outgoing calls—use the separate,
provisional `outgoing_calls` surface and confirm it with source reads.
