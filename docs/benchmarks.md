# Indexing speed and server memory

[All guides](README.md) · [Run a performance comparison](performance.md)

The first index prepares a checkout for search and navigation. For a server
you leave running, two other costs matter: refreshing after an edit and how
much memory stays in use after clients finish.

## First index and one-file edits

These are median wall times from ten runs per checkout on Linux with eight
logical CPUs. The [release build](https://github.com/bnomei/frigg/commit/bc04a6445bdb3fc6c9b887f5fca141238ecd0f06)
used built-in navigation with embeddings off and no external generators.

| Checkout | Files scanned | Fresh index | One file edited | No edits |
| --- | ---: | ---: | ---: | ---: |
| [bat](https://github.com/sharkdp/bat/tree/902b7eb37fd4b14d9820d7aa46dceb53f447d419) | 846 | 0.75 s | 69 ms | 30 ms |
| [ComfyUI](https://github.com/Comfy-Org/ComfyUI/tree/3640a9fa3db75e9cfc47a5f6f80e20f0ed6008ed) | 1,314 | 1.4 s | 684 ms | 32 ms |
| [Ruff](https://github.com/astral-sh/ruff/tree/a9021780829f902e04e3ab0f1991c66e1f09c220) | 9,501 | 2.7 s | 585 ms | 136 ms |
| [Blood compiler](https://github.com/anomalyco/blood/tree/c706b306aa33ae378f13e73eac094dc6f749efbf) | 7,660 | 6.0 s | 936 ms | 122 ms |

Each run started without `.frigg/`. The fresh column includes both `frigg init`
and `frigg index`. The [quickstart](../README.md#install-and-run) skips the
optional `init` command. The other columns time `frigg index --changed` after
renaming one declaration or with the tree untouched. On Ruff, the edit renamed
`TextSize::to_u32`. The refresh took 547–657 ms across the ten runs.

These CLI timings exclude the [watcher's quiet period](operator-runbook.md#watch-and-storage-recovery)
and the time an agent spends reading results. An edit to a widely imported
declaration can cost more than an edit confined to one file.

## What one server retains between sessions

In a [Linux memory test](https://github.com/bnomei/frigg/commit/fa643c98080b0507ba1d59fa83792af143ce9a73),
one `frigg serve` process handled 12 rounds of six concurrent HTTP sessions
with local embeddings enabled. Each session opened one or two repositories
from bat, frp, erpsaas, Ruff, Symfony and n8n, asked 20 questions and closed.

| Process memory | First round | Last round | Range over 12 rounds |
| --- | ---: | ---: | ---: |
| Highest sampled resident memory during the round | 962 MiB | 1,284 MiB | 779–1,324 MiB |
| Resident memory after all six sessions closed | 192 MiB | 202 MiB | 188–202 MiB |

In a separate [three-hour Ruff run](https://github.com/bnomei/frigg/commit/e3385e07733e866ee59053aa6eac284f6f52b4a6),
six clients queried one checkout while a script edited batches of 200 files,
added and removed files, and periodically restored the tree. With a supplied
SCIP index, resident memory peaked at 1,916 MiB and fell to 178 MiB 15 seconds
after the load stopped.

These are observations from individual development builds, not memory limits.
Resident memory (RSS) measures RAM used by the process, separately from the
index on disk. Frigg can [release a repository's caches](../crates/cli/src/mcp/server/repository_use.rs)
after 15 minutes without a tool call. Background work can delay cleanup.
The next call reloads what it needs from disk.
