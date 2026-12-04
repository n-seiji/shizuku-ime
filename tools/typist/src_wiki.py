"""Japanese Wikipedia and Wikinews through the MediaWiki API.

Wikipedia: random main-namespace pages, 50 per request with their latest revision (timestamp and
wikitext). Only pages whose latest revision is older than the cutoff are used, so the text cannot
have been edited since (about 6% of random pages). Wikinews is edited by bots long after an
article is written, so each of its random pages is asked for the revision in force at the cutoff
(`rvstart`, one request per page) and kept when its `{{日付|…}}` date is before the cutoff.

The seed and the request number go into the URL of the random-page request (`typist_seed`, a
parameter the API ignores), so one seed always asks the same questions and a rebuild reads the
cache.
"""

from __future__ import annotations

import json
import logging
import re
from urllib.parse import quote, urlencode

from typist.corpus import Doc
from typist.fetch_http import BudgetError, FetchError, Fetcher
from typist.wikitext import strip_wikitext

CUTOFF = "2022-11-01T00:00:00Z"
WIKIPEDIA = "ja.wikipedia.org"
WIKINEWS = "ja.wikinews.org"
_DATE = re.compile(r"\{\{日付\|(\d{4})年(\d{1,2})月(\d{1,2})日")
log = logging.getLogger("typist.fetch")


def _api(host: str, params: dict[str, str]) -> str:
    return f"https://{host}/w/api.php?" + urlencode(
        {"action": "query", "format": "json", "formatversion": "2", **params}
    )


def _pages(raw: bytes) -> list[dict[str, object]]:
    data = json.loads(raw.decode("utf-8"))
    pages = data.get("query", {}).get("pages", [])
    return [p for p in pages if isinstance(p, dict)]


def _revision(page: dict[str, object]) -> dict[str, object] | None:
    revisions = page.get("revisions")
    if isinstance(revisions, list) and revisions and isinstance(revisions[0], dict):
        return revisions[0]
    return None


def _content(revision: dict[str, object]) -> str:
    slots = revision.get("slots")
    main = slots.get("main") if isinstance(slots, dict) else None
    content = main.get("content") if isinstance(main, dict) else None
    return content if isinstance(content, str) else ""


def _random_url(host: str, seed: int, n: int, extra: dict[str, str]) -> str:
    return _api(
        host,
        {
            "generator": "random",
            "grnnamespace": "0",
            "grnfilterredir": "nonredirects",
            "grnlimit": "50",
            "typist_seed": f"{seed}-{n}",
            **extra,
        },
    )


def fetch_wikipedia(
    fetcher: Fetcher,
    seed: int,
    requests: int,
    host: str = WIKIPEDIA,
    source: str = "wikipedia",
    licence: str = "CC BY-SA 4.0 (Wikipedia contributors)",
) -> list[Doc]:
    """Random main-namespace pages of `host` whose latest revision predates the cutoff (the same
    path serves ja.wikibooks.org and ja.wikivoyage.org)."""
    docs: dict[str, Doc] = {}
    for n in range(requests):
        url = _random_url(
            host,
            seed,
            n,
            {
                "prop": "revisions",
                "rvprop": "timestamp|ids|content",
                "rvslots": "main",
            },
        )
        try:
            pages = _pages(fetcher.get(url))
        except BudgetError:
            break
        except (FetchError, ValueError) as err:
            log.warning("wikipedia request %d skipped: %s", n, err)
            continue
        for page in pages:
            revision = _revision(page)
            if revision is None or not isinstance(page.get("pageid"), int):
                continue
            stamp = str(revision.get("timestamp", ""))
            title = str(page.get("title", ""))
            if not stamp or stamp >= CUTOFF or not title:
                continue
            paragraphs = tuple(strip_wikitext(_content(revision)))
            docs[str(page["pageid"])] = Doc(
                source,
                str(page["pageid"]),
                title,
                f"https://{host}/wiki/{quote(title)}?oldid={revision.get('revid', '')}",
                stamp[:10],
                licence,
                paragraphs,
            )
    return list(docs.values())


def wikinews_date(wikitext: str, stamp: str) -> str:
    """The article's own date from its {{日付}} template, else the revision's date."""
    found = _DATE.search(wikitext)
    if found:
        return f"{int(found[1]):04d}-{int(found[2]):02d}-{int(found[3]):02d}"
    return stamp[:10]


def fetch_wikinews(fetcher: Fetcher, seed: int, requests: int) -> list[Doc]:
    """`requests` counts the page revision requests; the title lists come on top (one per 50)."""
    docs: dict[str, Doc] = {}
    asked = 0
    batch = 0
    while asked < requests:
        try:
            listed = _pages(fetcher.get(_random_url(WIKINEWS, seed, batch, {})))
        except BudgetError:
            break
        except (FetchError, ValueError) as err:
            log.warning("wikinews title list %d skipped: %s", batch, err)
            asked += 1  # a failing list must not loop for ever
            batch += 1
            continue
        titles = [
            p
            for p in listed
            if isinstance(p.get("title"), str) and isinstance(p.get("pageid"), int)
        ]
        batch += 1
        for page in titles:
            if asked >= requests:
                break
            asked += 1
            try:
                got = _pages(
                    fetcher.get(
                        _api(
                            WIKINEWS,
                            {
                                "titles": str(page["title"]),
                                "prop": "revisions",
                                "rvlimit": "1",
                                "rvstart": CUTOFF,
                                "rvprop": "timestamp|ids|content",
                                "rvslots": "main",
                            },
                        )
                    )
                )
            except BudgetError:
                return list(docs.values())
            except (FetchError, ValueError) as err:
                log.warning("wikinews page skipped: %s", err)
                continue
            revision = _revision(got[0]) if got else None
            if revision is None:
                continue
            content = _content(revision)
            date = wikinews_date(content, str(revision.get("timestamp", "")))
            if not date or f"{date}T00:00:00Z" >= CUTOFF:
                continue
            title = str(page["title"])
            docs[str(page["pageid"])] = Doc(
                "wikinews",
                str(page["pageid"]),
                title,
                f"https://{WIKINEWS}/wiki/{quote(title)}?oldid={revision.get('revid', '')}",
                date,
                "CC BY 2.5 (Wikinews contributors)",
                tuple(strip_wikitext(content)),
            )
    return list(docs.values())
