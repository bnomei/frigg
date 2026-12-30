#!/usr/bin/env python3
"""Decide whether a Frigg performance patch keeps every answer. See README.md in this directory."""

import argparse
import collections
import concurrent.futures
import contextlib
import hashlib
import json
import os
import pathlib
import signal
import subprocess
import sys
import time

sys.dont_write_bytecode = True

import bench
import golden
import places
import plan
import scip
import stress

HERE = pathlib.Path(__file__).resolve().parent
SHOWCASES = HERE.parent.parent / "showcases"
HOME = pathlib.Path(os.environ.get("FRIGG_PROVING_HOME", "~/frigg-corpora")).expanduser()
ALL_PHASES = ("warm", "concurrent", "precise", "native", "edited")
# Limit repeat passes on large corpora; every tier runs the fresh plan.
LARGE_PHASES = ("precise", "edited", "semantic")


def manifest() -> list[dict]:
    return json.loads((HERE / "corpora.json").read_text())["corpora"]


def directory(slug: str) -> str:
    return slug.replace("/", "__")


def checkout(corpus: dict) -> pathlib.Path:
    return HOME / "repos" / directory(corpus["slug"])


def showcase(corpus: dict) -> dict | None:
    file = SHOWCASES / f"{directory(corpus['slug'])}.json"
    return json.loads(file.read_text()) if file.is_file() else None


def select(args) -> list[dict]:
    corpora = manifest()
    if args.corpus:
        names = {name for value in args.corpus for name in value.split(",")}
        chosen = [c for c in corpora if c["slug"] in names or c["slug"].split("/")[1] in names]
        unknown = names - {c["slug"] for c in chosen} - {c["slug"].split("/")[1] for c in chosen}
        if unknown:
            raise SystemExit(f"unknown corpus: {', '.join(sorted(unknown))}")
        return chosen
    return [c for c in corpora if args.tier in ("full", c["tier"])]


def git(root: pathlib.Path, *command: str) -> str:
    env = {**os.environ, "GIT_LFS_SKIP_SMUDGE": "1"}
    return subprocess.run(
        ["git", "-C", str(root), "-c", "core.autocrlf=false", *command],
        check=True,
        capture_output=True,
        text=True,
        env=env,
    ).stdout.strip()


def prepare_corpus(corpus: dict) -> str:
    """Prepare a disposable clone, forcing checkout when HEAD differs from the pinned commit."""
    root = checkout(corpus)
    if not (root / ".git").is_dir():
        root.mkdir(parents=True, exist_ok=True)
        git(root, "init", "-q")
        git(root, "remote", "add", "origin", corpus["url"])
    try:
        head = git(root, "rev-parse", "HEAD")
    except subprocess.CalledProcessError:
        head = None
    if head != corpus["commit"]:
        git(root, "fetch", "-q", "--depth", "1", "origin", corpus["commit"])
        git(root, "checkout", "-q", "--force", "FETCH_HEAD")
    exclude = root / ".git" / "info" / "exclude"
    exclude.parent.mkdir(exist_ok=True)
    current = exclude.read_text() if exclude.is_file() else ""
    if ".frigg/" not in current.splitlines():
        exclude.write_text(f"{current}\n.frigg/\n")
    return corpus["slug"]


def planned(corpus: dict) -> tuple[pathlib.Path, list[dict]]:
    """Load the plan under the corpus lock so another run's edits cannot affect the queries."""
    prepare_corpus(corpus)
    root = checkout(corpus)
    with golden.corpus_lock(root):
        golden.restore(root)
        return root, plan.cached(root, corpus, showcase(corpus), HOME / "plans")


def prepare(args) -> int:
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        for slug in pool.map(prepare_corpus, select(args)):
            print(f"ready  {slug}", flush=True)
    return 0


