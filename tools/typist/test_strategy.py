"""The typist's moves, as pure functions of the screen."""

from dataclasses import replace

import pytest

from typist.strategy import (
    Decision,
    Memory,
    Screen,
    Stop,
    Task,
    accepts,
    chunk_ends,
    decide,
    make_task,
    pick_keys,
)

# 今日は雨 as three tokens; 今日は is the first chunk of two tokens when the baseline plan says so
TASK = Task(
    golds=("今日は雨",),
    tokens=("キョウ", "ハ", "アメ"),
    keys=("kyou", "ha", "ame"),
    chunk_ends=(2, 3),
)


def composing(marked: str, committed: str = "", **kw: object) -> Screen:
    return Screen("Composing", marked, committed, **kw)  # type: ignore[arg-type]


def listed(candidates: tuple[str, ...], committed: str = "") -> Screen:
    return Screen("Converting", candidates[0], committed, candidates, 0)


def decision(task: Task, memory: Memory, screen: Screen) -> Decision:
    out = decide(task, memory, screen)
    assert isinstance(out, Decision), out
    return out


def test_chunks_are_one_to_three_tokens_and_the_same_seed_gives_the_same_plan() -> None:
    tokens = tuple("ABCDEFGHIJ")
    ends = chunk_ends(tokens, 7)
    assert ends == chunk_ends(tokens, 7)
    assert ends[-1] == len(tokens)
    sizes = [b - a for a, b in zip((0, *ends), ends)]
    assert all(1 <= size <= 3 for size in sizes)
    assert {chunk_ends(tokens, s) for s in range(20)} != {ends}


def test_a_mark_token_stays_with_the_chunk_before_it() -> None:
    tokens = ("ア", "、", "イ", "。")
    for seed in range(30):
        starts = (0, *chunk_ends(tokens, seed)[:-1])
        assert all(tokens[s] not in "、。" for s in starts)


def test_minimal_keys_are_the_romaji_plus_one_enter_per_chunk() -> None:
    assert TASK.minimal_keys == 4 + 2 + 3 + 2


@pytest.mark.parametrize(
    "text, final, ok",
    [
        ("今日", False, True),
        (
            "今日は雨",
            False,
            False,
        ),  # a chunk that is not the last cannot finish the target
        ("今日は雨", True, True),
        ("今日は", True, False),
        ("強は", False, False),
    ],
)
def test_a_text_is_accepted_when_it_continues_a_gold(
    text: str, final: bool, ok: bool
) -> None:
    assert accepts(TASK, text, final) is ok


def test_the_first_move_types_the_baseline_chunk() -> None:
    out = decision(TASK, Memory(), Screen("Empty", "", ""))
    assert (out.keys, out.label, out.memory.typed) == ("kyouha", "type 0-2", 2)


def test_an_underline_that_continues_the_target_is_committed_with_enter() -> None:
    out = decision(TASK, Memory(typed=2), composing("今日は"))
    assert out.keys == "<enter>"


def test_a_wrong_underline_opens_the_list() -> None:
    out = decision(TASK, Memory(typed=2), composing("強は"))
    assert (out.keys, out.memory.listed) == ("<space>", True)


@pytest.mark.parametrize(
    "rank, keys",
    [
        (1, "<enter>"),
        (2, "<space>2"),
        (9, "<space>9"),
        (10, "<space>" * 9 + "<enter>"),
        (12, "<space>" * 11 + "<enter>"),
    ],
)
def test_the_cheapest_key_for_each_rank(rank: int, keys: str) -> None:
    assert pick_keys(rank) == keys


def test_the_first_candidate_that_continues_the_target_is_picked() -> None:
    memory = Memory(typed=2, listed=True)
    screen = listed(("強は", "きょうは", "今日は", "今日派"))
    out = decision(TASK, memory, screen)
    assert (out.keys, out.label) == ("<space>3", "pick 3")


def test_growth_of_committed_closes_the_chunk_and_the_next_one_starts() -> None:
    memory = Memory(typed=2, listed=True)
    out = decision(TASK, memory, Screen("Empty", "", "今日は"))
    assert (out.keys, out.memory.pos, out.memory.typed) == ("ame", 2, 1)


def test_the_last_chunk_must_complete_the_target() -> None:
    memory = Memory(pos=2, typed=1, seen=3)
    assert decision(TASK, memory, composing("雨", "今日は")).keys == "<enter>"
    assert decision(TASK, memory, composing("飴", "今日は")).keys == "<space>"


def test_done_when_the_committed_text_is_the_target() -> None:
    out = decide(TASK, Memory(pos=2, typed=1, seen=3), Screen("Empty", "", "今日は雨"))
    assert isinstance(out, Stop) and out.done and out.memory.pos == 3


