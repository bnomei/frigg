"""Record normalized Frigg answers for one corpus, and diff two recordings row by row."""

import collections
import concurrent.futures
import contextlib
import fcntl
import gzip
import hashlib
import json
import os
import pathlib
import platform
import re
import shutil
import sqlite3
import subprocess
import time

import client
import plan

# Handles, snapshot ids, clocks and cache budgets differ between runs without changing an answer.
VOLATILE = {
    "match_id",
    "result_handle",
    "target_ref",
    "target_scope",
    "snapshot_id",
    "elapsed_us",
    "duration_ms",
    "query_duration_ms",
    "indexed_min_mtime_ns",
    "indexed_max_mtime_ns",
    "runtime_cache_contract",
}
# Work counters. A faster search may legitimately touch fewer candidates, so these are reported
# as drift and do not fail a comparison. So are the sizes of SCIP files, because Frigg writes some of
# them itself and may store the same links in another way.
DIAGNOSTIC = {
    "stage_attribution",
    "lexical_backend",
    "lexical_backend_note",
    "artifacts_discovered_bytes",
    "artifacts_ingested_bytes",
}
ROW_IDENTITY = (
    "path",
    "line",
    "column",
    "kind",
    "match_kind",
    "relation",
    "symbol",
    "source_symbol",
    "target_symbol",
    "call_line",
    "call_column",
    "name",
    "anchor_capture_name",
)
CONCURRENT_SESSIONS = 6
# What Frigg returns at most when a question names no limit.
DEFAULT_LIMIT = 200
# A large repository gets a new server once the old one holds a quarter of the memory.
SERVER_LIMIT_KB = os.sysconf("SC_PHYS_PAGES") * os.sysconf("SC_PAGE_SIZE") // 4096
# Frigg scans this many nearest chunks, then filters them and sorts by distance and chunk id. Only
# this first cut depends on the order in which chunks were stored, which edits change.
SEMANTIC_SCAN_LIMIT = 4096
# Another embedding engine changes the last digits of a score. Such a change counts as drift.
SEMANTIC_ROUNDING = 1e-5
EDITED_SEMANTIC = ("semantic-edited:", "semantic-restored:")
SEMANTIC = ("--semantic-runtime-enabled", "true", "--semantic-runtime-provider", "local")

ADDED_SOURCE = {
    "rust": "\npub fn frigg_proving_added(value: usize) -> usize {\n    value + 1\n}\n",
    "php": "\nfunction frigg_proving_added($value) {\n    return $value + 1;\n}\n",
    "blade": '\n<div class="frigg_proving_added">{{ $slot }}</div>\n',
    "typescript": "\nexport function frigg_proving_added(value: number): number {\n  return value + 1;\n}\n",
    "python": "\n\ndef frigg_proving_added(value):\n    return value + 1\n",
    "go": "\nfunc frigg_proving_added(value int) int {\n\treturn value + 1\n}\n",
    "java": "\nclass FriggProvingAdded {\n  int frigg_proving_added(int value) { return value + 1; }\n}\n",
    "kotlin": "\nfun frigg_proving_added(value: Int): Int = value + 1\n",
    "lua": "\nlocal function frigg_proving_added(value)\n  return value + 1\nend\n",
    "nim": "\nproc frigg_proving_added(value: int): int =\n  value + 1\n",
    "roc": "\nfrigg_proving_added = |value| value + 1\n",
    "blood": "\npub fn frigg_proving_added(value: u64) -> u64 { value + 1 }\n",
    "goose": "\nfn frigg_proving_added(value: i64) -> i64 { return value + 1; }\n",
}


def normalize(value, replacements):
    if isinstance(value, dict):
        kept = {}
        for key, item in value.items():
            if key in VOLATILE or key.endswith("_result_handle"):
                continue
            if key == "continuation" and isinstance(item, str):
                item = "<token>"
            elif key == "note" and isinstance(item, str) and item.startswith("{"):
                item = json.loads(item)
            kept[key] = normalize(item, replacements)
        return kept
    if isinstance(value, list):
        return [normalize(item, replacements) for item in value]
    if isinstance(value, str):
        for old, new in replacements:
            value = value.replace(old, new)
    return value


