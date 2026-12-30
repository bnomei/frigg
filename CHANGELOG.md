# Changelog

## Unreleased

The storage schema changed. Frigg replaces the index of an older version by itself, on the next
`frigg index`, `frigg init` or attach, or when `frigg serve` starts. All embeddings are computed
again, which costs API calls with a hosted provider. Restart running servers after upgrading: an
older Frigg refuses the new index. Frigg also refuses an index written by a newer version.

- Added MCP `2026-07-28`, over stdio and HTTP, with `server/discover`, cache hints on lists and
  resources, and the new error codes. Clients of older versions keep their sessions. Over HTTP the
  new version has none, so all its clients share what is open:
  - A call that names no repository uses the only open one. When several are open, it fails and
    lists up to ten of them. An absolute `path` names the repository that contains it.
  - `workspace` with a `path` opens a repository and returns a `close_key`, in every version. A call
    with this key closes the repository, once every client that opened it has done so.
  - Result handles and continuations work in every later request. They end when a file changes, the
    repository closes, or the server restarts, and not after five minutes or 64 results.
  - A repository without calls for 15 minutes loses its watcher until the next call, and its result
    handles and continuations end.
  - A search stops when its client closes the connection.
- The server provides the `frigg-first-code-search` skill over MCP, with the extension
  `io.modelcontextprotocol/skills`. Clients that load skills from servers get the version that fits
  the running server, without a copy. A client that also has an installed copy lists both.
- `frigg adopt --client` and `--skill-provider` install the skill that is built into the binary, in
  every repository and also after `cargo install`. They used to need a Frigg checkout or
  `FRIGG_SKILL_SOURCE`, and skipped the skill without them. That variable is gone.
- A repository gives its caches back when no call has used it for 15 minutes, or when the last session
  that uses it ends. They used to stay until the server stopped. Edits do not count as use, and while
  a session is open they still reach the index. The next call loads the caches again.
- Added Blood: symbols, dotted names, navigation, structural search, and ranking of entry points
  and tests. Files above 2 MB, and declarations of a file after the first 65,536, get no symbols. No
  project that we know has either.
- Added Goose: symbols, full names such as `image::blur`, navigation that follows imports, scopes and
  overloads, structural search, and ranking of entry points and tests.
- Added Rattle (`.rt`): outlines, qualified names, navigation across modules and local Bazel
  dependencies, and structural queries for contracts and proofs. Proof text contributes no program calls.
- Navigation in Rust, Go, TypeScript, Java, Kotlin, PHP, Python, Lua, Roc, Nim, Goose, Blood and Rattle is
  precise without an external tool, also from Blade templates to PHP code and between Java and
  Kotlin. TypeScript includes TSX, but not JavaScript. In Laravel applications it follows factories,
  queries, scopes, relations and collections to the models without `vendor/`, and the names of
  Livewire components in templates to their classes. Frigg links definitions, references,
  implementations and calls from the sources
  alone, and after an edit it resolves only the files that the edit can affect. Meanwhile answers do
  not wait, but say that the same call finds more shortly. A name that the sources do not settle
  keeps its heuristic answer. In Java, Kotlin, PHP, Python, Lua, Roc and Goose, `find_references` and
  `incoming_calls` also list uses whose type is not known, if only one symbol has the name and the
  files have to do with each other. These rows are marked `heuristic`. An index of the same language
  in `.frigg/scip/` wins, and the order of `search_hybrid` answers stays as it was. To switch it
  off, list the languages in `.frigg/precise.json`, as in `"disabled_generators": ["rust", "go",
  "typescript", "kotlin", "php", "python", "lua", "roc", "nim", "goose", "blood", "rattle"]`, where `kotlin`
  stands for Java too.
- Frigg skips its own Java and Kotlin index when it estimates that the run will need more than
  1.5 GB of memory, as in the repositories of Kotlin and IntelliJ IDEA. It estimates that from the
  number and size of the files before reading them. Navigation there is heuristic, `workspace` says
  so in `precise_left_out`, and a SCIP file in `.frigg/scip/` makes it precise.
- A SCIP index answers only about the languages that it has. A TypeScript method used to be answered
  as precise and complete with a Rust method of the same name, if only Rust had an index. Such an
  answer is a guess now, and prefers symbols of the file's own language. `find_references` also takes
  a `symbol` together with a `path`.
- With a SCIP file of another tool, an answer about a place is precise only if the index has a name
  exactly there. At keywords and words in a text, `go_to_definition` used to name the nearest earlier
  symbol and call it precise. Such an answer comes from the sources now and is marked as a guess, also
  in a file that the index does not have.
- At a name that a dependency or the language declares, such as `insert` of a `HashMap`, navigation
  tools say so with the code `OUTSIDE_REPOSITORY`. They used to answer with a symbol of the
  repository that has the same name. `go_to_definition` and `find_declarations` call this precise and
  complete in Rust, Python, Go, Java, Kotlin, Goose, Blood, PHP and SCIP files of other tools, but
  not at a PHP variable. `find_references` and `incoming_calls` list all uses of the same thing if
  its package is known: with a SCIP file, for packages that Go code imports, and for the standard
  libraries of Go and Rust, where `core` and `alloc` are not `std`.
- At a name that Frigg's own index cannot settle and that fits no symbol in an outline, such as a
  field of a value of unknown type, navigation tools say so with the code `UNRESOLVED_NAME`. They used
  to answer about the function around the place, and in a template about a part of the name, such as a
  method `price()` at `<x-price.missing />`.
- At `Self` in Rust, navigation tools answer about the type or trait that it stands for, also in the
  arguments of macros such as `cfg_rt!` and `bitflags!`. The answer is `UNRESOLVED_NAME` if nothing
  declares the type, as in `impl Play for &Dot`, and its message names the type. It is also
  `UNRESOLVED_NAME` if no index tells what a macro makes of the block. They used to answer about the
  function around the place. `Self` does not count as a reference to the type.
- At a place, all navigation tools answer about the symbol that `go_to_definition` names, also if it
  is a field, a variable or another name that is in no outline. `find_references`, the call tools and
  `find_implementations` used to answer about a function with the same name, or about the one around
  the place.
- Without precise data, a place at the name of a declaration means this declaration. All navigation
  tools could take another one in the file with the same name.
- A `symbol` with a `path` means what has exactly this name in that file, or else in its language,
  also if it is a field or a variable. If that is more than one symbol, all navigation tools ask back
  and list them. They used to pick one, or `struct Connection` for `connection`, and call the answer
  complete. A `line` in the same request narrows the list, now also in `find_references`, which
  answered about the symbol around the line. With a `column` at the name, the place decides.
- If a `symbol` exists only in another case, navigation tools answer about it as a guess, with its own
  spelling. They used to call that precise and complete, also if a field had exactly this name.
  Without a `path`, a field that several types have is no longer answered with the first one: Frigg
  asks back. If the `line` for `find_references` does not have the `symbol`, the answer is about the
  symbol in the line, says so, and is not complete.
