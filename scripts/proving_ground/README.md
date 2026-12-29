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

The exit code is 0 when every answer is identical, 1 when one differs or a recording lacks something,
and 2 when the recordings cannot be compared. Every missing, added, moved or changed row is printed
with its old and new value. Record the base once and reuse it:

```bash
P=scripts/proving_ground/proving.py
uv run $P record --binary /tmp/frigg-base --out ~/frigg-corpora/recordings/base
uv run $P record --binary target/release/frigg --out ~/frigg-corpora/recordings/patch
uv run $P compare ~/frigg-corpora/recordings/base ~/frigg-corpora/recordings/patch
```

`compare` fails when one recording lacks a repository or a question that the other has, and names it.
To compare fewer on purpose, name them with `--corpus`, such as one repository of the patch with the
whole base. While a repository is recorded, its `.unfinished` file is next to the recordings. When a
run is cut short, the file stays, and `compare` fails on it even if both recordings lack the repository
or an earlier run left one there.

| Option | Effect |
| --- | --- |
| `--corpus bat` | One corpus, repeatable. Start here while you iterate. |
| `--tier quick` | The default: small corpora that cover every language of 0.11.0. |
| `--tier large` | Django, Symfony, VS Code and n8n, with at most four questions per tool, plus those that name a symbol or ask for a whole outline. Use `--jobs 1`. |
| `--tier full` | Every repository in `corpora.json`. Blood and Goose are only here: 0.11.0 does not know them, so compare them with a newer build. |
| `--fresh-only` | Run only the first of the phases below. |
| `--semantic` | Add the semantic phases. Combine it with `--fresh-only` to skip the others. |
| `--jobs 3` | Corpora recorded at once. |
| `--drift` | Also print work counters and rounded scores, which may change without failing the comparison. |

`gate --base <recording>...` runs rustfmt, clippy, the tests on stable and 1.92, the futura bench under
a time limit, a release build, the stress check, the places check and one comparison per base
recording, and prints one verdict. With an empty `target/` and the quick tier as base it takes about
20 minutes on 8 cores and 26 GB of disk. When the disk is full, its steps fail like broken code, so
look into their logs.

## What is compared

`plan.py` derives the questions from the files at the pinned commit and from `showcases/`. It never
asks Frigg, so a broken binary cannot change its own exam. The questions cover `search_text`,
`search_symbol`, `search_hybrid`, `search_batch`, `document_symbols`, `search_structural`,
`inspect_syntax_tree`, `list_files`, `read_match`, `impact_bundle` and the navigation tools, with
continuation pages, filters, zero-hit queries and targets passed from one tool to the next.

Per language, two `search_hybrid` questions name a symbol inside a sentence, such as "how does
`print_file` work". One symbol occurs only in runtime code, the other also in tests, defined there if
possible. Frigg ranks such a question by a rule of its own, which the other questions hardly reach. A
language without a name in snake_case or camelCase gets fewer of these questions.

Each navigation tool is asked by symbol, by a target from another answer, and by path, line and column.
`impact_bundle` takes no place. Per language, one place is the use of a local variable and one the use
of a field, because no question about a symbol reaches those.

| Phase | Question it answers |
| --- | --- |
| fresh | Do answers match after a full index? |
| warm | Does the same process give the same answer twice? |
| concurrent | Do six HTTP sessions on one `frigg serve` get the sequential answers? |
| precise | Do navigation, impact, hybrid and batch answers match when the repository was indexed with SCIP files? Run `proving.py scip` once to create them for the corpora listed in `scip.py`. |
| native | Do answers match without the ripgrep backend? |
| edited, restored | Do answers match after `index --changed`, and after undoing the edit? |
| semantic, semantic-edited, semantic-restored | Do hybrid and batch answers match with the local embedding model, on a fresh index, after an edit and after undoing it? Only with `--semantic`. |

An answer that changed on purpose is listed in `accepted.json` with its reason, and with the kind,
place and detail of every difference as `compare` prints them. An entry for a long list holds the
digest that `compare` prints above it instead. An answer passes only when it differs in exactly that
way. Add an entry only when the owner of the change confirms it.

Since `94119eb`, search rows show at most 500 bytes of a line. A row that shows such a part of the
line in an older recording counts as equal when the part holds the match. In a row with context
lines, a line may show its start instead, because the row does not say which line has the match.

Since `ba29fd9`, Frigg suggests `search_symbol` without the path class `runtime`, because a call
without a class now searches everything when runtime code has no match. A suggestion that only lost
this class counts as equal.

After the totals, the comparison lists hybrid answers that return fewer files although the old answer
had filled its limit. It lists them even when the change is in `accepted.json`.

Excluded: result handles, match ids, continuation tokens, snapshot ids, durations, modification
times and cache budgets. Stage counters are reported as drift.

Frigg abandons a search after 30 seconds. Record the base with `--fallback <binary>`, a build of the
same commit with a longer `SEARCH_WORK_TIMEOUT`, and that build answers only the questions the base
gave up on. A candidate that answers in time is then compared with those rows. A candidate that also
times out there is counted and does not fail. Use `--jobs 1` for large repositories, because a busy
machine causes timeouts of its own.

