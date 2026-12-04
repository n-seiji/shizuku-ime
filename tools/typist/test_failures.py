"""Cutting a sentence's actions into episodes and classifying each one."""

from __future__ import annotations

from pathlib import Path

import pytest
from imeeval import runstore

from typist import episodes, failures
from typist.episodes import Step, episodes_of

ACTION_COLUMNS = ("id", "n", "move", "keys", "phase", "marked", "committed", "candidates")


def act(move: str, keys: str, marked: str, committed: str, candidates: str = "") -> Step:
    return Step(move, keys, marked, committed, tuple(candidates.split("|")) if candidates else ())


@pytest.fixture(autouse=True)
def plain_normalizer(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(failures, "sudachi_same_word", lambda: lambda a, b: a == b)


def test_a_plain_enter_is_not_a_failure() -> None:
    (ep,) = episodes_of([act("type 0-2", "kyouha", "今日は", ""), act("enter", "<enter>", "", "今日は")])
    assert episodes.classify(ep) == ("enter", "", "na", "list")


def test_a_pick_from_the_first_list_has_its_rank_and_the_target() -> None:
    (ep,) = episodes_of(
        [
            act("type 0-1", "kyou", "強", ""),
            act("list", "<space>", "", "", "強|今日|京"),
            act("pick 2", "<space>2", "", "今日"),
        ]
    )
    assert episodes.classify(ep) == ("pick", "2", "yes", "list")
    assert (ep.target, ep.first_output, ep.candidates[0]) == ("今日", "強", "強")


def test_a_chunk_with_no_good_candidate_is_cleared_and_retyped_one_token_at_a_time() -> None:
    eps = episodes_of(
        [
            act("type 0-2", "ab", "えび", ""),
            act("list", "<space>", "", "", "エビ|海老"),
            act("clear", "<bs>", "", ""),
            act("type 0-1", "a", "あ", ""),
            act("enter", "<enter>", "", "あ"),
            act("type 1-2", "b", "び", "あ"),
            act("enter", "<enter>", "", "あび"),
        ]
    )
    assert [episodes.classify(e)[0] for e in eps] == ["clear+retype", "clear+retype"]
    assert episodes.classify(eps[0])[2] == "no"


def test_an_unfinished_episode_is_stuck_and_unreachable() -> None:
    (ep,) = episodes_of([act("type 0-1", "a", "あ", ""), act("list", "<space>", "", "", "あ")])
    assert episodes.classify(ep) == ("stuck", "", "no", "no")


def test_main_writes_the_tsv_with_target_and_first_output(tmp_path: Path) -> None:
    run = tmp_path / "run"
    run.mkdir()
    inp = tmp_path / "in.tsv"
    inp.write_text("wp\tverified-reading\twhole\t1\t今日は\tキョウ|ハ\n", encoding="utf-8")
    runstore.write_summary(run / "summary.tsv", [("input_path", str(inp))])
    runstore.write_table(
        run / "sentences.tsv",
        ("id", "scene", "aspect", "status", "reason", "minimal", "spent", "extra", "keys", "want", "got"),
        [("1.1", "wp", "x", "done", "", 9, 12, 3, "k", "今日は", "今日は")],
    )
    rows = [
        ("1.1", 1, "type 0-2", "kyouha", "", "強は", "", ""),
        ("1.1", 2, "list", "<space>", "", "", "", "強は|今日は"),
        ("1.1", 3, "pick 2", "<space>2", "", "", "今日は", ""),
    ]
    runstore.write_table(run / "actions.tsv", ACTION_COLUMNS, rows)
    assert failures.main([str(run)]) == 0
    row, rest = runstore.read_table(run / "failures.tsv")
    assert (rest["path"], rest["fix_keys"]) == ("unattributed", "1")  # 3 extra keys, 2 explained
    assert (row["source"], row["target"], row["first_output"], row["rank"], row["reading"]) == ("wp", "今日は", "強は", "2", "キョウハ")
    assert row["typed_reading"] == "キョウハ"
    assert row["fix_keys"] == "2"  # Space and the digit; the Enter is replaced by the pick


def test_a_run_made_without_text_is_refused(tmp_path: Path, caplog: pytest.LogCaptureFixture) -> None:
    run = tmp_path / "run"
    run.mkdir()
    inp = tmp_path / "in.tsv"
    inp.write_text("wp\tv\twhole\t1\tあ\tア\n", encoding="utf-8")
    runstore.write_summary(run / "summary.tsv", [("input_path", str(inp))])
    runstore.write_table(
        run / "sentences.tsv",
        ("id", "scene", "aspect", "status", "reason", "minimal", "spent", "extra", "keys", "want", "got"),
        [("1.1", "wp", "x", "done", "", 3, 5, 2, "k", "", "")],
    )
    runstore.write_table(run / "actions.tsv", ACTION_COLUMNS, [("1.1", 1, "type 0-1", "a", "", "", "", "")])
    assert failures.main([str(run)]) == 2


def test_the_fix_keys_of_a_sentence_add_up_to_its_extra_keys(tmp_path: Path) -> None:
    run = tmp_path / "run"
    run.mkdir()
    inp = tmp_path / "in.tsv"
    inp.write_text("wp\tv\twhole\t1\t今日は雨\tキョウ|ハ|アメ\n", encoding="utf-8")
    runstore.write_summary(run / "summary.tsv", [("input_path", str(inp))])
    runstore.write_table(
        run / "sentences.tsv",
        ("id", "scene", "aspect", "status", "reason", "minimal", "spent", "extra", "keys", "want", "got"),
        [("1.1", "wp", "x", "unreachable", "r", 10, 12, 9, "k", "今日は雨", "今日は")],
    )
    rows = [
        ("1.1", 1, "type 0-1", "kyou", "", "今日", "", ""),
        ("1.1", 2, "enter", "<enter>", "", "", "今日", ""),
        ("1.1", 3, "type 1-2", "ha", "", "は", "今日", ""),
        ("1.1", 4, "list", "<space>", "", "", "今日", "は"),
    ]
    runstore.write_table(run / "actions.tsv", ACTION_COLUMNS, rows)
    assert failures.main([str(run)]) == 0
    got = runstore.read_table(run / "failures.tsv")
    assert sum(int(r["fix_keys"]) for r in got) == 9
    assert "stuck" in [r["path"] for r in got]


def test_a_difference_in_writing_only_is_a_notation_kind_and_another_word_is_other() -> None:
    def kind(shown: str, target: str) -> str:
        (ep,) = episodes_of(
            [act("type 0-1", "k", shown, ""), act("list", "<space>", "", "", f"{shown}|{target}"), act("pick 2", "<space>2", "", target)]
        )
        words = {"頂きたい": "いただきたい"}
        return episodes.kind_of(ep, lambda a, b: words.get(a, a) == words.get(b, b))

    assert kind("いただきたい", "頂きたい") == "notation"
    assert kind("顕彰", "検証") == "other"
    assert kind("検証", "検証") == "n-a"


def test_a_digit_committed_mid_chunk_leaves_no_negative_episode_and_the_costs_still_add_up() -> None:
    steps = [
        act("type 0-3", "2Rdai", "Rだい", "2"),
        act("enter", "<enter>", "", "2R大"),
    ]
    costs = episodes.attribute(0, steps, ("2", "R", "ダイ"), (3,), lambda a, b: a == b)
    assert [c.fix_keys for c in costs] == [0, 0]
    assert [c.kind for c in costs] == [episodes.NOT_APPLICABLE, episodes.NOT_APPLICABLE]
    extra = 2  # a sentence that spent two more keys than its baseline
    costs = episodes.attribute(extra, steps, ("2", "R", "ダイ"), (3,), lambda a, b: a == b)
    assert sum(c.fix_keys for c in costs) == extra
    assert all(c.fix_keys >= 0 for c in costs)
