"""When two analyzers' readings count as the same."""

from __future__ import annotations

from typist.prepare import Prepared
from typist.readings import DIFFERS, UNKNOWN, VERIFIED, Reading, verdict


def prepared(gold: str, *tokens: str) -> Prepared:
    return Prepared(gold, tokens)


def test_identical_written_kana_is_verified_whatever_the_script() -> None:
    p = prepared("今日は。", "キョウ", "ハ", "。")
    got = verdict(p, [Reading("今日", "キョウ"), Reading("は", "ハ"), Reading("。", None)])
    assert got.status == VERIFIED


def test_a_particle_read_as_pronounced_is_a_difference() -> None:
    p = prepared("私は", "ワタクシ", "ハ")
    got = verdict(p, [Reading("私", "ワタシ"), Reading("は", "ハ")])
    assert got.status == DIFFERS


def test_a_long_vowel_mark_against_a_vowel_letter_is_a_difference() -> None:
    p = prepared("東京", "トウキョウ")
    assert verdict(p, [Reading("東京", "トーキョー")]).status == DIFFERS


def test_ascii_words_and_marks_stand_for_themselves() -> None:
    p = prepared("10時、", "10", "ジ", "、")
    got = verdict(p, [Reading("10", None), Reading("時", "ジ"), Reading("、", None)])
    assert got.status == VERIFIED


def test_a_morpheme_without_kana_makes_the_sentence_unknown() -> None:
    p = prepared("謎語", "ナゾゴ")
    assert verdict(p, [Reading("謎語", None)]).status == UNKNOWN


def test_surfaces_that_do_not_cover_the_sentence_are_unknown() -> None:
    p = prepared("猫が", "ネコ", "ガ")
    assert verdict(p, [Reading("猫", "ネコ")]).status == UNKNOWN
