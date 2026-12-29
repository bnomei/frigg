"""Ask one `frigg serve` many questions at once while files change that no index run has seen.

Questions share what the server reads from changed files, so one may wait for another. That can go
wrong in two ways: an answer never comes, or it depends on who else asks.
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
# Files edited, files added and files deleted. The last one is like a branch switch.
CHANGES = ((20, 0, 0), (20, 5, 5), (200, 20, 20))
EDIT_PAUSE_S = 0.05
# Generator ids accepted by .frigg/precise.json, checked against the server's registry.
OWN_GENERATORS = ["rust", "go", "typescript", "kotlin", "lua", "goose", "roc", "nim", "php", "python", "blood"]
# Java and Kotlin share a generator, as do Blade and PHP.
SHARED_GENERATORS = {"java": "kotlin", "blade": "php"}
# An answer says this until Frigg has written its own index again, in fields that differ then. It also
# has no token for a next page, because the precise answer has other rows.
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
    """Change the pinned commit, each round in other files. Return the content of the edited ones."""
    golden.restore(root)
    edit, add, delete = CHANGES[number % len(CHANGES)]
    order = sorted(sources, key=lambda path: plan._order(f"{number}/{path}"))
    # A small repository keeps at least half of its files as they are.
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
    """Give the edited files content that is new to the server and changes no answer.

    They end with a line of 16 blanks, and the count decides which of them are tabs. Nim has no tabs
    and would lose the last symbol, so it gets carriage returns.
    """
    for file, content in edited.items():
        other = "\r" if file.suffix in (".nim", ".nims") else "\t"
        blanks = "".join(other if count >> bit & 1 else " " for bit in range(16))
        file.write_bytes(content + f"\n\n\n\n{blanks}\n".encode())


def questions(queries: list[dict], number: int) -> list[list[dict]]:
    """Return one list per session. Half of the sessions ask search_hybrid while the others do not."""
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
    """Let all sessions start at the same moment and return (query, pages, seconds) of each answer."""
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
    """Wait until Frigg has written its own precise index."""
    while session.call("workspace", {})[0].get("precise_hint"):
        time.sleep(0.05)


def ask_alone(
    binary, root, env, asked: list[dict], limit: float, edited: dict
) -> tuple[list, list[dict]]:
    """Return what to call the repository, and the answers that a single session can get.

    Each edited language finishes its index independently. A namesake in a language still being
    indexed can make an otherwise precise reference partial. Record whole answers for each state
    of the edited generators, keeping the other languages available throughout.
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
    """Return what differs from an answer to a single session, except what may differ."""
    allowed = NOTICE if BEING_WRITTEN in json.dumps(pages) else ()
    return [
        d
        for d in golden.diff(expected, pages)
        if not d["diagnostic"] and not d["where"].endswith(allowed)
    ]


def one_round(number, repeats, binary, root, env, sources, queries, sessions, limit, found) -> None:
    """Change files, ask one session of a new server, then ask all sessions the same."""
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
    # Files may change while Frigg reads them, so these answers are only counted. The next round
    # shows whether the server kept anything of them.
    moving = ask_together(sessions, lists, names, limit, lambda: write(edited, next(count)))
    found["seconds"] += [seconds for _, _, seconds in moving]


def run(binary, root, queries, home, artifacts, rounds, repeats, limit) -> dict:
    """Return the problems of one repository, and the seconds that each answer took."""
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
                    # A server that hangs ignores SIGTERM.
                    server.process.kill()
                finally:
                    for session in sessions:
                        session.close()
        finally:
            golden.restore(root)
    return found
