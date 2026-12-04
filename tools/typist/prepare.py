#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["SudachiPy", "sudachidict_core"]
# [tool.uv]
# exclude-newer = "7 days"
# ///
"""Turns plain Japanese sentences (one per line) into the six-column TSV the typist reads.

    uv run --script tools/typist/prepare.py SENTENCES.txt [--out FILE] [--rejects FILE]
                                            [--mode A|B|C] [--text]

Each Sudachi morpheme becomes one token: its `reading_form` in katakana. ASCII letters and
digits stay as typed (full-width ones are made half-width first), kanji numerals keep the
reading Sudachi gives. 、。？！「」（）・：〜 are tokens of their own (the keys the simulator
knows for them, see imeeval/kana.py). A sentence is dropped, with the reason counted, when the
typist could not reproduce it or its reading cannot be trusted: an unknown word whose reading is
not kana, a symbol the keyboard has no key for, a mark right after an ASCII token (the IME
makes that one half-width), mostly symbols, a space, a reading `to_keys` cannot spell.

The reading comes from a dictionary, so it can be wrong (a proper noun, a number, 辛い); the
typist cannot tell. The score of such a sentence is still an effort on a possibly wrong reading:
measure that before trusting a corpus (see CLAUDE.md). Rejected lines are written to `--rejects`
as `line<TAB>reason`; the sentence itself only with `--text`.

All Sudachi use is in `analyze`; everything else is pure and tested without it (the
morphemes are passed in). `prepare.py.lock` pins the dictionary: `uv lock --script`.
"""

from __future__ import annotations

import argparse
import sys
from collections import Counter
from collections.abc import Callable, Iterable
from dataclasses import dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # tools/

from imeeval.kana import to_keys

from typist.inputs import UNVERIFIED_ASPECT

MARKS = "、。？！「」（）・：〜"
SCENE = "prepared"
ASPECT = UNVERIFIED_ASPECT
SPLIT = "whole"
MIN_TEXT_SHARE = 0.5
_FULLWIDTH = str.maketrans(
    "ＡＢＣＤＥＦＧＨＩＪＫＬＭＮＯＰＱＲＳＴＵＶＷＸＹＺａｂｃｄｅｆｇｈｉｊｋｌｍｎｏｐｑｒｓｔｕｖｗｘｙｚ０１２３４５６７８９～",
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789〜",
)


@dataclass(frozen=True)
class Morph:
    surface: str
    reading: str  # katakana, as `reading_form` gives it
    oov: bool
    symbol: bool  # Sudachi's part of speech is a symbol or a space


@dataclass(frozen=True)
class Prepared:
    gold: str
    tokens: tuple[str, ...]


@dataclass(frozen=True)
class Rejected:
    reason: str


Analyzer = Callable[[str], list[Morph]]


def normalize(text: str) -> str:
    """Full-width letters and digits as half-width (they would be typed as ASCII), ～ as 〜
    (the key `~` gives 〜)."""
    return text.strip().translate(_FULLWIDTH)


def _is_kana(c: str) -> bool:
    return "ぁ" <= c <= "ゖ" or "ァ" <= c <= "ヺ" or c == "ー"


def _is_kanji(c: str) -> bool:
    return "一" <= c <= "鿿" or "㐀" <= c <= "䶿" or c in "々〇"


def _is_ascii_word(text: str) -> bool:
    return bool(text) and text.isascii() and text.isalnum()


def _is_text_char(c: str) -> bool:
    return _is_kana(c) or _is_kanji(c) or (c.isascii() and c.isalnum())


def check_text(text: str) -> str | None:
    """Why the sentence cannot be typed at all, None when it can."""
    if not text:
        return "empty"
    if any(c in text for c in "|‖\t\n"):
        return "separator in text"
    if any(c.isspace() for c in text):
        return "space"
    if sum(_is_text_char(c) for c in text) < MIN_TEXT_SHARE * len(text):
        return "mostly symbols"
    if any(not (_is_text_char(c) or c in MARKS) for c in text):
        return "unsupported symbol"
    return None


