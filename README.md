# Frigg

[![Crates.io](https://img.shields.io/crates/v/frigg)](https://crates.io/crates/frigg)
[![Build status](https://github.com/bnomei/frigg/actions/workflows/ci.yml/badge.svg)](https://github.com/bnomei/frigg/actions/workflows/ci.yml)
[![Discord](https://flat.badgen.net/badge/discord/bnomei?color=7289da&icon=discord&label)](https://discordapp.com/users/bnomei)
[![Buy me a coffee](https://flat.badgen.net/badge/icon/donate?icon=buymeacoffee&color=FF813F&label)](https://www.buymeacoffee.com/bnomei)

**Frigg gives coding agents local code search and navigation over MCP.**
Ask “Where do we retry failed uploads?” Frigg [ranks likely files](docs/agent-workflows.md#choose-a-search).
Your agent can trace the calls, check how similar code handles failures and
cite just the relevant lines instead of reading whole files.

In [this Rust example](docs/agent-workflows.md#check-a-refactor), two functions
share the name `parse_port`. ripgrep finds five mentions. An ast-grep pattern
finds two direct calls, one to each function. Select the network port parser
in Frigg and you get **the two uses to rename: a direct call and a callback**.

Amp, Claude Code, Codex and Cursor can share one persistent server across
repositories. Frigg tracks uncommitted edits in your checkout without a
separate indexer or a [hosted service like Sourcegraph Cloud](docs/README.md#run-frigg).

[Guides](docs/README.md) · [CLI and MCP reference](docs/reference.md) · [Terminal demo](https://asciinema.org/a/1260121)

## Install and run

Install from `main` with Rust 1.92 or newer. [Prebuilt packages](docs/reference.md#1-install-frigg)
can lag behind `main`.

```sh
cargo install --locked --git https://github.com/bnomei/frigg.git frigg
```

Run these commands from the root of a [trusted Git checkout](docs/reference.md#safety-and-boundaries).
Installed indexers can run project code.

```sh
frigg index
frigg serve --workspace-root "$PWD"
```

Look for `ok index: complete status=ok`. Leave the server running and
[connect your MCP client](docs/reference.md#4-add-client-configuration) to
`http://127.0.0.1:37444/mcp`. Try the [Rust example](docs/agent-workflows.md)
or substitute a function from your project:

> Use Frigg to find the `parse_port` that returns `Option<u16>`. Where is it
> called or passed as a callback? Cite the file and line for each use.

See [how the answer changes after an edit](docs/agent-workflows.md#ask-again-after-an-edit).

## Language support

Frigg has [built-in navigation and structural search](docs/reference.md#precise-navigation-with-scip)
for **14 languages**: Rust, Blood, Python, Go, TypeScript (including TSX), Java,
Kotlin, PHP, Blade, Lua, Roc, Nim, Goose and Rattle. Text search works on other files too.

## Speed and memory

On Linux, a fresh index of Ruff's 9,501 files took **2.7 seconds**. Updating it
after a one-file edit took **585 ms**. In a separate test, six clients shared
one server for 12 rounds. After the clients disconnected each round, resident
memory settled at **188–202 MiB**. [See timings and peak memory](docs/benchmarks.md).

## Why Frigg combines search and navigation

A bug report says “uploads retry forever.” The code might call the delay
`backoff` and the limit `max_attempts`. The [turbopuffer guide to hybrid search](https://turbopuffer.com/docs/hybrid)
shows how to combine exact terms with matches by meaning.

Cursor [indexed millions of codebases with turbopuffer](https://turbopuffer.com/blog/turbopuffer#customers).
On [Cursor Context Bench](https://cursor.com/blog/semsearch), the team reported
“on average 12.5% higher accuracy in answering questions” when its agent could
use semantic search alongside tools like grep.

Once you find the retry policy, which uploads would a change affect?
As [Sourcegraph puts it](https://sourcegraph.com/blog/context-engineering),
“A function and the three places calling it are semantically related and
textually distant.”

Frigg [ranks files locally](docs/agent-workflows.md#choose-a-search) using text,
paths, relationships between symbols and optional [embeddings](docs/reference.md#semantic-search).
From the retry function, your agent can [follow its callers](docs/reference.md#references-calls-and-coverage)
and check which ones override the limit.

For more on how agents search, see two talks by turbopuffer’s Kuba Rogut:
[RAG is dead, right??](https://www.youtube.com/watch?v=UM6sFg_jdlE) and
[Benchmarking semantic code retrieval on Claude Code](https://www.youtube.com/watch?v=zKk7sDMGDEQ).

[Licenses and credits](docs/README.md#licenses-and-credits)
