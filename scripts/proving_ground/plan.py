"""Derive a fixed query plan from a pinned checkout.

The plan is a pure function of the files at the pinned commit and the showcase questions. It never
asks Frigg what to query, so a broken candidate binary cannot change the questions it is asked.
"""

import collections
import hashlib
import json
import pathlib
import re
import subprocess

MAX_SOURCE_BYTES = 512 * 1024
LARGE_QUERIES_PER_TOOL = 4

EXTENSIONS = {
    ".rs": "rust",
    ".php": "php",
    ".ts": "typescript",
    ".tsx": "typescript",
    ".py": "python",
    ".go": "go",
    ".java": "java",
    ".kt": "kotlin",
    ".kts": "kotlin",
    ".lua": "lua",
    ".nim": "nim",
    ".nims": "nim",
    ".roc": "roc",
    ".blood": "blood",
    ".goose": "goose",
    ".rt": "rattle",
}

DEFINITIONS = {
    "rust": r"\b(?:fn|struct|enum|trait)\s+([A-Za-z_]\w*)",
    "php": r"\b(?:function|class|interface|trait)\s+([A-Za-z_]\w*)",
    "blade": r"<x-([a-z][\w.-]*)",
    "typescript": r"\b(?:function|class|interface|enum|type)\s+([A-Za-z_]\w*)",
    "python": r"^\s*(?:async\s+def|def|class)\s+([A-Za-z_]\w*)",
    "go": r"^(?:func\s+(?:\([^)]*\)\s*)?|type\s+)([A-Za-z_]\w*)",
    "java": r"\b(?:class|interface|enum|record)\s+([A-Za-z_]\w*)"
    r"|\b(?:public|protected|private)\s+(?:static\s+)?[\w<>\[\],.? ]+\s([a-z]\w*)\s*\(",
    "kotlin": r"\b(?:fun|class|interface|object)\s+(?:<[^>]*>\s*)?([A-Za-z_]\w*)",
    "lua": r"\bfunction\s+(?:\w+[.:])*([A-Za-z_]\w*)",
    "nim": r"^\s*(?:proc|func|method|template|macro|iterator)\s+`?([A-Za-z]\w*)",
    "roc": r"^([a-z]\w*!?)\s*[:=]",
    "blood": r"^\s*(?:(?:pub|priv)\s+)?(?:fn|struct|enum|trait)\s+(?:\w+\.)*([A-Za-z_]\w*)",
    "goose": r"^\s*(?:private\s+)?(?:fn|struct|enum)\s+([A-Za-z_]\w*)",
    "rattle": r"^\s*(?:pub(?:\([^)]+\))?\s+)?(?:(?:const|unsafe|async)\s+)*(?:fn|struct|enum|trait)\s+([A-Za-z_]\w*)",
}

STRUCTURAL = {
    "rust": [
        "(function_item name: (identifier) @name)",
        "(impl_item trait: (type_identifier) @trait type: (_) @type)",
        "(call_expression function: (field_expression field: (field_identifier) @method)) @call",
    ],
    "php": [
        "(method_declaration name: (name) @name)",
        "(class_declaration name: (name) @class)",
        "(member_call_expression name: (name) @method) @call",
    ],
    "blade": ["(directive_start) @directive", "(tag_name) @tag"],
    "typescript": [
        "(function_declaration name: (identifier) @name)",
        "(interface_declaration name: (type_identifier) @interface)",
        "(import_statement source: (string) @source)",
    ],
    "python": [
        "(function_definition name: (identifier) @name)",
        "(class_definition name: (identifier) @class)",
        "(decorator) @decorator",
    ],
    "go": [
        "(function_declaration name: (identifier) @name)",
        "(method_declaration name: (field_identifier) @method)",
        "(type_spec name: (type_identifier) @type)",
    ],
    "java": [
        "(method_declaration name: (identifier) @name)",
        "(class_declaration name: (identifier) @class)",
        "(marker_annotation name: (identifier) @annotation)",
    ],
    "kotlin": ["(function_declaration) @function", "(class_declaration) @class"],
    "lua": ["(function_declaration) @function", "(function_call) @call"],
    "nim": ["(proc_declaration) @proc", "(import_statement) @import"],
    "roc": ["(annotation_type_def) @annotation", "(expect) @expect"],
    "blood": ["(fn_item) @function", "(struct_item) @struct"],
    "goose": ["(function_declaration) @function", "(struct_declaration) @struct"],
    "rattle": [
        "(function_item name: (identifier) @name)",
        "(struct_item name: (type_identifier) @name)",
        "(contract_clause body: (proof_block) @proof) @clause",
    ],
}