def scip_files(args) -> int:
    """Create the SCIP artifacts; recordings made with different artifacts are not comparable."""
    scip.install(HOME / "scip-tools")
    for corpus in select(args) if args.corpus else manifest():
        if corpus["slug"] in scip.INDEXERS:
            prepare_corpus(corpus)
            with golden.corpus_lock(checkout(corpus)):
                files = scip.generate(corpus["slug"], checkout(corpus), HOME)
            sizes = ", ".join(f"{file.stat().st_size / 1e6:.1f}" for file in files)
            print(f"scip  {corpus['slug']:<42} {len(files)} files, {sizes} MB", flush=True)
    return 0


def record_all(binary: pathlib.Path, corpora, out: pathlib.Path, jobs: int, phases,
               fallback: pathlib.Path | None = None) -> None:
    """Record corpora concurrently, leaving `.unfinished` markers for interrupted work."""
    binary = binary.expanduser().resolve(strict=True)

    def unfinished(corpus) -> pathlib.Path:
        return out / f"{directory(corpus['slug'])}.unfinished"

    def one(corpus):
        started = time.monotonic()
        root, queries = planned(corpus)
        wanted = [p for p in phases if corpus["tier"] != "large" or p in LARGE_PHASES]
        progress = out / f"{directory(corpus['slug'])}.progress" if corpus["tier"] == "large" else None
        recording = golden.record(
            binary, root, corpus["slug"], corpus["commit"], queries, HOME, wanted, fallback,
            progress,
        )
        golden.save(recording, out / f"{directory(corpus['slug'])}.json.gz")
        unfinished(corpus).unlink()
        if progress:
            progress.unlink()
        return corpus["slug"], recording, started

    # Mark every corpus before starting workers, including jobs that may never start.
    out.mkdir(parents=True, exist_ok=True)
    for corpus in corpora:
        unfinished(corpus).touch()
    # Start large corpora first to overlap them with shorter jobs.
    ordered = sorted(corpora, key=lambda c: -c["files"])
    with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
        futures = [pool.submit(one, corpus) for corpus in ordered]
        for future in concurrent.futures.as_completed(futures):
            if future.exception():
                pool.shutdown(wait=False, cancel_futures=True)
            slug, recording, started = future.result()
            note = "".join(
                f"  {len(recording[key])} {label}"
                for key, label in (("unstable", "UNSTABLE"), ("timeouts", "timed out"))
                if recording[key]
            )
            note += "  SCIP FILES REJECTED" if recording["rejected_scip"] else ""
            print(
                f"recorded  {slug:<42} {len(recording['answers']):>4} answers  "
                f"{time.monotonic() - started:6.1f}s{note}",
                flush=True,
            )


def record(args) -> int:
    record_all(args.binary, select(args), args.out, args.jobs, phases_of(args), args.fallback)
    return 0


def phases_of(args) -> tuple[str, ...]:
    phases = () if args.fresh_only else ALL_PHASES
    return (*phases, "semantic") if args.semantic else phases


def recordings(folder: pathlib.Path) -> tuple[dict[str, pathlib.Path], set[str]]:
    """Return recording paths and unfinished markers keyed by corpus directory name."""
    files = {p.name.removesuffix(".json.gz"): p for p in folder.glob("*.json.gz")}
    return files, {p.name.removesuffix(".unfinished") for p in folder.glob("*.unfinished")}


