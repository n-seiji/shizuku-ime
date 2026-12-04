#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Compares two typist runs over the same input and seed: a baseline and a candidate.

    uv run --script tools/typist/compare.py BASE_RUN CAND_RUN [--meta dev.meta.tsv]
                                            [--resamples 5000] [--json] [--text]

BASE_RUN and CAND_RUN are run directories (…/runs/<commit>-<NNN>). Both must have been made from
the same input file with the same seed; the sentence ids must match. `--meta` is the sidecar
verify.py writes (id, sid, source, doc): it gives each sentence its source and its document;
without it the source is the sentence's scene and every sentence is its own document.

Prints the score (extra keys / minimal keys, lower is better) before and after in total and per
source, how many sentences got better, worse or stayed the same (by extra keys), the sum of the
extra-key deltas, a paired bootstrap 95% confidence interval of the score difference (candidate
minus baseline: negative is an improvement; documents are resampled, not sentences, with a fixed
RNG seed), and the ids of the sentences that got worse and better. It also prints the macro score (the mean
of the per-source scores, so a big source does not decide it) and the extra keys on notation
(the IME's first output was the right word written differently) and on everything else. The text of those sentences is
printed only with --text, and only when the runs were made with --text.
"""

from __future__ import annotations

import argparse
import json
import logging
import random
import sys
from collections import defaultdict
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # tools/

from imeeval import runstore

log = logging.getLogger("typist.compare")
BOOTSTRAP_SEED = 0
CONFIDENCE = 0.95


class CompareError(ValueError):
    """The two runs cannot be paired (the message says why)."""


@dataclass(frozen=True)
class Rec:
    ident: str
    source: str
    doc: str
    status: str
    minimal: int
    extra: int
    want: str
    notation: int | None = None  # extra keys on a right word written differently


@dataclass(frozen=True)
class Pair:
    base: Rec
    cand: Rec

    @property
    def delta(self) -> int:
        return self.cand.extra - self.base.extra


@dataclass(frozen=True)
class Interval:
    low: float
    high: float


def load_meta(path: Path) -> dict[str, tuple[str, str]]:
    return {r["id"]: (r["source"], r["doc"]) for r in runstore.read_table(path)}


def load_run(run_dir: Path, meta: Mapping[str, tuple[str, str]] | None) -> dict[str, Rec]:
    recs: dict[str, Rec] = {}
    for r in runstore.read_table(run_dir / "sentences.tsv"):
        ident = r["id"]
        source, doc = meta[ident] if meta and ident in meta else (r["scene"], ident)
        recs[ident] = Rec(
            ident,
            source,
            doc,
            r["status"],
            int(r["minimal"]),
            int(r["extra"]),
            r["want"],
            int(r["notation_extra"]) if r.get("notation_extra") else None,
        )
    return recs


def check_comparable(base_dir: Path, cand_dir: Path) -> None:
    a = runstore.read_summary(base_dir / "summary.tsv")
    b = runstore.read_summary(cand_dir / "summary.tsv")
    for key in ("input", "seed"):
        if a.get(key) != b.get(key):
            raise CompareError(
                f"the runs differ in {key}: {a.get(key)!r} against {b.get(key)!r}"
            )


def pair_up(base: Mapping[str, Rec], cand: Mapping[str, Rec]) -> list[Pair]:
    if base.keys() != cand.keys():
        only = len(base.keys() ^ cand.keys())
        raise CompareError(f"the runs do not have the same sentences ({only} differ)")
    pairs = []
    for ident, b in base.items():
        c = cand[ident]
        if b.minimal != c.minimal:
            raise CompareError(f"sentence {ident} has different minimal keys in the two runs")
        pairs.append(Pair(b, c))
    return pairs


def ratio(extra: int, minimal: int) -> float:
    return extra / minimal if minimal else 0.0


def bootstrap(
    pairs: Sequence[Pair], resamples: int, seed: int = BOOTSTRAP_SEED
) -> Interval:
    """95% interval of (candidate score - baseline score), resampling whole documents."""
    docs: dict[str, list[int]] = defaultdict(lambda: [0, 0])
    for p in pairs:
        docs[p.base.doc][0] += p.delta
        docs[p.base.doc][1] += p.base.minimal
    rows = [tuple(v) for _, v in sorted(docs.items())]
    if not rows:
        return Interval(0.0, 0.0)
    rng = random.Random(seed)
    diffs = []
    for _ in range(resamples):
        chosen = rng.choices(rows, k=len(rows))
        diffs.append(ratio(sum(d for d, _ in chosen), sum(m for _, m in chosen)))
    diffs.sort()
    tail = (1 - CONFIDENCE) / 2
    return Interval(
        diffs[int(tail * (resamples - 1))], diffs[int((1 - tail) * (resamples - 1))]
    )


def summarize(pairs: Sequence[Pair], resamples: int) -> dict[str, object]:
    def block(items: Sequence[Pair]) -> dict[str, object]:
        minimal = sum(p.base.minimal for p in items)
        before = sum(p.base.extra for p in items)
        after = sum(p.cand.extra for p in items)
        return {
            "sentences": len(items),
            "minimal_keys": minimal,
            "extra_before": before,
            "extra_after": after,
            "score_before": round(ratio(before, minimal), 4),
            "score_after": round(ratio(after, minimal), 4),
        }

    by_source: dict[str, list[Pair]] = defaultdict(list)
    for p in pairs:
        by_source[p.base.source].append(p)
    per = {s: block(v) for s, v in sorted(by_source.items())}
    ci = bootstrap(pairs, resamples)
    macro = {
        side: round(
            sum(float(b[f"score_{side}"]) for b in per.values()) / max(len(per), 1), 4  # type: ignore[arg-type]
        )
        for side in ("before", "after")
    }
    worse = [p for p in pairs if p.delta > 0]
    better = [p for p in pairs if p.delta < 0]
    total = block(pairs)
    return {
        "total": total,
        "per_source": per,
        "macro_score": macro,
        "kinds": _kinds(pairs),
        "better": len(better),
        "worse": len(worse),
        "same": len(pairs) - len(better) - len(worse),
        "extra_delta_sum": sum(p.delta for p in pairs),
        "status_before": _statuses(p.base for p in pairs),
        "status_after": _statuses(p.cand for p in pairs),
        "score_difference": round(
            float(total["score_after"]) - float(total["score_before"]), 4  # type: ignore[arg-type]
        ),
        "ci95": [round(ci.low, 4), round(ci.high, 4)],
        "resamples": resamples,
        "documents": len({p.base.doc for p in pairs}),
        "worse_ids": [p.base.ident for p in worse],
        "better_ids": [p.base.ident for p in better],
    }


def _kinds(pairs: Sequence[Pair]) -> dict[str, object] | None:
    """Extra keys on notation (the right word written differently) and on the rest, before and
    after; None when either run lacks the column."""
    if any(p.base.notation is None or p.cand.notation is None for p in pairs):
        return None
    n_before = sum(p.base.notation or 0 for p in pairs)
    n_after = sum(p.cand.notation or 0 for p in pairs)
    e_before = sum(p.base.extra for p in pairs)
    e_after = sum(p.cand.extra for p in pairs)
    return {
        "notation_before": n_before,
        "notation_after": n_after,
        "other_before": e_before - n_before,
        "other_after": e_after - n_after,
    }


def _statuses(recs: object) -> dict[str, int]:
    counts: dict[str, int] = defaultdict(int)
    for r in recs:  # type: ignore[attr-defined]
        counts[r.status] += 1
    return dict(sorted(counts.items()))


def _kinds_line(kinds: object) -> str:
    if not isinstance(kinds, dict):
        return "extra keys by kind: not recorded in both runs"
    return (
        f"extra keys on notation {kinds['notation_before']} -> {kinds['notation_after']}, "
        f"on other {kinds['other_before']} -> {kinds['other_after']}"
    )


def render(summary: Mapping[str, object], pairs: Sequence[Pair], text: bool) -> str:
    t = summary["total"]
    assert isinstance(t, dict)
    lines = [
        f"sentences {t['sentences']}  documents {summary['documents']}",
        f"score {t['score_before']:.4f} -> {t['score_after']:.4f}  "
        f"(extra keys {t['extra_before']} -> {t['extra_after']}, minimal {t['minimal_keys']})",
        f"score difference (candidate - baseline) {summary['score_difference']:+.4f}, "
        f"paired bootstrap 95% CI over documents "
        f"[{summary['ci95'][0]:+.4f}, {summary['ci95'][1]:+.4f}] "  # type: ignore[index]
        f"({summary['resamples']} resamples, seed {BOOTSTRAP_SEED})",
        f"macro score (mean of the per-source scores) {summary['macro_score']['before']:.4f} -> "  # type: ignore[index]
        f"{summary['macro_score']['after']:.4f}",  # type: ignore[index]
        _kinds_line(summary["kinds"]),
        f"sentences better {summary['better']}  worse {summary['worse']}  same {summary['same']}  "
        f"sum of extra-key deltas {summary['extra_delta_sum']:+d}",
        f"status before {summary['status_before']}  after {summary['status_after']}",
        "per source:",
    ]
    per = summary["per_source"]
    assert isinstance(per, dict)
    for source, b in per.items():
        lines.append(
            f"  {source:10s} n {b['sentences']:5d}  {b['score_before']:.4f} -> {b['score_after']:.4f}  "
            f"(extra {b['extra_before']} -> {b['extra_after']})"
        )
    by_id = {p.base.ident: p for p in pairs}
    for label, key in (("worse", "worse_ids"), ("better", "better_ids")):
        ids = summary[key]
        assert isinstance(ids, list)
        lines.append(f"{label} ({len(ids)}):")
        for ident in ids:
            p = by_id[ident]
            suffix = f"  {p.base.want}" if text else ""
            lines.append(f"  {ident}  extra {p.base.extra} -> {p.cand.extra}{suffix}")
    return "\n".join(lines)


def _positive_int(text: str) -> int:
    value = int(text)
    if value < 1:
        raise argparse.ArgumentTypeError(f"must be at least 1, got {value}")
    return value


def parse_args(argv: list[str] | None) -> argparse.Namespace:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("base", help="baseline run directory")
    ap.add_argument("cand", help="candidate run directory")
    ap.add_argument("--meta", help="the sidecar of the input (id -> source, doc)")
    ap.add_argument("--resamples", type=_positive_int, default=5000)
    ap.add_argument("--json", action="store_true", help="print JSON instead of text")
    ap.add_argument("--text", action="store_true", help="show sentence text (runs made with --text)")
    return ap.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    logging.basicConfig(level=logging.INFO, format="%(message)s", stream=sys.stderr)
    args = parse_args(argv)
    base_dir, cand_dir = Path(args.base), Path(args.cand)
    try:
        check_comparable(base_dir, cand_dir)
        meta = load_meta(Path(args.meta)) if args.meta else None
        pairs = pair_up(load_run(base_dir, meta), load_run(cand_dir, meta))
    except (CompareError, OSError, KeyError, ValueError) as err:
        log.error("compare: %s", err)
        return 2
    summary = summarize(pairs, args.resamples)
    if args.json:
        print(json.dumps(summary, ensure_ascii=False, indent=2))
    else:
        print(render(summary, pairs, args.text))
    return 0


if __name__ == "__main__":
    sys.exit(main())