LANGUAGE_PATH_REGEX = {
    language: r"\.(" + "|".join(sorted(e[1:] for e, l in EXTENSIONS.items() if l == language)) + ")$"
    for language in set(EXTENSIONS.values())
}
LANGUAGE_PATH_REGEX["blade"] = r"\.blade\.php$"

# Local bindings seed navigation probes at the next use within 400 characters.
VARIABLES = {
    "rust": r"\blet\s+(?:mut\s+)?([a-z]\w{2,})",
    "php": r"\$([a-z]\w{2,})\s*=[^=>]",
    "typescript": r"^\s+(?:const|let|var)\s+([A-Za-z]\w{2,})",
    "python": r"^[ \t]+([a-z]\w{2,})\s*=[^=]",
    "go": r"^\s+([a-z]\w{2,})\s*:=",
    "java": r"^\s+(?:final\s+)?[A-Za-z][\w<>\[\], ]*\s([a-z]\w{2,})\s*=[^=]",
    "kotlin": r"^\s+va[lr]\s+([a-z]\w{2,})",
    "lua": r"^\s+local\s+([A-Za-z]\w{2,})\s*=",
    "nim": r"^\s+(?:let|var)\s+([a-z]\w{2,})",
    "roc": r"^\s+([a-z]\w{2,})\s*=[^=]",
    "blood": r"^\s+let\s+(?:mut\s+)?([a-z]\w{2,})",
    "goose": r"^\s+let\s+(?:mut\s+)?([a-z]\w{2,})",
    "rattle": r"\blet\s+(?:mut\s+)?([a-z]\w{2,})",
}
# Prefer self/this field accesses. Other languages fall back to ANY_FIELD.
FIELDS = {
    "rust": r"\bself\.([a-z]\w{2,})\b(?!\s*[(:])",
    "rattle": r"\bself\.((?!(?:now|old|new)\b)[a-z]\w{2,})\b(?!\s*[(:])",
    "php": r"\$this->([a-z]\w{2,})\b(?!\s*\()",
    "typescript": r"\bthis\.([a-z]\w{2,})\b(?!\s*[(<])",
    "python": r"\bself\.([a-z]\w{2,})\b(?!\s*\()",
    "java": r"\bthis\.([a-z]\w{2,})\b(?!\s*\()",
    "kotlin": r"\bthis\.([a-z]\w{2,})\b(?!\s*[({])",
    "lua": r"\bself\.([A-Za-z]\w{2,})\b(?!\s*[(\"'{])",
}
ANY_FIELD = r"(?<![\w.])[a-z]\w*\.([a-z]\w{2,})\b(?!\s*[(\[.!])"
COMMENT_LINE = re.compile(r"\s*(//|/\*|\*|#|--)")

NAVIGATION_TOOLS = [
    "go_to_definition",
    "find_declarations",
    "find_references",
    "find_implementations",
    "incoming_calls",
    "outgoing_calls",
]


SUPPORT_PATH = re.compile(
    r"(^|/)(tests?|specs?|fixtures?|testdata|snapshots?|examples?|vendor|third_party|node_modules"
    r"|__tests__|benches|benchmarks?)(/|$)|[._-](test|spec)s?\.|(^|/)test_",
    re.IGNORECASE,
)

# Use snake_case or camelCase names to exercise identifier ranking in search_hybrid.
CODE_NAME = re.compile(r"[A-Za-z0-9]_+[A-Za-z0-9]|[a-z][A-Z]")


def language_of(path: str) -> str | None:
    if path.endswith(".blade.php"):
        return "blade"
    return EXTENSIONS.get(pathlib.PurePosixPath(path).suffix)


def _order(name: str) -> str:
    return hashlib.sha256(name.encode()).hexdigest()


def _pick(names, count: int) -> list[str]:
    """Pick a stable pseudo-random sample that does not favour the start of the alphabet."""
    return sorted(sorted(set(names)), key=_order)[:count]


def _load(root: pathlib.Path):
    listing = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z"], check=True, capture_output=True
    ).stdout.decode("utf-8", "surrogateescape")
    sources = collections.defaultdict(dict)
    for path in sorted(p for p in listing.split("\0") if p):
        language = language_of(path)
        file = root / path
        if language is None or file.is_symlink() or not file.is_file():
            continue
        if file.stat().st_size > MAX_SOURCE_BYTES:
            continue
        # Match the default search scope, which excludes hidden files and directories.
        if any(part.startswith(".") for part in path.split("/")):
            continue
        sources[language][path] = file.read_text("utf-8", "replace")
    return sources


