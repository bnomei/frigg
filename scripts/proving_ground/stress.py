"""Stress concurrent HTTP sessions on one `frigg serve` after unindexed file changes.

While files are stable, compare responses with single-session results for
each precise index state. During writes, check responsiveness only.
"""

import collections
import concurrent.futures
import itertools
import json
import pathlib
import threading
import time

import client
import golden
import plan

SESSIONS = 8
QUESTIONS_PER_SESSION = 4
# Counts of edits, additions and deletions, up to a simulated branch switch.
CHANGES = ((20, 0, 0), (20, 5, 5), (200, 20, 20))
EDIT_PAUSE_S = 0.05
# Generator IDs in .frigg/precise.json. The Rust registry test reads this list directly.
OWN_GENERATORS = ["rust", "go", "typescript", "kotlin", "lua", "goose", "roc", "nim", "php", "python", "blood", "rattle"]
# Java and Kotlin share a generator, as do Blade and PHP.
SHARED_GENERATORS = {"java": "kotlin", "blade": "php"}
# During a precise rebuild the server can report temporary status fields and
# withhold continuation tokens because the final result set may change.
BEING_WRITTEN = "Frigg is still writing the precise navigation data"
NOTICE = (
    ".completeness.continuation",
    ".correction_hint",
    ".error_code",
    ".message",
    ".precise_absence_reason",
    ".reason",
    ".rpc_error.data.repository_id",
    ".rpc_error.data.retryable",
    ".zero_hit_reason",
)


def change_files(root: pathlib.Path, sources: dict[str, str], number: int) -> dict:
    """Reset the clone, apply additions and deletions, and return pending edits for this round."""
    golden.restore(root)
    edit, add, delete = CHANGES[number % len(CHANGES)]
    order = sorted(sources, key=lambda path: plan._order(f"{number}/{path}"))
    # Leave at least half of the original source files untouched in small corpora.
    share = min(1.0, len(order) / 2 / (edit + delete))
    edited = order[: int(edit * share)]
    for path in order[len(edited) :][: int(delete * share)]:
        (root / path).unlink()
    for path in edited[:add]:
        file = root / path
        file.with_name(f"frigg_proving_{number}_{file.name}").write_bytes(file.read_bytes())
    added = {p: golden.ADDED_SOURCE[sources[p]].replace("added", f"added_{number}") for p in edited}
    return {root / path: (root / path).read_bytes() + added[path].encode() for path in edited}


def write(edited: dict, count: int) -> None:
    """Vary file bytes between repetitions without changing the expected answers.

    Encode the counter in trailing whitespace. Use carriage returns instead
    of tabs for Nim so the parser retains the last symbol.
    """
    for file, content in edited.items():
        other = "\r" if file.suffix in (".nim", ".nims") else "\t"
        blanks = "".join(other if count >> bit & 1 else " " for bit in range(16))
        file.write_bytes(content + f"\n\n\n\n{blanks}\n".encode())


def questions(queries: list[dict], number: int) -> list[list[dict]]:
    """Stagger hybrid and other tool calls across sessions and probe the new symbol."""
    by_tool = collections.defaultdict(list)
    for query in sorted(queries, key=lambda q: plan._order(f"{number}/{q['id']}")):
        by_tool[query["tool"]].append(query)
    hybrid = itertools.cycle(by_tool.pop("search_hybrid"))
    others = itertools.cycle(
        [q for row in itertools.zip_longest(*by_tool.values()) for q in row if q is not None]
    )
    lists = [
        [next(others if (session + turn) % 2 else hybrid) for turn in range(QUESTIONS_PER_SESSION)]
        for session in range(SESSIONS)
    ]
    for asked, tool in zip(lists, ("search_text", "search_symbol", "search_hybrid")):
        args = {"query": f"frigg_proving_added_{number}", "limit": 20}
        asked[-1] = {"id": f"{tool}/added", "tool": tool, "args": args}
    return lists


def ask_together(sessions, lists, replacements, limit: float, meanwhile=None) -> list[tuple]:
    """Start sessions at a barrier and return (query, pages, seconds) for each response."""
    begin = threading.Barrier(len(sessions))

    def work(session, asked: list[dict]) -> list[tuple]:
        answers = []
        begin.wait()
        for query in asked:
            started = time.monotonic()
            try:
                pages = golden.ask(session, query, replacements, limit)[0]
            except client.ToolTimeout as error:
                raise RuntimeError(f"no answer to {query['id']} within {limit:.0f} s") from error
            answers.append((query, pages, time.monotonic() - started))
        return answers

    with concurrent.futures.ThreadPoolExecutor(len(sessions)) as pool:
        running = [pool.submit(work, *pair) for pair in zip(sessions, lists)]
        while meanwhile and concurrent.futures.wait(running, EDIT_PAUSE_S).not_done:
            meanwhile()
    errors = sorted({str(one.exception()) for one in running if one.exception()})
    if errors:
        raise RuntimeError("; ".join(errors))
    return [answer for one in running for answer in one.result()]


