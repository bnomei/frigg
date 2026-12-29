"""Ask every navigation tool at the same places and check the answers against each other.

Recorded answers show only that a tool still says what it said before. These rules also find a tool
that has always been wrong at a kind of place that no recorded question asks about.
"""

import collections
import pathlib
import re

import client
import golden
import plan
import scip

# Files of one family use each other's names, so a precise answer may lead from one to the other.
FAMILY = {"blade": "php"}
JAVASCRIPT = {".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"}

RULES = {
    "lines": "find_declarations names other lines than go_to_definition",
    "symbol": "a tool answers about another symbol than go_to_definition",
    "language": "an answer called precise or complete names a file of another language",
    "name": "an answer is called precise and complete, but a language without precise data has a "
    "symbol with this name too",
    "uncovered": "an answer is called precise at a word that no name in the SCIP files covers",
}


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


def family(path: str) -> str | None:
    if pathlib.PurePosixPath(path).suffix in JAVASCRIPT:
        return "typescript"
    language = plan.language_of(path)
    return FAMILY.get(language, language)


def is_precise(answer: dict) -> bool:
    return answer.get("mode") in ("precise", "precise_partial")


def is_complete(answer: dict) -> bool:
    return bool((answer.get("completeness") or {}).get("complete"))


def shown(lines) -> str:
    return ", ".join(f"{path}:{line}" for path, line in sorted(lines)[:3]) or "-"


class Asker:
    """Asks one server and keeps where each chosen symbol is defined."""

    def __init__(self, server, sources: dict[str, dict[str, str]], names: dict):
        self.server = server
        self.names = names
        self.files = {path: text for files in sources.values() for path, text in files.items()}
        self.defined = {}

    def ask(self, tool: str, arguments: dict) -> dict:
        return self.server.call(tool, {**arguments, "limit": 50})[0]

    def everywhere(self, arguments: dict) -> dict[str, dict]:
        return {tool: self.ask(tool, arguments) for tool in plan.NAVIGATION_TOOLS}

    def chosen(self, answer: dict) -> str | None:
        return (answer.get("target_selection") or {}).get("selected_stable_symbol_id")

    def definitions_of(self, symbol: str | None) -> list[dict]:
        if symbol and symbol not in self.defined:
            answer = self.ask("go_to_definition", {"symbol": symbol})
            self.defined[symbol] = answer.get("matches") or []
        return self.defined.get(symbol, [])

    def is_among(self, row: dict, rows: list[dict]) -> bool:
        """Whether `rows` has this definition. For Frigg's own symbols a PHP class starts at its
        attributes, for an index at its name.
        """
        path, line = row["path"], row["line"]
        text = self.files.get(path, "").split("\n")[line - 1 : line]
        has_attribute = "".join(text).lstrip().startswith("#[")
        return any(
            path == other["path"]
            and (
                line == other["line"]
                or has_attribute
                and line < other["line"]
                and row["symbol"] == other["symbol"]
            )
            for other in rows
        )

    def is_uncovered(self, path: str, line: int, column: int) -> bool:
        """Whether the SCIP files know the language of this file, but no name at this place."""
        if path not in self.names:
            return family(path) in {family(other) for other in self.names}
        # Indexes count columns in different units, which are equal only on an ASCII line.
        text = self.files[path].split("\n")[line - 1]
        if not text.isascii():
            return False
        names = self.names[path].get(line - 1, [])
        return not any(start < column <= end for start, end in names)

    def faults_at(self, path: str, answers: dict[str, dict]) -> dict[str, list[str]]:
        """Return per broken rule what the tools say at one place in `path`."""
        faults = collections.defaultdict(list)
        definition = answers["go_to_definition"]
        lines = lines_named(definition)
        declared = lines_named(answers["find_declarations"])
        if declared != lines:
            faults["lines"] = [f"find_declarations: {shown(declared)}"]
        named = definition.get("matches") or []
        for tool, answer in answers.items():
            # The same symbol can have an ID of an index and one of Frigg, so its lines decide. They
            # need not be all lines: at `Server { port }` go_to_definition names the field and the
            # variable, and the other tools stay with the field.
            symbol = self.chosen(answer)
            is_other = symbol != self.chosen(definition)
            about = self.definitions_of(symbol) if is_other else []
            is_unknown = is_other and not about
            if tool == "find_references":
                rows = answer.get("matches") or []
                about = about + [row for row in rows if row["match_kind"] == "definition"]
            if is_unknown or not all(self.is_among(row, named) for row in about):
                said = shown({(row["path"], row["line"]) for row in about})
                faults["symbol"].append(f"{tool}: {said}")
            if is_precise(answer) or is_complete(answer):
                others = {
                    row for row in lines_named(answer) if family(row[0]) not in (None, family(path))
                }
                if others:
                    faults["language"].append(f"{tool}: {shown(others)}")
        for rule in ("lines", "symbol"):
            if rule in faults:
                faults[rule].insert(0, f"go_to_definition: {shown(lines)}")
        return faults

    def faults_of_name(self, name: str, language: str) -> list[str]:
        """Return the tools that call an answer about `name` precise and complete, if `language`,
        which has no precise data, has a symbol with this name.
        """
        answers = self.everywhere({"symbol": name})
        sure = [tool for tool, a in answers.items() if is_precise(a) and is_complete(a)]
        if not sure:
            return []
        files = {"path_regex": plan.LANGUAGE_PATH_REGEX[language], "path_class": "any"}
        symbols = self.ask("search_symbol", {"query": name, **files})
        also = {(r["path"], r["line"]) for r in symbols.get("matches") or [] if r["symbol"] == name}
        if not also:
            return []
        said = [f"{tool}: {shown(lines_named(answers[tool]))}" for tool in sure]
        return [f"in {language}: {shown(also)}", *said]


