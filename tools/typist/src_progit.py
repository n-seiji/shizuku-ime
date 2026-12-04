"""Pro Git, Japanese translation (progit/progit2-ja on GitHub), pinned to a commit before the cutoff.

A developer-register source (git commands and tool names inside Japanese prose). The commit is
the newest one dated before 2022-11-01 (one API request); its tree lists the book's `.asc`
files and each chosen file is fetched from raw.githubusercontent.com at that commit, so the text
is exactly what stood in the repository then, and the commit date is the date evidence. The
files hold the English original in `////` comment blocks and the Japanese outside them; code,
listings, tables, headings, images and comments are dropped by `strip_asciidoc`.
"""

from __future__ import annotations

import json
import logging
import re

from typist.corpus import Doc, stable_int
from typist.fetch_http import BudgetError, FetchError, Fetcher

REPO = "progit/progit2-ja"
CUTOFF_STAMP = "2022-10-31T23:59:59Z"
LICENCE = "CC BY-NC-SA 3.0 (Pro Git, translators of progit2-ja); read-only use, not redistributed"
_FENCE = re.compile(r"^(/{4,}|-{4,}|\.{4,}|={4,}|\+{4,}|\*{4,}|_{4,}|\|={3,})$")
_DROPPED = ("=", ".", "[", "image::", "include::", "//", "ifdef", "ifndef", "endif", "toc::", ":")
_INDEX = re.compile(r"\({3}.*?\){3}")
_XREF = re.compile(r"<<[^,>]*,([^>]*)>>")
_LINK = re.compile(r"(?:link:)?\S+://\S*\[([^\]]*)\]")
_FOOTNOTE = re.compile(r"footnote:\[[^\]]*\]")
_MARKS = re.compile(r"[`*_+]")
_BULLET = re.compile(r"^(?:[*.\-]+|\d+\.)\s+")
log = logging.getLogger("typist.fetch")


def strip_asciidoc(text: str) -> list[str]:
    """The Japanese prose lines of an AsciiDoc file with translated text next to comment-quoted English."""
    out: list[str] = []
    fence = ""
    for raw in text.replace("\r\n", "\n").split("\n"):
        line = raw.strip()
        if _FENCE.match(line):
            fence = "" if fence == line[:4] else (fence or line[:4])
            continue
        if fence or not line or line.startswith(_DROPPED):
            continue
        line = _BULLET.sub("", line)
        line = _FOOTNOTE.sub("", _INDEX.sub("", line))
        line = _MARKS.sub("", _LINK.sub(lambda m: m[1], _XREF.sub(lambda m: m[1], line)))
        if line.strip():
            out.append(line.strip())
    return out


def latest_commit_url() -> str:
    return f"https://api.github.com/repos/{REPO}/commits?until={CUTOFF_STAMP}&per_page=1"


def parse_commit(raw: bytes) -> tuple[str, str]:
    """(sha, committer date) of the first commit in a commits listing."""
    (first,) = json.loads(raw.decode("utf-8"))[:1]
    return str(first["sha"]), str(first["commit"]["committer"]["date"])[:10]


def book_files(tree_raw: bytes) -> list[str]:
    tree = json.loads(tree_raw.decode("utf-8"))
    if tree.get("truncated"):
        raise ValueError("progit tree listing truncated")
    return sorted(
        str(t["path"])
        for t in tree.get("tree", [])
        if str(t.get("path", "")).startswith("book/") and str(t["path"]).endswith(".asc")
    )


def fetch_progit(fetcher: Fetcher, seed: int, files: int) -> list[Doc]:
    try:
        sha, date = parse_commit(fetcher.get(latest_commit_url()))
        paths = book_files(
            fetcher.get(f"https://api.github.com/repos/{REPO}/git/trees/{sha}?recursive=1")
        )
    except (FetchError, ValueError, KeyError) as err:
        log.warning("progit listing failed: %s", err)
        return []
    paths.sort(key=lambda p: stable_int(seed, "progit", p))
    docs: list[Doc] = []
    for path in paths[:files]:
        try:
            raw = fetcher.get(f"https://raw.githubusercontent.com/{REPO}/{sha}/{path}")
        except BudgetError:
            break
        except FetchError as err:
            log.warning("progit %s skipped: %s", path, err)
            continue
        docs.append(
            Doc(
                "progit-ja",
                path,
                path.rsplit("/", 1)[-1],
                f"https://github.com/{REPO}/blob/{sha}/{path}",
                date,
                LICENCE,
                tuple(strip_asciidoc(raw.decode("utf-8", errors="replace"))),
            )
        )
    return docs