One 0.11.0 server on VS Code held 10.5 GB after two hybrid questions. A recording of a large repository
therefore starts a new server once the old one holds a quarter of the machine's memory, and every
question for `--fallback` gets its own. An interrupted recording leaves a `.progress` file, and the
same command continues from it.

The comparison also ends with exit code 2 when the base rejected its SCIP files, because its precise
answers would then prove nothing. scip-go is pinned to 0.2.7 for that reason: later releases write
only typed ranges, which Frigg 0.11.0 cannot read.

Frigg runs with only `rg` and `git` on PATH and its own HOME. Installed SCIP generators such as
rust-analyzer would otherwise change navigation answers from one machine to the next.

### Semantic search

`--semantic` is off by default. The first run downloads the ONNX runtime (8 MB), which
Frigg up to 0.11.0 needs, and Frigg downloads the MiniLM model (87 MB), both into
`~/frigg-corpora/semantic`.
The phases ask every hybrid and batch question three more times. On 0.11.0 and a busy 8-CPU machine
that added 11 s for roc-pg, 24 s for Cachet, 40 s for gson and 200 s for frp.
Scores of these answers may differ by less than 0.00001, because another embedding engine rounds
differently. Such differences are drift.

Frigg scans the 4,096 nearest chunks, then filters them and sorts by distance and chunk id. Only that
first cut depends on the order in which chunks were stored, and edits change that order. After an
edit, a swap at the cut is therefore listed as `tie` and does not fail when

- the index holds more than 4,096 chunks,
- each chunk that left was replaced by one with the identical vector, and
- every other row is the same.

A tied chunk that disappears without a visible replacement still fails, and so does any swap on a
fresh index. Frigg embeds the path with the text, so only equal text within one file ties. The edit
adds such a file.

A repository that Frigg cannot embed is recorded with its error, so it must keep failing the same way.

## Ask from many sessions at once

```bash
uv run $P scip                                  # once, creates the SCIP files
uv run $P stress --binary target/release/frigg
```

Eight HTTP sessions ask one `frigg serve` at the same moment, half of them `search_hybrid` and the
others one of the remaining tools. Before each time, up to 200 files get new content that no index run
has seen. This runs on every small repository with SCIP files, once without those files and once with
them.

The check fails when an answer does not come within `--limit` seconds, or when no single session of
a new server gives that whole answer for the same files. Each edited language can finish rebuilding
its index before the others. The check records each combination separately. For example, a TypeScript
reference can be partial while Go rebuilds an index that contains the same name.

Once per round the files also change while Frigg answers. Those answers must only come, because
nobody can say which content they should show.

The limit is 20 seconds, because Frigg answers a search that hangs with an error after 30. Navigation
tools have no such deadline and never answer.

A hang needs an unlucky moment, so `--rounds` and `--repeats` decide how likely the check is to find
one. After a hang the check kills the server and goes on with the next repository.

## Check the navigation tools against each other

```bash
uv run $P places --binary target/release/frigg --corpus bat
```

This asks every navigation tool at 200 names per language, taken from anywhere in the code, and fails
when the answers break one of these rules. A repository with SCIP files is asked with and without
them.

- `find_declarations` names the same lines as `go_to_definition`.
- Every other tool answers about the symbol that `go_to_definition` names. An empty answer counts too,
  because a tool also says which symbol it chose.
- An answer called precise or complete names no file of another language. PHP and Blade are one
  language here, and so are TypeScript and JavaScript.
- An answer about a bare `symbol` is not called precise and complete if a language without precise data
  has a symbol with this name too. This asks only names that two languages of the repository define. It
  goes by the symbols that Frigg knows, and a name in a `declare function` of a `.d.ts` file is none.
- An answer at a word that no name in the SCIP files covers is not called precise. These are keywords,
  words in strings and some names from outside the repository. A range over several lines is no name.
  All words count in a file that the SCIP files lack, if they have other files in its language.

Recorded answers only show that a tool still says what it said before. Up to `baeac57`,
`find_declarations` named another line at 51 of 200 places in luacheck, but every comparison passed.
`go_to_definition` is the reference here, so a place where every tool is wrong in the same way passes,
unless it breaks one of the other rules.
The gate runs this on the quick tier, which takes about six minutes and has no Blood. `--show` sets
how many examples it prints per rule.

## Time a patch

```bash
uv run $P bench --binary /tmp/frigg-base --out base.json --corpus bat
uv run $P bench --binary target/release/frigg --out patch.json --corpus bat
uv run $P bench-report base.json patch.json
```

Run nothing else meanwhile, and compare only files made on the same machine. Each measurement runs
ten times, three times once it exceeds `--budget` seconds, and once if it exceeds four budgets. The
report shows the number of index runs, so check it before you quote a gain.

Large repositories are timed with one question for each of `search_text`, `search_symbol`,
`search_hybrid` and `go_to_definition`, and a new server for each tool. Repeats stop once a server
holds half of the machine's memory.

## Corpora

`corpora.json` pins each repository to a commit. Clones, plans, recordings and timings live in
`~/frigg-corpora`, or in `$FRIGG_PROVING_HOME`, and are never committed. Recording resets a clone to
its pinned commit, so do not work in one.
