"""Aozora Bunko: public-domain works in modern kana and modern kanji (新字新仮名).

The index (`list_person_all_extended_utf8.zip`, one request) lists every work with its author,
orthography and the URL of its text zip. Works are chosen from a fixed list of authors, one or
two per author, by a hash of the seed and the work id. Each text zip holds one Shift_JIS file;
it is decoded as text only, with the header, the footer, ruby (`《》`, `｜`) and the editor's
notes (`［＃…］`) removed.
"""

from __future__ import annotations

import csv
import io
import logging
import re
import zipfile
from collections.abc import Collection, Sequence
from dataclasses import dataclass

from typist.corpus import Doc, stable_int
from typist.fetch_http import BudgetError, FetchError, Fetcher

INDEX_URL = "https://www.aozora.gr.jp/index_pages/list_person_all_extended_utf8.zip"
# (author, number of works): 16 works by 10 authors, essays and fiction
AUTHORS = (
    ("芥川龍之介", 2),
    ("夏目漱石", 2),
    ("太宰治", 2),
    ("宮沢賢治", 2),
    ("寺田寅彦", 2),
    ("坂口安吾", 2),
    ("中島敦", 1),
    ("梶井基次郎", 1),
    ("織田作之助", 1),
    ("小川未明", 1),
)
MAX_MEMBER_BYTES = 8 * 1024 * 1024
ORTHOGRAPHY = "新字新仮名"
LICENCE = "public domain (copyright expired); text by Aozora Bunko volunteers"
_RUBY = re.compile(r"《[^》]*》")
_NOTE = re.compile(r"［＃[^］]*］")
_RULE = re.compile(r"^-{20,}$")
_FOOTER = ("底本：", "底本:")
log = logging.getLogger("typist.fetch")


def strip_aozora(text: str) -> list[str]:
    """Paragraphs of the body: no header (up to the second ruled line), footer, ruby or notes."""
    lines = text.replace("\r\n", "\n").split("\n")
    rules = [i for i, line in enumerate(lines) if _RULE.match(line.strip())]
    if len(rules) >= 2:
        lines = lines[rules[1] + 1 :]
    body: list[str] = []
    for line in lines:
        if line.startswith(_FOOTER):
            break
        line = _NOTE.sub("", _RUBY.sub("", line)).replace("｜", "")
        line = line.strip("　 \t")
        if line:
            body.append(line)
    return body


def read_index(raw: bytes) -> list[dict[str, str]]:
    with zipfile.ZipFile(io.BytesIO(raw)) as z:
        (name,) = z.namelist()
        if z.getinfo(name).file_size > 64 * 1024 * 1024:
            raise FetchError("aozora index is unexpectedly large")
        text = z.read(name).decode("utf-8-sig")
    return list(csv.DictReader(io.StringIO(text)))


def choose_works(
    index: Sequence[dict[str, str]],
    seed: int,
    authors: Sequence[tuple[str, int]] = AUTHORS,
) -> list[dict[str, str]]:
    """Up to the listed number of works per author: modern orthography, free of copyright, a text
    zip on the Aozora server."""
    chosen: list[dict[str, str]] = []
    for author, count in authors:
        pool = [
            r
            for r in index
            if r.get("姓", "") + r.get("名", "") == author
            and r.get("文字遣い種別") == ORTHOGRAPHY
            and r.get("作品著作権フラグ") == "なし"
            and r.get("人物著作権フラグ") == "なし"
            and r.get("役割フラグ") == "著者"
            and r.get("テキストファイルURL", "").startswith("https://www.aozora.gr.jp/")
            and r.get("テキストファイルURL", "").endswith(".zip")
        ]
        pool.sort(key=lambda r: stable_int(seed, r["作品ID"]))
        chosen.extend(pool[:count])
    return chosen


def read_text_zip(raw: bytes) -> str:
    with zipfile.ZipFile(io.BytesIO(raw)) as z:
        names = [n for n in z.namelist() if n.lower().endswith(".txt")]
        if len(names) != 1 or z.getinfo(names[0]).file_size > MAX_MEMBER_BYTES:
            raise FetchError("aozora zip is not one small text file")
        return z.read(names[0]).decode("cp932", errors="replace")


