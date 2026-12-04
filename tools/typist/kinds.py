"""What "the same word written differently" means for `kind` (episodes.py), with SudachiPy.

Two different texts are a notation difference when either
- their normalised forms (`normalized_form`, joined) are equal: 頂きたい / いただきたい, 付いて /
  ついて, 死体 / 屍体; or
- their readings are equal and at least one of them has no kanji: a word opened into kana or
  written in katakana (せーぶ / セーブ, さん / 三, ちく） / 地区）, をもとに / を基に).
Two kanji spellings with the same reading and different normalised forms (検証 / 顕彰, 資料 /
飼料) are different words. The only use of Sudachi is here, imported when the judge is built,
so tests inject their own.
"""

from __future__ import annotations

from typist.episodes import SameWord


def has_kanji(text: str) -> bool:
    return any("一" <= c <= "鿿" or c in "々〆" for c in text)


def to_hiragana(text: str) -> str:
    return "".join(chr(ord(c) - 0x60) if "ァ" <= c <= "ヶ" else c for c in text)


def sudachi_same_word() -> SameWord:
    from sudachipy import Dictionary, SplitMode

    tokenizer = Dictionary().tokenizer()
    cache: dict[str, tuple[str, str]] = {}

    def analyze(text: str) -> tuple[str, str]:
        if text not in cache:
            morphs = tokenizer.tokenize(text, SplitMode.C)
            cache[text] = (
                "".join(m.normalized_form() for m in morphs),
                to_hiragana("".join(m.reading_form() for m in morphs)),
            )
        return cache[text]

    def same_word(a: str, b: str) -> bool:
        (norm_a, read_a), (norm_b, read_b) = analyze(a), analyze(b)
        if norm_a == norm_b:
            return True
        return read_a == read_b and not (has_kanji(a) and has_kanji(b))

    return same_word
