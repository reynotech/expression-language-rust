#!/usr/bin/env python3
"""Builds the seed corpus of the cargo-fuzz targets (fuzz/corpus/<target>/seed-*, not committed).

Seeds are expressions harvested from

* tests/fixtures/syntax.expected.json  (the ~670 syntax cases checked against real Symfony; the operator
  corpora of the other fixtures are machine-generated and add nothing a mutator cannot make),
* every Rust string literal in tests/*.rs that can be an expression (the ports of the Symfony PHP tests and
  of the TypeScript tests, plus our own).

The same set seeds `lexer`, `parser`, `evaluate`, `compile` and `roundtrip`; the `serialized` target also
takes JSON trees, which `fuzz/examples/make_serialized_seeds.rs` writes (use --serialized).

    python3 tools/make-fuzz-corpus.py                # (re)writes the seed-* files
    python3 tools/make-fuzz-corpus.py --serialized   # also writes serialized trees (runs cargo)
    python3 tools/make-fuzz-corpus.py --stats        # only counts

Seeds are named after a hash of their content and chosen deterministically, so rerunning is idempotent.
The whole corpus is git-ignored; minimise what libFuzzer adds with `cargo fuzz cmin`.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGETS = ["lexer", "parser", "evaluate", "compile", "roundtrip", "serialized"]
MAX_LEN = 400

# a Rust string literal: "..." with escapes, or r"..." / r#"..."# raw
STRING = re.compile(r'r(#*)"(.*?)"\1|"((?:[^"\\\n]|\\.)*)"', re.S)
ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'"}


def unescape(raw: str) -> str | None:
    out, i = [], 0
    while i < len(raw):
        c = raw[i]
        if c != "\\":
            out.append(c)
            i += 1
            continue
        i += 1
        if i >= len(raw):
            return None
        e = raw[i]
        if e in ESCAPES:
            out.append(ESCAPES[e])
            i += 1
        elif e == "x" and re.fullmatch(r"[0-9a-fA-F]{2}", raw[i + 1 : i + 3]):
            out.append(chr(int(raw[i + 1 : i + 3], 16)))
            i += 3
        elif e == "u" and raw[i + 1 : i + 2] == "{":
            end = raw.find("}", i)
            if end < 0:
                return None
            out.append(chr(int(raw[i + 2 : end].replace("_", ""), 16)))
            i = end + 1
        elif e == "\n":  # line continuation
            i += 1
            while i < len(raw) and raw[i] in " \t\n":
                i += 1
        else:
            return None
    return "".join(out)


def plausible(s: str) -> bool:
    """Keeps strings that can be an expression (or an interesting piece of one)."""
    if not s or len(s) > MAX_LEN or "\n" in s:
        return False
    if not re.search(r"[A-Za-z0-9\[\]{}()'\"]", s):
        return False
    # prose from assertion messages: long, with sentence punctuation and no operator or bracket
    if len(s) > 60 and not re.search(r"[()\[\]{}+\-*/%<>=~?:]", s):
        return False
    return True


def from_fixtures():
    for path in [ROOT / "tests" / "fixtures" / "syntax.expected.json"]:
        data = json.loads(path.read_text(encoding="utf-8"))

        def walk(node):
            if isinstance(node, dict):
                for key in ("expr", "expression"):
                    if isinstance(node.get(key), str):
                        yield node[key]
                for value in node.values():
                    yield from walk(value)
            elif isinstance(node, list):
                for value in node:
                    yield from walk(value)

        yield from walk(data)


def from_tests():
    for path in sorted((ROOT / "tests").glob("*.rs")):
        if path.name in ("property.rs", "regressions.rs"):
            continue
        text = path.read_text(encoding="utf-8")
        for m in STRING.finditer(text):
            if m.group(2) is not None:
                yield m.group(2)
            else:
                s = unescape(m.group(3))
                if s is not None:
                    yield s


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--stats", action="store_true", help="count the seeds, write nothing")
    ap.add_argument("--max", type=int, default=1000, help="most seeds per target (default: 1000)")
    ap.add_argument("--serialized", action="store_true", help="also write serialized trees (needs cargo)")
    args = ap.parse_args()

    seeds = {}
    # fixtures first (they are real expressions), then the test literals, shortest first: short seeds
    # mutate better and a handful of long ones is enough
    # ties are broken by the text itself: the same sources always give the same seeds
    def shortest_first(s):
        return (len(s), s)

    for source in (sorted(set(from_fixtures()), key=shortest_first), sorted(set(from_tests()), key=shortest_first)):
        for s in source:
            if plausible(s) and len(seeds) < args.max:
                seeds[hashlib.sha1(s.encode("utf-8", "surrogatepass")).hexdigest()[:16]] = s
    print(f"{len(seeds)} distinct seeds")
    if args.stats:
        return 0

    for target in TARGETS:
        directory = ROOT / "fuzz" / "corpus" / target
        directory.mkdir(parents=True, exist_ok=True)
        for old in directory.glob("seed-*"):
            if not old.name.startswith("seed-json-"):
                old.unlink()
        for name, s in seeds.items():
            (directory / f"seed-{name}").write_bytes(s.encode("utf-8", "surrogatepass"))

    if args.serialized:
        directory = ROOT / "fuzz" / "corpus" / "serialized"
        subprocess.run(
            ["cargo", "run", "--quiet", "--manifest-path", str(ROOT / "fuzz" / "Cargo.toml"),
             "--example", "make_serialized_seeds", "--", str(directory)],
            check=True,
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