def test_a_commit_that_left_the_target_stops_the_sentence() -> None:
    out = decide(TASK, Memory(typed=2, seen=0), Screen("Empty", "", "強は"))
    assert isinstance(out, Stop) and out.reason.startswith("unreachable")


def test_a_chunk_with_no_matching_candidate_is_backspaced_away() -> None:
    memory = Memory(typed=2, listed=True)
    out = decision(TASK, memory, listed(("強は", "きょうは")))
    assert (out.keys, out.label, out.memory.clearing) == ("<bs>", "clear", True)


def test_backspace_goes_on_until_the_screen_is_empty_then_types_one_token() -> None:
    memory = Memory(typed=2, clearing=True)
    assert decision(TASK, memory, composing("今")).keys == "<bs>"
    out = decision(TASK, memory, Screen("Empty", "", ""))
    assert (
        out.keys,
        out.memory.typed,
        out.memory.careful_until,
        out.memory.clearing,
    ) == (
        "kyou",
        1,
        2,
        False,
    )


def test_one_token_at_a_time_until_the_failed_chunk_is_done_then_the_baseline_again() -> (
    None
):
    task = replace(TASK, chunk_ends=(2, 3))
    after_first = Memory(pos=0, typed=1, seen=0, careful_until=2)
    out = decision(task, after_first, Screen("Empty", "", "今日"))
    assert (out.keys, out.memory.pos) == ("ha", 1)
    out = decision(
        task, replace(out.memory, typed=1, seen=2), Screen("Empty", "", "今日は")
    )
    assert (out.keys, out.label) == ("ame", "type 2-3")


@pytest.mark.parametrize(
    "token, gold, keys",
    [("ガッコウ", "ガッコウ", "<F7><enter>"), ("ガッコウ", "がっこう", "<F6><enter>")],
)
def test_a_single_token_with_no_candidate_uses_katakana_or_hiragana(
    token: str, gold: str, keys: str
) -> None:
    task = make_task((gold,), (token,), 0)
    memory = Memory(typed=1, listed=True)
    assert decision(task, memory, listed(("学校",))).keys == keys


def test_a_single_token_nothing_can_produce_is_unreachable() -> None:
    task = make_task(("学校",), ("ガッコウ",), 0)
    out = decide(task, Memory(typed=1, listed=True), listed(("岳航", "がっこう")))
    assert isinstance(out, Stop) and not out.done
    assert out.reason.startswith("unreachable:")


def test_a_composition_that_disappears_without_a_commit_is_unreachable() -> None:
    out = decide(TASK, Memory(typed=2), Screen("Empty", "", ""))
    assert isinstance(out, Stop) and "vanished" in out.reason


def test_numerals_may_be_written_either_way() -> None:
    task = make_task(("三時に会う",), ("サンジ", "ニ", "アウ"), 0)
    assert accepts(task, "3時に", False)
    assert accepts(task, "3時に会う", True)
    assert not accepts(task, "4時に", False)


def test_an_ascii_underline_that_is_not_the_target_skips_the_list() -> None:
    # Space on English text commits it as typed and opens no list
    task = make_task(("Rustで書く",), ("Rust", "デ", "カク"), 0)
    out = decision(task, Memory(typed=2), composing("Rustde"))
    assert (out.keys, out.label) == ("<bs>", "clear")


def test_a_candidate_that_uses_up_the_reading_but_not_the_target_is_refused() -> None:
    # 通る typed as トオル|ル...: the candidate 通 would leave る in the target with no reading
    task = make_task(("谷を通る時",), ("タニ", "ヲ", "トオ", "ル", "トキ"), 0)
    assert accepts(task, "谷を通", False, 3)  # ル is still to be typed
    assert not accepts(task, "谷を通", False, 4)  # ル was typed with it and has been used up
    full = make_task(("思い出す",), ("オモ", "イ", "ダス"), 0)
    assert not accepts(full, "思", False, 2)  # オモ + イ typed together, い has no reading left
    assert accepts(full, "思い", False, 2)
    assert accepts(full, "思", False, 1)  # イ is still to be typed


def test_the_first_matching_candidate_must_also_fit_the_rest_of_the_reading() -> None:
    task = make_task(("組み合わせ",), ("クミ", "アワセ"), 0)
    memory = Memory(pos=0, typed=2, listed=True)
    out = decide(task, memory, listed(("組", "組み合わせ")))
    assert isinstance(out, Decision) and out.label == "pick 2"


def test_a_digit_the_ime_commits_by_itself_takes_only_its_own_token() -> None:
    task = make_task(("2R大",), ("2", "R", "ダイ"), 0)
    memory = Memory(pos=0, typed=3)
    out = decide(task, memory, Screen("Literal", "Rdai", "2"))
    assert isinstance(out, Decision)
    assert out.memory.pos == 1 and out.memory.typed == 2
