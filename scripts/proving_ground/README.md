# Proving ground

Decides whether a performance patch may merge: every ranked row must stay the same, and the gain
must repeat on real repositories. It drives a release `frigg` binary over MCP, as agents do.

## Check a patch

```bash
cargo build --release -p frigg
cp target/release/frigg /tmp/frigg-base        # built from the base commit
# ... apply the patch, build again ...
uv run scripts/proving_ground/proving.py check --base /tmp/frigg-base --candidate target/release/frigg
```

The exit code is 0 when every answer is identical, 1 when one differs, and 2 when the recordings
cannot be compared. Every missing, added, moved or changed row is printed with its old and new
value. Record the base once and reuse it:

```bash
P=scripts/proving_ground/proving.py
uv run $P record --binary /tmp/frigg-base --out ~/frigg-corpora/recordings/base
uv run $P record --binary target/release/frigg --out ~/frigg-corpora/recordings/patch
uv run $P compare ~/frigg-corpora/recordings/base ~/frigg-corpora/recordings/patch
```

| Option | Effect |
| --- | --- |
| `--corpus bat` | One corpus, repeatable. Start here while you iterate. |
| `--tier quick` | The default: small corpora that cover every language. |
| `--tier large` | Django, Symfony, VS Code and n8n, with at most four questions per tool. Use `--jobs 1`. |
| `--tier full` | Every repository in `corpora.json`. |
| `--fresh-only` | Run only the first of the phases below. |
| `--semantic` | Run only the fresh and semantic phases. Downloads the local model on first use. |
| `--jobs 3` | Corpora recorded at once. |
| `--drift` | Also print work counters, which may change without failing the comparison. |

`gate --base <recording>...` runs rustfmt, clippy, the tests on stable and 1.88, the futura bench under
a time limit, a release build and one comparison per base recording, and prints one verdict.

## What is compared

`plan.py` derives the questions from the files at the pinned commit and from `showcases/`. It never
asks Frigg, so a broken binary cannot change its own exam. The questions cover `search_text`,
`search_symbol`, `search_hybrid`, `search_batch`, `document_symbols`, `search_structural`,
`inspect_syntax_tree`, `list_files`, `read_match`, `impact_bundle` and the navigation tools, with
continuation pages, filters, zero-hit queries and targets passed from one tool to the next.

| Phase | Question it answers |
| --- | --- |
| fresh | Do answers match after a full index? |
| warm | Does the same process give the same answer twice? |
| concurrent | Do six HTTP sessions on one `frigg serve` get the sequential answers? |
| precise | Do navigation, impact, hybrid and batch answers match when the repository was indexed with SCIP files? Run `proving.py scip` once to create them for the corpora listed in `scip.py`. |
| native | Do answers match without the ripgrep backend? |
| edited, restored | Do answers match after `index --changed`, and after undoing the edit? |
| semantic | Do hybrid and batch answers match with the local embedding model? Only with `--semantic`. |

Excluded: result handles, match ids, continuation tokens, snapshot ids, durations, modification
times and cache budgets. Stage counters are reported as drift.

Frigg abandons a search after 30 seconds. Record the base with `--fallback <binary>`, a build of the
same commit with a longer `SEARCH_WORK_TIMEOUT`, and that build answers only the questions the base
gave up on. A candidate that answers in time is then compared with those rows. A candidate that also
times out there is counted and does not fail. Use `--jobs 1` for large repositories, because a busy
machine causes timeouts of its own.

The comparison also ends with exit code 2 when the base rejected its SCIP files, because its precise
answers would then prove nothing. scip-go is pinned to 0.2.7 for that reason: later releases write
only typed ranges, which Frigg 0.11.0 cannot read.

Frigg runs with only `rg` and `git` on PATH and its own HOME. Installed SCIP generators such as
rust-analyzer would otherwise change navigation answers from one machine to the next.

## Time a patch

```bash
uv run $P bench --binary /tmp/frigg-base --out base.json --corpus bat
uv run $P bench --binary target/release/frigg --out patch.json --corpus bat
uv run $P bench-report base.json patch.json
```

Run nothing else meanwhile, and compare only files made on the same machine. Each measurement runs
ten times, three times once it exceeds `--budget` seconds, and once if it exceeds four budgets. The
report shows the number of index runs, so check it before you quote a gain.

## Corpora

`corpora.json` pins each repository to a commit. Clones, plans, recordings and timings live in
`~/frigg-corpora`, or in `$FRIGG_PROVING_HOME`, and are never committed. Recording resets a clone to
its pinned commit, so do not work in one.