- `go_to_definition` calls a place ambiguous only if the request has no `column` and its line has
  several names. It used to say so at every place, also next to a precise and complete answer.
- An empty answer of a navigation tool that only looked by name says so, with the code
  `PRECISE_GRAPH_UNAVAILABLE`, and suggests a search. It used to say "Trust this zero".
- Roc files are read in the syntax of Roc 0.1.0. Methods in `.{ … }`, names from patterns, and
  functions that the platform or the compiler provides are symbols now, functions have the kind
  `function`, and `$n = …` no longer counts as a declaration. Names of nodes for `search_structural`
  changed too. Files in the older syntax, with functions like `\x -> x`, can lose symbols.
- `frigg serve` uses far less memory under searches and edits. Requests share a symbol corpus and
  PHP and Blade graphs per repository. Matched lines are copied only for the rows that are
  returned, file-open events stay out of the watch queue, each thread keeps one parser instead of one
  per language, and on Linux with glibc freed memory goes back to the system, also during
  `frigg index`.
- With the watcher off, `search_text` and `search_hybrid` now drop old graphs when they see that
  PHP or Blade files changed. Switching versions of Koel 72 times left the server at 67 MB after
  hybrid searches, down from 218 MB.
- The symbols that `frigg serve` keeps for `search_symbol` and navigation take about half the memory:
  118 instead of 264 MB for Symfony, 69 instead of 125 MB for VS Code. The first such call on a new
  server takes a fifth to a third less time.
- `frigg serve` keeps a sixth to a third less memory for `search_hybrid`, for example 192 instead of
  277 MB for n8n. On Linux with glibc the first such call on a new server takes a sixth to a quarter
  less time.
- Upgraded `rmcp`, the MCP library, from 2.2.0 to 3.17.0. The old version kept about 4 KB per
  request until the session ended. The upgrade changes no tool name, description, input schema or
  tool answer. Clients can notice this:
  - Current clients that ask `server/discover` first can use Frigg. Over stdio the server exited at
    that request, so the Python, Go and C# SDKs and mcp-go could not connect, and the C# SDK failed
    over HTTP too.
  - A session stays open while the client listens on its `GET` stream. It used to end after five
    minutes without a request.
  - Output schemas in `tools/list` also require the optional fields that Frigg always writes, as
    `null` when they are empty.
  - A client that asks for 2026-07-28 in `initialize`, which this version no longer has, gets
    2025-11-25. A missing resource is then error -32002, not -32602.
  - `tools/list` with a `cursor`, even an empty one, is error -32602. The cursor was ignored before.
  - HTTP request bodies above 4 MiB are refused with 413.
  - `Accept` and `Content-Type` are compared exactly and in any case. Upper case and several
    `Accept` lines work now. Longer names such as `application/jsonx`, and types with `q=0`, do not.
  - An HTTP request without a session gets 400 instead of 422. A broken body or a batch gets 400
    with a JSON-RPC error instead of 415 with text. A session or version header that is sent twice
    gets 400.
  - Over stdio, a request before `initialize` gets an error, and a notification before it is
    ignored. The server used to exit. A request with an invalid ID gets an error instead of nothing.
  - `completion/complete`, which Frigg never advertised, is error -32601 instead of an empty list.
    `tools/call` without `params` is error -32602 instead of -32601.
- Text search runs inside Frigg on all threads and no longer starts `rg`, so an installed `rg` is not
  needed. `search_text` on Ruff takes 0.23 seconds instead of 0.61, and the slowest pattern 0.45
  instead of 7. `--lexical-backend ripgrep` still uses `rg`. Some answers change, because `rg` and
  Frigg disagreed:
  - `$` matches in front of a Windows line end, and `\r` is not part of a line. In repositories with
    more than 256 files, `;$` found nothing in such files.
  - A byte order mark is not part of the first line, so `^` matches there and columns do not count it.
  - Every pattern searches files that are not valid UTF-8. Some regexes skipped them and marked the
    answer as incomplete.
  - `\A` and `\z` match at the start and end of every line, as they did in small repositories. In
    large ones they matched only in some places.
  - Patterns such as `[[:upper:]]{4,}$` find every match. They missed some at line ends.
  - `\b` alone no longer uses up all memory. On BookStack it took 14 GB and ended the server.
- Searches skip files that cannot contain the searched text. After a search, Frigg notes which pieces
  of three letters each file has, in up to 64 MB for all repositories. Later searches read only the
  files that may match or have changed. On the Linux sources a search takes about 50 ms instead of
  200. On Windows, on network drives and in folders that a container shares with its host, every file
  is read as before. On macOS a search can miss text that a program has written through a memory map
  that it still holds open.
- Search rows show at most 500 bytes of a line: the part around the match, with `…` where text is
  missing. One answer could reach 25 MB on minified files. This holds for `search_text`,
  `search_hybrid`, `search_batch` and the matches of `explore`. `read_match` and `read_file` still
  return the whole line.
- `search_structural` compiles its query once per request and searches files in parallel. Questions
  about all PHP files of Symfony take about 3 seconds instead of 54 to 105. It now stops after 30
  seconds with the same retryable `timeout` error as the other search tools.
- `search_structural` no longer parses a file that lacks a text the query needs, such as the name in
  `(#eq? @name "QuerySet")`. A query for one name takes a tenth to a half of the time.
- `search_structural` counts the matches behind the requested page without reading their texts. A
  query that captures large nodes again and again no longer runs out of memory: on telescope.nvim,
  `(_ (_) @x (_) @y) @z` passed 9 GB and now takes 72 MB. Queries that match most of a repository,
  such as `(identifier) @i`, take about a third less time.
- Symbol search and navigation answer much sooner after an edit. In repositories of 5,000 to 14,000
  files the first call took 0.6 to 1.6 seconds, and so did the first one after the index run that
  follows. Now only the changed files are read again, and the index run costs nothing.
- `search_text` no longer reads all symbols of a repository to suggest a next step. It looks up only
  the files of its rows, so the first call answers sooner and a server that only searches text needs
  a fraction of the memory.
- `search_hybrid` looks up a name from the question only in the files it found. It used to read all
  symbols of the repository first, so a question right after a branch switch waited for them. The
  first `search_symbol`, `go_to_definition` or other navigation call now does that reading.
- `search_symbol` without a `path_class` searches all files when runtime code has no match, and
  `search_batch` does the same for its symbol searches. Only folders such as `src` count as runtime
  code, so in many Go and Python repositories most definitions were not found. With a class it
  still searches only there. Suggested next calls leave the class out.
- `impact_bundle` without a `path_class` also looks in all files when runtime code does not have the
  symbol. When no symbol has the name, it lists symbols with similar names instead of failing with
  `symbol not found`.