@contextlib.contextmanager
def corpus_lock(root: pathlib.Path):
    """Two recordings of one corpus share `.frigg/`, so they take turns."""
    with open(root.parent / f".{root.name}.lock", "w") as handle:
        fcntl.flock(handle, fcntl.LOCK_EX)
        yield


def restore(root: pathlib.Path) -> None:
    git = ["git", "-C", str(root)]
    subprocess.run([*git, "checkout", "-q", "--", "."], check=True)
    subprocess.run([*git, "clean", "-fdq", "-e", ".frigg"], check=True)


def full_index(binary, root, env, extra=(), artifacts=()) -> dict:
    shutil.rmtree(root / ".frigg", ignore_errors=True)
    if artifacts:
        (root / ".frigg" / "scip").mkdir(parents=True)
        for artifact in artifacts:
            shutil.copy(artifact, root / ".frigg" / "scip")
    client.run_cli(binary, root, env, "init", extra=extra)
    return client.run_cli(binary, root, env, "index", extra=extra)


def ask(session, query: dict, replacements, limit: float = 1800) -> tuple[list, float]:
    """Run one planned query, following continuations, and return its normalized pages."""
    arguments = dict(query["args"])
    producer = query.get("target_from") or query.get("match_from")
    if producer:
        found, _ = session.call(producer["tool"], producer["args"], limit)
        if timed_out([found]):
            return [normalize(found, replacements)], 0.0
        rows = found.get("matches") or []
        if not rows:
            return [{"producer_returned_no_rows": True}], 0.0
        if "target_from" in query:
            arguments["target"] = rows[0]["target_ref"]
        else:
            arguments["result_handle"] = found["result_handle"]
            arguments["match_id"] = rows[0]["match_id"]
    pages, seconds = [], None
    for _ in range(query.get("pages", 1)):
        answer, elapsed = session.call(query["tool"], arguments, limit)
        seconds = elapsed if seconds is None else seconds
        pages.append(normalize(answer, replacements))
        token = (answer.get("completeness") or {}).get("continuation")
        if not token:
            break
        arguments = {**arguments, "continuation": token}
    return pages, seconds


def repository_replacements(session, root) -> list[tuple[str, str]]:
    text = json.dumps(session.call("workspace", {})[0])
    match = re.search(r'"repository_id": ?"([^"]+-[0-9a-f]{12})"', text)
    if match is None:
        raise RuntimeError(f"no repository id in the workspace answer for {root}")
    return [(match.group(1), "$REPO"), (str(root), "$ROOT")]


def index_answer(result: dict) -> list:
    wanted = ("status", "mode", "scanned", "changed", "deleted", "diagnostics")
    return [{key: result["fields"].get(key) for key in wanted}]


def semantic_environment(env: dict, home: pathlib.Path) -> dict:
    """Fetch the ONNX runtime once, which Frigg up to 0.11.0 loads. Frigg downloads a missing model."""
    script = pathlib.Path(__file__).resolve().parent.parent / "prepare-onnxruntime.sh"
    library = subprocess.run(
        ["bash", str(script)],
        check=True,
        stdout=subprocess.PIPE,
        text=True,
        env={
            **os.environ,
            "TARGET": f"{platform.machine()}-unknown-linux-gnu",
            "ONNX_RUNTIME_CACHE_DIR": str(home / "semantic"),
        },
    ).stdout.strip()
    models = str(home / "semantic" / "models")
    return {**env, "ORT_DYLIB_PATH": library, "FRIGG_SEMANTIC_MODEL_CACHE": models}