def finish_generators(session) -> None:
    """Wait for the workspace's precise indexing hint to clear."""
    while session.call("workspace", {})[0].get("precise_hint"):
        time.sleep(0.05)


def ask_alone(
    binary, root, env, asked: list[dict], limit: float, edited: dict
) -> tuple[list, list[dict]]:
    """Return repository substitutions and single-session baselines for each generator state.

    Edited languages finish rebuilding independently. A same-named symbol in a
    pending language can make another language's references partial, so compare
    whole answers for each combination and leave unaffected generators enabled.
    """
    config = root / ".frigg" / "precise.json"
    languages = {plan.language_of(path.name) for path in edited}
    edited_generators = {SHARED_GENERATORS.get(lang, lang) for lang in languages}
    if unknown := edited_generators.difference(OWN_GENERATORS):
        raise RuntimeError(f"no generator id for {unknown}")
    generators = sorted(edited_generators)
    states = (itertools.combinations(generators, n) for n in range(len(generators), -1, -1))
    answers = []
    for disabled in itertools.chain.from_iterable(states):
        if disabled:
            config.write_text(json.dumps({"precise": {"disabled_generators": disabled}}))
        try:
            with client.StdioServer(binary, root, env) as alone:
                names = golden.repository_replacements(alone, root)
                # The first navigation question starts the enabled generators.
                for query in asked:
                    golden.ask(alone, query, names, limit)
                finish_generators(alone)
                answers.append({q["id"]: golden.ask(alone, q, names, limit)[0] for q in asked})
        finally:
            config.unlink(missing_ok=True)
    return names, answers


def differences(expected: list, pages: list) -> list[dict]:
    """Ignore diagnostic drift and, only during a precise rebuild, the notice fields."""
    allowed = NOTICE if BEING_WRITTEN in json.dumps(pages) else ()
    return [
        d
        for d in golden.diff(expected, pages)
        if not d["diagnostic"] and not d["where"].endswith(allowed)
    ]


def one_round(number, repeats, binary, root, env, sources, queries, sessions, limit, found) -> None:
    """Compare each concurrent answer with its closest single-session baseline after an edit."""
    finish_generators(sessions[0])
    edited = change_files(root, sources, number)
    lists = questions(queries, number)
    count = itertools.count()
    write(edited, next(count))
    names, expected = ask_alone(binary, root, env, list(itertools.chain(*lists)), limit, edited)
    different = set()
    for repeat in range(repeats):
        write(edited, next(count))
        turn = repeat % QUESTIONS_PER_SESSION
        for query, pages, seconds in ask_together(
            sessions, [[asked[turn]] for asked in lists], names, limit
        ):
            found["seconds"].append(seconds)
            rows = min((differences(one[query["id"]], pages) for one in expected), key=len)
            if rows and query["id"] not in different:
                different.add(query["id"])
                found["problems"].append((number, query["id"], rows))
    # No single file snapshot defines the expected answer during concurrent writes.
    moving = ask_together(sessions, lists, names, limit, lambda: write(edited, next(count)))
    found["seconds"] += [seconds for _, _, seconds in moving]


def run(binary, root, queries, home, artifacts, rounds, repeats, limit) -> dict:
    """Collect failures and latencies across rounds on one server, then restore the clone."""
    env = client.sealed_environment(home)
    found = {"problems": [], "seconds": []}
    with golden.corpus_lock(root):
        golden.restore(root)
        try:
            golden.full_index(binary, root, env, artifacts=artifacts)
            loaded = plan._load(root)
            sources = {p: lang for lang in plan.languages_of(loaded) for p in loaded[lang]}
            with client.HttpServer(binary, root, env) as server:
                sessions = [server.session() for _ in range(SESSIONS)]
                try:
                    for number in range(rounds):
                        one_round(number, repeats, binary, root, env, sources, queries, sessions,
                                  limit, found)
                except (RuntimeError, OSError) as error:
                    found["problems"].append((number, str(error), []))
                    # A stalled server may not handle SIGTERM or session cleanup.
                    server.process.kill()
                finally:
                    for session in sessions:
                        session.close()
        finally:
            golden.restore(root)
    return found
