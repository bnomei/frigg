"""Generate the SCIP files for the `precise` phase with pinned indexers.

Frigg takes hybrid-search relations only from artifacts up to 8 MiB in total, and up to 0.11.0 only
from artifacts up to 2 MiB each, while navigation reads larger ones. The indexers write one big
file, so most corpora are split into parts that every version accepts for both. frp keeps its 13 MB
original, to cover an artifact that only navigation reads.
"""

import collections
import json
import os
import pathlib
import posixpath
import shutil
import subprocess

PART_BYTES = 1_900_000
RUST_ANALYZER = "2026-12-21"
# Later releases write only typed ranges, which Frigg up to 0.11.0 rejects, so there would be no
# base answers to compare with.
SCIP_GO = "v0.2.7"
GO = "go1.27.5"
NODE_PACKAGES = ("@sourcegraph/scip-typescript@0.6.2", "@sourcegraph/scip-python@0.6.8")

# corpus -> (command, where document paths are relative to, split into parts)
INDEXERS = {
    "sharkdp/bat": (["rust-analyzer", "scip", ".", "--output", "{out}"], "", True),
    "fatedier/frp": (["scip-go", "--output", "{out}"], "", False),
    "wagoodman/dive": (["scip-go", "--output", "{out}"], "", True),
    "tailwindlabs/tailwindcss": (
        ["scip-typescript", "index", "--cwd", ".", "--infer-tsconfig", "--output", "{out}",
         "packages/tailwindcss", "packages/@tailwindcss-upgrade"],
        "",
        True,
    ),
    "django/django": (
        ["scip-python", "index", ".", "--project-name", "django", "--environment", "{empty}",
         "--target-only=django/forms", "--output", "{out}"],
        "django/forms",
        True,
    ),
}


def install(tools: pathlib.Path) -> None:
    """Download the indexers. Linux x86-64 only, like the orbs."""
    versions = tools / "versions.json"
    wanted = json.dumps([RUST_ANALYZER, SCIP_GO, GO, *NODE_PACKAGES])
    if not versions.is_file() or versions.read_text() != wanted:
        shutil.rmtree(tools, ignore_errors=True)
        tools.mkdir(parents=True)

    def sh(script: str) -> None:
        subprocess.run(["bash", "-euo", "pipefail", "-c", script], cwd=tools, check=True)

    if not (tools / "rust-analyzer").exists():
        sh("curl -fsSL https://github.com/rust-lang/rust-analyzer/releases/download/"
           f"{RUST_ANALYZER}/rust-analyzer-x86_64-unknown-linux-gnu.gz | gunzip > rust-analyzer"
           " && chmod +x rust-analyzer")
    if not (tools / "scip-go").exists():
        sh("curl -fsSL https://github.com/sourcegraph/scip-go/releases/download/"
           f"{SCIP_GO}/scip-go-linux-amd64.tar.gz | tar xz")
    if not (tools / "go/bin/go").exists():
        sh(f"curl -fsSL https://go.dev/dl/{GO}.linux-amd64.tar.gz | tar xz")
    if not (tools / "node_modules/.bin/scip-python").exists():
        sh(f"npm install --silent --no-fund --no-audit --prefix . {' '.join(NODE_PACKAGES)}")
    versions.write_text(wanted)


