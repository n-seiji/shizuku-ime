"""Documents, and the choice of typable sentences out of them. Pure: no network, no files.

A `Doc` is one fetched document (an article, a speech, a work, a sentence) as paragraphs of
plain text. `select` turns the documents of one source into sentence rows: split at 。？！ (a
closing 」』） stays with its sentence), keep 8 to 60 characters that the typist can type
(prepare.py's `check_text`) and that are mostly Japanese, drop headings and URLs, dedupe, cap per
document and per source. Every random choice comes from a hash of the seed and the ids, so the
same documents and seed always give the same rows.
"""

from __future__ import annotations

import hashlib
import random
from collections.abc import Iterable, Sequence
from dataclasses import dataclass

from typist.prepare import check_text, normalize

TERMINATORS = "。？！"
CLOSERS = "」』）"
MIN_CHARS = 8
MAX_CHARS = 60
MIN_JAPANESE_SHARE = 0.6
NOT_TEXT = ("http", "www.", "://", "ISBN", "@", "ウィキニュース")


@dataclass(frozen=True)
class Doc:
    source: str
    doc_id: str  # unique within the source
    title: str
    url: str
    date: str  # ISO date, "" when unknown
    licence: str
    paragraphs: tuple[str, ...]


@dataclass(frozen=True)
class Row:
    sid: str  # <source>-<8 hex of the text's hash>
    source: str
    doc: str  # <source>:<doc_id>, the unit of the dev / held-out split
    date: str
    licence: str
    text: str


def stable_int(*parts: object) -> int:
    digest = hashlib.sha256("\x1f".join(str(p) for p in parts).encode()).digest()
    return int.from_bytes(digest[:8], "big")


def split_sentences(paragraph: str) -> list[str]:
    """Sentences that end in 。？！ (with the closing brackets after it); a tail without a
    terminator is a fragment and is dropped."""
    out: list[str] = []
    start = 0
    i = 0
    while i < len(paragraph):
        if paragraph[i] in TERMINATORS:
            j = i + 1
            while j < len(paragraph) and paragraph[j] in TERMINATORS + CLOSERS:
                j += 1
            out.append(paragraph[start:j].strip())
            start = i = j
        else:
            i += 1
    return [s for s in out if s]


def _is_japanese(c: str) -> bool:
    return "ぁ" <= c <= "ゟ" or "ァ" <= c <= "ヿ" or "一" <= c <= "鿿" or c == "々"


def balanced(text: str) -> bool:
    return text.count("「") == text.count("」") and text.count("（") == text.count("）")


def usable(text: str) -> str | None:
    """The sentence as the typist would get it (normalised), None when it must not be used."""
    s = normalize(text)
    if not MIN_CHARS <= len(s) <= MAX_CHARS:
        return None
    if check_text(s) is not None or any(n in s for n in NOT_TEXT):
        return None
    if sum(_is_japanese(c) for c in s) < MIN_JAPANESE_SHARE * len(s):
        return None
    if s[0] in "」）、。？！・：" or s[-1] not in TERMINATORS + CLOSERS:
        return None
    return s if balanced(s) else None


def doc_sentences(doc: Doc) -> list[str]:
    """The usable sentences of a document in text order, without repeats."""
    seen: set[str] = set()
    out: list[str] = []
    for paragraph in doc.paragraphs:
        for sentence in split_sentences(paragraph):
            s = usable(sentence)
            if s and s not in seen:
                seen.add(s)
                out.append(s)
    return out


def _sample(items: Sequence[str], n: int, rng: random.Random) -> list[str]:
    if len(items) <= n:
        return list(items)
    keep = set(rng.sample(range(len(items)), n))
    return [x for i, x in enumerate(items) if i in keep]


def select(docs: Iterable[Doc], seed: int, doc_cap: int, source_cap: int) -> list[Row]:
    """Rows of one source: at most `doc_cap` per document, `source_cap` in all (a random sample
    over the documents' picks, so no document dominates)."""
    picked: list[Row] = []
    seen: set[str] = set()
    for doc in sorted(docs, key=lambda d: d.doc_id):
        fresh = [s for s in doc_sentences(doc) if s not in seen]
        rng = random.Random(stable_int(seed, doc.source, doc.doc_id))
        for s in _sample(fresh, doc_cap, rng):
            seen.add(s)
            picked.append(
                Row(
                    f"{doc.source}-{hashlib.sha1(s.encode()).hexdigest()[:8]}",
                    doc.source,
                    f"{doc.source}:{doc.doc_id}",
                    doc.date,
                    doc.licence,
                    s,
                )
            )
    if len(picked) > source_cap:
        rng = random.Random(stable_int(seed, "source"))
        keep = set(rng.sample(range(len(picked)), source_cap))
        picked = [r for i, r in enumerate(picked) if i in keep]
    return picked