- Nim symbols no longer have the `*` that exports them in their name. `go_to_definition`,
  `find_references` and the other navigation tools found no exported Nim symbol by its name.
- `search_hybrid` parses fewer files after a branch switch. For questions about tests, entry points or
  configuration it read the symbols of every changed file. Now it reads only those of files that
  contain a word of the question.
- `search_hybrid` in PHP repositories answers much faster while files differ from the last index
  run, and so do `find_implementations` and the first `find_references`. They parsed every PHP file
  again; now they read the stored parse results.
- `search_hybrid` ranks changed files before they are indexed. It uses the last index and reads only
  the files that changed, so answers right after an edit or a branch switch are those of the
  finished index. Only relations that come from the content of a file, such as a PHP class and its
  listener, stay as they were until the file is indexed.
- `search_hybrid` answers much sooner on large repositories. On Django, questions about entry points and
  tests take 0.1 seconds instead of 4.5 to 5, and the first question to a new server 0.3 instead of
  6.3. On Symfony, where 0.11.0 ran into its limit of 30 seconds, answers take 0.03 to 0.25 seconds.
- The first `search_hybrid` after an edit takes about half the time: 0.08 instead of 0.19 seconds in
  Symfony. Without a watcher, as over stdio by default, every search gains, because each one looks for
  changed files.
- `search_hybrid` takes 8 to 22% less time on a warm server. A question opens the database once instead
  of about six times, and reads the files of its answer on all threads.
- Searches that arrive together share a check of the files. For 16 simultaneous text, symbol, hybrid
  and batch searches on n8n with the watcher on, the median fell from 282 to 134 ms. Under continuous
  load some searches wait longer for that check, but the slowest answers usually come sooner.
- `search_hybrid` keeps using embeddings after an edit. It ran without them until the changes were
  indexed. A passage of a changed file counts while the file still contains it, at its new line.
- `search_hybrid` no longer leaves rows empty when it found more files. Ranking looks at four matches
  per row, and a few files with many matches could take up all of them. The best match of each other
  file now fills the empty rows. Files that were in the answer before stay in it.
- `search_hybrid` finds the files with a name from the question, as in "How does ByteMultiple work?" or
  "Where is MAX_TABLE_SIZE read?". The other words used to fill the search limit first, and most
  answers lacked these files. Now the file that defines the name comes first, then all other files
  that contain it, and then the rest. A name counts when it is written like code, such as
  `load_config` or `LoadConfig`, and when it has fewer matches than the search limit. A name that no
  file defines, such as a setting or another product, counts only when at most three files per row of
  the answer contain it, 30 files with `limit: 10`. So a higher limit can also change which files come
  first. `truncated` says when files are left out. Symbols of new and edited files count before they
  are indexed.
- A row of `search_hybrid` names at most three pairs of related files in `lexical_sources`: first
  pairs with a word exactly as in the question, then other pairs that share a word with it. A central
  file could list thousands, which made answers of up to 10 MB. Rows, order and scores are the same.
- `frigg index --changed` and the watcher parse only the files whose content changed. Per-file
  parse results are stored in SQLite, and the first symbol request reads them too.
- An index run stores only the search rows and the file entries that changed. It used to copy those
  of all files for every snapshot. After one edit in Symfony, `frigg index --changed` takes 2.6
  seconds instead of 4.4, and with eight snapshots the database takes 100 MB instead of 1.2 GB.
- After an edit, `frigg index --changed` and the watcher build only the search rows of the changed
  files. With one changed file in Kubernetes they take 0.3 seconds instead of 1.4 and 53 MB of memory
  instead of 401. After an edit of one PHP file in Symfony they take 0.2 seconds instead of 1.9 and
  36 MB instead of 408.
- When an edit changes the names or references of a PHP or Blade file, only the relations of files
  that use these names are built again. A renamed class in Symfony takes 0.3 seconds instead of 1.9.
- After a file was added or removed, only it and the files that it can be related to get new search
  rows, in all languages. That takes 0.4 seconds in Symfony instead of 1.9, and 0.6 in Kubernetes.
  In repositories with SCIP files all relations between files are still built again. A question that
  comes before the index run is done takes 0.5 seconds in Kubernetes instead of 0.9.
- Frigg keeps the index of up to three earlier branches. After a switch back to one of them,
  `frigg index --changed` and the watcher parse only what is new there. For 13,773 changed files in
  Symfony that takes 0.4 seconds instead of 2.2, and 46 MB of memory instead of 360.
- `frigg cache make` and `frigg cache load` take about a third of the time, and loading over an
  existing index a fifth: 1.2 seconds instead of 5.2 for Symfony. They slept while they copied the
  database.
- `frigg cache load` empties the write-ahead log of the database. Beside a running server the log could
  stay as large as the copy.
- `frigg index` parses files, reads their lines and stores results at the same time. A full index of
  Kubernetes takes 3.6 seconds instead of 4.3 and 470 MB of memory instead of 590.
- A server keeps the search rows of unchanged files after an index run. The first `search_hybrid`
  after it takes half the time or less, and the server holds that memory while it is idle.
- After an index run, a server uses the file list of that run. It used to list and compare all files
  again for the next question. In Kubernetes that question takes 0.46 seconds instead of 0.74.
- `frigg serve` keeps up with a branch switch that changes thousands of files, and indexes once
  after it, not twice. In Kubernetes, with 18,000 changed files, the index is current after 10
  seconds.
- A tool call that panics is answered with an internal error that names the tool and the reason. The
  client got no answer and waited for its own timeout. After a panic in the local embedding model,
  `search_hybrid` ranked without embeddings until the server was restarted.
- `impact_bundle` answers when a file of its rows cannot be read again, for example because it was
  deleted or grew too large during the call. It panicked when all rows of a section were in such files.
- `workspace` no longer keeps a processor busy for up to 10 seconds, and other requests waiting, when
  a file is not indexed yet and a precise generator runs.
- `workspace` no longer waits up to 10 seconds for a precise generator or for embeddings. It answers
  once the lexical index is ready. While a generator runs, the answer has a `precise_hint`, because
  navigation can be heuristic until it ends. While the first embeddings are created, it has a
  `semantic_hint`, because `search_hybrid` ranks without them. The next search after they are done
  uses them, without another `workspace` call.
- `workspace` no longer calls every tool fresh while the index of a large repository is still being
  written. The answer has an `index_hint` until the index is done, and `fresh_enough_for` leaves out
  the tools that need it.
- `search_symbol` and `search_hybrid` no longer run into their 30-second limit during that time. They
  do not parse the files again beside the index run. `search_symbol` and navigation wait up to 15
  seconds for the index and then answer from the symbols that are there. `search_hybrid` does not
  wait and ranks without the links between files that need a parse. The answers say that results can
  be missing, also when they are empty, and `incomplete_reasons` has `index_is_being_written`.
  Navigation answers, `impact_bundle` and `symbol not found` errors say it too.
