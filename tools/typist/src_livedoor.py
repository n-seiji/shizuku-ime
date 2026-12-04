"""The livedoor News corpus (RONDHUIT, collected 2012-09, CC BY-ND 2.1 JP) from its tar.gz.

One download. Every article file is URL, ISO timestamp, title, then the body lines. The archive
is read in memory, member by member, and only `.txt` files of the wanted categories are decoded
(as text, nothing is extracted to disk). An article whose own timestamp is not before the cutoff
is dropped.
"""

from __future__ import annotations

import io
import logging
import tarfile
from collections.abc import Collection

from typist.corpus import Doc
from typist.fetch_http import Fetcher

URL = "https://www.rondhuit.com/download/ldcc-20140209.tar.gz"
CUTOFF_DATE = "2022-11-01"
MAX_MEMBER = 1024 * 1024
LICENCE = "CC BY-ND 2.1 JP (livedoor News articles, RONDHUIT corpus); read-only use, not redistributed"
LIFE = ("dokujo-tsushin", "peachy", "livedoor-homme", "movie-enter")
TECH = ("it-life-hack", "kaden-channel", "smax")
log = logging.getLogger("typist.fetch")


def livedoor_docs(raw: bytes, source: str, categories: Collection[str]) -> list[Doc]:
    docs: list[Doc] = []
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:gz") as tar:
        for member in tar:
            parts = member.name.split("/")
            if (
                not member.isfile()
                or len(parts) != 3
                or parts[1] not in categories
                or not parts[2].endswith(".txt")
                or parts[2] == "LICENSE.txt"
                or member.size > MAX_MEMBER
            ):
                continue
            handle = tar.extractfile(member)
            if handle is None:
                continue
            lines = handle.read().decode("utf-8", errors="replace").split("\n")
            if len(lines) < 4 or not lines[0].startswith("http"):
                continue
            date = lines[1][:10]
            if not date or date >= CUTOFF_DATE:
                continue
            docs.append(
                Doc(
                    source,
                    parts[2][: -len(".txt")],
                    lines[2].strip(),
                    lines[0].strip(),
                    date,
                    LICENCE,
                    tuple(line.strip() for line in lines[3:] if line.strip()),
                )
            )
    return docs


def fetch_livedoor(fetcher: Fetcher, source: str, categories: Collection[str]) -> list[Doc]:
    return livedoor_docs(fetcher.get(URL), source, categories)
