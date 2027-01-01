# Trace a setting and check a rename

[All guides](README.md) · [Client setup](reference.md#4-add-client-configuration) · [MCP tools](reference.md#mcp-tool-surface)

Two functions share the name `parse_port`. One parses a network port number.
The other reads a serial device name. Which lines would you change to rename
only the first function? Try it with a coding agent connected to Frigg over
the Model Context Protocol (MCP).

## Find where a setting comes from

With [Frigg installed](../README.md#install-and-run), create a disposable Rust
project outside any other checkout:

```sh
cargo new --lib --vcs git port-demo
cd port-demo
```

Replace `src/lib.rs` with:

```rust
fn parse_port(text: &str) -> Option<u16> {
    text.parse().ok()
}

pub fn env_port() -> Option<u16> {
    let port = std::env::var("PORT").ok()?;
    parse_port(&port)
}

pub fn cli_port(arg: Option<&str>) -> Option<u16> {
    arg.and_then(parse_port)
}

pub mod serial {
    fn parse_port(path: &str) -> Option<&str> {
        path.strip_prefix("/dev/")
    }

    pub fn device_name(path: &str) -> Option<&str> {
        parse_port(path)
    }
}
```

Start one server in `port-demo` on the default port. If you already have a
server on that port, [add the checkout to it](reference.md#3-choose-and-start-the-mcp-transport)
instead of starting a second one.

```sh
frigg index
frigg serve --workspace-root "$PWD"
```

Ask your agent:

> Use Frigg to find which environment variable sets the port. Show me where
> its value becomes a number and what happens if the value is invalid.

The answer should cite `src/lib.rs`: `env_port` reads `PORT` on line 6 and
passes the string to `parse_port` on line 7. The return type on line 1 tells
Rust to parse a `u16`. On line 2, `.ok()` turns a parse error into `None`.

For an everyday change, ask what a new `file_port` function should reuse.
Both `env_port` and `cli_port` return `Option<u16>` and use the same parser.
Following that pattern keeps all three sources consistent if parsing changes.

## Check a refactor

> I want to rename the `parse_port` that returns `Option<u16>`. Which lines
> outside the definition need to change? Separate direct calls from other
> uses and show the source.

The answer should include **only lines 7 and 11**. Line 7 calls the function.
Line 11 passes it to `and_then`, which calls it only if `arg` is `Some`.
Leave the `serial` module alone.

Compare the three searches on the same file before editing:

| Question | Search | Lines in `src/lib.rs` |
| --- | --- | --- |
| Where does the name appear? | `rg -nw parse_port src/lib.rs` | 1, 7, 11, 15, 20 |
| What looks like a direct call? | `ast-grep run --lang rust --pattern 'parse_port($ARG)' src/lib.rs` | 7, 20 |
| Which uses refer to the definition on line 1? | Frigg `impact_bundle` for that definition | 7, 11 |

The [ast-grep pattern](https://ast-grep.github.io/guide/introduction.html)
matches both direct calls. If you know to look for `and_then`, the pattern
`$OPT.and_then(parse_port)` finds the callback too. For the rename, you also
need to know which definition each match refers to.

To check the result in an MCP client:

1. Call `search_symbol` with `{"query":"parse_port"}`. Choose the definition on
   line 1 of `src/lib.rs` and copy its [entire `target_ref`](reference.md#follow-a-result-with-target_ref).
2. Pass that value as `target` to `impact_bundle`. The `reference` section
   should list lines 7 and 11. The `incoming_call` section should have one
   row with `call_line: 7`. Its `line: 5` points to the caller's definition.
   Check [coverage](reference.md#references-calls-and-coverage) before ruling out other uses.
3. Read the lines with `read_match` using the section's `result_handle` and
   the row's `match_id`. For a real rename, also check test files, strings and
   registrations with `search_text`. A name in a comment is not a caller.

## Ask again after an edit

Leave the server running. Replace `arg.and_then(parse_port)` on line 11 with
`parse_port(arg?)`. Ask the same question again. Both lines still refer to
`parse_port`, but **both are now direct calls**.

If the agent still sees a callback, check `workspace` and follow
[the post-edit strategy](operator-runbook.md#after-an-edit). The watcher waits
for a pause in edits, and navigation can finish after text search. Repeat the
symbol search to get a fresh target rather than reusing a pre-edit match.

## Choose a search

If you only know the behavior, start with a description. Frigg combines text
matches, file paths, relationships between symbols and optional [embeddings](reference.md#semantic-search).
Its [reranker](../crates/cli/src/searcher/reranker.rs) accounts for what you're
looking for, such as an implementation, a test or a configuration file. Use
the results to pick a starting point. Switch to the exact symbol to count uses.

| What you know | How to narrow it down |
| --- | --- |
| An exact error or setting | Find the literal with `search_text`, then read the surrounding lines with `read_match`. |
| A behavior, such as retrying uploads | Use `search_hybrid` to rank likely files. Verify the code with `read_file`. |
| Several clues about the same bug | Send text, symbol and hybrid probes together with [`search_batch`](reference.md#build-an-evidence-trail). Check which probes found each hit. |
| A method name shared by several types | Use `go_to_definition` on the name at the call site. Check the receiver before selecting a declaration. |
| A pattern you want new code to follow | Inspect a nearby example with `inspect_syntax_tree`, then find similar expressions with `search_structural`. Check how neighboring code names and handles the same case. |

For more examples, see the [search and navigation reference](reference.md#5-use-frigg-from-an-mcp-client).
