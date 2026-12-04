"""The driver against a small model of the simulator (a conversion table, no binary)."""

from dataclasses import dataclass, field

from imeeval.kana import hira
from imeeval.simulator import Step, VerboseRun, split_steps

from typist.driver import key_cap, screen_of, type_all, type_sentence
from typist.strategy import Task, make_task


@dataclass
class FakeIme:
    """Live conversion by table: the typed romaji decides the underline and the list."""

    table: dict[str, tuple[str, tuple[str, ...]]]
    kana: dict[str, str] = field(default_factory=dict)
    calls: list[str] = field(default_factory=list)

    def __call__(self, line: str) -> VerboseRun:
        self.calls.append(line)
        assert line.startswith("<live>")
        committed, typed, phase, window, selected = "", "", "Empty", False, 0
        cands: tuple[str, ...] = ()
        steps: list[Step] = []
        for token in split_steps(line[len("<live>") :]):
            shown = ()
            if token == "<space>" and phase == "Composing":
                phase, window, selected = "Converting", False, 0
                cands = self.table.get(typed, (typed, (typed,)))[1]
                shown = cands
            elif token == "<space>" and phase == "Converting":
                window, selected = True, min(selected + 1, len(cands) - 1)
            elif token.isdigit() and phase == "Converting" and window:
                committed, typed, phase = committed + cands[int(token) - 1], "", "Empty"
            elif token == "<enter>" and phase == "Converting":
                committed, typed, phase = committed + cands[selected], "", "Empty"
            elif token == "<enter>" and phase in ("Composing", "Transliterated"):
                committed += self._marked(typed, phase)
                typed, phase = "", "Empty"
            elif token == "<bs>":
                typed = typed if phase == "Converting" else ""
                phase = "Reverted" if phase == "Converting" else "Empty"
            elif token in ("<F7>", "<F6>"):
                phase = "Transliterated"
                self._kana = token
            elif not token.startswith("<"):
                typed, phase = typed + token, "Composing"
            marked = self._marked(typed, phase, selected, cands)
            raw = (
                f"Converting {{ selected: {selected}, window: {str(window).lower()} }}"
                if phase == "Converting"
                else phase
            )
            steps.append(Step(token, marked, committed, False, shown, raw))
        return VerboseRun(tuple(steps), committed, "", False, False)

    _kana = "<F7>"

    def _marked(
        self, typed: str, phase: str, selected: int = 0, cands: tuple[str, ...] = ()
    ) -> str:
        if phase == "Converting":
            return cands[selected]
        if phase == "Transliterated":
            katakana = self.kana.get(typed, typed)
            return katakana if self._kana == "<F7>" else hira(katakana)
        if phase == "Reverted":
            return typed
        return self.table.get(typed, (typed, ()))[0]


def task(
    golds: tuple[str, ...], tokens: tuple[str, ...], ends: tuple[int, ...]
) -> Task:
    made = make_task(golds, tokens, 0)
    return Task(made.golds, made.tokens, made.keys, ends)


EASY = FakeIme({"kyouha": ("今日は", ("今日は", "強は")), "ame": ("雨", ("雨", "飴"))})


def test_a_sentence_the_engine_gets_right_costs_nothing_extra() -> None:
    t = task(("今日は雨",), ("キョウ", "ハ", "アメ"), (2, 3))
    typing = type_sentence(t, EASY)
    assert typing.status == "done"
    assert typing.keys == "kyouha<enter>ame<enter>"
    assert typing.spent == t.minimal_keys


def test_every_decision_replays_the_whole_line_from_live() -> None:
    ime = FakeIme({"kyouha": ("今日は", ("今日は",)), "ame": ("雨", ("雨",))})
    type_sentence(task(("今日は雨",), ("キョウ", "ハ", "アメ"), (2, 3)), ime)
    assert ime.calls == [
        "<live>kyouha",
        "<live>kyouha<enter>",
        "<live>kyouha<enter>ame",
        "<live>kyouha<enter>ame<enter>",
    ]


def test_a_wrong_underline_is_fixed_from_the_list_with_a_digit() -> None:
    ime = FakeIme({"ame": ("飴", ("飴", "雨", "天"))})
    t = task(("雨",), ("アメ",), (1,))
    typing = type_sentence(t, ime)
    assert typing.status == "done"
    assert typing.keys == "ame<space><space>2"
    assert [a.label for a in typing.actions] == ["type 0-1", "list", "pick 2"]
    assert typing.spent - t.minimal_keys == 2  # Space, Space, 2 instead of Enter


def test_a_chunk_without_the_target_is_typed_again_one_token_at_a_time() -> None:
    ime = FakeIme(
        {
            "kyouha": ("強は", ("強は", "きょうは")),
            "kyou": ("今日", ("今日", "強")),
            "ha": ("は", ("は",)),
        }
    )
    t = task(("今日は",), ("キョウ", "ハ"), (2,))
    typing = type_sentence(t, ime)
    assert typing.status == "done"
    assert typing.keys == "kyouha<space><bs><bs>kyou<enter>ha<enter>"
    assert [a.label for a in typing.actions] == [
        "type 0-2",
        "list",
        "clear",
        "clear",
        "type 0-1",
        "enter",
        "type 1-2",
        "enter",
    ]


def test_a_single_token_is_finished_with_katakana_when_no_candidate_matches() -> None:
    ime = FakeIme({"gakkou": ("学校", ("学校",))}, kana={"gakkou": "ガッコウ"})
    t = task(("ガッコウ",), ("ガッコウ",), (1,))
    typing = type_sentence(t, ime)
    assert typing.status == "done"
    assert typing.keys == "gakkou<space><F7><enter>"


def test_a_token_nothing_can_make_is_unreachable_and_keeps_the_committed_count() -> (
    None
):
    ime = FakeIme({"ame": ("飴", ("飴",))})
    typing = type_sentence(task(("雨",), ("アメ",), (1,)), ime)
    assert (typing.status, typing.pos) == ("unreachable", 0)


def test_past_the_key_cap_the_sentence_is_given_up() -> None:
    ime = FakeIme({"ame": ("飴", ("飴",))})
    t = task(("雨",), ("アメ",), (1,))
    typing = type_sentence(t, ime, cap=3)
    assert typing.status == "gave_up" and typing.spent > 3


def test_the_default_cap_grows_with_the_sentence() -> None:
    short = task(("雨",), ("アメ",), (1,))
    longer = task(("今日は雨",), ("キョウ", "ハ", "アメ"), (2, 3))
    assert key_cap(short) < key_cap(longer)


def test_screen_of_reads_the_phase_name_and_the_selected_index() -> None:
    run = EASY("<live>ame<space><space>")
    screen = screen_of(run)
    assert (screen.phase, screen.selected, screen.committed) == ("Converting", 1, "")


def test_type_all_keeps_the_order_of_the_tasks() -> None:
    tasks = [task(("雨",), ("アメ",), (1,)), task(("今日は",), ("キョウ", "ハ"), (2,))]
    progress: list[int] = []
    results = type_all(tasks, EASY, 2, lambda done, total: progress.append(done))
    assert [r.keys for r in results] == ["ame<enter>", "kyouha<enter>"]
    assert progress == [1, 2]


def test_the_list_a_space_opened_is_kept_on_that_action() -> None:
    ime = FakeIme({"ame": ("飴", ("飴", "雨", "天"))})
    typing = type_sentence(task(("雨",), ("アメ",), (1,)), ime)
    listed = [a for a in typing.actions if a.label == "list"]
    assert [a.candidates for a in listed] == [("飴", "雨", "天")]
    assert all(a.candidates == () for a in typing.actions if a.label != "list")
