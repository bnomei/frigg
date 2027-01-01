# Frigg guides

Start with [installation and your first search](../README.md#install-and-run).
For a small project you can change while Frigg runs, [trace a port setting in Rust](agent-workflows.md).

## Work with an agent

| I want to… | Start here |
| --- | --- |
| Connect Amp, Claude Code, Codex, Cursor or Copilot | [Client setup and the bundled skill](reference.md#4-add-client-configuration) |
| Find code from an error, a name or a description | [Choose a search](agent-workflows.md#choose-a-search) |
| Check callers, callbacks and tests before a rename | [Check a refactor](agent-workflows.md#check-a-refactor) |
| Look up supported file types and navigation limits | [Language support and SCIP](reference.md#precise-navigation-with-scip) |
| Use one server across repositories and agents | [Open and close repositories](reference.md#open-and-close-repositories) |
| Check whether an edit has reached the index | [After an edit](operator-runbook.md#after-an-edit) |
| Add local embeddings or choose a remote provider | [Semantic search](reference.md#semantic-search) |

## Run Frigg

[Sourcegraph Cloud](https://sourcegraph.com/docs/cloud) connects to your code
hosts for managed search and [navigation across repositories](https://sourcegraph.com/docs/code-navigation).
Use Frigg when your agent needs to check the code you're editing before you
push. It indexes each checkout on your machine, including saved changes you
haven't committed. You don't need to grant a service access to your code host.

Keep one [HTTP server](reference.md#3-choose-and-start-the-mcp-transport)
running and repeat `--workspace-root` for each checkout. Agents and subagents
can reuse the same index and file watcher. Use [`frigg adopt`](reference.md#4-add-client-configuration)
to give different clients the same search instructions.
For one client, stdio starts a dedicated process and leaves file watching off
by default.

Frigg keeps its index in `.frigg/`. [Exclude secrets before indexing](reference.md#safety-and-boundaries).
An installed external indexer can run project code. Embeddings are off by default.
The local provider downloads MiniLM weights on first use. Remote providers receive
the text they embed, including source excerpts and queries.

| Task | Documentation |
| --- | --- |
| Look up commands, tool arguments or defaults | [CLI](reference.md#cli-reference), [MCP tools](reference.md#mcp-tool-surface), [configuration](reference.md#configuration) |
| Diagnose missing tools, stale results or incomplete navigation | [Operator runbook](operator-runbook.md) |
| Reuse a checkout's index in CI | [Portable caches](portable-cache.md) and [GitHub Actions](reference.md#github-actions) |
| Estimate indexing time and server memory | [Measurements and workloads](benchmarks.md) |
| Check how an agent chooses tools and cites results | [Search skill](../skills/frigg-first-code-search/SKILL.md) and [Futura runbook](futura-operator.md) |
| Change or benchmark Frigg | [Project layout](reference.md#project-layout), [development checks](reference.md#development), [performance procedure](performance.md) |

## Upgrading to v1

Frigg now includes its parser, grammars and navigation indexers. You can retire
separate index generation for supported languages. Check [index precedence](reference.md#precise-navigation-with-scip)
first if you supply SCIP files or have external indexers installed.

Restart the server after upgrading. Frigg rebuilds older indexes and recomputes
embeddings, which can incur charges with a hosted provider. See the [changelog](../CHANGELOG.md).

## Licenses and credits

Frigg's package license is [MIT](../LICENSE) AND [Apache-2.0](../crates/cli/LICENSES/Apache-2.0.txt)
AND [MPL-2.0](../crates/cli/LICENSES/MPL-2.0.txt). See the [third-party notices](../crates/cli/THIRD_PARTY_NOTICES.md)
for the parser, grammars and libraries. The [Blood grammar](../crates/grammars/blood/UPSTREAM)
and [standard library signatures](../crates/frigg-scip-blood/std/UPSTREAM) come from
[anomalyco/blood](https://github.com/anomalyco/blood).
