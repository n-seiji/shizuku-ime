"""Tatoeba Japanese sentences (CC BY 2.0 FR): short colloquial sentences written by volunteers.

The export has id, language, text, username, date added and date last modified. A sentence is
kept when no date on it is after the cutoff and at least one is present, so a sentence added or
edited after 2022-10 (when generated text could appear) is not used. Every sentence is its own
document.
"""

from __future__ import annotations

import bz2
import logging

from typist.corpus import Doc
from typist.fetch_http import Fetcher

URL = "https://downloads.tatoeba.org/exports/per_language/jpn/jpn_sentences_detailed.tsv.bz2"
CUTOFF_DATE = "2022-11-01"
MAX_UNPACKED = 256 * 1024 * 1024
LICENCE = "CC BY 2.0 FR (Tatoeba contributors)"
log = logging.getLogger("typist.fetch")


def unpack(raw: bytes) -> str:
    decoder = bz2.BZ2Decompressor()
    data = decoder.decompress(raw, MAX_UNPACKED + 1)
    if len(data) > MAX_UNPACKED:
        raise ValueError("tatoeba export unpacks to an unexpected size")
    return data.decode("utf-8")


def tatoeba_docs(text: str) -> list[Doc]:
    docs = []
    for line in text.split("\n"):
        cols = line.split("\t")
        if len(cols) != 6 or cols[1] != "jpn":
            continue
        ident, _lang, sentence, _user, added, modified = cols
        dates = [d[:10] for d in (added, modified) if d and d != "\\N"]
        if not dates or max(dates) >= CUTOFF_DATE:
            continue
        docs.append(
            Doc(
                "tatoeba",
                ident,
                f"sentence {ident}",
                f"https://tatoeba.org/en/sentences/show/{ident}",
                min(dates),
                LICENCE,
                (sentence,),
            )
        )
    return docs


def fetch_tatoeba(fetcher: Fetcher) -> list[Doc]:
    return tatoeba_docs(unpack(fetcher.get(URL)))