- An index run that was stopped before its end no longer leaves parse results of other files behind. It
  could happen if files had come back exactly as an earlier run saw them, with their dates. Then
  `search_hybrid` could list a file that uses a symbol before the one that defines it, until the next
  edit.
- `frigg index` waits when another process, such as a server, writes to the same index. It could end at
  once with `database is locked` while it deleted old snapshots or stored embeddings.
- An index run that was stopped before its end, for example with its server, starts again with the
  next `workspace` call or the first call of the next server. Without a watcher, as over stdio, it
  used to stay unfinished until someone ran `frigg index` or opened the repository by its path, and
  `search_hybrid` ranked worse without a word about it.
- Answers say when the repository has no index and none is being written: `search_hybrid`, a batch
  with it, `impact_bundle` and navigation answers that are heuristic. They can lack results then, and
  `next_actions` has the `workspace` call that indexes the repository. `incomplete_reasons` of
  `search_hybrid` has `repository_is_not_indexed`. Frigg still indexes nothing that nobody asked for.
  An empty `search_text` or `search_symbol` answer no longer blames a missing index, because both read
  the files.
- The `gate_hint` of `workspace` names the `workspace` call that writes a missing index. It said that
  only `frigg index` can.
- Searches and navigation return a `continuation` also while an index run or embeddings are active,
  and when files have changed since the last index run. Answers said that rows were left out but gave
  no way to get them. An answer has none only when it asks to repeat the same call, because symbols or
  precise data are still being written.
- An edit is indexed while the embeddings of its repository are still being computed. It had to wait
  until they were done, which can take minutes. Its own embeddings follow shortly after them.
- An index run reads and embeds only the files that changed since the last run with embeddings, also
  when a client opens an edited repository or when runs without embeddings came in between. It read
  all files again. In Ruff, `search_hybrid` has the embeddings of an edit about 2 seconds after
  `workspace` opened the repository instead of 12.
- When an indexed file can no longer be read once its embeddings are due, the run fails and names the
  file, and the next run tries again. Its new embeddings used to stay missing without a word, until
  the next edit of the file.
- `frigg index` prints `ok index: lexical status=ready` for each repository before the precise
  generators start. A server can search the repository from then on. `ok index: complete` is still
  the last line.
- `duration_ms` in the last line of `frigg index` is the time of the whole run. It left out the
  precise generators, and Frigg's own indexes with them. `without_precise_ms` has the time without
  them.
- `frigg index --changed` and the watcher see a file that was replaced by another one of the same size
  and date, as `mv` and `rsync` can do. On Windows they still miss it.
- `frigg index --changed`, the watcher and `workspace` leave out a new file that they cannot read or that
  is gone again, and index everything else, as `frigg index` does. They used to fail, so one such file
  kept all other edits out of the index. It gets in as soon as it can be read. `frigg index` names up to
  ten files that it could not read, also without `--verbose`.
- The index no longer depends on how the root is written. After `frigg index` inside a repository, a
  server or a command with the full path or a symlink took every unchanged file for a new one.
- After `frigg cache load`, `frigg index --changed` reads and embeds only the files that differ from
  the archive. It took every file for a new one and computed all embeddings again.
- For a repository with more directories than the system lets a program watch, `frigg serve` says so
  and names the setting to raise. It no longer walks the directories again for every call, and it
  gives back the watches that it got, which all programs of the user share.
- On Linux, the watcher no longer hears of files that are only read, so searches cost less CPU time.
- Fixed two cases in which HTTP sessions stopped hearing of edits, while `workspace` still called the
  repository clean: one session started while the last one ended, or the directory was deleted and
  created again while another session used it.
- An edit is indexed even when the system drops file events, as Linux does while a build writes more
  than 16,384 files at once. Such an edit stayed out of the index until another file changed.
- With the watcher off, as over stdio by default, `search_text` and `search_hybrid` find files that
  were created after the first search. Before, only `frigg index` or a new server made them appear.
- With the watcher off, `search_symbol` and navigation tools find an edit that keeps the size and date
  of a file, as `cp -p` or `rsync -a` can make it, also when the index is out of date or when a full
  `frigg index` came first. The same holds for the second of two edits within a few milliseconds. They
  kept the old names until another edit or a new server.
- `search_hybrid` shows no line from before an edit that keeps the size and date of a file. It took
  such a file for unchanged, also after `frigg index --changed`. On Windows it still does.
- The first question of a new process reads only the files that changed after the last index run, where
  it read all files of the repository.
- With the watcher off, search and navigation tools list and check the files of a repository once per
  call, where they did so up to seven times. `go_to_definition` takes 11 ms instead of 35 in a
  repository of 670 files, and 11 instead of 44 when 100 of them have changed since the last index.
- One server can serve several repositories that were indexed on their own. Edits in the second one
  were never indexed, and its rows and `read_file` could name or open the other repository.
- A file that is not valid UTF-8 no longer stops semantic indexing of the whole repository.
  `frigg index` leaves it out, counts it in `diagnostics_read` and names it with `--verbose`.
- Frigg parses nearly all code that PHP accepts, up to PHP 8.6. A heredoc or nowdoc ends at its word
  whatever follows, as in `YAML]);`. Before, it could swallow the rest of the file, whose symbols
  were then missing. Keywords as names of arguments, constants, methods and traits, a cast before
  `match`, `clone` with changes and data after `__halt_compiler();` work too.
- Frigg parses nearly all code that rustc accepts. Files with const traits, `macro` definitions,
  default field values, `safe fn`, or an attribute in a tuple or closure could miss symbols before.
- Frigg parses nearly all code that Kotlin accepts. A line that starts with `(`, `[` or `::` after a
  statement, `catch` and `field` as names, `$$"…"`, or a class with an annotated constructor could
  cost the symbols of the rest of a file. A missing quote no longer hides the declarations after it.
- Frigg parses nearly all code that TypeScript accepts, in `.ts` and `.tsx` files. Calls such as
  ``sql<User[]>`…` ``, types from `import("a")`, `accessor` fields, `in` and `out` parameters and `&`
  in JSX could miss symbols before. Without an error it also read some code wrong: `a < b!.c` as
  `(a < b)!.c`, `a as B.C.D` as a member of `a as B.C`, `await f<T>(x)` as a call of `await f`, and
  `using a = b()` as an assignment.
- Frigg reads `new` with a value, as in `new(1)` of Go 1.26, and methods with type parameters of Go
  1.27. A file with one could miss symbols before.
- Python type aliases with type parameters, such as `type A[T] = list[T]`, are symbols.
- PHP files with thousands of nested brackets, joined strings or `if` blocks no longer end
  `frigg index` or a running server with a stack overflow.
- `document_symbols` no longer ends the server on a file with thousands of nested functions or
  classes. It nests at most 50 levels and lists deeper symbols on the last one.
- `include_follow_up_structural` parses each file once, and no longer again for every row of the
  answer. `document_symbols` with it on a file with 298 symbols takes 0.07 seconds instead of 2.1.
