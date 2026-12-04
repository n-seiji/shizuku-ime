"""Romaji conversion and the key counter."""

import pytest

from imeeval.kana import key_count, to_keys


@pytest.mark.parametrize(
    "kana, keys",
    [
        ("カレノ", "kareno"),
        ("コウエンヲ", "kouennwo"),
        ("キョウ", "kyou"),
        ("シタ|", "sita|"),
        ("ヤスミマス。", "yasumimasu."),
        ("ガッコウ", "gakkou"),
        ("リリース", "riri-su"),
        ("ファイル", "fairu"),
        ("Rust", "Rust"),
        ("a<b", "a<lt>b"),
        ("？！、", "?!,"),
        ("エッ？", "extu?"),  # っ before a mark is a small っ, not a doubled mark
        ("ッ。", "xtu."),
        ("ッ", "xtu"),
        ("ッパ", "ppa"),
    ],
)
def test_to_keys(kana: str, keys: str) -> None:
    assert to_keys(kana) == keys


def test_to_keys_rejects_kanji_instead_of_skipping_it() -> None:
    with pytest.raises(ValueError):
        to_keys("漢字")


def test_the_error_for_an_untypable_character_leaves_the_text_out() -> None:
    with pytest.raises(ValueError) as err:
        to_keys("ひみつ漢字")
    message = str(err.value)
    assert "U+6F22" in message and "position 3" in message
    assert "漢" not in message and "ひみつ" not in message


def test_key_count_counts_a_token_as_one_key() -> None:
    assert key_count("a<lt>b<enter>") == 4
