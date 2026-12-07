"""How the typist corrects, as pure functions of what is on the screen. No I/O.

`decide` gets the fixed `Task`, what the typist remembers (`Memory`) and the `Screen` after the
keys pressed so far, and returns the next keys (or a `Stop`). The moves, live conversion only:

 1. type 1 to 3 reading tokens (the chunk size comes from the sentence's seed);
 2. the underline continues the target: Enter;
 3. otherwise Space for the list (not when the underline is plain ASCII: Space would commit
    that English text as typed, so the chunk is corrected as in 4); the first candidate that continues the target is picked with
    Space + a digit (ranks 2 to 9), Enter (rank 1) or Space presses (rank 10 and more);
 4. no such candidate: Backspace the chunk away and type it again one token at a time, doing
    2 and 3 for each token;
 5. a single token with no candidate: F7 (katakana) or F6 (hiragana) when that is the target.

A candidate is taken only if it can render the whole reading of the chunk (`covers_reading`:
`を` for をきて would drop きて on commit) and the text also leaves a rest of the target that the tokens not yet read
can spell (`accepts(..., end)`): one that leaves kana the reading no longer has (思 for オモイ) is refused.

"Continues the target" is a prefix test: committed + text must be the start of a gold sentence
(the whole gold for the last chunk), numerals written either way. The simulator does not say which reading a candidate
covers, so nothing is cut out of a candidate. Progress is the growth of `committed`: when it
grows, the chunk that was open is done.
"""

from __future__ import annotations

import random
from dataclasses import dataclass, replace

from imeeval.kana import hira, key_count, to_keys
from imeeval.notation import is_equivalent

MARKS = "、。？！"
MAX_CHUNK = 3
DIGIT_MAX_RANK = 9


@dataclass(frozen=True)
class Task:
    golds: tuple[str, ...]
    tokens: tuple[str, ...]
    keys: tuple[str, ...]  # the romaji of each token
    chunk_ends: tuple[int, ...]  # the token index where each baseline chunk ends

    @property
    def minimal_keys(self) -> int:
        return sum(key_count(k) for k in self.keys) + len(self.chunk_ends)


@dataclass(frozen=True)
class Screen:
    phase: str  # Empty | Composing | Converting | Reverted | Transliterated
    marked: str
    committed: str
    candidates: tuple[str, ...] = ()  # only when the last key opened the list
    selected: int | None = None


EMPTY = Screen("Empty", "", "")


@dataclass(frozen=True)
class Memory:
    pos: int = 0  # tokens whose text is committed
    typed: int = 0  # tokens typed into the open composition
    seen: int = 0  # length of `committed` the last time it was looked at
    listed: bool = False  # Space was pressed for this composition
    clearing: bool = False  # the composition is being backspaced away
    careful_until: int = 0  # one token at a time while pos is below this


@dataclass(frozen=True)
class Decision:
    keys: str  # appended to the key line
    label: str
    memory: Memory


@dataclass(frozen=True)
class Stop:
    reason: str  # "done" | "unreachable:<why>"
    memory: Memory

    @property
    def done(self) -> bool:
        return self.reason == "done"


def make_task(golds: tuple[str, ...], tokens: tuple[str, ...], seed: int) -> Task:
    return Task(
        golds, tokens, tuple(to_keys(t) for t in tokens), chunk_ends(tokens, seed)
    )


def chunk_ends(tokens: tuple[str, ...], seed: int) -> tuple[int, ...]:
    """Where a person who types 1 to 3 tokens and presses Enter would stop; one `random()` draw
    per chunk. A mark token never starts a chunk."""
    rng = random.Random(seed)
    ends: list[int] = []
    pos = 0
    while pos < len(tokens):
        end = min(len(tokens), pos + 1 + int(rng.random() * MAX_CHUNK))
        while end < len(tokens) and all(c in MARKS for c in tokens[end]):
            end += 1
        ends.append(end)
        pos = end
    return tuple(ends)


def accepts(task: Task, text: str, final: bool, end: int | None = None) -> bool:
    """Whether `text` (committed + a candidate) continues a gold; a final chunk must complete it.
    Numerals may be written either way (十時 / 10時), as in the dogfood score.

    With `end` (the number of tokens the text would have consumed) a non-final text must also
    leave a rest of the gold that the unread tokens can spell: a candidate that ends before the
    reading does (思 for オモイ, 組 for クミ, 通 for トオル) leaves kana the reading no longer
    has, and is refused."""
    if final or end is None:
        return any(_continues(g, text, final) for g in task.golds)
    rest = hira("".join(task.tokens[end:]))
    return any(
        _continues(g, text, False) and _rest_fits(_remainders(g, text), rest)
        for g in task.golds
    )


def _is_kana(c: str) -> bool:
    # ヶ / ヵ (3ヶ月) are read か / が / こ, so they count as other characters, not kana
    return "ぁ" <= c <= "ゔ" or "ァ" <= c <= "ヴ" or c == "ー"


def covers_reading(candidate: str, reading: str) -> bool:
    """Whether `candidate` can be a rendering of the whole `reading`, not a part of it. Each kana
    of the candidate stands for itself (hiragana and katakana equal, ー as typed); each run of
    other characters (kanji, digits, letters, symbols) stands for one or more reading characters.
    Picking a candidate that covers only the start of the reading drops the rest on commit.
    A kanji run of the wrong length passes (を着 for ヲキテ): the length of a run is not known."""
    cand, read = hira(candidate), hira(reading)
    runs: list[str] = []  # a kana character, or "" for a run of other characters
    for i, c in enumerate(cand):
        if _is_kana(c):
            runs.append(c)
        elif i == 0 or _is_kana(cand[i - 1]):
            runs.append("")
    reach = {0}  # reading positions a match of the pattern so far can end at
    for run in runs:
        nxt: set[int] = set()
        for at in reach:
            if run:
                if at < len(read) and read[at] == run:
                    nxt.add(at + 1)
            else:
                nxt.update(range(at + 1, len(read) + 1))
        reach = nxt
    return bool(runs) and len(read) in reach