def fetch_aozora(fetcher: Fetcher, seed: int) -> list[Doc]:
    works = choose_works(read_index(fetcher.get(INDEX_URL)), seed)
    docs: list[Doc] = []
    for work in works:
        try:
            text = read_text_zip(fetcher.get(work["テキストファイルURL"]))
        except BudgetError:
            break
        except (FetchError, zipfile.BadZipFile) as err:
            log.warning("aozora work %s skipped: %s", work["作品ID"], err)
            continue
        docs.append(
            Doc(
                "aozora",
                work["作品ID"],
                f"{work['姓']}{work['名']} {work['作品名']}",
                work["図書カードURL"],
                "",
                LICENCE,
                tuple(p for p in strip_aozora(text) if "�" not in p),
            )
        )
    return docs


# Round 2: works chosen by genre (the index's NDC class) instead of by author.
CUTOFF_DATE = "2022-11-01"
ROUND1_AUTHORS = frozenset(a for a, _ in AUTHORS)


@dataclass(frozen=True)
class Genre:
    source: str  # the corpus source name, e.g. aozora-novel
    ndc: tuple[str, ...]  # NDC classes (with NDC's K prefix for children's books) that count
    works: int  # works wanted
    per_author: int  # at most this many works by one author


def ndc_classes(field: str) -> list[str]:
    """The classes of an index `分類番号` such as 'NDC 913' or 'NDC K913 913' (without 'NDC')."""
    return [t for t in field.split() if t != "NDC"]


def _in_genre(classes: Sequence[str], genre: Genre) -> bool:
    """Only the first listed class counts, so a work with several classes belongs to one genre
    whatever the call order. A class matches by prefix; a children's book (class K...) is never
    in a grown-ups' genre."""
    if not classes or not classes[0].startswith(genre.ndc):
        return False
    return genre.ndc[0].startswith("K") or not any(c.startswith("K") for c in classes)


def choose_genre_works(
    index: Sequence[dict[str, str]],
    seed: int,
    genre: Genre,
    exclude_authors: Collection[str] = ROUND1_AUTHORS,
) -> list[dict[str, str]]:
    """`genre.works` works of the genre, chosen by a hash of the seed and the work id: modern
    orthography, free of copyright, a text zip on the Aozora server, published and last updated
    before the cutoff, not by an excluded author, at most `per_author` by one author."""
    pool = [
        r
        for r in index
        if r.get("文字遣い種別") == ORTHOGRAPHY
        and r.get("作品著作権フラグ") == "なし"
        and r.get("人物著作権フラグ") == "なし"
        and r.get("役割フラグ") == "著者"
        and r.get("姓", "") + r.get("名", "") not in exclude_authors
        and r.get("テキストファイルURL", "").startswith("https://www.aozora.gr.jp/")
        and r.get("テキストファイルURL", "").endswith(".zip")
        and 0 < len(r.get("公開日", "")) <= 10
        and r.get("公開日", "") < CUTOFF_DATE
        and 0 < len(r.get("テキストファイル最終更新日", "")) <= 10
        and r.get("テキストファイル最終更新日", "") < CUTOFF_DATE
        and _in_genre(ndc_classes(r.get("分類番号", "")), genre)
    ]
    pool.sort(key=lambda r: stable_int(seed, genre.source, r["作品ID"]))
    chosen: list[dict[str, str]] = []
    per_author: dict[str, int] = {}
    for r in pool:
        who = r["人物ID"]
        if per_author.get(who, 0) >= genre.per_author:
            continue
        per_author[who] = per_author.get(who, 0) + 1
        chosen.append(r)
        if len(chosen) == genre.works:
            break
    return chosen


def fetch_aozora_genre(fetcher: Fetcher, seed: int, genre: Genre) -> list[Doc]:
    works = choose_genre_works(read_index(fetcher.get(INDEX_URL)), seed, genre)
    docs: list[Doc] = []
    for work in works:
        try:
            text = read_text_zip(fetcher.get(work["テキストファイルURL"]))
        except BudgetError:
            break
        except (FetchError, zipfile.BadZipFile) as err:
            log.warning("aozora work %s skipped: %s", work["作品ID"], err)
            continue
        docs.append(
            Doc(
                genre.source,
                work["作品ID"],
                f"{work['姓']}{work['名']} {work['作品名']}",
                work["図書カードURL"],
                work["テキストファイル最終更新日"],
                LICENCE,
                tuple(p for p in strip_aozora(text) if "�" not in p),
            )
        )
    return docs