- Frigg ignores a `.frigg/precise.json` above 1 MiB, and a device or a named pipe in its place, and
  logs a warning. A link to `/dev/zero` in a cloned repository used up the memory.
- SCIP relations now count in `search_hybrid`, which changes the order of some answers. Frigg reads
  SCIP files of up to 8 MB in total for this, and one file may use all of it, where 2 MB was the
  limit for one file. Only the strongest SCIP relation of a file counts, so a file with many
  relations does not win for that alone. Stored relations never matched their row count before, so
  Frigg ignored them and rebuilt all relations on many queries. Files are no longer related through
  SCIP local symbols or Go packages. The names of SCIP symbols are no longer search terms of a file,
  so SCIP files do not change which files the text search reads.
- `search_hybrid` keeps the order of its ranking when the question is a sentence. Since 0.9.0 it
  took a name out of the best rows, such as a license name in a notice, and sorted the answer again
  by where that name occurs. Exact hits still come first when the question itself is code, such as
  `capture_screen`. On 288 questions about 62 repositories, the expected file is now first 44 times
  instead of 29. Each answer has the same files as before. `search_batch` merges its searches by
  rank, so there some of the last rows change too.
- Go navigation works with indexes from scip-go 0.2.10, whose typed occurrence ranges Frigg
  refused.
- `incoming_calls` lists calls outside of any declaration, such as those in an anonymous function or
  at the top of a script, with their file as the caller. It left them out and still called the
  answer complete.
- `incoming_calls` names a recursive function as its own caller. It named what is around the
  function, such as the `impl`.
- Navigation tools keep local variables of different files apart. SCIP numbers local variables per
  file, and Frigg mixed up the ones with the same number, often under the wrong name.
  `go_to_definition` and `find_references` also find local variables by name, if no other symbol has
  that name.
- SCIP files that count columns in UTF-16 units or characters, such as those of scip-typescript, are
  read right. Behind an `ü` or an emoji in the same line, navigation used to miss a name or to answer
  about its neighbor, and gave only guesses in the rest of the file.
- `find_references` and `find_declarations` at a place answer for the name there with any SCIP index.
  They often took another symbol, such as the function around a variable or a field with the same
  name, and called the answer complete. If a file changed since its index was made, only names that
  are still in their place count, and any other answer says that it is a guess.
- Blade templates are parsed by Frigg itself. In `search_structural`, a directive has one
  `parameter`, directives inside a tag are directives, `@lang`, custom directives,
  `@section … @stop` and `<x-slot:title>…</x-slot>` parse, and void elements end at their own tag.
  A custom directive such as `@icon(…)` is a `directive`, so a query for `directive_start` no longer
  finds it, and an `@` inside a word, as in `dropdown@toggle`, is text.
  Blade queries with fields, `MISSING`, supertypes or other predicates than `#eq?`, `#match?` and
  `#any-of?` are now an error that names the unsupported part.
- Semantic search scans embeddings in Rust instead of sqlite-vec. An embedding without a usable
  length is refused when it is written. `frigg index --validate-embeddings` checks that every chunk
  has a usable embedding, and the hidden `repair-storage` command is gone.
- Building Frigg from source needs Rust 1.92 or newer.
- Local embeddings need no library any more. Frigg cuts text into tokens and runs all-MiniLM-L6-v2
  itself, in the new crate `frigg-embed`. This replaces ONNX Runtime, fastembed, tokenizers and the C
  library `onig`. Linux archives contain only `frigg`, `cargo install frigg` works without
  `ORT_DYLIB_PATH`, and `ORT_DYLIB_PATH` has no effect. Vectors differ from 0.11.0 in the last digits.
  A full index of `sharkdp/bat` takes 9 s instead of 15 s on 8 Linux cores and 5 s instead of 12 s on
  an Apple M6, and needs about 240 MB instead of 690 to 750 MB.
- The musl and Intel macOS releases now include the local embedding provider.
- A new cache of the local model is filled at a fixed revision, and each file is checked against its
  SHA-256. Existing caches keep their files. When one is damaged, the error names it, and
  `frigg index` downloads that file again. The download uses the certificates of the system, as all
  other requests do, so a machine without any can no longer download the model. The error says so.
- Removed sqlite-vec, the Blade grammar, aws-lc-sys, protobuf, the `scip` crate, petgraph and the
  unused top-level `vendor/` directory. ring does all TLS.
- The Tree-sitter runtime and all grammars are Rust now. The runtime comes from Mesquite, and
  `crates/grammar-convert` makes a crate of each grammar's `parser.c`. Syntax trees are the same as
  before, but parsing takes about half the time and a tree a fifth of the memory. Building Frigg no
  longer compiles C grammars, and a checkout is 100 MB smaller.
- `frigg index` takes 0.9 seconds instead of 20.7 for a Rust file with 50,000 traits, 1.7 MB. The time
  no longer grows with the square of the number of different names in a file.
- `frigg index` always ends. On some files with syntax errors, among them a Kotlin file of 27 bytes
  and a TSX file of 132, the parser went on without end. It now gives up on a file when it gets no
  further, when the parse needs more than 16 MiB of memory, 1,024 bytes for each of the first 256 KiB
  of the file and 256 for each byte after them, or when it has read and freed 1.5 GiB, which takes up
  to about 10 seconds. Such a file has no symbols and structural search finds nothing in it, but text
  search does. `frigg index` counts it in `diagnostics_parse` and names it with `--verbose`. This also
  affects files that the parser did read before:
  - Code that nests very deep where the grammar can read it in two ways, from about 5,000 `return` or
    `break` inside each other in Blood.
  - Long lists after a bracket that nothing closes, from about 1,400 constants in Nim, 1,100 unclosed
    `A<B<` in Blood and 2,300 unclosed `a<` in Java.
  - Files of more than about 70 KB that open a comment or a string again and again and close none.
  Parses that run at the same time take 512 MiB together. If one needs more, it goes on beyond that
  alone, and others wait until there is room. So eight Blood files of 2 MB that nest deep take
  700 MB, and how many threads parse does not change which files have symbols.
- With the watcher off, `search_text` and `search_symbol` on large repositories answer in about a
  second instead of ten. They walked the whole repository again for every file with a result.
- Navigation tools find a name in a large SCIP index without comparing it with every symbol.
- `incoming_calls`, `outgoing_calls` and `find_implementations` with SCIP data go through a file
  once, not once for every reference in it. In the Rust repository basic-cli, 1,800 questions take 10
  seconds instead of 66.
- When a name fits several symbols, an answer lists at most 10,000 of them, and `candidate_count` has
  the full number. It leaves out containers and signatures above 4 KB.
- Navigation tools no longer load the list of all indexed files twice for each request.
  `go_to_definition` on Ruff takes 5 ms instead of 63.
