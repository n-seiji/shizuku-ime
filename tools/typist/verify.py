#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["SudachiPy", "sudachidict_core", "fugashi", "ipadic"]
# [tool.uv]
# exclude-newer = "7 days"
# ///
"""Turns the fetched sentences into typist inputs, keeping only readings two analyzers agree on.

    uv run --script tools/typist/verify.py --corpus CORPUS_DIR [--mode A|B|C]

Reads CORPUS_DIR/sentences.tsv (fetch.py). SudachiPy (prepare.py, the typist's tokenizer) makes
the tokens; fugashi with the IPAdic dictionary reads the same sentence independently, and a
sentence is `verified` only when both give the identical reading (the rules are in
readings.py). IPAdic and not UniDic: SudachiDict descends from UniDic and shares its misreadings
(measured: unidic-lite gives 私 -> ワタクシ and 明日 -> アス exactly as Sudachi does, so the
check would pass the very errors it is for), IPAdic reads 私 -> ワタシ, 明日 -> アシタ. Writes, in CORPUS_DIR:

  dev.tsv, heldout.tsv              the verified sentences in the typist's six-column format
                                    (scene = source, aspect = verified-reading), split 50/50 by a
                                    hash of the document, so a document is wholly in one split
  dev.meta.tsv, heldout.meta.tsv    id (as run.py names it, <line>.1), sentence id, source, doc
  unverified.tsv, unverified.meta.tsv  the sentences the analyzers disagree on or the second one
                                    cannot read (aspect unverified-reading); not typed by default
  disagreements.tsv                 sentence id, source, the two readings, the text
  VERIFY.md                         per source: prepared, rejected, verified, differs, unknown,
                                    agreement rate = verified / (sentences both analyzers read)
"""

from __future__ import annotations

import argparse
import logging
import sys
from collections import Counter
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # tools/

from imeeval import runstore

from typist.corpus import Row, stable_int
from typist.inputs import UNVERIFIED_ASPECT
from typist.prepare import Prepared, Rejected, analyze_with, prepare
from typist.readings import VERIFIED, Reading, Verdict, verdict

VERIFIED_ASPECT = "verified-reading"
REJECTED = "rejected"
SPLITS = ("dev", "heldout")
META_COLUMNS = ("id", "sid", "source", "doc")
log = logging.getLogger("typist.verify")

SecondAnalyzer = Callable[[str], list[Reading]]


@dataclass(frozen=True)
class Checked:
    row: Row
    status: str  # verified | differs | unknown | rejected
    prepared: Prepared | None
    reason: str  # why prepare.py rejected it
    first: str
    second: str


def check_rows(
    rows: Sequence[Row],
    first_analyzer: Callable[[str], list],  # prepare.Analyzer
    second_analyzer: SecondAnalyzer,
) -> list[Checked]:
    out = []
    for row in rows:
        result = prepare(row.text, first_analyzer)
        if isinstance(result, Rejected):
            out.append(Checked(row, REJECTED, None, result.reason, "", ""))
            continue
        v: Verdict = verdict(result, second_analyzer(result.gold))
        out.append(Checked(row, v.status, result, "", v.first, v.second))
    return out


def split_of(doc: str, names: Sequence[str] = SPLITS, salt: str = "") -> str:
    """The split a document belongs to (a hash of the document, and of `salt` when given, so a
    second corpus gets its own deterministic split; round 1 has no salt)."""
    key = ("split", salt, doc) if salt else ("split", doc)
    return names[stable_int(*key) % 2]


def input_row(c: Checked, aspect: str) -> str:
    assert c.prepared is not None
    seed = stable_int("seed", c.row.sid) % 1_000_000
    return "\t".join(
        (
            c.row.source,
            aspect,
            "whole",
            str(seed),
            c.prepared.gold,
            "|".join(c.prepared.tokens),
        )
    )


def write_input(path: Path, meta_path: Path, items: Sequence[Checked], aspect: str) -> None:
    runstore.write_atomically(
        path, "".join(input_row(c, aspect) + "\n" for c in items)
    )
    runstore.write_table(
        meta_path,
        META_COLUMNS,
        [
            (f"{n}.1", c.row.sid, c.row.source, c.row.doc)
            for n, c in enumerate(items, 1)
        ],
    )