def compare_directories(old_dir: pathlib.Path, new_dir: pathlib.Path, show_drift: bool,
                        chosen: set[str] | None = None) -> int:
    """Compare selected corpora, defaulting to the union of both recording directories.

    Return 0 for a match, 1 for differences or missing recordings, and 2 for
    incompatible inputs or insufficient baseline evidence. Drift alone passes.
    """
    old_files, old_unfinished = recordings(old_dir)
    new_files, new_unfinished = recordings(new_dir)
    if not old_files:
        print(f"no recordings in {old_dir}", file=sys.stderr)
        return 2
    everything = {*old_files, *new_files, *old_unfinished, *new_unfinished}
    names = everything if chosen is None else chosen
    missing = set()
    for name in sorted(names):
        for folder, files, unfinished in (
            (old_dir, old_files, old_unfinished),
            (new_dir, new_files, new_unfinished),
        ):
            # An unfinished marker takes precedence over any stale recording.
            if name in unfinished or name not in files:
                state = "cut short" if name in unfinished else "missing"
                print(f"{name.replace('__', '/', 1)}\n  recording {state} in {folder}")
                missing.add(name)
    totals = collections.Counter()
    shorter: list[str] = []
    table = collections.defaultdict(collections.Counter)
    for name in sorted(names - missing):
        old, new = golden.load(old_files[name]), golden.load(new_files[name])
        slug = old["meta"]["slug"]
        for key in ("commit", "plan_sha256", "phases", "scip", "root"):
            if old["meta"][key] != new["meta"][key]:
                print(
                    f"{slug}: recordings are not comparable, {key} differs: "
                    f"{old['meta'][key]} and {new['meta'][key]}",
                    file=sys.stderr,
                )
                if key == "plan_sha256":
                    for folder, here, there in ((old_dir, old, new), (new_dir, new, old)):
                        for query in sorted({*there["answers"]} - {*here["answers"]}):
                            print(f"  {query} is missing in {folder}", file=sys.stderr)
                return 2
        totals["corpora"] += 1
        hits_old, questions = golden.showcase_hits(old)
        hits_new, _ = golden.showcase_hits(new)
        shorter += [f"{slug}  {line}" for line in golden.shortened(old, new)]
        totals["questions"] += questions
        totals["hits_old"] += hits_old
        totals["hits_new"] += hits_new
        for query in sorted({*old["answers"], *new["answers"]}):
            before, after = old["answers"].get(query), new["answers"].get(query)
            tool = (before or after)["tool"]
            table[tool]["queries"] += 1
            if before is None or after is None:
                found = [
                    {
                        "kind": "missing" if after is None else "added",
                        "where": "answer",
                        "detail": query,
                        "diagnostic": False,
                    }
                ]
            elif before["timed_out"] and after["timed_out"]:
                totals["both_timed_out"] += 1
                found = []
            elif before["timed_out"] and golden.timed_out(before["pages"]):
                print(f"{slug}  {query}\n  the old binary timed out and has no answer to compare")
                totals["unanswered"] += 1
                found = []
            elif after["timed_out"]:
                found = [
                    {
                        "kind": "missing",
                        "where": "answer",
                        "detail": "the new binary hit its search deadline, the old one answered; "
                        "a busy machine can cause this, so repeat it on an idle one",
                        "diagnostic": False,
                    }
                ]
            else:
                found = golden.diff(before["pages"], after["pages"])
                if query.startswith(golden.EDITED_SEMANTIC) and found:
                    found, ties = golden.split_ties(before["pages"], after["pages"], old["vectors"])
                    totals["ties"] += bool(ties)
                    for swap in ties:
                        print(f"{slug}  {query}\n    tie      {swap}")
            if query.startswith("semantic"):
                for entry in found:
                    entry["diagnostic"] |= entry.get("apart", 1) < golden.SEMANTIC_ROUNDING
            strict = [entry for entry in found if not entry["diagnostic"]]
            reason = accepted_reason(slug, query, strict)
            if reason:
                print(f"{slug}  {query}\n    accepted {strict[0]['detail']}  {reason}")
                totals["accepted"] += 1
                found = [entry for entry in found if entry["diagnostic"]]
                strict = []
            drift = [entry for entry in found if entry["diagnostic"]]
            table[tool]["differ"] += bool(strict)
            table[tool]["drift"] += bool(drift)
            for entry in strict:
                table[tool][entry["kind"]] += 1
            shown = found if show_drift else strict
            if shown:
                print(f"{slug}  {query}\n  args {json.dumps((before or after)['args'])}")
                if strict:
                    print(f"  digest {digest(strict)}")
                for entry in shown:
                    label = "drift" if entry["diagnostic"] else entry["kind"]
                    print(f"    {label:<8} {entry['where']}  {entry['detail']}")
            totals["failed"] += bool(strict)
        # Only newly unstable answers fail the repeatability check.
        for query in sorted({*new["unstable"]} - {*old["unstable"]}):
            print(f"{slug}  {query}\n  the candidate contradicts its own first answer")
            for entry in new["unstable"][query]:
                print(f"    {entry['kind']:<8} {entry['where']}  {entry['detail']}")
            totals["failed"] += 1
        totals["unstable_old"] += len(old["unstable"])
        if old["rejected_scip"]:
            print(f"{slug}\n  the old binary rejected its SCIP files, so precise answers prove nothing")
            totals["unanswered"] += 1

    print(f"\n{'tool':<22}{'answers':>8}{'differ':>8}{'missing':>9}{'added':>7}{'moved':>7}"
          f"{'changed':>9}{'drift':>7}")
    for tool, row in sorted(table.items()):
        print(
            f"{tool:<22}{row['queries']:>8}{row['differ']:>8}{row['missing']:>9}{row['added']:>7}"
            f"{row['moved']:>7}{row['changed']:>9}{row['drift']:>7}"
        )
    print(
        f"\n{totals['corpora']} corpora, {sum(r['queries'] for r in table.values())} answers, "
        f"{totals['failed']} differ. Showcase questions with an expected path: "
        f"{totals['hits_old']}/{totals['questions']} before, "
        f"{totals['hits_new']}/{totals['questions']} after."
    )
    if shorter:
        print("Hybrid answers with fewer files, although the old answer had filled its limit:")
        print(*(f"    {line}" for line in shorter), sep="\n")
    if totals["unstable_old"]:
        print(f"The old recording contradicts itself on {totals['unstable_old']} repeated answers.")
    if totals["accepted"]:
        print(f"Accepted: {totals['accepted']} answers changed exactly as accepted.json lists.")
    if totals["ties"]:
        print(f"Accepted: {totals['ties']} answers swap chunks that tie exactly at the cut-off.")
    if totals["both_timed_out"]:
        print(f"Both binaries time out on {totals['both_timed_out']} questions.")
    if everything - names:
        print(f"Repositories left out by --corpus: {len(everything - names)}.")
    if missing:
        print(f"Repositories that a recording lacks, listed at the top: {len(missing)}. "
              "Use --corpus to compare only some on purpose.")
    if totals["failed"] or missing:
        print("FAIL")
        return 1
    if totals["unanswered"]:
        print(f"INCOMPLETE: {totals['unanswered']} of the old answers above prove nothing. "
              "Record the old binary with --fallback to answer questions that time out.")
        return 2
    print("PASS")
    return 0


