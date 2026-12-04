"""e-Gov law text (laws.e-gov.go.jp API version 2), as the laws stood on 2022-10-31.

`laws?asof=` lists the revision in force on a date, `law_data/{id}?asof=` returns its text as
XML. Only Acts promulgated in 1997 or later are used (the older ones are in katakana-and-
kanji or historical kana and would give false engine failures). The date evidence of a document
is the enforcement date of the revision in force on 2022-10-31, from its `revision_info`.
Every `<Sentence>` is a paragraph; ruby readings (`<Rt>`) are dropped.
"""

from __future__ import annotations

import json
import logging
import xml.etree.ElementTree as ET
from urllib.parse import urlencode

from typist.corpus import Doc, stable_int
from typist.fetch_http import BudgetError, FetchError, Fetcher

API = "https://laws.e-gov.go.jp/api/2"
ASOF = "2022-10-31"
MIN_PROMULGATED = "1997-01-01"
LIST_PAGE = 1000
LICENCE = "Japanese government work (e-Gov terms of use: free to reuse with a source note)"
log = logging.getLogger("typist.fetch")


def list_url(offset: int) -> str:
    return f"{API}/laws?" + urlencode(
        {"law_type": "Act", "limit": str(LIST_PAGE), "offset": str(offset), "asof": ASOF}
    )


def law_url(law_id: str) -> str:
    return f"{API}/law_data/{law_id}?" + urlencode({"asof": ASOF, "response_format": "xml"})


def parse_list(raw: bytes) -> tuple[list[dict[str, str]], int]:
    """(the usable laws of one page as dicts id/title/promulgated/enforced, the next offset or 0)."""
    data = json.loads(raw.decode("utf-8"))
    out = []
    for entry in data.get("laws", []):
        info, rev = entry.get("law_info", {}), entry.get("revision_info", {})
        promulgated = str(info.get("promulgation_date", ""))
        enforced = str(rev.get("amendment_enforcement_date") or promulgated)
        if (
            info.get("law_id")
            and promulgated >= MIN_PROMULGATED
            and rev.get("repeal_status", "None") == "None"
            and enforced < "2022-11-01"
        ):
            out.append(
                {
                    "id": str(info["law_id"]),
                    "title": str(rev.get("law_title", "")),
                    "promulgated": promulgated,
                    "enforced": enforced,
                }
            )
    return out, int(data.get("next_offset") or 0)


def law_sentences(raw: bytes) -> list[str]:
    """The text of every <Sentence> of a law_data XML response (a DOCTYPE or entity is refused)."""
    if b"<!DOCTYPE" in raw or b"<!ENTITY" in raw:
        raise ValueError("e-Gov response with a DOCTYPE or entity")
    root = ET.fromstring(raw)  # noqa: S314  (no DTD or entity reaches here)
    out = []
    for sentence in root.iter("Sentence"):
        text = _text_without_ruby(sentence).strip()
        if text:
            out.append(text)
    return out


def _text_without_ruby(element: ET.Element) -> str:
    parts = [element.text or ""]
    for child in element:
        if child.tag != "Rt":
            parts.append(_text_without_ruby(child))
        parts.append(child.tail or "")
    return "".join(parts)


def fetch_egov(fetcher: Fetcher, seed: int, laws: int) -> list[Doc]:
    listed: list[dict[str, str]] = []
    offset = 0
    try:
        while True:
            page, nxt = parse_list(fetcher.get(list_url(offset)))
            listed += page
            if not nxt:
                break
            offset = nxt
    except BudgetError:
        pass
    except (FetchError, ValueError) as err:
        log.warning("e-Gov list stopped at offset %d: %s", offset, err)
    listed.sort(key=lambda d: stable_int(seed, "egov", d["id"]))
    docs: list[Doc] = []
    for law in listed[:laws]:
        try:
            sentences = law_sentences(fetcher.get(law_url(law["id"])))
        except BudgetError:
            break
        except (FetchError, ValueError, ET.ParseError) as err:
            log.warning("law %s skipped: %s", law["id"], err)
            continue
        docs.append(
            Doc(
                "egov-law",
                law["id"],
                law["title"],
                f"https://laws.e-gov.go.jp/law/{law['id']}",
                law["enforced"],
                LICENCE,
                tuple(sentences),
            )
        )
    return docs