def languages_of(sources) -> list[str]:
    """The three languages with the most runtime files, plus Blade, ignoring stray files."""
    runtime = {
        language: sum(not SUPPORT_PATH.search(path) for path in files)
        for language, files in sources.items()
    }
    ranked = sorted(sources, key=lambda l: (-runtime[l], -len(sources[l]), l))
    kept = [l for l in ranked if l == ranked[0] or runtime[l] >= 5][:3]
    if runtime.get("blade", 0) >= 5 and "blade" not in kept:
        kept.append("blade")
    return kept


def _definitions(language: str, files: dict[str, str]) -> dict[str, list]:
    found = collections.defaultdict(list)
    pattern = re.compile(DEFINITIONS[language], re.MULTILINE)
    for path, text in files.items():
        for match in pattern.finditer(text):
            name = next(group for group in match.groups() if group)
            if len(name) >= 3:
                found[name].append((path, text, match))
    return found


def build(root: pathlib.Path, corpus: dict, showcase: dict | None) -> list[dict]:
    """Return the ordered queries for one corpus."""
    slug = corpus["slug"]
    sources = _load(root)
    languages = languages_of(sources)
    frequency = collections.Counter()
    for files in sources.values():
        for text in files.values():
            frequency.update(re.findall(r"[A-Za-z_]\w{3,}", text))

    places = _places(sources)
    mentions = collections.Counter()
    for files in sources.values():
        for path, text in files.items():
            if SUPPORT_PATH.search(path):
                mentions.update(set(re.findall(r"[A-Za-z_]\w{2,}", text)))

    queries: list[dict] = []

    def add(name: str, tool: str, args: dict, **extra) -> None:
        queries.append({"id": f"{tool}/{name}", "tool": tool, "args": args, **extra})

    _hybrid(add, slug, showcase, languages)
    for language in languages:
        # Prefer runtime symbols. The support filter can exclude entire Android packages
        # under com/example, leaving too few files or no definitions to sample.
        runtime = {p: t for p, t in sources[language].items() if not SUPPORT_PATH.search(p)}
        files, definitions = runtime, _definitions(language, runtime)
        if len(runtime) < 5 or not definitions:
            files = sources[language]
            definitions = _definitions(language, files)
        _text(add, language, files, definitions, frequency)
        _symbols(add, language, definitions, frequency)
        _named(add, language, definitions, places, mentions)
        _outlines(add, language, files)
        _navigation(add, language, definitions, frequency)
        _values(add, language, files)
    _batches(add, languages, queries, showcase)
    for question in corpus.get("questions", []):
        add(f"pinned:{question['args']['query']}", question["tool"], question["args"])
    add("zero", "search_text", {"query": "zz_frigg_proving_ground_absent"})
    add("zero", "search_symbol", {"query": "ZzFriggProvingGroundAbsent"})
    add("zero", "search_hybrid", {"query": "zz_frigg_proving_ground_absent"})
    add("missing", "document_symbols", {"path": "zz/absent.rs"})
    add("page", "list_files", {"limit": 200}, pages=3)
    add("support", "list_files", {"path_class": "support", "limit": 100})
    if corpus["tier"] == "large":
        queries = thin(queries)
    ids = collections.Counter(query["id"] for query in queries)
    repeated = [name for name, count in ids.items() if count > 1]
    if repeated:
        raise ValueError(f"{slug}: query ids are not unique: {repeated[:5]}")
    return queries


def thin(queries: list[dict]) -> list[dict]:
    """Keep a few questions per tool, because one can take half a minute on a large repository.

    Questions that name a symbol stay as well: a ranking rule of their own decides their answers.
    So do whole outlines, which are cheap and the only questions about methods.
    """
    kept, taken = [], collections.Counter()
    for query in sorted(queries, key=lambda q: ("/pinned:" not in q["id"], _order(q["id"]))):
        if "/named:" in query["id"] or ":nested:" in query["id"]:
            kept.append(query)
            continue
        taken[query["tool"]] += 1
        if "/pinned:" in query["id"] or taken[query["tool"]] <= LARGE_QUERIES_PER_TOOL:
            kept.append(query)
    chosen = {query["id"] for query in kept}
    return [query for query in queries if query["id"] in chosen]


