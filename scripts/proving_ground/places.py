"""Ask go_to_definition and find_declarations at the same places. Both must name the same lines.

Recorded answers show only that a tool still says what it said before. This check also finds a tool
that has always been wrong at a kind of place that no recorded question asks about.
"""

import pathlib
import re

import client
import golden
import plan

TOOLS = ("go_to_definition", "find_declarations")


def names_in(files: dict[str, str], count: int) -> list[tuple[str, int, int, str]]:
    """Pick `count` names from anywhere in the code: uses and definitions, locals and fields."""
    found = []
    for path in plan._pick(files, count):
        spots = [
            (path, number, len(line[: match.start()].encode()) + 1, match.group())
            for number, line in enumerate(files[path].split("\n"), 1)
            if not plan.COMMENT_LINE.match(line)
            for match in re.finditer(r"[A-Za-z_]\w{2,}", line)
        ]
        found += sorted(spots, key=lambda spot: plan._order(repr(spot)))[:20]
    return sorted(found, key=lambda spot: plan._order(repr(spot)))[:count]


def lines_named(answer: dict) -> set[tuple[str, int]]:
    return {(row["path"], row["line"]) for row in answer.get("matches") or []}


def run(binary, root: pathlib.Path, home, artifacts, count: int) -> dict:
    """Return per language how many places were asked and answered, and where the tools disagree."""
    env = client.sealed_environment(home)
    found = {}
    with golden.corpus_lock(root):
        golden.restore(root)
        golden.full_index(binary, root, env, artifacts=artifacts)
        sources = plan._load(root)
        with client.StdioServer(binary, root, env) as server:
            for language in plan.languages_of(sources):
                if language == "blade":
                    continue
                result = found[language] = {"asked": 0, "answered": 0, "apart": []}
                for path, line, column, name in names_in(sources[language], count):
                    place = {"path": path, "line": line, "column": column, "limit": 50}
                    named = [lines_named(server.call(tool, place)[0]) for tool in TOOLS]
                    result["asked"] += 1
                    result["answered"] += any(named)
                    if named[0] != named[1]:
                        spot = f"{path}:{line}:{column} {name}"
                        result["apart"].append((spot, *map(sorted, named)))
    return found
