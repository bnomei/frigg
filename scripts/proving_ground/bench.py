"""Measure indexing, cold and warm MCP latency, peak RSS and database size on pinned corpora."""

import json
import os
import pathlib
import platform
import statistics
import time

import client
import golden

RUNS = 10
MIN_RUNS = 3
QUERIES_PER_TOOL = 6
LARGE_QUERIES_PER_TOOL = 1
# On large corpora, go_to_definition samples the symbol setup shared by navigation tools.
LARGE_TOOLS = ("search_text", "search_symbol", "search_hybrid", "go_to_definition")
# Stop warm repetitions once the server holds more than half of physical memory.
MEMORY_LIMIT_KB = os.sysconf("SC_PHYS_PAGES") * os.sysconf("SC_PAGE_SIZE") // 2048


def quantile(samples: list[float], share: float) -> float:
    ordered = sorted(samples)
    return ordered[min(len(ordered) - 1, int(share * len(ordered)))]


def summary(samples: list[float]) -> dict:
    return {
        "runs": len(samples),
        "median": statistics.median(samples),
        "p95": quantile(samples, 0.95),
        "min": min(samples),
        "max": max(samples),
    }


def repeat(action, budget: float, exhausted=lambda: False) -> list:
    """Collect up to ten samples, checking elapsed time between runs.

    Stop after three or more samples if the budget expires. Exceeding four times
    the budget or hitting the memory limit can stop sampling after one run.
    """
    results, started = [], time.monotonic()
    while len(results) < RUNS:
        spent = time.monotonic() - started
        if (len(results) >= MIN_RUNS and spent > budget) or (results and spent > 4 * budget):
            break
        if results and exhausted():
            break
        results.append(action())
    return results


def index_summary(runs: list[dict]) -> dict:
    def reported(fields: dict) -> int:
        # Compare timings without precise generators, as in older builds' duration_ms.
        return int(fields.get("without_precise_ms", fields["duration_ms"]))

    return {
        "wall_s": summary([run["wall_s"] for run in runs]),
        "reported_s": summary([reported(run["fields"]) / 1000 for run in runs]),
        "peak_rss_kb": max(run["rss_kb"] for run in runs),
        "changed": runs[-1]["fields"]["changed"],
    }


def storage_bytes(root: pathlib.Path) -> int:
    return sum(file.stat().st_size for file in (root / ".frigg").rglob("*") if file.is_file())


def measure(binary, root, queries, home, budget: float, large: bool) -> dict:
    """Benchmark one disposable checkout under the corpus lock.

    Cold timings exclude process startup. Warm timings reuse a server after
    priming it with the selected queries, with a separate server per tool on
    large corpora to bound retained memory.
    """
    env = client.sealed_environment(home)
    result = {}
    with golden.corpus_lock(root):
        golden.restore(root)
        try:
            full = repeat(lambda: golden.full_index(binary, root, env), budget)
            result["index_full"] = index_summary(full)
            result["files_indexed"] = int(full[-1]["fields"]["scanned"])
            result["database_bytes"] = storage_bytes(root)

            changed = lambda: client.run_cli(binary, root, env, "index", "--changed")
            result["index_unchanged"] = index_summary(repeat(changed, budget))
            outlined = [
                query
                for query in queries
                if query["tool"] == "document_symbols" and not query["id"].endswith("/missing")
            ]
            # Reduced plans may omit the median-size file; fall back to another outline.
            outlined.sort(key=lambda query: not query["id"].endswith(":median"))
            target = root / outlined[0]["args"]["path"]
            original = target.read_bytes()

            def edit_and_index(counter=iter(range(1, 1000))):
                target.write_bytes(original + b"\n" * next(counter))
                return changed()

            result["index_one_file"] = index_summary(repeat(edit_and_index, budget))
            target.write_bytes(original)
            golden.full_index(binary, root, env)

            by_tool: dict[str, list[dict]] = {}
            for query in sorted(queries, key=lambda q: "/pinned:" not in q["id"]):
                if large and query["tool"] not in LARGE_TOOLS:
                    continue
                absent = query["id"].endswith(("/zero", "/missing"))
                if not absent and "target_from" not in query and "match_from" not in query:
                    asked = by_tool.setdefault(query["tool"], [])
                    if len(asked) < (LARGE_QUERIES_PER_TOOL if large else QUERIES_PER_TOOL):
                        asked.append(query)

            memory = {"rss_start_kb": 0, "rss_after_plan_kb": 0, "rss_end_kb": 0, "rss_peak_kb": 0}

            def note(**measured):
                memory.update({key: max(memory[key], value) for key, value in measured.items()})

            starts: list[float] = []
            deadline_hits: dict[str, int] = {}

            def ask(server, query):
                answer, seconds = server.call(query["tool"], query["args"])
                if golden.timed_out([answer]):
                    deadline_hits[query["id"]] = deadline_hits.get(query["id"], 0) + 1
                return seconds

            def first_call(query):
                started = time.perf_counter()
                with client.StdioServer(binary, root, env) as server:
                    starts.append(time.perf_counter() - started)
                    seconds = ask(server, query)
                    note(rss_peak_kb=server.memory()["peak_kb"])
                    return seconds

            result["cold_s"] = {
                tool: summary(repeat(lambda: first_call(asked[0]), budget / 4))
                for tool, asked in by_tool.items()
            }
            result["start_s"] = summary(starts)

            warm: dict[str, list[list[float]]] = {}
            for tools in [[tool] for tool in by_tool] if large else [list(by_tool)]:
                with client.StdioServer(binary, root, env) as server:
                    note(rss_start_kb=server.memory()["rss_kb"])
                    for tool in tools:
                        for query in by_tool[tool]:
                            ask(server, query)
                    note(rss_after_plan_kb=server.memory()["rss_kb"])
                    for tool in tools:
                        # Keep query order across rounds for per-query medians.
                        asked = by_tool[tool]
                        warm[tool] = repeat(
                            lambda: [ask(server, q) for q in asked],
                            budget,
                            lambda: server.memory()["rss_kb"] > MEMORY_LIMIT_KB,
                        )
                    end = server.memory()
                    note(rss_end_kb=end["rss_kb"], rss_peak_kb=end["peak_kb"])
            result.update(memory)
            result["warm_s"] = {
                tool: {
                    **summary([value for row in rounds for value in row]),
                    "queries": len(by_tool[tool]),
                    "rounds": len(rounds),
                    "query_median": {
                        query["id"]: statistics.median(row[column] for row in rounds)
                        for column, query in enumerate(by_tool[tool])
                    },
                }
                for tool, rounds in warm.items()
            }
            result["deadline_hits"] = deadline_hits
        finally:
            golden.restore(root)
    return result