def _hybrid(add, slug, showcase, languages) -> None:
    for case in (showcase or {}).get("cases", []):
        expected = {
            "expected_any": case.get("expected_paths_any", []),
            "expected_should": case.get("expected_paths_should", []),
        }
        question = case["question"]
        add(
            f"showcase:{case['case_id']}",
            "search_hybrid",
            {"query": question, "limit": 30, "response_mode": "full"},
            **expected,
        )
        add(f"showcase-default:{case['case_id']}", "search_hybrid", {"query": question})
    project = slug.split("/")[1]
    for language in languages:
        add(
            f"entrypoint:{language}",
            "search_hybrid",
            {
                "query": f"where does {project} start and load its configuration",
                "language": language,
                "limit": 20,
                "response_mode": "full",
            },
        )
        add(
            f"tests:{language}",
            "search_hybrid",
            {
                "query": f"{language} tests for error handling and validation",
                "limit": 20,
                "response_mode": "full",
            },
        )
    add(
        "weights",
        "search_hybrid",
        {
            "query": "how are errors reported to the user",
            "limit": 20,
            "weights": {"lexical": 0.2, "graph": 0.8},
            "response_mode": "full",
        },
    )


def _text(add, language, files, definitions, frequency) -> None:
    named = [name for name in definitions if name in frequency]
    rare = _pick([n for n in named if frequency[n] <= 3], 3)
    medium = _pick([n for n in named if 4 <= frequency[n] <= 60], 3)
    common = sorted(named, key=lambda n: (-frequency[n], n))[:2]
    scope = LANGUAGE_PATH_REGEX[language]
    for name in rare:
        add(f"{language}:rare:{name}", "search_text", {"query": name, "limit": 50})
    for name in medium:
        add(f"{language}:medium:{name}", "search_text", {"query": name, "limit": 20}, pages=3)
        add(
            f"{language}:word-context:{name}",
            "search_text",
            {"query": name, "word": True, "context_lines": 2, "limit": 20, "response_mode": "full"},
        )
        add(
            f"{language}:ignore-case:{name}",
            "search_text",
            {"query": name.lower(), "ignore_case": True, "path_regex": scope, "limit": 50},
        )
    for name in common:
        add(f"{language}:common:{name}", "search_text", {"query": name, "limit": 100}, pages=2)
        add(f"{language}:count:{name}", "search_text", {"query": name, "count_only": True})
        add(
            f"{language}:files:{name}",
            "search_text",
            {"query": name, "files_with_matches": True, "limit": 100},
        )
        add(
            f"{language}:per-file:{name}",
            "search_text",
            {"query": name, "max_count_per_file": 2, "limit": 60},
        )
        add(
            f"{language}:collapse:{name}",
            "search_text",
            {"query": name, "collapse_by_file": True, "limit": 60},
        )
    suffix = "blade.php" if language == "blade" else scope[3:-2].split("|")[0]
    if len(medium) >= 2:
        add(
            f"{language}:alternation",
            "search_text",
            {
                "query": f"{re.escape(medium[0])}|{re.escape(medium[1])}",
                "pattern_type": "regex",
                "limit": 50,
            },
        )
        add(
            f"{language}:glob",
            "search_text",
            {
                "query": medium[0],
                "glob": f"**/*.{suffix}",
                "exclude_glob": "**/test*/**",
                "limit": 50,
            },
        )
    add(
        f"{language}:regex-call",
        "search_text",
        {
            "query": r"\b[a-z]+_?[a-z]+\((true|false|null|None|nil)\)",
            "pattern_type": "regex",
            "path_regex": scope,
            "limit": 40,
        },
    )
    # Use a larger sample for non-ASCII text than for punctuation.
    lines = [
        line.strip()
        for path in _pick(files, 12)
        for line in files[path].splitlines()
        if 20 <= len(line.strip()) <= 80 and "�" not in line
    ]
    for line in _pick([l for l in lines if re.search(r"[({\"$]", l)], 1):
        add(f"{language}:punctuation", "search_text", {"query": line, "limit": 20})
    wide = [
        line.strip()[:40]
        for path in _pick(files, 400)
        for line in files[path].splitlines()
        if not line.isascii() and "�" not in line and len(line.strip()) >= 8
    ]
    for line in _pick(wide, 1):
        add(f"{language}:unicode", "search_text", {"query": line, "limit": 20})