def _remainders(gold: str, text: str) -> list[str]:
    if gold.startswith(text):
        return [gold[len(text) :]]
    return [gold[n:] for n in range(1, len(gold)) if is_equivalent(text, gold[:n])]


def _kana_lead(text: str) -> str:
    """The run of kana at the start of `text`, as hiragana."""
    n = 0
    while n < len(text) and ("ぁ" <= text[n] <= "ヿ"):
        n += 1
    return hira(text[:n])


def _rest_fits(remainders: list[str], rest: str) -> bool:
    return any(rest.startswith(_kana_lead(r)) for r in remainders)


def _continues(gold: str, text: str, final: bool) -> bool:
    if final:
        return is_equivalent(text, gold)
    if gold.startswith(text) and len(gold) > len(text):
        return True
    return any(is_equivalent(text, gold[:n]) for n in range(1, len(gold)))


def _compatible(task: Task, committed: str) -> bool:
    """Whether the committed text is the start of a gold, or all of it."""
    return (
        not committed
        or accepts(task, committed, False)
        or accepts(task, committed, True)
    )


def _baseline_end(task: Task, pos: int) -> int:
    return min(e for e in task.chunk_ends if e > pos)


def _settle(task: Task, memory: Memory, screen: Screen) -> Memory:
    """Committed text that grew means the open chunk is done, unless the composition is still
    open: then a digit the IME committed by itself (`2` of `2R`) took its token with it and the
    rest of the chunk is still being typed."""
    if len(screen.committed) == memory.seen:
        return memory
    delta = screen.committed[memory.seen :]
    if screen.phase != "Empty":
        done = 0
        for token in task.tokens[memory.pos : memory.pos + memory.typed]:
            if not (token.isdigit() and delta.startswith(token)):
                break
            delta, done = delta[len(token) :], done + 1
        if done and not delta:
            return replace(
                memory,
                pos=memory.pos + done,
                typed=memory.typed - done,
                seen=len(screen.committed),
            )
    return replace(
        memory,
        pos=memory.pos + memory.typed,
        typed=0,
        seen=len(screen.committed),
        listed=False,
        clearing=False,
    )


def pick_keys(rank: int) -> str:
    """The keys that choose candidate `rank` (1-based) when the list was just opened by Space.
    Digits work only once the panel is open, which the second Space does."""
    if rank == 1:
        return "<enter>"
    if rank <= DIGIT_MAX_RANK:
        return f"<space>{rank}"
    return "<space>" * (rank - 1) + "<enter>"


def _begin(task: Task, memory: Memory) -> Decision:
    goal = (
        1
        if memory.pos < memory.careful_until
        else _baseline_end(task, memory.pos) - memory.pos
    )
    end = memory.pos + goal
    return Decision(
        "".join(task.keys[memory.pos : end]),
        f"type {memory.pos}-{end}",
        replace(memory, typed=goal, listed=False),
    )


def _fallback(
    task: Task, memory: Memory, screen: Screen, final: bool, end: int
) -> Decision | Stop:
    if memory.typed > 1:
        return Decision("<bs>", "clear", replace(memory, clearing=True, listed=False))
    token = task.tokens[memory.pos]
    for key, text in (("<F7>", token), ("<F6>", hira(token))):
        if accepts(task, screen.committed + text, final, end):
            return Decision(key + "<enter>", "kana " + key[1:-1], memory)
    return Stop("unreachable:no candidate or kana form", memory)


def decide(task: Task, memory: Memory, screen: Screen) -> Decision | Stop:
    memory = _settle(task, memory, screen)
    if not _compatible(task, screen.committed):
        return Stop("unreachable:committed text left the target", memory)
    if memory.pos == len(task.tokens):
        if accepts(task, screen.committed, True):
            return Stop("done", memory)
        return Stop("unreachable:final text is not the target", memory)
    if memory.typed == 0:
        return _begin(task, memory)
    if memory.clearing:
        if screen.phase != "Empty":
            return Decision("<bs>", "clear", memory)
        retry = replace(
            memory, typed=0, clearing=False, careful_until=memory.pos + memory.typed
        )
        return _begin(task, retry)
    if screen.phase == "Empty":
        return Stop("unreachable:composition vanished", memory)
    end = memory.pos + memory.typed
    final = end == len(task.tokens)
    reading = "".join(task.tokens[memory.pos : end])
    if not memory.listed:
        if covers_reading(screen.marked, reading) and accepts(
            task, screen.committed + screen.marked, final, end
        ):
            return Decision("<enter>", "enter", memory)
        if (
            screen.marked and screen.marked.isascii()
        ):  # Space would commit English as typed, with no list
            return _fallback(task, memory, screen, final, end)
        return Decision("<space>", "list", replace(memory, listed=True))
    for rank, candidate in enumerate(screen.candidates, 1):
        if covers_reading(candidate, reading) and accepts(
            task, screen.committed + candidate, final, end
        ):
            return Decision(pick_keys(rank), f"pick {rank}", memory)
    return _fallback(task, memory, screen, final, end)