def run(binary, root: pathlib.Path, home, artifacts, count: int) -> dict:
    """Return per language how many questions were asked, and per broken rule what was said."""
    env = client.sealed_environment(home)
    found = {}
    with golden.corpus_lock(root):
        golden.restore(root)
        golden.full_index(binary, root, env, artifacts=artifacts)
        sources = plan._load(root)
        with client.StdioServer(binary, root, env) as server:
            asker = Asker(server, sources, scip.names(artifacts))
            definitions = {
                language: plan._definitions(language, files) for language, files in sources.items()
            }
            for language in plan.languages_of(sources):
                if language == "blade":
                    continue
                result = found[language] = {
                    "places": 0,
                    "precise": 0,
                    "uncovered": 0,
                    "names": 0,
                    "faults": collections.defaultdict(list),
                }
                for path, line, column, name in names_in(sources[language], count):
                    answers = asker.everywhere({"path": path, "line": line, "column": column})
                    definition = answers["go_to_definition"]
                    result["places"] += 1
                    result["precise"] += is_precise(definition) and any(
                        family(path) == family(other) for other, _ in lines_named(definition)
                    )
                    faults = asker.faults_at(path, answers)
                    if asker.is_uncovered(path, line, column):
                        result["uncovered"] += 1
                        faults["uncovered"] = [
                            f"{tool}: {shown(lines_named(answer))}"
                            for tool, answer in answers.items()
                            if is_precise(answer)
                        ]
                    for rule, said in faults.items():
                        if said:
                            result["faults"][rule].append((f"{path}:{line}:{column} {name}", said))
                if result["precise"]:
                    continue
                # No place has a precise answer, so nothing precise is known about this language.
                # Only a name that another language defines too can tempt a tool to say otherwise.
                others = [
                    set(names)
                    for other, names in definitions.items()
                    if FAMILY.get(other, other) != language
                ]
                shared = set(definitions[language]) & set().union(*others)
                for name in plan._pick(shared, count):
                    result["names"] += 1
                    if said := asker.faults_of_name(name, language):
                        result["faults"]["name"].append((name, said))
    return found
