"""Kokkai (国会会議録検索システム) speeches through the NDL API: spoken register, 2005 to 2021.

One request per (year, committee) pair, 30 speeches each, taken from a seeded position in that
year's list. The speaker prefix (`○委員長（…）　`) and the stage directions in （） are removed.
"""

from __future__ import annotations

import json
import logging
import re
from urllib.parse import urlencode

from typist.corpus import Doc, stable_int
from typist.fetch_http import BudgetError, FetchError, Fetcher

API = "https://kokkai.ndl.go.jp/api/speech"
YEARS = (2005, 2007, 2009, 2011, 2013, 2015, 2017, 2019, 2021)
MEETINGS = (
    "予算委員会",
    "厚生労働委員会",
    "文部科学委員会",
    "総務委員会",
    "法務委員会",
    "外務委員会",
    "国土交通委員会",
    "農林水産委員会",
)
PAGE = 30
POSITIONS = 12
LICENCE = "NDL Kokkai system terms of use (reuse with attribution; terms not re-checked by this tool)"
_PREFIX = re.compile(r"^○[^　\s]*[　\s]+")
_STAGE = re.compile(r"[（(][^）)]*[）)]")
log = logging.getLogger("typist.fetch")


def clean_speech(speech: str) -> list[str]:
    """Paragraphs of a speech without the speaker prefix and the （…） remarks."""
    out = []
    for i, line in enumerate(speech.replace("\r\n", "\n").split("\n")):
        line = _PREFIX.sub("", line) if i == 0 else line
        line = _STAGE.sub("", line).strip("　 \t")
        if line:
            out.append(line)
    return out


def speech_docs(raw: bytes) -> list[Doc]:
    data = json.loads(raw.decode("utf-8"))
    docs = []
    for record in data.get("speechRecord", []):
        if not isinstance(record, dict) or record.get("speaker") == "会議録情報":
            continue
        speech = record.get("speech")
        speech_id = record.get("speechID")
        if not isinstance(speech, str) or not isinstance(speech_id, str):
            continue
        meeting = f"{record.get('nameOfHouse', '')}{record.get('nameOfMeeting', '')}"
        docs.append(
            Doc(
                "kokkai",
                speech_id,
                f"{meeting} {record.get('issue', '')} {record.get('date', '')}",
                str(record.get("speechURL", "")),
                str(record.get("date", "")),
                LICENCE,
                tuple(clean_speech(speech)),
            )
        )
    return docs


def _url(year: int, meeting: str, start: int) -> str:
    return API + "?" + urlencode(
        {
            "from": f"{year}-01-01",
            "until": f"{year}-12-31",
            "nameOfMeeting": meeting,
            "maximumRecords": str(PAGE),
            "startRecord": str(start),
            "recordPacking": "json",
        }
    )


def pairs(seed: int, count: int) -> list[tuple[int, str]]:
    grid = [(y, m) for y in YEARS for m in MEETINGS]
    grid.sort(key=lambda p: stable_int(seed, "kokkai", p[0], p[1]))
    return grid[:count]


def fetch_kokkai(fetcher: Fetcher, seed: int, requests: int) -> list[Doc]:
    docs: dict[str, Doc] = {}
    for year, meeting in pairs(seed, requests):
        start = 1 + PAGE * (stable_int(seed, "pos", year, meeting) % POSITIONS)
        found: list[Doc] = []
        for first in dict.fromkeys((start, 1)):  # the seeded position, else the start
            try:
                found = speech_docs(fetcher.get(_url(year, meeting, first)))
            except BudgetError:
                return list(docs.values())
            except (FetchError, ValueError) as err:
                log.warning("kokkai %s %s: %s", year, meeting, err)
            if found:
                break
        docs.update((d.doc_id, d) for d in found)
    return list(docs.values())

