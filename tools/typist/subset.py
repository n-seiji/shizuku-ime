#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""A smaller, stratified input for quick runs: N sentences of an input that keep its source mix.

    uv run --script tools/typist/subset.py INPUT.tsv INPUT.meta.tsv --size 250 --out OUT.tsv

Each source gets its share of N (largest remainder, so the sizes add up to N); within a source
the documents are taken in the order of a hash of the document id and every sentence of a taken
document goes in (the last document is cut to fit), so the choice is deterministic and the
subset is document-wise, not random sentences. Writes OUT.tsv and OUT.meta.tsv (ids renumbered
<line>.1 as run.py names them).
"""

from __future__ import annotations

import argparse
import sys
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # tools/

from imeeval import runstore

from typist.corpus import stable_int


def quotas(counts: dict[str, int], size: int) -> dict[str, int]:
    """Shares of `size` by largest remainder, never more than a source has."""
    total = sum(counts.values())
    exact = {s: size * c / total for s, c in counts.items()}
    got = {s: min(int(v), counts[s]) for s, v in exact.items()}
    by_remainder = sorted(exact, key=lambda s: (-(exact[s] - int(exact[s])), s))
    for s in by_remainder:
        if sum(got.values()) >= min(size, total):
            break
        if got[s] < counts[s]:
            got[s] += 1
    return got


def subset(
    lines: list[str], meta: list[dict[str, str]], size: int
) -> tuple[list[str], list[tuple[str, str, str, str]]]:
    by_source: dict[str, list[int]] = defaultdict(list)
    for i, m in enumerate(meta):
        by_source[m["source"]].append(i)
    quota = quotas({s: len(v) for s, v in by_source.items()}, size)
    chosen: list[int] = []
    for source, indexes in sorted(by_source.items()):
        ordered = sorted(indexes, key=lambda i: (stable_int("subset", meta[i]["doc"]), i))
        chosen.extend(ordered[: quota[source]])
    chosen.sort()
    out_meta = [(f"{n}.1", meta[i]["sid"], meta[i]["source"], meta[i]["doc"]) for n, i in enumerate(chosen, 1)]
    return [lines[i] for i in chosen], out_meta


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("input")
    ap.add_argument("meta")
    ap.add_argument("--size", type=int, default=250)
    ap.add_argument("--out", required=True)
    args = ap.parse_args(argv)
    lines = [
        ln for ln in Path(args.input).read_text(encoding="utf-8").splitlines() if ln.strip() and not ln.startswith("#")
    ]
    meta = runstore.read_table(Path(args.meta))
    if len(lines) != len(meta):
        print(f"subset: {len(lines)} input lines but {len(meta)} meta rows", file=sys.stderr)
        return 2
    rows, out_meta = subset(lines, meta, args.size)
    out = Path(args.out)
    runstore.write_atomically(out, "".join(r + "\n" for r in rows))
    runstore.write_table(out.with_suffix(".meta.tsv"), ("id", "sid", "source", "doc"), out_meta)
    print(f"{len(rows)} sentences -> {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
