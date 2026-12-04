"""The token and normalisation rules of prepare.py, with the morphemes passed in (no Sudachi)."""

from __future__ import annotations

from typist import prepare
from typist.inputs import parse_input
from typist.prepare import Morph, Prepared, Rejected, prepare_lines


def m(
    surface: str, reading: str = "", oov: bool = False, symbol: bool = False
) -> Morph:
    return Morph(surface, reading or surface, oov, symbol)


def fixed(*morphs: Morph):
    return lambda text: list(morphs)


def run(text: str, *morphs: Morph) -> Prepared | Rejected:
    return prepare.prepare(text, fixed(*morphs))


def test_each_morpheme_is_one_token_with_its_reading() -> None:
    got = run(
        "今日は晴れ。",
        m("今日", "キョウ"),
        m("は", "ハ"),
        m("晴れ", "ハレ"),
        m("。", symbol=True),
    )
    assert got == Prepared("今日は晴れ。", ("キョウ", "ハ", "ハレ", "。"))


def test_full_width_alphanumerics_become_ascii_and_stay_as_typed() -> None:
    got = run(
        "Ｐｙｔｈｏｎを２回",
        m("Python", "パイソン"),
        m("を", "ヲ"),
        m("2", "ニ"),
        m("回", "カイ"),
    )
    assert got == Prepared("Pythonを2回", ("Python", "ヲ", "2", "カイ"))


def test_kanji_numerals_keep_the_reading() -> None:
    got = run("十時", m("十", "ジュウ"), m("時", "ジ"))
    assert got == Prepared("十時", ("ジュウ", "ジ"))


def test_wave_dash_is_normalised_to_the_character_the_key_gives() -> None:
    got = run("あ～い", m("あ"), m("〜", symbol=True), m("い"))
    assert got == Prepared("あ〜い", ("あ", "〜", "い"))


def test_brackets_and_middle_dot_are_tokens() -> None:
    got = run(
        "「あいう」・えお",
        m("「", symbol=True),
        m("あいう"),
        m("」", symbol=True),
        m("・", symbol=True),
        m("えお"),
    )
    assert got == Prepared("「あいう」・えお", ("「", "あいう", "」", "・", "えお"))


def test_unknown_word_with_a_kanji_or_surface_reading_is_rejected() -> None:
    assert run("羅", m("羅", "羅", oov=True)) == Rejected("unknown word")
    assert run("羅", m("羅", "ラ羅", oov=True)) == Rejected("unknown word")


def test_unknown_katakana_word_keeps_its_own_reading() -> None:
    assert run("ガジェ", m("ガジェ", "ガジェ", oov=True)) == Prepared(
        "ガジェ", ("ガジェ",)
    )


def test_unsupported_symbol_is_rejected() -> None:
    assert run("あ…", m("あ"), m("…", symbol=True)) == Rejected("unsupported symbol")


def test_ascii_symbol_and_space_are_rejected_before_analysis() -> None:
    def boom(text: str) -> list[Morph]:
        raise AssertionError("analysed")

    assert prepare.prepare("a b", boom) == Rejected("space")
    assert prepare.prepare("あ,い", boom) == Rejected("unsupported symbol")
    assert prepare.prepare("a|b", boom) == Rejected("separator in text")


def test_mostly_symbols_is_rejected() -> None:
    assert prepare.prepare("あ「」（）", lambda t: []) == Rejected("mostly symbols")


def test_mark_right_after_an_ascii_word_is_rejected() -> None:
    assert run("OK。", m("OK"), m("。", symbol=True)) == Rejected(
        "mark after an ascii word"
    )
    assert run("2026。", m("2026"), m("。", symbol=True)) == Rejected(
        "mark after an ascii word"
    )


def test_a_reading_without_keys_is_rejected() -> None:
    assert run("ヺあ", m("ヺあ")) == Rejected("reading has no keys")


def test_ascii_mixed_into_a_morpheme_is_rejected() -> None:
    assert run("3月", m("3月", "サンガツ")) == Rejected("ascii mixed into a word")


def test_analysis_that_drops_text_is_rejected() -> None:
    assert run("あい", m("あ")) == Rejected("analysis does not cover the sentence")


def test_rows_parse_as_typist_input_and_rejects_are_numbered() -> None:
    lines = ["# comment", "あい", "a b"]
    rows, rejected = prepare_lines(lines, lambda t: [m("あい", "アイ")])
    assert rejected == [(3, "space")]
    parsed = parse_input("\n".join(rows))
    assert parsed[0].golds == ("あい",)
    assert parsed[0].tokens == ("アイ",)
    assert parsed[0].seed == 2
