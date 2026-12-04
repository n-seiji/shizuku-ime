"""Two analyzers must agree on a sentence's reading before the typist types it.

The first analyzer is prepare.py's (SudachiPy); its tokens are what the typist types. The second
(fugashi with IPAdic, see verify.py) only checks: it gets the same normalised sentence and its
morphemes are reduced here to what a person types, then compared as one string.

What counts as the same reading:
- both sides use the written kana form (Sudachi `reading_form` / IPAdic 読み): は stays ハ and へ stays
  ヘ (not ワ / エ), 東京 is トウキョウ (not トーキョー), so what is compared is the keys a person
  presses (`konnnichiha`, `toukyou`);
- katakana and hiragana are the same (everything is folded to hiragana);
- a long vowel is NOT folded: トーキョー against トウキョウ is a difference, because 「ー」 is
  a different key from う, and the typist must not guess which one the word is typed with;
- ASCII letters and digits and the mark tokens (、。？！「」（）・：〜) stand for themselves.
Whatever the second analyzer cannot read (no kana for a morpheme, ASCII mixed into a word)
makes the sentence `unknown`, which is not verified.
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass

from imeeval.kana import hira

from typist.prepare import MARKS, Prepared

VERIFIED = "verified"
DIFFERS = "differs"
UNKNOWN = "unknown"


@dataclass(frozen=True)
class Reading:
    """A morpheme from the second analyzer: its surface and its written kana (None: none)."""

    surface: str
    kana: str | None


@dataclass(frozen=True)
class Verdict:
    status: str  # verified | differs | unknown
    first: str  # the typist's reading, folded to hiragana
    second: str  # the second analyzer's, "" when unknown


def _is_ascii_word(text: str) -> bool:
    return bool(text) and text.isascii() and text.isalnum()


def _is_mark_run(text: str) -> bool:
    return bool(text) and all(c in MARKS for c in text)


def _is_kana_text(text: str) -> bool:
    return bool(text) and all("ぁ" <= c <= "ゖ" or "ァ" <= c <= "ヺ" or c == "ー" for c in text)


def second_reading(gold: str, morphs: Sequence[Reading]) -> str | None:
    """The second analyzer's reading of the whole sentence, None when it cannot give one."""
    if "".join(m.surface for m in morphs) != gold:
        return None
    parts: list[str] = []
    for m in morphs:
        if _is_mark_run(m.surface) or _is_ascii_word(m.surface):
            parts.append(m.surface)
        elif m.kana is not None and _is_kana_text(m.kana):
            parts.append(hira(m.kana))
        else:
            return None
    return "".join(parts)


def verdict(prepared: Prepared, morphs: Sequence[Reading]) -> Verdict:
    first = hira("".join(prepared.tokens))
    second = second_reading(prepared.gold, morphs)
    if second is None:
        return Verdict(UNKNOWN, first, "")
    return Verdict(VERIFIED if second == first else DIFFERS, first, second)