def stored_vectors(root: pathlib.Path) -> dict:
    """Count the embedded chunks and group those whose vectors are identical: they always tie."""
    database = next((root / ".frigg").rglob("storage.sqlite3"))
    with contextlib.closing(sqlite3.connect(f"file:{database}?mode=ro", uri=True)) as connection:
        rows = connection.execute("SELECT chunk_id, embedding_blob FROM semantic_chunk_embedding")
        groups = collections.defaultdict(list)
        for chunk, vector in rows:
            groups[vector].append(chunk)
    shared = [sorted(chunks) for chunks in groups.values() if len(chunks) > 1]
    return {
        "chunks": sum(map(len, groups.values())),
        "group_of": {chunk: chunks[0] for chunks in shared for chunk in chunks},
    }


def apply_edits(root: pathlib.Path) -> None:
    """Change three files, delete one, rename one and add one, as an agent's edit would."""
    sources = plan._load(root)
    language = plan.languages_of(sources)[0]
    files = plan._pick(sources[language], 6)
    for path in files[:3]:
        with open(root / path, "a", encoding="utf-8") as handle:
            handle.write(ADDED_SOURCE[language])
    if len(files) >= 5:
        (root / files[3]).unlink()
        moved = root / files[4]
        moved.rename(moved.with_name("frigg_proving_renamed_" + moved.name))
    model = root / files[0]
    prefix = "<?php\n" if language == "php" else ""
    (model.parent / f"frigg_proving_new_{model.name}").write_text(prefix + ADDED_SOURCE[language])


def add_tied_document(root: pathlib.Path) -> None:
    """Add forty equal sections. Frigg embeds path and text, so only equal text in one file ties."""
    section = "## Proving section\n\nEvery proving section carries the same words.\n\n"
    (root / "frigg_proving_ties.md").write_text(section * 40)


def timed_out(pages: list) -> bool:
    """Frigg gives up on a search after a fixed deadline and answers with a timeout error."""
    error = pages[-1].get("rpc_error") if isinstance(pages[-1], dict) else None
    return bool(error) and "search deadline" in error.get("message", "")