def accepted_reason(slug: str, query: str, strict: list[dict]) -> str | None:
    """Require an exact match to the accepted difference list or its digest for this answer."""
    for entry in json.loads((HERE / "accepted.json").read_text()):
        if (entry["corpus"], entry["answer"]) == (slug, query):
            if entry["differences"] in (listed(strict), digest(strict)):
                return entry["reason"]
    return None


def listed(strict: list[dict]) -> list[dict]:
    return [{key: found[key] for key in ("kind", "where", "detail")} for found in strict]


def digest(strict: list[dict]) -> str:
    return hashlib.sha256(json.dumps(listed(strict)).encode()).hexdigest()[:16]


def compare(args) -> int:
    chosen = {directory(corpus["slug"]) for corpus in select(args)} if args.corpus else None
    return compare_directories(args.old, args.new, args.drift, chosen)


def check(args) -> int:
    corpora = select(args)
    out = args.out or HOME / "recordings"
    stamp = time.strftime("%Y%m%d-%H%M%S")
    old, new = out / f"{stamp}-base", out / f"{stamp}-candidate"
    record_all(args.base, corpora, old, args.jobs, phases_of(args))
    record_all(args.candidate, corpora, new, args.jobs, phases_of(args))
    return compare_directories(old, new, args.drift)