- Large SCIP files load in about half the time and with less peak memory. Frigg reads them in pieces
  and decodes them on all threads. With an index of 379 MB, the first navigation answer takes 2.6
  seconds instead of 4.2.
- SCIP data stays loaded while source files change, and concurrent calls share one load. On Ruff with a
  SCIP file of 139 MB, the first `find_references` after an edit takes 0.22 seconds instead of 0.64,
  and memory under load peaks at 0.8 GB instead of 1.1.
- After an edit, Frigg loads the new precise index as soon as it is written, not at the next request.
  On Ruff, the first `find_references` 1.5 seconds after an edit takes 0.04 seconds instead of 0.14.
- `find_references` in PHP projects with SCIP files again lists the rows that come from PHP and Blade
  relations, such as implementing classes and including views.
- Navigation tools and `search_batch` no longer block other requests while a symbol corpus builds,
  and HTTP answers no longer wait for the client's delayed acknowledgement.
- Attaching a workspace no longer waits for a precise generation that never started.
- Requests stay fast while a precise generator runs after an edit. Each one checked every file of the
  repository again until the generator was done.
- Answers have text only from files that are inside of the workspace when Frigg opens them. It checked
  the path and opened it later, so a file or folder that became a link to the outside in between could
  show text from there in searches, and bring it into the index and to an embedding provider. Links to
  a place inside work as before. This holds on Linux and macOS, and not for the `ripgrep` backend,
  external generators and hard links. `list_files` leaves out such files too.
- `search_text`, `search_batch`, `search_symbol`, `search_structural` and `list_files` no longer say
  that an answer is complete while a file or folder in their scope cannot be read. They did so for a
  new file, after an index run also for a known one, and `search_structural` and `list_files` for
  folders. `list_files` still lists an unreadable file, so there only a folder counts.
- Added `scripts/proving_ground`, which compares the answers of two Frigg builds row by row on
  pinned repositories and times them.

## 0.11.0 - 2026-10-05

- Added `frigg cache make` and `frigg cache load` for release-seeded workspaces. The fixed
  `frigg-cache.zip` archive carries SQLite, semantic, and SCIP state when present, together with
  full source-commit and compatibility metadata; loading localizes repository identity to the new
  checkout before `frigg index --changed` reconciles source changes.
- Hardened portable cache handling with bounded and allowlisted ZIP extraction, per-file BLAKE3
  verification, SQLite integrity and relational checks, WAL-safe online backup, semantic-vector
  validation, workspace/symlink containment, and coordinated database/SCIP rollback on errors.
- Extended the release workflow to build and smoke-test one lexical-only portable cache with the
  released binary, then attach exactly one `frigg-cache.zip` from the final GitHub Release
  publisher. Added optional latest-release cache seeding for Amp orbs and updated workflow action
  versions, setup guidance, and portable cache documentation.
- Added Streamable HTTP session diagnostics for expired, terminated, and pre-restart session IDs.
  Every response identifies the server instance, missing-session 404s preserve rmcp's status and
  body while recommending a fresh `initialize`, and real-process coverage exercises restart,
  explicit termination, reinitialization, and the five-minute idle expiry boundary.

## 0.10.4 - 2026-09-21

- Fixed Linux release builds by installing the pinned `cross` executable in GitHub Actions
  instead of only configuring cross-compilation toolchains.

## 0.10.3 - 2026-09-21

- Updated Cargo dependencies and the lockfile within their existing compatibility ranges,
  including Clap, Tokio, UUID, SmallVec, Tree-sitter, SQLite, and schema/serialization crates.
  Resolution retains the Rust 1.88 minimum and the exact protobuf and ONNX Runtime pins;
  FastEmbed remains on 5.17.3 because 5.17.4 requires a newer ONNX Runtime prerelease.
- Corrected two semantic-index test expectations to compare string paths, keeping the test
  targets compilable on Rust 1.88 without relying on newer `String`/`PathBuf` comparisons.
- Fixed MCP output schemas that incorrectly required `metadata` in compact symbol, navigation,
  outline, and structural responses. Metadata may be omitted but remains object-only when present;
  regression tests cover live schemas and compact/full outline responses.
- Added a check that the bundled Amp skill's tool allowlist matches the core MCP tool surface,
  preventing symbol, batch, and navigation tools from being silently excluded by the bundle.
- Preserved the full Frigg-first skill and added targeted guidance for source-proof follow-ups,
  partial tool availability, stale installed filters, schema failures, and manifest glob scope.
  Tool descriptions now point to `read_match` and target-based navigation; installation guidance
  explains how to preserve custom MCP endpoints and credentials during skill updates.

## 0.10.2 - 2026-09-18

- Made Linux releases portable across older distributions: GNU binaries are cross-built against
  an older glibc baseline and bundle a checksum-pinned ONNX Runtime 1.24 shared library requiring
  at most glibc 2.27. The npm wrapper now selects GNU or musl assets from Node's runtime libc,
  validates `FRIGG_LIBC` overrides, and installs bundled runtime libraries. Musl packages remain
  available without the local FastEmbed provider; remote and OpenAI-compatible semantics continue
  to work.
- Fixed runaway first-call `search_symbol` work by replacing the global quadratic containing-symbol
  pass with a per-file sorted nesting pass. Compact symbol responses now retain the required
  structured `metadata` object.
- Bounded exact `search_text` result retention while preserving exact occurrence totals and stable
  continuation pages. `search_text`, `search_symbol`, and `search_hybrid` now enforce a 30-second
  deadline and cooperatively cancel dropped or timed-out work, including in-flight semantic query
  embedding requests and ripgrep children.
- Added packaged GNU-on-Debian-Bookworm and musl-on-Alpine MCP release smoke coverage for init,
  indexing, workspace discovery, exact text and symbol search, and full semantic hybrid search.
  npm and container publishing now wait for these runtime checks.

## 0.10.1 - 2026-07-21

- Fixed stale symbol-corpus reuse in sessions without an active watch lease, ensuring symbol and
  navigation tools revalidate live repository metadata after source edits.

## 0.10.0 - 2026-07-20

- Added first-class Amp support: an Amp skill provider with bundled MCP configuration and a
  project plugin for concise setup/status commands, documentation access, and conservative
  Frigg-first source-discovery nudges.
- Added side-effect-free `frigg status --json` plus authenticated HTTP `/healthz` and `/status`
  endpoints for plugin and operator readiness checks without adopting an MCP session or acquiring
  a watch lease.
- Made HTTP serving shut down gracefully on Ctrl-C and SIGTERM, and preserved legacy repository
  status aliases for compatibility.
- Expanded skill packaging with a Claude plugin manifest, provider-scoped assets, recursive skill
  installation, and creation of `~/.claude/skills` when Claude's config directory already exists.
- Made adopt target selection client-aware instead of inferring clients only from output filenames.
- Expanded the opt-in Claude PreToolUse hook to file discovery/read operations and added an `ask`
  mode that requests user permission without hard-denying or auto-approving shell tools.
