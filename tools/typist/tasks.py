"""The task a sentence of the input becomes (its seed decides the baseline chunks)."""

from __future__ import annotations

from typist.inputs import SentenceInput
from typist.strategy import Task, make_task

SEED_STRIDE = 1000
SEED_OFFSET_STRIDE = 1_000_003


def task_for(sentence: SentenceInput, seed_offset: int) -> Task:
    seed = (
        sentence.seed * SEED_STRIDE
        + sentence.sentence
        + seed_offset * SEED_OFFSET_STRIDE
    )
    return make_task(sentence.golds, sentence.tokens, seed)