def ask_at_once(args) -> int:
    """Stress a shared server during edits, with and without available SCIP artifacts."""
    binary = args.binary.expanduser().resolve(strict=True)
    with_scip = [c for c in manifest() if c["slug"] in scip.INDEXERS and c["tier"] != "large"]
    failed = False
    for corpus in select(args) if args.corpus else with_scip:
        slug = corpus["slug"]
        root, queries = planned(corpus)
        artifacts = sorted((HOME / "scip" / directory(slug)).glob("*.scip"))
        if slug in scip.INDEXERS and not artifacts:
            raise SystemExit(f"{slug} has no SCIP files here; run `proving.py scip` once")
        for files in ([], artifacts) if artifacts else ([],):
            started = time.monotonic()
            found = stress.run(
                binary, root, queries, HOME, files, args.rounds, args.repeats, args.limit
            )
            failed |= bool(found["problems"])
            lines = [
                f"{'FAIL' if found['problems'] else 'pass'}  {slug}  "
                f"{'with' if files else 'without'} SCIP files  {len(found['seconds'])} answers, "
                f"slowest {max(found['seconds'], default=0):.1f} s  "
                f"({time.monotonic() - started:.0f} s)"
            ]
            for number, problem, differences in found["problems"]:
                suffix = " differs from the answer to a single session" if differences else ""
                lines.append(f"    round {number + 1}: {problem}{suffix}")
                lines += [
                    f"      {entry['kind']:<8} {entry['where']}  {entry['detail']}"
                    for entry in differences[:5]
                ]
            print(*lines, sep="\n", flush=True)
    print("FAIL" if failed else "PASS")
    return 1 if failed else 0


def ask_places(args) -> int:
    """Check navigation consistency in prepared clones with and without available SCIP artifacts."""
    binary = args.binary.expanduser().resolve(strict=True)
    failed = False
    for corpus in select(args):
        root = checkout(corpus)
        artifacts = sorted((HOME / "scip" / directory(corpus["slug"])).glob("*.scip"))
        for files in ([], artifacts) if artifacts else ([],):
            for language, found in places.run(binary, root, HOME, files, args.count).items():
                failed |= bool(found["faults"])
                asked = f"{found['places']} places, {found['precise']} precise"
                if found["uncovered"]:
                    asked += f", {found['uncovered']} not in the SCIP files"
                if found["names"]:
                    asked += f", {found['names']} names"
                print(
                    f"{'FAIL' if found['faults'] else 'pass'}  {corpus['slug']}  {language}  "
                    f"{'with' if files else 'without'} SCIP files  {asked}",
                    flush=True,
                )
                for rule, broken in found["faults"].items():
                    print(f"  {len(broken)}  {places.RULES[rule]}")
                    for question, said in broken[: args.show]:
                        print(f"    {question}", *said, sep="\n      ", flush=True)
    print("FAIL" if failed else "PASS")
    return 1 if failed else 0


def benchmark(args) -> int:
    """Resume per-corpus timings only when the saved digest matches the requested binary."""
    binary = args.binary.expanduser().resolve(strict=True)
    busy = os.getloadavg()[0]
    if busy > 1.5:
        print(f"warning: load average is {busy:.1f}; timings need an idle machine", file=sys.stderr)
    document = {"machine": bench.machine(), "corpora": {}}
    if args.out.is_file():
        document = json.loads(args.out.read_text())
    digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    if document.setdefault("binary_sha256", digest) != digest:
        raise SystemExit(f"{args.out} holds timings of another binary")
    for corpus in sorted(select(args), key=lambda c: c["files"]):
        if corpus["slug"] in document["corpora"]:
            continue
        started = time.monotonic()
        root, queries = planned(corpus)
        document["corpora"][corpus["slug"]] = bench.measure(
            binary, root, queries, HOME, args.budget, corpus["tier"] == "large"
        )
        bench.write(document, args.out)
        print(f"timed  {corpus['slug']:<42} {time.monotonic() - started:6.1f}s", flush=True)
    return 0


