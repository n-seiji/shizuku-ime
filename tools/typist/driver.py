"""Runs the strategy against the simulator by replay.

The simulator cannot be resumed, so at every decision the whole key line so far is played again
from `<live>` with `--simulate` (the same keys always give the same output; see
imeeval/simulator.py). `--simulate-file` is not used here: it prints only the committed and the
underlined text, not the candidate list the strategy needs. One sentence is one process per
decision; sentences are independent (a fresh process has no context and no memory), so they run
on several threads.
"""

from __future__ import annotations

import re
from collections.abc import Callable, Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass

from imeeval.kana import key_count
from imeeval.simulator import VerboseRun

from typist.strategy import EMPTY, Decision, Memory, Screen, Task, decide

Simulate = Callable[[str], VerboseRun]

PREFIX = "<live>"
_PHASE_NAME = re.compile(r"[A-Za-z]+")
_SELECTED = re.compile(r"selected: (\d+)")
CAP_FACTOR = 4
CAP_SLACK = 20


@dataclass(frozen=True)
class Action:
    n: int
    label: str
    keys: str
    phase: str  # the phase after the keys, as its bare name
    marked: str
    committed: str
    candidates: tuple[str, ...] = ()  # the list the keys opened, empty otherwise


@dataclass(frozen=True)
class Typing:
    status: str  # done | gave_up | unreachable
    reason: str
    keys: str  # the key line after `<live>`
    actions: tuple[Action, ...]
    committed: str
    pos: int  # tokens committed when the typing stopped

    @property
    def spent(self) -> int:
        return key_count(self.keys)


def key_cap(task: Task) -> int:
    return CAP_FACTOR * task.minimal_keys + CAP_SLACK


def screen_of(run: VerboseRun) -> Screen:
    step = run.steps[-1]
    name = _PHASE_NAME.match(step.phase)
    picked = _SELECTED.search(step.phase)
    return Screen(
        name[0] if name else step.phase,
        step.marked,
        step.committed,
        step.candidates,
        int(picked[1]) if picked else None,
    )


def type_sentence(task: Task, simulate: Simulate, cap: int | None = None) -> Typing:
    limit = key_cap(task) if cap is None else cap
    memory, screen = Memory(), EMPTY
    line = ""
    actions: list[Action] = []
    while True:
        outcome = decide(task, memory, screen)
        if not isinstance(outcome, Decision):
            status = "done" if outcome.done else "unreachable"
            reason = "" if outcome.done else outcome.reason.split(":", 1)[1]
            return Typing(
                status,
                reason,
                line,
                tuple(actions),
                screen.committed,
                outcome.memory.pos,
            )
        line += outcome.keys
        memory = outcome.memory
        if key_count(line) > limit:
            return Typing(
                "gave_up", "key cap", line, tuple(actions), screen.committed, memory.pos
            )
        screen = screen_of(simulate(PREFIX + line))
        actions.append(
            Action(
                len(actions) + 1,
                outcome.label,
                outcome.keys,
                screen.phase,
                screen.marked,
                screen.committed,
                screen.candidates,
            )
        )


def type_all(
    tasks: Sequence[Task],
    simulate: Simulate,
    jobs: int,
    on_done: Callable[[int, int], None] = lambda done, total: None,
) -> list[Typing]:
    results: list[Typing | None] = [None] * len(tasks)

    def work(index: int) -> None:
        results[index] = type_sentence(tasks[index], simulate)

    with ThreadPoolExecutor(max_workers=jobs) as pool:
        for finished, _ in enumerate(pool.map(work, range(len(tasks))), 1):
            on_done(finished, len(tasks))
    return [r for r in results if r is not None]
