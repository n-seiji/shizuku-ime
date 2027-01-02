"""The splits that press more than one Enter per sentence: when each Enter goes and what it costs."""

import pytest
import run
from imeeval.simulator import Step, VerboseRun
from scoring import stray_keys
from typing_plan import Chunk, clause_query_keys, key_line, make_chunks, parse_input

ROW = "日常\t基本\t{split}\t0\t{gold}\t{reading}\n"


def step(token: str, committed: str) -> Step:
    return Step(token, "", committed, False, ())


@pytest.mark.parametrize(
    ("split", "keys"),
    [
        ("token", "<live>ame<enter>ga<enter>huru.<enter>kasa.<enter>"),
        ("space", "<live>amegahuru.<space><enter>kasa.<space><enter>"),
        ("send", "<live>amegahuru.<enter><enter>kasa.<enter><enter>"),
    ],
)
def test_each_split_presses_its_own_commit_keys(split: str, keys: str) -> None:
    text = ROW.format(split=split, gold="雨が降る。‖傘。", reading="アメ|ガ|フル|。‖カサ|。")
    (p,) = parse_input(text)
    assert key_line(p, make_chunks(p)) == keys


def test_space_split_opens_the_candidates_of_english_with_shift_space() -> None:
    (p,) = parse_input(ROW.format(split="space", gold="Slack‖で送る。‖gitを使う。", reading="Slack‖デ|オクル|。‖git|ヲ|ツカウ|。"))
    chunks = make_chunks(p)
    assert key_line(p, chunks) == "<live>Slack<S-space><enter>deokuru.<space><enter>gitwotukau.<space><enter>"
    assert clause_query_keys(p, chunks, 1, (0, 3)) == "<live>Slack<S-space><enter><space-mode>deokuru.<space>"


def test_a_clause_query_repeats_the_commit_keys_of_the_sentences_before_it() -> None:
    (p,) = parse_input(ROW.format(split="send", gold="雨。‖傘。", reading="アメ|。‖カサ|。"))
    assert (
        clause_query_keys(p, make_chunks(p), 1, (0, 2))
        == "<live>ame.<enter><enter><space-mode>kasa.<space>"
    )


@pytest.mark.parametrize(
    ("text", "sends", "expected"),
    [
        ("了解。\n", True, ("了解。", 0)),
        ("OK.\n\n", True, ("OK.", 1)),  # the first Enter already sent it
        ("了解。", True, ("了解。", 1)),  # never sent
        ("OK ", True, ("OK", 2)),
        ("OK \n", True, ("OK", 1)),
        ("会議", False, ("会議", 0)),
        ("git \n", False, ("git", 2)),  # Space committed, Enter reached the app
    ],
)
def test_spaces_and_newlines_nobody_wanted_are_counted(
    text: str, sends: bool, expected: tuple[str, int]
) -> None:
    assert stray_keys(text, sends) == expected


def test_an_enter_with_nothing_to_commit_is_counted_and_its_newline_stays() -> None:
    steps = (step("<space>", "git "), step("<enter>", "git \n"))
    result = VerboseRun(steps, "git \n", "", False, False)
    chunks = (Chunk(0, 0, 1),)
    assert run.sentence_texts(result, chunks, 1, 1, True) == ["git \n"]
    assert run.early_enters(result, [1]) == 1


def test_the_second_enter_of_send_is_not_an_early_one() -> None:
    steps = (step("<enter>", "了解。"), step("<enter>", "了解。\n"))
    result = VerboseRun(steps, "了解。\n", "", False, False)
    chunks = (Chunk(0, 0, 1),)
    commits = run.commit_steps(result, chunks, 2)
    assert run.sentence_texts(result, chunks, 1, 2, True) == ["了解。\n"]
    assert run.early_enters(result, commits) == 0