def record(
    binary, root, slug, commit, queries, home, phases, fallback=None, progress=None
) -> dict:
    """Record every phase for one corpus.

    `fallback` is a build of the same commit with a longer search deadline. It answers only the
    questions that `binary` gave up on, so a faster candidate has something to be compared with.
    `progress` marks a large repository: its fresh answers are kept in that file while the recording
    runs, so an interrupted one continues, and it uses many short-lived servers to limit memory.
    """
    env = client.sealed_environment(home)
    artifacts = sorted((home / "scip" / root.name).glob("*.scip")) if "precise" in phases else []
    ran = {phase for phase in phases if phase != "precise" or artifacts}
    answers: dict[str, dict] = {}
    unstable: dict[str, list] = {}
    timeouts: list[str] = []
    unanswered: list[tuple[str, dict]] = []
    stats: dict[str, dict] = {"tools": {}}
    rejected_scip = False
    vectors: dict = {}
    identity = {
        "binary_sha256": hashlib.sha256(pathlib.Path(binary).read_bytes()).hexdigest(),
        "plan_sha256": hashlib.sha256(json.dumps(queries, sort_keys=True).encode()).hexdigest(),
    }
    key = [identity, sorted(ran), str(fallback)]
    if progress and progress.is_file() and load(progress)["key"] == key:
        answers, timeouts, unanswered, stats = load(progress)["kept"]
        unanswered = [tuple(entry) for entry in unanswered]

    def compare_with_cold(phase, query, pages):
        if timed_out(pages):
            timeouts.append(f"{phase}:{query['id']}")
            return
        if timed_out(answers[query["id"]]["pages"]):
            return
        found = [d for d in diff(answers[query["id"]]["pages"], pages) if not d["diagnostic"]]
        if found:
            unstable[f"{phase}:{query['id']}"] = found

    def store(phase, query, pages):
        name = query["id"] if phase == "fresh" else f"{phase}:{query['id']}"
        gave_up = timed_out(pages)
        if gave_up:
            timeouts.append(name)
            unanswered.append((name, query))
        answers[name] = {
            "tool": query["tool"],
            "args": query["args"],
            "pages": pages,
            "timed_out": gave_up,
            **{k: query[k] for k in ("expected_any", "expected_should") if k in query},
        }

    def answer_late(server_env=env, extra=()):
        """Ask the fallback once the main server is gone: two would not fit in memory together."""
        while fallback and unanswered:
            with client.StdioServer(fallback, root, server_env, extra) as server:
                names = repository_replacements(server, root)
                # Without a deadline a single answer on Symfony can take gigabytes.
                for name, query in unanswered[: 1 if progress else None]:
                    answers[name]["pages"] = ask(server, query, names)[0]
                    unanswered.remove((name, query))
                    keep_progress()
        unanswered.clear()

    def keep_progress():
        if progress:
            save({"key": key, "kept": [answers, timeouts, unanswered, stats]}, progress)

    # Edits and restores need less than the full plan: one query in three, chosen by id.
    sampled = [q for q in queries if int(plan._order(q["id"])[:8], 16) % 3 == 0]

    with corpus_lock(root):
        restore(root)
        try:
            index = full_index(binary, root, env)
            stats["index"] = index
            store("fresh", {"id": "index/full", "tool": "index", "args": {}}, index_answer(index))
            left = [query for query in queries if query["id"] not in answers]
            while True:
                with client.StdioServer(binary, root, env) as server:
                    replacements = repository_replacements(server, root)
                    # On 0.11.0 two hybrid questions on VS Code took one server past 10 GB.
                    while left and not (progress and server.memory()["rss_kb"] > SERVER_LIMIT_KB):
                        query = left.pop(0)
                        pages, seconds = ask(server, query, replacements)
                        store("fresh", query, pages)
                        stats["tools"].setdefault(query["tool"], []).append(seconds)
                        keep_progress()
                    if "warm" in phases:
                        for query in queries:
                            compare_with_cold("warm", query, ask(server, query, replacements)[0])
                    stats.setdefault("server", []).append(server.memory())
                if not left:
                    break
            answer_late()

            if "concurrent" in phases:
                with client.HttpServer(binary, root, env) as server:

                    def worker(number: int):
                        session = server.session()
                        try:
                            start = number * len(sampled) // CONCURRENT_SESSIONS
                            return [
                                (query, ask(session, query, replacements)[0])
                                for query in sampled[start:] + sampled[:start]
                            ]
                        finally:
                            session.close()

                    with concurrent.futures.ThreadPoolExecutor(CONCURRENT_SESSIONS) as pool:
                        for result in pool.map(worker, range(CONCURRENT_SESSIONS)):
                            for query, pages in result:
                                compare_with_cold("concurrent", query, pages)
                    stats["concurrent_server"] = server.memory()

            if artifacts:
                # Index with the artifacts in place: hybrid search reads the relations stored then.
                stats["precise_index"] = full_index(binary, root, env, artifacts=artifacts)
                related = (*plan.NAVIGATION_TOOLS, "impact_bundle", "search_hybrid", "search_batch")
                with client.StdioServer(binary, root, env) as server:
                    for query in queries:
                        if query["tool"] in related:
                            store("precise", query, ask(server, query, replacements)[0])
                    stats["precise_server"] = server.memory()
                answer_late()
                rejected_scip = any(
                    re.search(r'"artifacts_failed": [1-9]', json.dumps(answer["pages"]))
                    for name, answer in answers.items()
                    if name.startswith("precise:")
                )
                full_index(binary, root, env)

            if "native" in phases:
                extra = ("--lexical-backend", "native")
                with client.StdioServer(binary, root, env, extra) as server:
                    for query in sampled:
                        if query["tool"] in ("search_text", "search_hybrid", "search_batch"):
                            pages = ask(server, query, replacements)[0]
                            store("native", query, pages)
                answer_late(extra=extra)

            if "edited" in phases:
                added = "frigg_proving_added"
                probes = [
                    {"id": f"{tool}/added", "tool": tool, "args": args}
                    for tool, args in (
                        ("search_text", {"query": added, "limit": 50}),
                        ("search_symbol", {"query": added, "limit": 50}),
                        ("search_hybrid", {"query": added, "limit": 20, "response_mode": "full"}),
                        ("find_references", {"symbol": added, "limit": 50}),
                    )
                ]
                apply_edits(root)
                for phase in ("edited", "restored"):
                    if phase == "restored":
                        restore(root)
                    result = client.run_cli(binary, root, env, "index", "--changed")
                    store(
                        phase,
                        {"id": "index/changed", "tool": "index", "args": {}},
                        index_answer(result),
                    )
                    with client.StdioServer(binary, root, env) as server:
                        for query in probes + sampled:
                            store(phase, query, ask(server, query, replacements)[0])
                    answer_late()

            if "semantic" in phases:
                semantic_env = semantic_environment(env, home)
                started = time.monotonic()
                asked = [q for q in queries if q["tool"] in ("search_hybrid", "search_batch")]
                tied = {"query": "proving section with the same words", "limit": 30}
                asked.append({"id": "search_hybrid/ties", "tool": "search_hybrid", "args": tied})
                for phase in ("semantic", "semantic-edited", "semantic-restored"):
                    if phase == "semantic-edited":
                        apply_edits(root)
                        add_tied_document(root)
                    elif phase == "semantic-restored":
                        restore(root)
                    indexing = {"id": "index/semantic", "tool": "index", "args": {}}
                    try:
                        if phase == "semantic":
                            result = full_index(binary, root, semantic_env, SEMANTIC)
                        else:
                            result = client.run_cli(
                                binary, root, semantic_env, "index", "--changed", extra=SEMANTIC
                            )
                    except client.CommandFailed as failure:
                        # A repository that cannot be embedded must keep failing the same way.
                        store(phase, indexing, normalize([failure.output], replacements))
                        break
                    store(phase, indexing, index_answer(result))
                    stats[f"{phase}_index"] = result
                    if phase == "semantic-edited":
                        vectors = stored_vectors(root)
                    with client.StdioServer(binary, root, semantic_env, SEMANTIC) as server:
                        for query in asked:
                            pages = ask(server, query, replacements)[0]
                            store(phase, query, pages)
                    answer_late(semantic_env, SEMANTIC)
                stats["semantic_s"] = time.monotonic() - started
        finally:
            restore(root)

    return {
        "meta": {
            "slug": slug,
            "commit": commit,
            "root": str(root),
            **identity,
            "phases": sorted(ran),
            "scip": {a.name: hashlib.sha256(a.read_bytes()).hexdigest() for a in artifacts},
        },
        "answers": answers,
        "unstable": unstable,
        "timeouts": timeouts,
        "rejected_scip": rejected_scip,
        "vectors": vectors,
        "stats": stats,
    }