- Changed markdown uninstall to preserve files that become empty after removing Frigg-managed
  content; repeated uninstall is now an unchanged no-op.

## 0.9.2 - 2026-07-15

- Made workspace attachment acknowledge within a short grace period while lexical, precise, and semantic preparation continues in the background.
- Restricted exact embedding membership validation to `frigg index --validate-embeddings`.

## 0.9.1 - 2026-07-13

- Fixed live-watch filtering to honor nested `.gitignore` and `.ignore` rules, preventing
  generated files such as Laravel compiled views from triggering unnecessary refreshes.

## 0.9.0 - 2026-07-13

- Workspace freshness now adds authoritative `snapshot`, `continuous`, `post_edit`, dirty-scope,
  changed-path, and per-tool capability fields. Existing `recommended_action`, `gate_hint`, and
  `fresh_enough_for` remain derived compatibility fields for at least two consecutive minor
  releases. `wait_watch` is projected only from `wait_for_refresh`; CLI `frigg index` remains
  operator-only and no public write/reindex MCP tool was added.
- Trust-preserving composers: `search_batch` now exposes fixed
  `merge_strategy=reciprocal_rank_fusion`, `merge_algorithm_version`, per-row evidence,
  consensus, RRF, and derived strength instead of implying cross-kind raw-score comparison.
  Its opaque continuation binds the normalized probes, scope, snapshots, and merge version.
  The historical `merge="rank_by_probe_hit_strength"` input remains accepted only for two minor
  releases, normalizes to RRF, and returns a compatibility note; the canonical schema no longer
  presents merge as a choice.
- Fail-closed impact composition: `impact_bundle` now resolves copied `target_ref` values once,
  reports legacy same-rank ambiguity without running children, and exposes section execution,
  trust, completeness, and section-qualified proof targets. Test mentions are explicit via
  `include_test_mentions=true`; outgoing calls remain outside the bundle. These additive fields
  preserve direct symbol compatibility and do not require persisted migration or backfill.
- Stable result targets: search and navigation rows now add optional `target_ref`; navigation
  parameters add optional `target`; and `impact_bundle` accepts exactly one of `target` or legacy
  non-empty `symbol`. Result-match targets are session/source scoped, stable-symbol targets are
  repository/corpus scoped, and target-mode impact resolves the supplied target once without
  reranking it. Existing direct symbol/location clients remain compatible.
- Typed executable follow-ups: `next_actions` is authoritative and names existing MCP tools with
  exact `arguments`; hosts choose role/order/dependencies and retain authorization. Compact and
  full modes carry identical actions. Stale/mixed proof retries use typed origins and fresh match
  ids. `suggested_next` remains a deprecated lossy projection for at least two minor releases.
- Exact-search completeness rollout: bounded MCP collections now expose typed `completeness`
  (`unit`, page-local `returned`, exact-or-absent `total`, complete/truncated state, typed
  reasons, and canonical v2 `continuation`); valid legacy `resume_from` remains accepted during
  its compatibility window. Documented request/snapshot-bound continuation recovery, raw
  occurrence `search_text.total_matches` versus shaped row totals, hybrid ranked-discovery
  honesty, per-probe/per-section propagation, and the corrected pre-page active-mode meaning of
  `find_references.total_matches`.
- Hygiene (EXP-when-to-grow-surface / EXP-split-mega-modules): skill surface-growth filter (skill → internal → thin composer → new tool last); operator runbook contributor rules for opportunistic module splits (no split-for-LOC, one registration manifest); `mcp/server.rs` module-doc pointer to that policy.
- Hybrid graph channel honesty (EXP-nav-hybrid-graph-channel): per-match `graph_mode`, ranking_note when graph contributes (“ranking signal not nav call edges”), full channel `pipeline: hybrid_ephemeral`; skill/operator dual-pipeline docs. Hybrid graph remains separate from MCP navigation.
- Google Gemini embeddings positioned as **credential_peer** (use when `GEMINI_API_KEY` is already present; not an unmeasured preferred-quality cloud default) in catalog, README, operator runbook, and skill.
- Local MiniLM positioned as **offline_smoke** (zero-key general embedder) in catalog, README, operator runbook, and skill; semantic document embeddings for **all** providers now include a compact `path` + `language` envelope (stored excerpt body stays pure source; run a **full** `frigg index` after upgrade so partitions do not mix envelopes).
- Semantic provider `openai_compat`: OpenAI-protocol embeddings against a configurable full POST URL (`--semantic-runtime-openai-compat-endpoint` / `FRIGG_SEMANTIC_RUNTIME_OPENAI_COMPAT_ENDPOINT`), Bearer via `FRIGG_OPENAI_COMPAT_API_KEY` (falls back to `OPENAI_API_KEY`), distinct storage partition from `openai`. Catalog/preset `openai-compat-selfhost` on `frigg://policy/semantic-models.json`.
- Hybrid compact `ranking_note` signals `lexical_only (semantic not contributing)` when semantic is off or empty (product default remains semantic-off; no readiness metadata dump in compact).
- MCP policy resource `frigg://policy/semantic-models.json`: curated embedding-model catalog (defaults, **real** `native_dimensions` only, pad flag, offline, credentials; `quality_scores: curated` — no retained public leaderboard) plus soft intent presets (`offline-small`, `cloud-openai`, `cloud-google`, `openai-compat-selfhost`) that expand to provider+model (not CLI aliases). Docs: why sqlite-vec pads short vectors to projection width.
- Skill + operator runbook: probe-on-spawn for Task/subagent Frigg registration; classify `Tool not found: frigg__*` as harness inheritance (FUT-003), not ranking/product P0.
- Soft PreToolUse `HOOK_NUDGE` teaches preferred Frigg next steps (`search_text` / `search_batch` / …) while remaining soft-only (no `permissionDecision` deny; no strict mode).
- Adopt: best-effort `--skill-provider {claude,codex,cursor,copilot}` copies `frigg-first-code-search` only when the host parent skills directory already exists (never creates `…/skills`).
- Adopt: dropped `gemini-md` target; kept `copilot` for CI and expanded host notes (install triangle + Cursor MCP/hooks guidance).

## 0.8.0 - 2026-07-09