def _symbols(add, language, definitions, frequency) -> None:
    unique = _pick([n for n, found in definitions.items() if len(found) == 1], 4)
    ambiguous = sorted(definitions, key=lambda n: (-len(definitions[n]), n))[:2]
    for name in dict.fromkeys([*unique, *ambiguous]):
        add(
            f"{language}:exact:{name}",
            "search_symbol",
            {"query": name, "limit": 50, "response_mode": "full"},
        )
    for name in unique[:2]:
        add(f"{language}:prefix:{name}", "search_symbol", {"query": name[: max(3, len(name) // 2)]})
        add(f"{language}:lower:{name}", "search_symbol", {"query": name.lower()})
    for name in ambiguous[:1]:
        add(
            f"{language}:any:{name}",
            "search_symbol",
            {"query": name, "path_class": "any", "limit": 100},
        )
        add(
            f"{language}:scoped:{name}",
            "search_symbol",
            {"query": name, "path_regex": LANGUAGE_PATH_REGEX[language], "limit": 30},
        )


def _places(sources) -> dict[str, set]:
    """Every file that defines a name, tests included."""
    places = collections.defaultdict(set)
    for language, files in sources.items():
        if language != "blade":
            for name, found in _definitions(language, files).items():
                places[name] |= {path for path, _, _ in found}
    return places


def _named(add, language, definitions, places, mentions) -> None:
    """Name a symbol inside a sentence: one from runtime code, and one that also exists in tests."""
    if language == "blade":
        return
    names = [n for n, found in definitions.items() if len(found) == 1 and CODE_NAME.search(n)]
    in_tests = {n: sum(bool(SUPPORT_PATH.search(path)) for path in places[n]) for n in names}
    alone = [n for n in names if len(places[n]) == 1]
    unseen = [n for n in alone if mentions[n] == in_tests[n]]
    defined = [n for n in names if len(places[n]) > 1 and in_tests[n]]
    used = [n for n in alone if mentions[n] > in_tests[n]]
    for label, name in (
        *(("runtime", name) for name in _pick(unseen or alone, 1)),
        *(("tests", name) for name in _pick(defined or used, 1)),
    ):
        add(
            f"named:{language}:{label}:{name}",
            "search_hybrid",
            {"query": f"how does {name} work", "limit": 20, "response_mode": "full"},
        )


def _outlines(add, language, files) -> None:
    by_size = sorted(files, key=lambda p: (len(files[p]), p))
    chosen = {
        "largest": by_size[-1],
        "median": by_size[len(by_size) // 2],
        "sampled": _pick(files, 1)[0],
    }
    for label, path in chosen.items():
        add(
            f"{language}:{label}",
            "document_symbols",
            {"path": path, "limit": 300, "response_mode": "full"},
        )
        # Nested methods are absent from the default top-level outline.
        add(
            f"{language}:nested:{label}",
            "document_symbols",
            {"path": path, "top_level_only": False, "limit": 300, "response_mode": "full"},
            pages=3,
        )
    add(
        f"{language}:top-level",
        "document_symbols",
        {"path": chosen["largest"], "top_level_only": True},
    )
    middle = max(1, files[chosen["median"]].count("\n") // 2)
    add(
        f"{language}:median",
        "inspect_syntax_tree",
        {"path": chosen["median"], "line": middle, "column": 1},
    )
    for index, query in enumerate(STRUCTURAL[language]):
        add(
            f"{language}:{index}",
            "search_structural",
            {"query": query, "language": language, "limit": 100},
        )
    add(
        f"{language}:captures",
        "search_structural",
        {
            "query": STRUCTURAL[language][0],
            "language": language,
            "path_regex": f"^{re.escape(chosen['largest'])}$",
            "result_mode": "captures",
            "include_follow_up_structural": True,
            "limit": 40,
        },
    )


def _navigation(add, language, definitions, frequency) -> None:
    if language == "blade":
        return
    single = [n for n, found in definitions.items() if len(found) == 1]
    used = _pick([n for n in single if 3 <= frequency[n] <= 40], 3)
    ambiguous = sorted(definitions, key=lambda n: (-len(definitions[n]), n))[:1]
    for name in dict.fromkeys([*used, *ambiguous]):
        for tool in NAVIGATION_TOOLS:
            add(f"{language}:symbol:{name}", tool, {"symbol": name, "limit": 100})
        add(
            f"{language}:symbol:{name}",
            "impact_bundle",
            {"symbol": name, "include_implementations": True, "include_test_mentions": True},
        )
    for number, name in enumerate(used[:2]):
        path, text, match = definitions[name][0]
        place = _place(path, text, match.start(match.lastindex))
        for tool in NAVIGATION_TOOLS:
            if number == 0 or tool != "find_implementations":
                add(
                    f"{language}:location:{name}",
                    tool,
                    {**place, "limit": 50, "response_mode": "full"},
                )
        producer = {"tool": "search_symbol", "args": {"query": name, "limit": 5}}
        for tool in NAVIGATION_TOOLS:
            if number == 0 or tool in ("find_references", "find_implementations"):
                add(f"{language}:target:{name}", tool, {"limit": 50}, target_from=producer)
        if number == 0:
            add(f"{language}:target:{name}", "impact_bundle", {}, target_from=producer)
        add(f"{language}:proof:{name}", "read_match", {"before": 2, "after": 4}, match_from=producer)


def _place(path: str, text: str, start: int) -> dict:
    begin = text.rfind("\n", 0, start) + 1
    return {
        "path": path,
        "line": text.count("\n", 0, start) + 1,
        "column": len(text[begin:start].encode()) + 1,
    }


def _values(add, language, files) -> None:
    """Ask where a local variable and a field are used. No question about a symbol reaches them."""
    if language == "blade":
        return
    spots = {"variable": [], "field": []}
    for path in _pick(files, 60):
        text = files[path]
        for match in re.finditer(VARIABLES[language], text, re.MULTILINE):
            use = re.compile(rf"(?<![\w.]){match[1]}\b").search(text, match.end(), match.end() + 400)
            if use:
                spots["variable"].append((path, text, use.start()))
        for match in re.finditer(FIELDS.get(language, ANY_FIELD), text):
            spots["field"].append((path, text, match.start(1)))

    def in_code(spot) -> bool:
        _, text, start = spot
        before = text[text.rfind("\n", 0, start) + 1 : start]
        return before.count('"') % 2 == 0 and not COMMENT_LINE.match(before)

    for kind, found in spots.items():
        for spot in sorted(filter(in_code, found), key=lambda s: _order(f"{s[0]}:{s[2]}"))[:1]:
            for tool in ("go_to_definition", "find_declarations", "find_references"):
                args = {**_place(*spot), "limit": 50, "response_mode": "full"}
                add(f"{language}:{kind}", tool, args)


def _batches(add, languages, queries, showcase) -> None:
    def first(tool: str, marker: str) -> str | None:
        return next(
            (q["args"]["query"] for q in queries if q["tool"] == tool and marker in q["id"]), None
        )

    questions = [case["question"] for case in (showcase or {}).get("cases", [])]
    for index, language in enumerate(languages):
        text = first("search_text", f"{language}:medium:")
        symbol = first("search_symbol", f"{language}:exact:")
        if not text or not symbol:
            continue
        question = questions[index % len(questions)] if questions else "where are errors handled"
        add(
            f"{language}:mixed",
            "search_batch",
            {
                "probes": [
                    {"id": "text", "kind": "text", "query": text},
                    {"id": "symbol", "kind": "symbol", "query": symbol},
                    {"id": "hybrid", "kind": "hybrid", "query": question},
                ],
                "limit": 40,
                "response_mode": "full",
            },
        )
        add(
            f"{language}:same-text",
            "search_batch",
            {
                "probes": [
                    {"id": "literal", "kind": "text", "query": symbol},
                    {"id": "scoped", "kind": "text", "query": symbol,
                     "path_regex": LANGUAGE_PATH_REGEX[language]},
                    {"id": "symbol", "kind": "symbol", "query": symbol, "path_class": "any"},
                ],
            },
        )


def cached(root: pathlib.Path, corpus: dict, showcase: dict | None, cache: pathlib.Path):
    """Build the plan once per corpus, plan source and showcase; large corpora take a while."""
    key = hashlib.sha256(
        json.dumps([corpus, showcase], sort_keys=True).encode() + pathlib.Path(__file__).read_bytes()
    ).hexdigest()[:16]
    file = cache / f"{root.name}-{key}.json"
    if file.is_file():
        return json.loads(file.read_text())
    queries = build(root, corpus, showcase)
    cache.mkdir(parents=True, exist_ok=True)
    partial = file.with_suffix(".partial")
    partial.write_text(json.dumps(queries))
    partial.replace(file)
    return queries
