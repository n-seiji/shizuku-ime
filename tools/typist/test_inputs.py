import pytest

from typist.inputs import InputError, parse_input

ROW = "日常\t基本\t{split}\t{seed}\t{gold}\t{reading}\n"


def test_each_sentence_of_a_paragraph_is_its_own_input() -> None:
    text = "# comment\n" + ROW.format(
        split="chunk", seed=3, gold="あ。‖十時|10時", reading="ア|。‖ジュウジ"
    )
    first, second = parse_input(text)
    assert (first.ident, second.ident) == ("1.1", "1.2")
    assert (first.seed, first.tokens) == (3, ("ア", "。"))
    assert second.golds == ("十時", "10時")


@pytest.mark.parametrize(
    "line, message",
    [
        ("あ\tい\n", "columns"),
        (ROW.format(split="x", seed="s", gold="あ", reading="ア"), "seed"),
        (ROW.format(split="x", seed=1, gold="あ‖い", reading="ア"), "gold sentences"),
        (ROW.format(split="x", seed=1, gold="あ", reading="漢"), r"U\+6F22"),
    ],
)
def test_a_malformed_line_is_an_error_naming_it(line: str, message: str) -> None:
    with pytest.raises(InputError, match=message):
        parse_input(line)