def generate(slug: str, root: pathlib.Path, home: pathlib.Path) -> list[pathlib.Path]:
    command, base, split_up = INDEXERS[slug]
    tools, work, out = home / "scip-tools", home / "scip-work", home / "scip" / root.name
    # Indexers leave build output behind, so they run in a copy and the pinned clone stays clean.
    copy = work / root.name
    shutil.rmtree(copy, ignore_errors=True)
    shutil.copytree(root, copy, symlinks=True, ignore=shutil.ignore_patterns(".frigg"))
    empty = work / "empty.json"
    empty.write_text("[]")
    raw = work / f"{root.name}.scip"
    path = [tools, tools / "go/bin", tools / "node_modules/.bin", os.environ["PATH"]]
    # The indexers print hundreds of lines even when they succeed.
    with open(work / f"{root.name}.log", "w") as log:
        subprocess.run(
            [part.format(out=raw, empty=empty) for part in command],
            cwd=copy,
            check=True,
            stdout=log,
            stderr=log,
            env={**os.environ, "PATH": ":".join(map(str, path)), "GOPATH": str(work / "gopath")},
        )
    shutil.rmtree(copy, ignore_errors=True)
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True)
    data = raw.read_bytes()
    parts = split(data, base, PART_BYTES if split_up else len(data))
    for number, part in enumerate(parts):
        (out / f"part-{number:02}.scip").write_bytes(part)
    return sorted(out.iterdir())


def split(data: bytes, base: str, limit: int) -> list[bytes]:
    """Cut an index into several, each with the metadata and whole documents.

    scip-go 0.2.7 also describes generated files in Go's build cache. Frigg rejects a whole index for
    one document outside the repository, so those are left out, as later scip-go releases do.
    """
    metadata, documents, external = b"", [], b""
    for number, value, raw in _fields(data):
        if number == 1:
            metadata = raw
        elif number == 2:
            path = next(field.decode() for key, field, _ in _fields(value) if key == 1)
            if not posixpath.normpath(posixpath.join(base, path)).startswith("../"):
                documents.append(_rebase(value, base) if base else raw)
        else:
            external += raw
    parts, current = [], metadata + external
    for document in documents:
        if len(current) + len(document) > limit and current != metadata:
            parts.append(current)
            current = metadata
        current += document
    return [*parts, current]


def names(files: list[pathlib.Path]) -> dict[str, dict[int, list[tuple[int, int]]]]:
    """Return per file and line, counted from 0, the columns where each name starts and ends.

    A range over several lines is no name: rust-analyzer writes one over each whole file.
    """
    found = {}
    for file in files:
        for number, document, _ in _fields(file.read_bytes()):
            if number != 2:
                continue
            fields = [(key, value) for key, value, _ in _fields(document)]
            path = next(value.decode() for key, value in fields if key == 1)
            lines = found.setdefault(path, collections.defaultdict(list))
            for occurrence in (value for key, value in fields if key == 2):
                packed = next(value for key, value, _ in _fields(occurrence) if key == 1)
                line, start, *end = _integers(packed)
                if len(end) == 1 or end[0] == line:
                    lines[line].append((start, end[-1]))
    return found


def _integers(packed: bytes) -> list[int]:
    out, at = [], 0
    while at < len(packed):
        value, at = _read_varint(packed, at)
        out.append(value)
    return out


def _rebase(document: bytes, base: str) -> bytes:
    """Make a document's path relative to the repository root."""
    body = b""
    for number, value, raw in _fields(document):
        if number == 1:
            path = posixpath.normpath(posixpath.join(base, value.decode())).encode()
            raw = b"\x0a" + _varint(len(path)) + path
        body += raw
    return b"\x12" + _varint(len(body)) + body


def _varint(value: int) -> bytes:
    out = bytearray()
    while value > 127:
        out.append(value & 127 | 128)
        value >>= 7
    return bytes([*out, value])


def _read_varint(data: bytes, at: int) -> tuple[int, int]:
    value = shift = 0
    while True:
        byte = data[at]
        at += 1
        value |= (byte & 127) << shift
        shift += 7
        if byte < 128:
            return value, at


def _fields(data: bytes):
    """Yield (field number, value, raw bytes) for one protobuf message."""
    at = 0
    while at < len(data):
        start = at
        key, at = _read_varint(data, at)
        if key & 7 == 0:
            value, at = _read_varint(data, at)
        elif key & 7 == 2:
            size, at = _read_varint(data, at)
            value = data[at : at + size]
            at += size
        else:
            raise ValueError(f"unexpected wire type {key & 7}")
        yield key >> 3, value, data[start:at]
