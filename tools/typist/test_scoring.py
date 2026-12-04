"""The score and the cost of a sentence that did not finish."""

from typist.driver import Typing
from typist.scoring import Score, score_sentence, totals
from typist.strategy import Task

TASK = Task(("今日は雨",), ("キョウ", "ハ", "アメ"), ("kyou", "ha", "ame"), (2, 3))


def typing(status: str, keys: str, pos: int) -> Typing:
    return Typing(status, "", keys, (), "", pos)


def test_a_clean_sentence_has_no_extra_keys() -> None:
    score = score_sentence(TASK, typing("done", "kyouha<enter>ame<enter>", 3))
    assert (score.minimal, score.extra) == (11, 0)


def test_extra_keys_are_every_key_beyond_the_minimum() -> None:
    score = score_sentence(TASK, typing("done", "kyouha<space><space>3ame<enter>", 3))
    assert score.extra == 2  # Space, Space, 3 instead of Enter


def test_an_unreachable_sentence_pays_the_keys_spent_since_the_last_commit_and_a_retype() -> (
    None
):
    # nothing was committed: 4 keys typed for the stuck token and 2 more tried, plus its retype (4 keys + 1)
    score = score_sentence(TASK, typing("unreachable", "kyou<space><bs>", 0))
    assert score.extra == 6 + 4 + 1


def test_the_minimal_keys_already_committed_are_not_charged() -> None:
    score = score_sentence(TASK, typing("gave_up", "kyouha<enter>ame<space>", 2))
    # spent 11 - minimal of the first chunk (4 + 2 + 1 = 7) = 4, plus ame's retype 3 + 1
    assert score.extra == 4 + 3 + 1


def test_totals_divide_the_sums_not_the_ratios() -> None:
    scores = [
        Score("done", 10, 11, 1),
        Score("unreachable", 90, 100, 19),
        Score("gave_up", 0, 0, 0),
    ]
    t = totals(scores)
    assert (t.sentences, t.done, t.unreachable, t.gave_up) == (3, 1, 1, 1)
    assert (t.minimal, t.extra, t.ratio) == (100, 20, 0.2)
