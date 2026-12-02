"""The score: extra keys over minimal keys, summed over sentences (not a mean of ratios).

Minimal keys of a sentence are the romaji keys of its tokens plus one Enter per baseline chunk
(the chunks a person who types 1 to 3 tokens at a time would press, from the seed). Extra keys
are everything else the typist pressed: Space, digits, Backspace, F6/F7, and the typing and
Enters again after a correction.

A sentence that is not finished (`gave_up`: past the key cap, `unreachable`: no move gets the
target) is still scored, at retype cost as in tools/dogfood: the keys pressed so far, minus
the minimal keys of the part that was committed, plus the keys of the stuck token and one more.
It counts as if the rest of the sentence were typed without trouble.
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass

from imeeval.kana import key_count

from typist.driver import Typing
from typist.strategy import Task


@dataclass(frozen=True)
class Score:
    status: str
    minimal: int
    spent: int
    extra: int


@dataclass(frozen=True)
class Totals:
    sentences: int
    done: int
    gave_up: int
    unreachable: int
    minimal: int
    extra: int

    @property
    def ratio(self) -> float:
        return self.extra / self.minimal if self.minimal else 0.0


def _minimal_through(task: Task, pos: int) -> int:
    return sum(key_count(k) for k in task.keys[:pos]) + sum(
        e <= pos for e in task.chunk_ends
    )


def score_sentence(task: Task, typing: Typing) -> Score:
    minimal, spent = task.minimal_keys, typing.spent
    if typing.status == "done":
        return Score("done", minimal, spent, spent - minimal)
    stuck = min(typing.pos, len(task.keys) - 1)
    retype = key_count(task.keys[stuck]) + 1
    extra = spent - _minimal_through(task, typing.pos) + retype
    return Score(typing.status, minimal, spent, extra)


def totals(scores: Sequence[Score]) -> Totals:
    return Totals(
        len(scores),
        sum(s.status == "done" for s in scores),
        sum(s.status == "gave_up" for s in scores),
        sum(s.status == "unreachable" for s in scores),
        sum(s.minimal for s in scores),
        sum(s.extra for s in scores),
    )