def bench_report(args) -> int:
    documents = [json.loads(path.read_text()) for path in args.files]
    print(bench.report(documents[0]) if len(documents) == 1 else bench.compare(*documents), end="")
    return 0


def gate(args) -> int:
    """Collect merge-check logs and verdicts. Golden comparisons require a release build."""
    repository = HERE.parent.parent
    out = (args.out or HOME / "gates" / time.strftime("%Y%m%d-%H%M%S")).resolve()
    out.mkdir(parents=True, exist_ok=True)
    cargo = ["cargo", "+stable"]
    steps = [
        ("fmt", [*cargo, "fmt", "--all", "--", "--check"], 120),
        ("clippy", [*cargo, "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"], 1800),
        ("tests", [*cargo, "test", "--workspace", "--all-targets", "--no-fail-fast"], 3600),
        ("tests on 1.92", ["cargo", "+1.92", "test", "--workspace", "--all-targets",
                           "--no-fail-fast"], 3600),
        ("futura", [*cargo, "test", "-p", "frigg", "--features", "futura-bench", "--test",
                    "futura_bench", "--release", "--", "--nocapture"], 1800),
        ("release build", [*cargo, "build", "--release", "-p", "frigg"], 1800),
        ("stress", [sys.executable, str(HERE / "proving.py"), "stress", "--binary",
                    str(repository / "target/release/frigg")], 3600),
        ("places", [sys.executable, str(HERE / "proving.py"), "places", "--binary",
                    str(repository / "target/release/frigg")], 1800),
    ]
    # CLI tests need the binary path at runtime; Cargo 1.92 sets it only at compile time.
    env = {**os.environ, "CARGO_BIN_EXE_frigg": str(repository / "target/debug/frigg")}
    results = []
    for name, command, limit in steps:
        log = out / f"{name.replace(' ', '-')}.log"
        with open(log, "w") as handle:
            # Kill the whole process group on timeout, including Cargo's test binaries.
            process = subprocess.Popen(
                command, cwd=repository, env=env, stdout=handle, stderr=subprocess.STDOUT,
                start_new_session=True,
            )
            try:
                verdict = "pass" if process.wait(limit) == 0 else "FAIL"
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait()
                verdict = f"FAIL (no exit within {limit}s)"
        results.append((name, verdict, log))
        print(f"{name:<20} {verdict:<5} {log}", flush=True)
    built = dict(result[:2] for result in results)["release build"] == "pass"
    for base in args.base:
        name, log = f"golden {base.name}", out / f"golden-{base.name}.log"
        verdict = "FAIL (no binary)"
        if built:
            corpora, phases = recorded_corpora(base)
            answers = out / base.name
            record_all(repository / "target/release/frigg", corpora, answers, args.jobs, phases)
            with open(log, "w") as handle, contextlib.redirect_stdout(handle):
                code = compare_directories(base, answers, False)
            verdict = "pass" if code == 0 else "FAIL"
        results.append((name, verdict, log))
        print(f"{name:<20} {verdict:<5} {log}", flush=True)
    passed = all(verdict == "pass" for _, verdict, _ in results)
    print("PASS" if passed else "FAIL")
    return 0 if passed else 1