- Promoted a scenario-first `frigg-first-code-search` skill and lightweight default AGENTS adopt; use `frigg adopt --target agents-md --policy expanded` for a compact in-repo routing policy.
- Added core MCP tools `search_batch` (concurrent multi-probe merge) and `impact_bundle` (combined impact navigation).
- Added structured zero-hit / recovery fields, workspace gate actions (dirty + path-scoped live-disk), and scoped handle STALE/MIXED failures on `read_match`.
- Added `presentation_mode=citation` on `read_file` / `read_match` for `LINE|content` citation output.
- Added local opt-in routing stats via `FRIGG_ROUTING_STATS` and `frigg stats` (MCP resource `frigg://stats/routing`; no cloud telemetry).
- Added competitive search-latency proof boards (`cargo test -p frigg --test futura_bench`; release gate `cargo futura-bench`): warm `search_text` p95 ≤ local `rg` p95 × 1.5 noise budget (debug soft only).
- Added optional harness policy templates under `policy-pack/frigg-harness/`.
- Hardened batch probe scope/handles, go_to recovery, result-handle detach invalidation, precise spawn re-queue, and corpus re-read path containment.
- Deferred (documented): live `EvidencePacket` tool, HTTP tools/call suite, large-repo SLO, hot-reindex lag p95, `FriggUnavailable` emit path.

## 0.6.3 - 2026-07-05

- Hardened MCP search, navigation, SCIP ingest, and adopt paths against symlink and workspace-boundary escapes.
- Fixed workspace attach/index edge cases, including Git-root validation, default attach rejection for non-Git parents, and stale precise-generation lifecycle reporting.
- Improved precise-generation failure diagnostics, including spawn failures and generator argument handling.
- Refined `search_text` guidance and compatibility by accepting the legacy `pattern` alias while documenting `query`.
- Polished CLI/TUI badge and intro-color rendering.

## 0.6.2 - 2026-07-05

- Fixed the release build process for Intel macOS assets and Docker image publishing.
- Refreshed the release packaging defaults and install examples for `v0.6.2`.

## 0.6.0 - 2026-07-04

- Added a canonical Frigg-first directive and aligned the README, MCP guidance, and bundled skill guidance around it.
- Added a GitHub Release installer with SHA-256 verification and install-cache CI support.
- Added `frigg adopt` for managed agent docs, MCP config entries, and Claude PreToolUse hook setup.
- Added local semantic embeddings with optional FastEmbed support and automatic local model preparation.
- Added context-efficiency telemetry for MCP search/read surfaces and a `frigg context` summary command.
- Renamed `reindex` / `workspace_reindex` to `index` / `workspace_index`; `frigg reindex` remains as a CLI compatibility alias.
- Improved hybrid search exact pivots, compact context savings, and freshness metadata across MCP search/navigation responses.
- Improved runtime performance with bounded MCP caches, semantic provider reuse, incremental semantic refreshes, tuned SQLite index passes, and watch refresh backoff/concurrency controls.
- Standardized CLI/TUI output modes, quiet/verbose behavior, timing details, tool-call completion events, terminal progress, and watch/semantic refresh status reporting.
- Hardened workspace write/path handling, manifest snapshot validation, read-only MCP workspace tools, leaner workspace responses, and text-mode reads.
- Renamed the internal trace MCP tools to feature-gated `playbook_*` tools so they are not exposed in default builds.
- Removed legacy Cursor `.cursorrules` adoption support, the manual `prepare-semantic-model` command, and SQLite provenance event storage.
- Raised the Rust MSRV, upgraded `rmcp`, updated dependencies, and trimmed unused feature/dependency surface.

## 0.5.0 - 2026-06-29

- Hardened MCP workspace adoption, path containment, provenance, workload-corpus redaction, and HTTP auth handling to close security and data-leak edge cases.
- Improved index, watch, semantic refresh, precise-generation, and cache lifecycle handling across detach/reattach races, stale snapshots, unreadable files, active tasks, and startup recovery.
- Fixed user-facing tool contracts for `find_references` totals, bounded line-window reads, hybrid lexical-only metadata, playbook regression exit status, and stale index lifecycle reporting.

## 0.4.7 - 2026-06-18

- Fixed semantic reindex recovery for stale deleted manifest paths from moved or removed workspace roots, preventing full rebuilds from failing on missing source path canonicalization and forcing safe full semantic rebuilds when changed-only deletes cannot be mapped to the current workspace.

## 0.4.6 - 2026-06-17

- Added a Frigg CI scorecard workflow and release artifact smoke checks to improve release confidence.
- Added the operator runbook and updated README guidance for workspace adoption, safety boundaries, and precise-generator side effects.
- Added semantic provider redaction regression tests for OpenAI and Google transport diagnostics.
- Documented and tested the `workspace_attach` side-effect contract, including `index_mode=skip` behavior and `wait_for_precise=false` precise-generation scheduling.
- Added a precise-generator diagnostics scorecard with discovery state, failure classes, recommended actions, duration, artifact count/byte metrics, and repo-local touch-risk reporting.

## 0.4.5 - 2026-06-07

- Fixed compact MCP responses for navigation, symbol search, `document_symbols`, `inspect_syntax_tree`, and `search_structural` to omit absent `metadata` and `note` fields instead of serializing them as `null`, keeping payloads compatible with the object-only `metadata` output schema used by strict clients.

## 0.4.4 - 2026-06-05

- Changed `workspace_attach` to default to `index_mode=ensure`: stale or missing lexical/semantic indexed state is refreshed and waited on for up to 30s before returning. Use `index_mode=skip` for lightweight adoption without attach-time indexing, or `index_mode=defer` to start recovery and return quickly. Attach/current responses now include `index_lifecycle`.
- Changed default for `wait_for_precise` on `workspace_attach` and `workspace_reindex` from `false` to `true` (now waits up to 30s for precise generation by default, matching the `waited_for_completion` behavior previously only available when explicitly passing `true`). Use `wait_for_precise=false` to restore the previous fast/non-blocking return. Updated docs and README.

## 0.4.2 - 2026-05-27

- Fixed semantic reindex recovery for deleted files recorded with absolute paths when indexing from a relative workspace root, allowing stale semantic chunks to be skipped or cleaned instead of failing on path canonicalization.
- Updated dependencies.

## 0.4.1 - 2026-05-24

- Fixed scoped MCP search to use runtime repository IDs for manifest and semantic storage lookups while preserving stable public repository IDs in responses.
- Fixed adjacent symbol/navigation manifest lookup, hybrid exact-pivot repository scoping, and root generated SCIP artifact watch churn.

## 0.4.0 - 2026-05-18

- Updated dependencies and removed the unused `gix` workspace dependency.

## 0.3.2 - 2026-04-17

- Upgraded dependencies

## 0.2.2 - 2026-04-17

- Replaced permissive `outputSchema.properties.metadata` boolean schemas with explicit object schemas for the affected MCP navigation and symbol-search tools, improving compatibility with strict clients such as Cursor.

## 0.2.1

- Upgraded `rmcp` from `1.2.0` to `1.4.0`.

## 0.2.0 - 2026-03-23

- Upgraded `rmcp` from `1.1.0` to `1.2.0`.
- Verified the `frigg` crate builds and its package test suite passes against `rmcp 1.2.0`.
- Restored bounded-SCIP coverage in max-file-bytes tool-handler tests by disabling `full_scip_ingest` in the test helper that exercises budgeted paths.
- Updated the `document_symbols` unsupported-extension expectation to include `.java`, matching the current language registry.
