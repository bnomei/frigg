# Frigg

[![Crates.io](https://img.shields.io/crates/v/frigg)](https://crates.io/crates/frigg)
[![Build status](https://github.com/bnomei/frigg/actions/workflows/ci.yml/badge.svg)](https://github.com/bnomei/frigg/actions/workflows/ci.yml)
[![Discord](https://flat.badgen.net/badge/discord/bnomei?color=7289da&icon=discord&label)](https://discordapp.com/users/bnomei)
[![Buy me a coffee](https://flat.badgen.net/badge/icon/donate?icon=buymeacoffee&color=FF813F&label)](https://www.buymeacoffee.com/bnomei)

**Frigg is local code search and navigation for coding agents.** It serves your repositories over the Model Context Protocol (MCP). Claude, Codex, Amp, Cursor and other clients can share one running process and follow a search result straight to the source.

Ask “What would break if I renamed `parse_config`?” Frigg can find the declaration, distinguish its callers from unrelated uses of the same name, and return just the lines your agent needs to check. If you only know what the code does, hybrid search ranks files using text, paths, relationships between symbols and optional embeddings.

[![Frigg in a terminal](https://raw.githubusercontent.com/bnomei/frigg/main/frigg.gif)](https://asciinema.org/a/1260121)

## Quickstart

Install from source with Rust 1.92 or newer:

```sh
cargo install --locked --git https://github.com/bnomei/frigg.git frigg
```

Prefer a prebuilt binary? The [installer and packages](docs/reference.md#1-install-frigg) follow [published releases](https://github.com/bnomei/frigg/releases), which can lag behind the source.

From the root of a trusted Git checkout, build the index and start the server:

```sh
frigg index
frigg serve --workspace-root "$PWD"
```

Connect your MCP client to `http://127.0.0.1:37444/mcp`. Ask it to **use Frigg to find a function, show its callers and cite the source lines**. Keep the server running to watch for edits. Repeat `--workspace-root` to share more repositories.

For client-specific setup, preview what `frigg adopt --client amp --dry-run` would change. Replace `amp` with `claude`, `codex`, `cursor` or `copilot` as needed. For a single client over stdio, launch `frigg --workspace-root /absolute/path/to/repo` without `serve`. Stdio leaves watching off by default.

## First index in seconds

| Repository | Files scanned | Fresh `init` + `index` |
| --- | ---: | ---: |
| [bat](https://github.com/sharkdp/bat) | 846 | 0.8 s |
| [ComfyUI](https://github.com/Comfy-Org/ComfyUI) | 1,314 | 2.3 s |
| [Ruff](https://github.com/astral-sh/ruff) | 9,501 | 3.5 s |
| [Blood compiler](https://github.com/anomalyco/blood) | 7,660 | 10 s |

These are rounded medians of ten runs on an eight-core Linux machine, starting without `.frigg/`, with built-in navigation on and embeddings off. A subsequent `frigg index --changed` with no edits took about 30–150 ms on these checkouts.

## What your agent can ask

| Question | Start with |
| --- | --- |
| Where does this exact error occur? | `search_text` for literals or regex, then `read_match` |
| Where do we retry failed uploads? | `search_hybrid` for a concept, then `read_file` |
| Which `send` does this line call? | `go_to_definition` at the source position |
| Who uses this API? | `search_symbol`, then pass the chosen `target_ref` as `target` to `find_references` or `impact_bundle` |
| Which functions match this syntax pattern? | `inspect_syntax_tree` and `search_structural` |

Frigg parses **14 source languages**: Rust, Blood, Python, Go, TypeScript (`.ts`, `.tsx`, `.mts`, `.cts`), Java, Kotlin, PHP, Blade, Lua, Roc, Nim, Goose and [Rattle](docs/reference.md#rattle). Text search also works on other file types.

### Moving to v1

Earlier versions needed separate indexers for precise navigation. Frigg now ships its Rust parser, grammars and **12 built-in SCIP resolvers** for all 14 languages. Java and Kotlin share `kotlin`; PHP and Blade share `php`. You can skip the separate indexing step. [External indexers and supplied SCIP files](docs/reference.md#precise-navigation-with-scip) can still take precedence. Navigation distinguishes precise links from partial or inferred results.

## What stays local

Frigg stores indexes in `.frigg/` and respects ignore rules. Keep secrets out of the index and use trusted repositories: Frigg can run an installed external indexer when one is available. Text search runs in-process by default and does not require `rg`.

Semantic search is off by default. The [local provider](docs/reference.md#semantic-search) downloads MiniLM weights on first use and embeds code on your machine. Remote providers send text to the configured service. After enabling embeddings or changing models, run `frigg index`.

## Documentation

- [Client configuration](docs/reference.md#4-add-client-configuration) and [Frigg search skill](skills/frigg-first-code-search/)
- [CLI and MCP reference](docs/reference.md#cli-reference), [settings](docs/reference.md#configuration) and [troubleshooting](docs/reference.md#troubleshooting)
- [Operator runbook](docs/operator-runbook.md) and [portable CI caches](docs/portable-cache.md)
- [Development](docs/reference.md#development), [performance SOP](docs/performance.md) and [changelog](CHANGELOG.md)

## License

Frigg's package license is [MIT](LICENSE) AND [Apache-2.0](crates/cli/LICENSES/Apache-2.0.txt) AND [MPL-2.0](crates/cli/LICENSES/MPL-2.0.txt).

The [grammar crates](crates/grammars/) include upstream rules and license notices. The Blood grammar and standard library signatures come from [anomalyco/blood](https://github.com/anomalyco/blood). See the [grammar source](crates/grammars/blood/UPSTREAM) and [signature source](crates/frigg-scip-blood/std/UPSTREAM) for the pinned versions.