def recorded_corpora(directory_path: pathlib.Path) -> tuple[list[dict], set[str]]:
    """Derive the gate's corpus selection and union of phases from the base recordings."""
    files = {path.name.removesuffix(".json.gz"): path for path in directory_path.glob("*.json.gz")}
    if not files:
        raise SystemExit(f"no recordings in {directory_path}")
    phases = {phase for path in files.values() for phase in golden.load(path)["meta"]["phases"]}
    return [corpus for corpus in manifest() if directory(corpus["slug"]) in files], phases


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)

    def command(name, handler, summary, *, corpora=True, recording=False):
        sub = commands.add_parser(name, help=summary, description=summary)
        sub.set_defaults(handler=handler)
        if corpora:
            sub.add_argument("--tier", choices=("quick", "large", "full"), default="quick")
            sub.add_argument("--corpus", action="append", help="owner/name or name, repeatable")
        if recording:
            sub.add_argument("--jobs", type=int, default=3, help="corpora recorded at once")
            sub.add_argument("--fresh-only", action="store_true",
                             help="run only the fresh phase")
            sub.add_argument("--semantic", action="store_true",
                             help="also run hybrid search with the local embedding model")
        return sub

    command("prepare", prepare, "clone the pinned corpora")
    command("scip", scip_files, "create the SCIP files for the precise phase")
    sub = command("record", record, "record one binary's answers", recording=True)
    sub.add_argument("--binary", type=pathlib.Path, required=True)
    sub.add_argument("--out", type=pathlib.Path, required=True)
    sub.add_argument("--fallback", type=pathlib.Path,
                     help="same commit with a longer search deadline, for questions that time out")
    sub = command("compare", compare, "diff two recordings", corpora=False)
    sub.add_argument("old", type=pathlib.Path)
    sub.add_argument("new", type=pathlib.Path)
    sub.add_argument("--corpus", action="append",
                     help="compare only this one and leave out the others; owner/name or name, "
                     "repeatable")
    sub.add_argument("--drift", action="store_true", help="also print work-counter drift")
    sub = command("check", check, "record two binaries and diff them", recording=True)
    sub.add_argument("--base", type=pathlib.Path, required=True)
    sub.add_argument("--candidate", type=pathlib.Path, required=True)
    sub.add_argument("--out", type=pathlib.Path)
    sub.add_argument("--drift", action="store_true", help="also print work-counter drift")
    sub = command("stress", ask_at_once, "ask from many sessions at once while files change",
                  corpora=False)
    sub.add_argument("--binary", type=pathlib.Path, required=True)
    sub.add_argument("--corpus", action="append", help="owner/name or name, repeatable")
    sub.add_argument("--rounds", type=int, default=6, help="sets of changed files")
    sub.add_argument("--repeats", type=int, default=20,
                     help="times all sessions ask at once per set, each with new content")
    sub.add_argument("--limit", type=float, default=20,
                     help="seconds to wait for one answer; Frigg gives up on a search after 30")
    sub = command("places", ask_places, "check that the navigation tools agree with each other")
    sub.add_argument("--binary", type=pathlib.Path, required=True)
    sub.add_argument("--count", type=int, default=200, help="places asked per language")
    sub.add_argument("--show", type=int, default=5, help="examples printed per broken rule")
    sub = command("bench", benchmark, "time one binary; run nothing else meanwhile")
    sub.add_argument("--binary", type=pathlib.Path, required=True)
    sub.add_argument("--out", type=pathlib.Path, required=True, help="JSON file, resumed if present")
    sub.add_argument("--budget", type=float, default=30, help="seconds per measurement")
    sub = command("bench-report", bench_report, "show one timing file or compare two",
                  corpora=False)
    sub.add_argument("files", type=pathlib.Path, nargs="+")
    sub = command("gate", gate, "run every merge check on this working tree", corpora=False)
    sub.add_argument("--base", type=pathlib.Path, required=True, nargs="+",
                     help="recordings of the base; the same corpora and phases are run")
    sub.add_argument("--out", type=pathlib.Path)
    sub.add_argument("--jobs", type=int, default=3)
    args = parser.parse_args()
    return args.handler(args)


if __name__ == "__main__":
    sys.exit(main())