def machine() -> dict:
    model = next(
        (
            line.split(":", 1)[1].strip()
            for line in pathlib.Path("/proc/cpuinfo").read_text().splitlines()
            if line.startswith("model name")
        ),
        platform.machine(),
    )
    return {"cpu": model, "cpus": os.cpu_count(), "kernel": platform.release()}


def milliseconds(value: float) -> str:
    return f"{value * 1000:.0f}" if value >= 0.01 else f"{value * 1000:.1f}"


def report(document: dict) -> str:
    """Render one benchmark file as Markdown tables."""
    corpora = document["corpora"]
    lines = [
        f"Machine: {document['machine']['cpu']}, {document['machine']['cpus']} CPUs.",
        "",
        "| Corpus | Files | Full index (s) | No change (s) | One file (s) "
        "| Index peak RSS (MB) | Database (MB) | Server RSS after plan / peak (MB) |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for slug, row in corpora.items():
        times = [
            f"{row[k]['wall_s']['median']:.2f} ({row[k]['wall_s']['min']:.2f}-"
            f"{row[k]['wall_s']['max']:.2f}, n={row[k]['wall_s']['runs']})"
            for k in ("index_full", "index_unchanged", "index_one_file")
        ]
        lines.append(
            f"| {slug} | {row['files_indexed']} | {' | '.join(times)} "
            f"| {row['index_full']['peak_rss_kb'] / 1024:.0f} "
            f"| {row['database_bytes'] / 1e6:.1f} "
            f"| {row['rss_after_plan_kb'] / 1024:.0f} / {row['rss_peak_kb'] / 1024:.0f} |"
        )
    lines += ["", "Latency in milliseconds, median / p95."]
    tools = sorted({tool for row in corpora.values() for tool in row["warm_s"]})
    for label, key in (("Cold: first request to a new process", "cold_s"),
                       ("Warm: every planned query, repeated", "warm_s")):
        lines += [
            "",
            f"### {label}",
            "",
            "| Tool | " + " | ".join(slug.split("/")[1] for slug in corpora) + " |",
            "| --- |" + " ---: |" * len(corpora),
        ]
        for tool in tools:
            cells = [
                f"{milliseconds(row[key][tool]['median'])} / {milliseconds(row[key][tool]['p95'])}"
                if tool in row[key]
                else ""
                for row in corpora.values()
            ]
            lines.append(f"| {tool} | " + " | ".join(cells) + " |")
    hits = [
        f"- {slug}: {', '.join(sorted(row['deadline_hits']))}"
        for slug, row in corpora.items()
        if row["deadline_hits"]
    ]
    if hits:
        lines += ["", "Questions that hit the 30-second search deadline at least once:", "", *hits]
    return "\n".join(lines) + "\n"


def compare(old: dict, new: dict) -> str:
    """Pair two benchmark files made on one machine. Ratios below 1 are faster or smaller."""
    lines = ["| Corpus | Measure | Before | After | Ratio |", "| --- | --- | ---: | ---: | ---: |"]

    def add(slug, name, before, after, unit):
        ratio = after / before if before else float("inf")
        lines.append(f"| {slug} | {name} | {before:.4g} {unit} | {after:.4g} {unit} | {ratio:.2f} |")

    for slug, before in old["corpora"].items():
        after = new["corpora"].get(slug)
        if after is None:
            continue
        for key in ("index_full", "index_unchanged", "index_one_file"):
            add(slug, key, *(r[key]["wall_s"]["median"] for r in (before, after)), "s")
        for key in ("rss_after_plan_kb", "rss_peak_kb"):
            add(slug, key[:-3], before[key] / 1024, after[key] / 1024, "MB")
        add(slug, "index peak RSS", *(r["index_full"]["peak_rss_kb"] / 1024
                                      for r in (before, after)), "MB")
        add(slug, "database", *(r["database_bytes"] / 1e6 for r in (before, after)), "MB")
        for key in ("cold_s", "warm_s"):
            for tool in sorted(before[key]):
                if tool in after[key]:
                    add(slug, f"{key[:-2]} {tool}",
                        *(r[key][tool]["median"] * 1000 for r in (before, after)), "ms")
    return "\n".join(lines) + "\n"


def write(document: dict, path: pathlib.Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(document, indent=1, sort_keys=True) + "\n")