def save(recording: dict, path: pathlib.Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    partial = path.with_suffix(".partial")
    # mtime=0 keeps identical recordings byte-identical.
    with open(partial, "wb") as raw, gzip.GzipFile("", "wb", 6, raw, 0) as handle:
        handle.write(json.dumps(recording, sort_keys=True, ensure_ascii=False).encode())
    partial.replace(path)


def load(path: pathlib.Path) -> dict:
    with gzip.open(path, "rb") as handle:
        return json.loads(handle.read())


def _is_rows(value) -> bool:
    return (
        isinstance(value, list)
        and bool(value)
        and all(isinstance(item, dict) and "path" in item for item in value)
    )


def _keyed(rows: list) -> dict:
    """Map each row to a stable identity; a repeated identity gets its occurrence number."""
    keyed, seen = {}, {}
    for rank, row in enumerate(rows, 1):
        identity = tuple(json.dumps(row.get(name)) for name in ROW_IDENTITY)
        seen[identity] = seen.get(identity, 0) + 1
        keyed[(*identity, seen[identity])] = (rank, row)
    return keyed


def _label(row: dict) -> str:
    place = ":".join(str(row[k]) for k in ("path", "line", "column") if row.get(k) is not None)
    name = row.get("symbol") or row.get("source_symbol") or row.get("name")
    return f"{place} ({name})" if name else place


def diff(old, new, where: str = "", diagnostic: bool = False) -> list[dict]:
    """List every difference. Rows are matched by identity, so a move is not a rewrite."""
    if old == new and type(old) is type(new):
        return []

    def entry(kind: str, detail: str, place: str = where) -> dict:
        return {"kind": kind, "where": place, "detail": detail, "diagnostic": diagnostic}

    if isinstance(old, dict) and isinstance(new, dict):
        if old.get("tool") == new.get("tool") == "search_symbol":
            old = _without_runtime_class(old, new)
        found = []
        for key in sorted({*old, *new}):
            place = f"{where}.{key}" if where else key
            hidden = diagnostic or key in DIAGNOSTIC
            if key not in new:
                found += _absent("missing", old[key], place, hidden)
            elif key not in old:
                found += _absent("added", new[key], place, hidden)
            elif key != "excerpt" or not _is_cut(old[key], new[key], new.get("column")):
                found += diff(old[key], new[key], place, hidden)
        return found
    if isinstance(old, list) and isinstance(new, list):
        if (_is_rows(old) or not old) and (_is_rows(new) or not new):
            return _diff_rows(old, new, where, entry, diagnostic)
        found = []
        for index in range(max(len(old), len(new))):
            place = f"{where}[{index}]"
            if index >= len(new):
                found += _absent("missing", old[index], place, diagnostic)
            elif index >= len(old):
                found += _absent("added", new[index], place, diagnostic)
            else:
                found += diff(old[index], new[index], place, diagnostic)
        return found
    if isinstance(old, str) and isinstance(new, str):
        # Start long strings shortly before the first difference, or it could be cut off.
        same = next((i for i, (a, b) in enumerate(zip(old, new)) if a != b), min(len(old), len(new)))
        old, new = old[max(0, same - 40) :], new[max(0, same - 40) :]
    change = entry("changed", f"{_short(old)} -> {_short(new)}")
    if isinstance(old, float) and isinstance(new, float):
        change["apart"] = abs(old - new)
    return [change]


def split_ties(old: list, new: list, vectors: dict) -> tuple[list[dict], list[str]]:
    """Separate swaps between tied chunks from real differences.

    A swap is accepted only when the index is larger than the scan limit and every chunk that left
    was replaced by one with the identical vector. Everything outside the swapped rows must match.
    """
    everything = diff(old, new)
    if vectors["chunks"] <= SEMANTIC_SCAN_LIMIT:
        return everything, []
    before, after = _semantic_chunks(old), _semantic_chunks(new)
    left, came = before - after, after - before
    group = vectors["group_of"]
    if not left or not (left | came) <= group.keys():
        return everything, []
    if sorted(group[chunk] for chunk in left) != sorted(group[chunk] for chunk in came):
        return everything, []
    swapped = left | came
    remaining = diff(_without(old, swapped), _without(new, swapped))
    pairs = zip(sorted(left, key=group.get), sorted(came, key=group.get))
    return remaining, [f"{gone} -> {arrived}" for gone, arrived in pairs]


def _semantic_chunks(value) -> set[str]:
    if isinstance(value, dict):
        found = set(value.get("semantic_sources") or [])
        return found.union(*map(_semantic_chunks, value.values()))
    if isinstance(value, list):
        return set().union(*map(_semantic_chunks, value))
    return set()


def _without(value, chunks: set[str]):
    """Drop the rows that rest on any of these chunks."""
    if isinstance(value, dict):
        return {key: _without(item, chunks) for key, item in value.items()}
    if isinstance(value, list):
        return [
            _without(item, chunks)
            for item in value
            if not (isinstance(item, dict) and chunks & set(item.get("semantic_sources") or []))
        ]
    return value


def _is_cut(old, new, column) -> bool:
    """Tell whether a row differs only because a newer Frigg cuts lines above 500 bytes.

    The part it shows must hold the match, which starts at the byte `column`. Context lines keep
    their start, and a row does not say which of its lines is the one with the match.
    """
    if not (isinstance(old, str) and isinstance(new, str) and isinstance(column, int)):
        return False
    before, after = old.split("\n"), new.split("\n")

    def shows(line: str, cut: str) -> bool:
        whole, kept = line.encode(), cut.removeprefix("…").removesuffix("…").encode()
        # Up to three bytes are missing when the limit is inside a character.
        if len(whole) <= 500 or not 497 <= len(kept) <= 500:
            return False
        start = 0
        if cut.startswith("…"):
            start = whole.find(kept, max(1, column - len(kept)))
        end = start + len(kept)
        holds_match = start < column <= end or len(before) > 1 and start == 0
        return holds_match and whole[start:end] == kept and cut.endswith("…") == (end < len(whole))

    return len(before) == len(after) and all(a == b or shows(a, b) for a, b in zip(before, after))


def _without_runtime_class(old: dict, new: dict) -> dict:
    """Drop the path class of an old suggestion if the new one only leaves it out.

    Without a class, a newer `search_symbol` searches runtime code first and then everything.
    """
    if old.get("path_class") == "runtime" and "path_class" not in new:
        old = {key: value for key, value in old.items() if key != "path_class"}
    before, after = old.get("arguments") or {}, new.get("arguments") or {}
    if before.get("path_class") == "runtime" and after.get("path_class", "") is None:
        old = {**old, "arguments": {**before, "path_class": None}}
    return old


def _absent(kind: str, value, where: str, diagnostic: bool) -> list[dict]:
    return [{"kind": kind, "where": where, "detail": _short(value), "diagnostic": diagnostic}]


def _diff_rows(old, new, where, entry, diagnostic) -> list[dict]:
    before, after = _keyed(old), _keyed(new)
    found = []
    for key, (rank, row) in before.items():
        if key not in after:
            found.append(entry("missing", f"rank {rank}  {_label(row)}"))
    for key, (rank, row) in after.items():
        if key not in before:
            found.append(entry("added", f"rank {rank}  {_label(row)}"))
    kept_before = [key for key in before if key in after]
    kept_after = [key for key in after if key in before]
    for ours, theirs in zip(kept_before, kept_after):
        if ours != theirs:
            rank, row = before[ours]
            found.append(entry("moved", f"rank {rank} -> {after[ours][0]}  {_label(row)}"))
    for key in kept_before:
        rank, row = before[key]
        found += diff(row, after[key][1], f"{where}[{_label(row)}]", diagnostic)
    return found


def _short(value) -> str:
    text = json.dumps(value, ensure_ascii=False, sort_keys=True)
    return text if len(text) <= 240 else f"{text[:237]}..."


def shortened(old: dict, new: dict) -> list[str]:
    """List hybrid answers that lost files although the old one had filled its limit.

    The old answer proves that enough files match, so the search must have dropped some of them.
    """
    found = []
    for name, before in sorted(old["answers"].items()):
        after = new["answers"].get(name)
        if before["tool"] != "search_hybrid" or after is None or timed_out(after["pages"]):
            continue
        rows, kept = ([row["path"] for row in answer["pages"][0].get("matches") or []]
                      for answer in (before, after))
        if len(rows) >= before["args"].get("limit", DEFAULT_LIMIT) and len(set(kept)) < len(set(rows)):
            found.append(f"{name}  {len(set(rows))} -> {len(set(kept))} files")
    return found


def showcase_hits(recording: dict) -> tuple[int, int]:
    """Count showcase questions whose ranked rows contain at least one expected path."""
    hits = total = 0
    for answer in recording["answers"].values():
        expected = set(answer.get("expected_any", []))
        if expected:
            total += 1
            rows = answer["pages"][0].get("matches") or []
            hits += any(row["path"] in expected for row in rows)
    return hits, total