def token_of(m: Morph) -> str | Rejected:
    if m.surface in MARKS:
        return m.surface
    if m.symbol:
        return Rejected("unsupported symbol")
    if _is_ascii_word(m.surface):
        return m.surface
    if any(c.isascii() and c.isalnum() for c in m.surface):
        return Rejected("ascii mixed into a word")
    if not m.reading:
        return Rejected("no reading")
    if m.oov and (
        any(_is_kanji(c) for c in m.reading)
        or (m.reading == m.surface and not all(_is_kana(c) for c in m.surface))
    ):
        return Rejected("unknown word")
    if not all(_is_kana(c) for c in m.reading):
        return Rejected("reading is not kana")
    try:
        to_keys(m.reading)
    except ValueError:
        return Rejected("reading has no keys")
    return m.reading


def prepare(text: str, analyze: Analyzer) -> Prepared | Rejected:
    gold = normalize(text)
    why = check_text(gold)
    if why:
        return Rejected(why)
    morphs = analyze(gold)
    if "".join(m.surface for m in morphs) != gold:
        return Rejected("analysis does not cover the sentence")
    tokens: list[str] = []
    for m in morphs:
        token = token_of(m)
        if isinstance(token, Rejected):
            return token
        if token in MARKS and tokens and _is_ascii_word(tokens[-1]):
            return Rejected("mark after an ascii word")
        tokens.append(token)
    if all(t in MARKS for t in tokens):
        return Rejected("mostly symbols")
    return Prepared(gold, tuple(tokens))


def row_of(index: int, prepared: Prepared) -> str:
    return "\t".join(
        (
            SCENE,
            ASPECT,
            SPLIT,
            str(index),
            prepared.gold,
            "|".join(prepared.tokens),
        )
    )


def prepare_lines(
    lines: Iterable[str], analyze: Analyzer
) -> tuple[list[str], list[tuple[int, str]]]:
    """The TSV rows and the (line number, reason) of every rejected line."""
    rows: list[str] = []
    rejected: list[tuple[int, str]] = []
    for number, line in enumerate(lines, 1):
        if not line.strip() or line.startswith("#"):
            continue
        result = prepare(line, analyze)
        if isinstance(result, Rejected):
            rejected.append((number, result.reason))
        else:
            rows.append(row_of(number, result))
    return rows, rejected


def analyze_with(mode: str) -> Analyzer:
    """The only use of Sudachi."""
    from sudachipy import Dictionary, SplitMode

    tokenizer = Dictionary().tokenizer()
    split = getattr(SplitMode, mode)

    def analyze(text: str) -> list[Morph]:
        return [
            Morph(
                m.surface(),
                m.reading_form(),
                m.is_oov(),
                m.part_of_speech()[0] in ("補助記号", "空白"),
            )
            for m in tokenizer.tokenize(text, split)
        ]

    return analyze


def parse_args(argv: list[str] | None) -> argparse.Namespace:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("input")
    ap.add_argument("--out", help="the TSV to write (default: standard output)")
    ap.add_argument("--rejects", help="write `line<TAB>reason` of rejected lines here")
    ap.add_argument(
        "--mode",
        choices=("A", "B", "C"),
        default="C",
        help="Sudachi split mode (A = shortest units)",
    )
    ap.add_argument(
        "--text", action="store_true", help="put the sentence in --rejects too"
    )
    return ap.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    lines = Path(args.input).read_text(encoding="utf-8").splitlines()
    rows, rejected = prepare_lines(lines, analyze_with(args.mode))
    body = "\n".join(rows) + ("\n" if rows else "")
    if args.out:
        Path(args.out).write_text(body, encoding="utf-8")
    else:
        sys.stdout.write(body)
    if args.rejects:
        Path(args.rejects).write_text(
            "".join(
                f"{n}\t{why}" + (f"\t{lines[n - 1]}" if args.text else "") + "\n"
                for n, why in rejected
            ),
            encoding="utf-8",
        )
    counts = Counter(why for _, why in rejected)
    print(
        f"prepared {len(rows)}, rejected {len(rejected)}"
        + "".join(f"  {why}: {n}" for why, n in counts.most_common()),
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
