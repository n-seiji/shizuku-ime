"""Sentences to type, read from the six-column TSV that tools/dogfood uses.

    scene <TAB> aspect <TAB> split <TAB> seed <TAB> golds <TAB> readings

`split` is ignored (the typist chooses its own chunks). Sentences are separated by `‖` in golds
and readings; a gold may list alternatives with `|`; a reading is katakana tokens separated by
`|`. Each sentence is typed on its own, so the same sentence in two paragraphs is typed twice.
"""

from __future__ import annotations

from dataclasses import dataclass

from imeeval.kana import to_keys

COLUMNS = 6
SENTENCE_SEP = "‖"
# The aspect prepare.py gives: the reading comes from a dictionary and nothing has checked it.
UNVERIFIED_ASPECT = "unverified-reading"


class InputError(ValueError):
    """The input file is malformed (the message names the line)."""


@dataclass(frozen=True)
class SentenceInput:
    paragraph: int  # 1-based, counting data lines only
    sentence: int  # 1-based within the paragraph
    scene: str
    aspect: str
    seed: int
    golds: tuple[str, ...]
    tokens: tuple[str, ...]

    @property
    def ident(self) -> str:
        return f"{self.paragraph}.{self.sentence}"


def parse_input(text: str) -> list[SentenceInput]:
    out: list[SentenceInput] = []
    paragraph = 0
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        paragraph += 1
        cols = line.split("\t")
        if len(cols) != COLUMNS:
            raise InputError(
                f"line {number}: expected {COLUMNS} tab-separated columns, got {len(cols)}"
            )
        scene, aspect, _split, seed_text, golds, readings = cols
        try:
            seed = int(seed_text)
        except ValueError as err:
            raise InputError(
                f"line {number}: seed must be an integer, got {seed_text!r}"
            ) from err
        gold_groups = golds.split(SENTENCE_SEP)
        reading_groups = readings.split(SENTENCE_SEP)
        if len(gold_groups) != len(reading_groups):
            raise InputError(
                f"line {number}: {len(gold_groups)} gold sentences but "
                f"{len(reading_groups)} reading sentences"
            )
        for k, (gold, reading) in enumerate(zip(gold_groups, reading_groups), 1):
            alternatives = tuple(gold.split("|"))
            tokens = tuple(reading.split("|"))
            if not all(alternatives) or not all(tokens):
                raise InputError(f"line {number} sentence {k}: empty gold or token")
            try:
                for token in tokens:
                    to_keys(token)
            except ValueError as err:
                raise InputError(f"line {number} sentence {k}: {err}") from err
            out.append(
                SentenceInput(paragraph, k, scene, aspect, seed, alternatives, tokens)
            )
    return out
