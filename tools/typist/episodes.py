"""Cuts a sentence's typing log into episodes and tells what each one cost and why.

An episode is the run of actions from the start of a chunk until its text is committed. Its
`fix_keys` are the keys it spent above its baseline (the keys of the tokens committed in it plus
the Enter of a baseline chunk end), so the episodes of a finished sentence add up to its extra keys; the retype cost of
a sentence that did not finish goes to its stuck episode (or an `unattributed` row).

`kind` says what was wrong with the IME's output for the chunk, for the episodes that needed a
fix: `notation` when its last underline and the committed target are the same word written
differently (see kinds.py: いただきたい / 頂きたい, せーぶ / セーブ, さん / 三),
`other` when they are different words, `n-a` when the underline was the target (the cost was in
the segmentation or the list, not the text).
"""

from __future__ import annotations

import re
from collections.abc import Callable, Sequence
from dataclasses import dataclass

from imeeval.kana import key_count, to_keys

SHOWN_CANDIDATES = 8
_TYPE = re.compile(r"^type (\d+)-(\d+)$")
_PICK = re.compile(r"^pick (\d+)$")
NOTATION = "notation"
OTHER = "other"
NOT_APPLICABLE = "n-a"

SameWord = Callable[[str, str], bool]


@dataclass(frozen=True)
class Step:
    move: str
    keys: str
    marked: str
    committed: str
    candidates: tuple[str, ...]


@dataclass(frozen=True)
class Episode:
    first_type: tuple[int, int]
    last_type: tuple[int, int]
    first_output: str
    last_output: str
    candidates: tuple[str, ...]
    labels: tuple[str, ...]
    keys: int
    target: str
    complete: bool
    after_clear: bool


@dataclass(frozen=True)
class Cost:
    number: int  # 1-based; 0 for the unattributed rest
    episode: Episode | None
    path: str
    rank: str
    in_list: str
    reachable: str
    fix_keys: int
    kind: str


def _last_type(batch: Sequence[Step]) -> tuple[int, int] | None:
    for a in reversed(batch):
        if m := _TYPE.match(a.move):
            return int(m[1]), int(m[2])
    return None


def episodes_of(steps: Sequence[Step]) -> list[Episode]:
    out: list[Episode] = []
    batch: list[Step] = []
    committed = ""
    careful_until = 0
    for a in steps:
        batch.append(a)
        if a.move == "clear" and (m := _last_type(batch)):
            careful_until = max(careful_until, m[1])
        if len(a.committed) > len(committed):
            out.append(_episode(batch, a.committed[len(committed) :], True, careful_until))
            batch, committed = [], a.committed
    if batch:
        out.append(_episode(batch, "", False, careful_until))
    return out


def _episode(batch: Sequence[Step], target: str, complete: bool, careful_until: int) -> Episode:
    types = [(a, m) for a in batch if (m := _TYPE.match(a.move))]
    first, last = (types[0], types[-1]) if types else (None, None)
    ranges = [(int(m[1]), int(m[2])) if m else (0, 0) for m in (first and first[1], last and last[1])]
    listing = next((a for a in batch if a.move == "list"), None)
    return Episode(
        ranges[0],
        ranges[1],
        first[0].marked if first else "",
        last[0].marked if last else "",
        listing.candidates if listing else (),
        tuple(a.move for a in batch),
        sum(key_count(a.keys) for a in batch),
        target,
        complete,
        ranges[1][0] < careful_until,
    )


def classify(ep: Episode) -> tuple[str, str, str, str]:
    """(path, rank, in_list, reachable). `in_list` and `rank` are about the first list of the
    episode, the one opened for the chunk as typed."""
    labels = ep.labels
    in_list, rank = "na", ""
    if "list" in labels:
        after = labels[labels.index("list") + 1 :][:1]
        pick = _PICK.match(after[0]) if after else None
        in_list, rank = ("yes", pick[1]) if pick else ("no", "")
    kana = [label for label in labels if label.startswith("kana ")]
    cleared = "clear" in labels or ep.after_clear
    if not ep.complete:
        return "stuck", rank, in_list, "no"
    parts = (["pick"] if rank else []) + (["clear+retype"] if cleared else []) + kana[-1:]
    reachable = "kana" if kana else "retype" if cleared else "list"
    return "+".join(parts) or "enter", rank, in_list, reachable


def _typeless(ep: Episode) -> bool:
    return ep.last_type == (0, 0)


def kind_of(ep: Episode, same_word: SameWord) -> str:
    if not ep.complete or not ep.target or ep.last_output == ep.target:
        return NOT_APPLICABLE
    if same_word(ep.last_output, ep.target):
        return NOTATION
    return OTHER


def attribute(
    extra: int,
    steps: Sequence[Step],
    tokens: Sequence[str],
    chunk_ends: Sequence[int],
    same_word: SameWord,
) -> list[Cost]:
    """Every episode with its cost; the costs add up to `extra`. The baseline of an episode is
    the keys of its tokens, plus the Enter when it ends where the baseline plan ends a chunk."""
    costs: list[Cost] = []
    eps = episodes_of(steps)
    for n, ep in enumerate(eps, 1):
        a, b = ep.last_type
        if _typeless(ep):
            # the IME committed part of the chunk on its own; this one only commits the rest,
            # so it carries the Enter that the chunk before it was credited with
            enter = n > 1 and eps[n - 2].last_type[1] in chunk_ends
        else:
            handed_on = n < len(eps) and _typeless(eps[n])
            enter = b in chunk_ends and not handed_on
        baseline = sum(key_count(to_keys(t)) for t in tokens[a:b]) + enter
        fix = ep.keys - baseline if ep.complete else 0
        path, rank, in_list, reachable = classify(ep)
        kind = kind_of(ep, same_word) if fix else NOT_APPLICABLE
        costs.append(Cost(n, ep, path, rank, in_list, reachable, fix, kind))
    residual = extra - sum(c.fix_keys for c in costs)
    stuck = [i for i, c in enumerate(costs) if c.path == "stuck"]
    if stuck and residual:
        c = costs[stuck[-1]]
        costs[stuck[-1]] = Cost(
            c.number, c.episode, c.path, c.rank, c.in_list, c.reachable, residual, OTHER
        )
    elif residual:
        costs.append(Cost(0, None, "unattributed", "", "na", "", residual, OTHER))
    return costs


def kind_totals(costs: Sequence[Cost]) -> tuple[int, int]:
    """(notation extra, other extra) of one sentence's costs."""
    notation = sum(c.fix_keys for c in costs if c.kind == NOTATION)
    return notation, sum(c.fix_keys for c in costs) - notation