def report(
    checked: Sequence[Checked], names: Sequence[str] = SPLITS, salt: str = ""
) -> str:
    lines = [
        "# Reading verification",
        "",
        "Agreement = verified / (sentences SudachiPy accepted and the second analyzer read or "
        "not): `verified` needs the identical written-kana reading from SudachiPy and "
        "fugashi+IPAdic (readings.py); `differs` is two readings; `unknown` is a morpheme the "
        "second analyzer has no kana for.",
        "",
        f"| source | sentences | rejected by prepare | verified | differs | unknown | agreement | {names[0]} | {names[1]} |",
        "|---|---|---|---|---|---|---|---|---|",
    ]
    for source in sorted({c.row.source for c in checked}):
        mine = [c for c in checked if c.row.source == source]
        n = Counter(c.status for c in mine)
        read = len(mine) - n[REJECTED]
        splits = Counter(split_of(c.row.doc, names, salt) for c in mine if c.status == VERIFIED)
        rate = f"{n[VERIFIED] / read:.1%}" if read else "n/a"
        lines.append(
            f"| {source} | {len(mine)} | {n[REJECTED]} | {n[VERIFIED]} | {n['differs']} "
            f"| {n['unknown']} | {rate} | {splits[names[0]]} | {splits[names[1]]} |"
        )
    reasons = Counter(c.reason for c in checked if c.status == REJECTED)
    lines += ["", "Rejected by prepare.py: " + ", ".join(f"{r} {k}" for r, k in reasons.most_common())]
    return "\n".join(lines) + "\n"


def write_all(
    out: Path,
    checked: Sequence[Checked],
    names: Sequence[str] = SPLITS,
    salt: str = "",
) -> None:
    for name in names:
        mine = [
            c
            for c in checked
            if c.status == VERIFIED and split_of(c.row.doc, names, salt) == name
        ]
        write_input(out / f"{name}.tsv", out / f"{name}.meta.tsv", mine, VERIFIED_ASPECT)
    loose = [c for c in checked if c.status in ("differs", "unknown")]
    write_input(out / "unverified.tsv", out / "unverified.meta.tsv", loose, UNVERIFIED_ASPECT)
    runstore.write_table(
        out / "disagreements.tsv",
        ("sid", "source", "status", "first", "second", "text"),
        [(c.row.sid, c.row.source, c.status, c.first, c.second, c.row.text) for c in loose],
    )
    runstore.write_atomically(out / "VERIFY.md", report(checked, names, salt))


IPADIC_READING_FIELD = 7  # surname,pos...,base form, 読み, 発音: the written kana is field 7


def ipadic_kana(feature: str) -> str | None:
    """The 読み of an IPAdic feature string; unknown words have no such field."""
    fields = feature.split(",")
    if len(fields) <= IPADIC_READING_FIELD or fields[IPADIC_READING_FIELD] in ("", "*"):
        return None
    return fields[IPADIC_READING_FIELD]


def second_analyzer() -> SecondAnalyzer:
    """The only use of fugashi and IPAdic."""
    import fugashi
    import ipadic

    tagger = fugashi.GenericTagger(ipadic.MECAB_ARGS)

    def analyze(text: str) -> list[Reading]:
        return [Reading(w.surface, ipadic_kana(w.feature_raw)) for w in tagger(text)]

    return analyze


def read_rows(path: Path) -> list[Row]:
    return [
        Row(r["id"], r["source"], r["doc"], r["date"], r["licence"], r["text"])
        for r in runstore.read_table(path)
    ]


def main(argv: list[str] | None = None) -> int:
    logging.basicConfig(level=logging.INFO, format="%(message)s", stream=sys.stderr)
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--corpus", required=True, help="the directory fetch.py wrote")
    ap.add_argument("--mode", choices=("A", "B", "C"), default="C")
    ap.add_argument(
        "--splits",
        default=",".join(SPLITS),
        help="the two split file names, e.g. explore,heldout2 (default dev,heldout)",
    )
    ap.add_argument(
        "--split-salt", default="", help="mixed into the split hash (round 2 uses its own)"
    )
    args = ap.parse_args(argv)
    out = Path(args.corpus)
    rows = read_rows(out / "sentences.tsv")
    checked = check_rows(rows, analyze_with(args.mode), second_analyzer())
    names = tuple(args.splits.split(","))
    if len(names) != 2 or not all(names):
        ap.error("--splits needs exactly two names")
    write_all(out, checked, names, args.split_salt)
    print((out / "VERIFY.md").read_text(encoding="utf-8"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
