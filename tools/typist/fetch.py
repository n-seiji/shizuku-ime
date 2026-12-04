#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = []
# [tool.uv]
# exclude-newer = "7 days"
# ///
"""Downloads human-written Japanese sentences for the typist (five sources by default, more with --sources).

    uv run --script tools/typist/fetch.py --out CORPUS_DIR [--seed N] [--per-source 600]
        [--source-cap wikipedia=800]
        [--sources wikipedia,wikinews,aozora,kokkai,tatoeba] [--wiki-requests 56]
        [--wikinews-requests 180] [--kokkai-requests 12] [--max-requests 500] [--delay 1.0]
        [--wikimedia-delay 8] [--cache-only]

Writes CORPUS_DIR/sentences.tsv (id, source, doc, date, licence, text), CORPUS_DIR/MANIFEST.md
(per source: how it was fetched, the date filter, the licence, counts, why it is believed to be
human-written, or why it could not be used) and keeps every response in CORPUS_DIR/http-cache, so
a second run with the same seed sends nothing (and --cache-only rebuilds from the cache whatever
the network does). CORPUS_DIR must be outside the repository: the
text is not ours to publish. Requests wait at least --delay seconds (--wikimedia-delay for the
wiki hosts, which rate-limit a generic User-Agent; the wait doubles on every 429), carry the User-Agent
`typist-eval/0.1` and are capped by --max-requests. Downloads are parsed as text only.

The sources (see the src_*.py files): Wikipedia pages whose latest revision predates 2022-11-01,
Wikinews articles as of that date, Aozora Bunko public-domain works, Kokkai speeches 2005-2021,
Tatoeba sentences added before 2022-11. A source that cannot be fetched is named in the manifest
with the reason; the others still run. Next step: verify.py (two analyzers must agree).
"""

from __future__ import annotations

import argparse
import logging
import sys
import zipfile
from collections.abc import Callable, Sequence
from dataclasses import dataclass, replace
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # tools/

from imeeval import runstore

from typist.corpus import Doc, Row, doc_sentences, select
from typist.fetch_http import FetchError, Fetcher
from typist.src_aozora import Genre, fetch_aozora, fetch_aozora_genre
from typist.src_egov import fetch_egov
from typist.src_livedoor import LIFE, TECH, fetch_livedoor
from typist.src_progit import fetch_progit
from typist.src_kokkai import fetch_kokkai
from typist.src_tatoeba import fetch_tatoeba
from typist.src_wiki import fetch_wikinews, fetch_wikipedia

REPO_ROOT = Path(__file__).resolve().parents[2]
WIKIMEDIA_HOSTS = ("ja.wikipedia.org", "ja.wikinews.org", "ja.wikibooks.org", "ja.wikivoyage.org")
WIKIMEDIA_DELAY = 8.0
COLUMNS = ("id", "source", "doc", "date", "licence", "text")
log = logging.getLogger("typist.fetch")


@dataclass(frozen=True)
class Budgets:
    wikipedia: int = 56
    wikinews: int = 180
    kokkai: int = 12
    wikibooks: int = 40
    wikivoyage: int = 40
    egov: int = 70
    progit: int = 45


@dataclass(frozen=True)
class Source:
    name: str
    how: str
    date_filter: str
    licence: str
    human: str
    doc_cap: int
    fetch: Callable[[Fetcher, int, Budgets], list[Doc]]


@dataclass(frozen=True)
class SourceReport:
    name: str
    docs: int
    docs_with_sentences: int
    candidates: int
    selected: int
    requests: int
    cache_hits: int
    error: str
    failed: int = 0  # requests that gave up (the pages they would have given are missing)
    budget_stops: int = 0  # times the request budget stopped a fetch
    failure_samples: tuple[str, ...] = ()


SOURCES = (
    Source(
        "wikipedia",
        "ja.wikipedia.org MediaWiki API: random main-namespace pages, 50 per request, latest "
        "revision wikitext (stripped by wikitext.py)",
        "only pages whose latest revision is before 2022-11-01 (never edited since)",
        "CC BY-SA 4.0",
        "pages untouched since before 2022-11 cannot contain text written by a chatbot "
        "(public release 2022-11-30); edited by volunteers",
        8,
        lambda f, seed, b: fetch_wikipedia(f, seed, b.wikipedia),
    ),
    Source(
        "wikinews",
        "ja.wikinews.org MediaWiki API: random main-namespace pages, then each page's revision "
        "in force at 2022-11-01 (rvstart)",
        "article date ({{日付}}) and revision both before 2022-11-01",
        "CC BY 2.5",
        "volunteer-written news reports dated 2005-2022, revision taken before 2022-11",
        10,
        lambda f, seed, b: fetch_wikinews(f, seed, b.wikinews),
    ),
    Source(
        "aozora",
        "www.aozora.gr.jp index CSV, then the Shift_JIS text zips of the works found (16) by 10 authors "
        "(新字新仮名, essays and fiction); ruby, notes, header and footer removed",
        "none needed: works by authors who died decades ago",
        "public domain (the text files are free to use under Aozora Bunko's terms)",
        "written by authors who died long before generative models",
        40,
        lambda f, seed, b: fetch_aozora(f, seed),
    ),
    Source(
        "kokkai",
        "kokkai.ndl.go.jp speech API: 30 speeches per request, 12 (year, committee) pairs of "
        "2005-2021, speaker prefix and （…） remarks removed",
        "meeting dates 2005-2021",
        "NDL Kokkai terms of use (reuse with attribution)",
        "stenographers' records of what members of the Diet said",
        5,
        lambda f, seed, b: fetch_kokkai(f, seed, b.kokkai),
    ),
    Source(
        "tatoeba",
        "downloads.tatoeba.org per-language export jpn_sentences_detailed.tsv.bz2 (one download)",
        "date added and date last modified both before 2022-11-01",
        "CC BY 2.0 FR",
        "sentences typed in by volunteers (some translated from other languages by people)",
        1,
        lambda f, seed, b: fetch_tatoeba(f),
    ),
)


ROUND1 = ("wikipedia", "wikinews", "aozora", "kokkai", "tatoeba")
GENRES = (
    Genre("aozora-novel", ("913",), 24, 2),
    Genre("aozora-essay", ("914", "915"), 24, 2),
    Genre("aozora-children", ("K",), 24, 2),
)
_AOZORA2_HOW = (
    "www.aozora.gr.jp index CSV, then the Shift_JIS text zips of {n} works of NDC class {ndc} "
    "chosen by a hash of the seed (at most 2 per author, none by a round-1 author; 新字新仮名; "
    "ruby, notes, header and footer removed)"
)
_AOZORA2_DATE = (
    "none needed for authenticity (authors died decades ago); the index's publication date and "
    "text last-update date must both be before 2022-11-01 (used as the date)"
)
_AOZORA2_HUMAN = "written by authors who died long before generative models; the text file was last revised before 2022-11"
ROUND2 = (
    *(
        Source(
            g.source,
            _AOZORA2_HOW.format(n=g.works, ndc="/".join(g.ndc)),
            _AOZORA2_DATE,
            "public domain (the text files are free to use under Aozora Bunko's terms)",
            _AOZORA2_HUMAN,
            15,
            lambda f, seed, b, g=g: fetch_aozora_genre(f, seed, g),
        )
        for g in GENRES
    ),
    Source(
        "wikibooks",
        "ja.wikibooks.org MediaWiki API: random main-namespace pages, 50 per request, latest revision wikitext",
        "only pages whose latest revision is before 2022-11-01 (never edited since)",
        "CC BY-SA 4.0",
        "volunteer-written textbooks and recipes untouched since before 2022-11 (chatbot release 2022-11-30)",
        8,
        lambda f, seed, b: fetch_wikipedia(
            f, seed, b.wikibooks, "ja.wikibooks.org", "wikibooks", "CC BY-SA 4.0 (Wikibooks contributors)"
        ),
    ),
    Source(
        "wikivoyage",
        "ja.wikivoyage.org MediaWiki API: random main-namespace pages, 50 per request, latest revision wikitext",
        "only pages whose latest revision is before 2022-11-01 (never edited since)",
        "CC BY-SA 3.0/4.0",
        "volunteer-written travel guides untouched since before 2022-11 (chatbot release 2022-11-30)",
        8,
        lambda f, seed, b: fetch_wikipedia(
            f, seed, b.wikivoyage, "ja.wikivoyage.org", "wikivoyage", "CC BY-SA (Wikivoyage contributors)"
        ),
    ),
    Source(
        "egov-law",
        "laws.e-gov.go.jp API v2: the list of Acts as of 2022-10-31 (promulgated 1997 or later, not repealed), "
        "then each chosen law's text as of 2022-10-31 (law_data?asof=), every <Sentence> a paragraph",
        "the revision in force on 2022-10-31 (asof); its enforcement date is the document date",
        "Japanese government work, e-Gov terms of use (reuse with a source note)",
        "statutes drafted and passed by humans, the text as it stood before 2022-11",
        6,
        lambda f, seed, b: fetch_egov(f, seed, b.egov),
    ),
    Source(
        "livedoor-life",
        "www.rondhuit.com ldcc-20140209.tar.gz (one download), categories "
        + ", ".join(LIFE),
        "each article's own timestamp (all 2012) is before 2022-11-01; corpus collected 2012-09, packaged 2014-02-09",
        "CC BY-ND 2.1 JP (read-only use, text not redistributed or modified in a published form)",
        "news and column articles from 2012, a decade before chatbots",
        3,
        lambda f, seed, b: fetch_livedoor(f, "livedoor-life", LIFE),
    ),
    Source(
        "livedoor-tech",
        "www.rondhuit.com ldcc-20140209.tar.gz (the same download), categories " + ", ".join(TECH),
        "each article's own timestamp (all 2012) is before 2022-11-01; corpus collected 2012-09, packaged 2014-02-09",
        "CC BY-ND 2.1 JP (read-only use, text not redistributed or modified in a published form)",
        "tech and gadget news from 2012, a decade before chatbots",
        3,
        lambda f, seed, b: fetch_livedoor(f, "livedoor-tech", TECH),
    ),
    Source(
        "progit-ja",
        "api.github.com commits (newest commit of progit/progit2-ja dated before 2022-11-01), its tree, then "
        "raw.githubusercontent.com .asc files of the Japanese translation at that commit "
        "(English original in comment blocks, code and tables dropped)",
        "the pinned commit's date (the repository text at that commit)",
        "CC BY-NC-SA 3.0 (read-only use, text not redistributed)",
        "human translation of Pro Git, text exactly as committed before 2022-11",
        8,
        lambda f, seed, b: fetch_progit(f, seed, b.progit),
    ),
)
SOURCES = (*SOURCES, *ROUND2)


def read_known_texts(path: Path) -> frozenset[str]:
    """The sentences of an earlier corpus's sentences.tsv (so a second round can leave them out)."""
    return frozenset(r["text"] for r in runstore.read_table(path))


def ensure_outside_repo(path: Path) -> None:
    if path.resolve().is_relative_to(REPO_ROOT.resolve()):
        raise OSError(f"the corpus must be outside the repository, got {path}")


def run_source(
    source: Source,
    fetcher: Fetcher,
    seed: int,
    budgets: Budgets,
    per_source: int,
) -> tuple[list[Row], SourceReport]:
    before = fetcher.requests, fetcher.cache_hits
    failed_before, stops_before = len(fetcher.failures), fetcher.budget_stops
    docs: list[Doc] = []
    error = ""
    try:
        docs = source.fetch(fetcher, seed, budgets)
    except (FetchError, ValueError, KeyError, OSError, zipfile.BadZipFile) as err:
        error = f"{type(err).__name__}: {err}"
        log.error("%s could not be fetched: %s", source.name, error)
    rows = select(docs, seed, source.doc_cap, per_source)
    report = SourceReport(
        source.name,
        len(docs),
        sum(bool(doc_sentences(d)) for d in docs),
        sum(len(doc_sentences(d)) for d in docs),
        len(rows),
        fetcher.requests - before[0],
        fetcher.cache_hits - before[1],
        error,
        len(fetcher.failures) - failed_before,
        fetcher.budget_stops - stops_before,
        tuple(fetcher.failures[failed_before : failed_before + 3]),
    )
    return rows, report


def merge(
    per_source_rows: Sequence[list[Row]], known: frozenset[str] = frozenset()
) -> list[Row]:
    """All rows in source order, a sentence that already came from an earlier source (or is in
    `known`) dropped."""
    seen: set[str] = set(known)
    out: list[Row] = []
    for rows in per_source_rows:
        for row in rows:
            if row.text not in seen:
                seen.add(row.text)
                out.append(row)
    return out


def manifest(
    sources: Sequence[Source], reports: Sequence[SourceReport], seed: int, total: int
) -> str:
    lines = [
        "# Corpus manifest",
        "",
        f"Seed {seed}. {total} sentences in sentences.tsv. Sentences are 8-60 characters, end in "
        "。？！, are typable by the typist (prepare.py's check_text), mostly Japanese, deduplicated, "
        "capped per document and per source. Fetched with the User-Agent `typist-eval/0.1`, at "
        "least 1 s between requests, every response cached. This text is not to be committed "
        "to the repository.",
        "",
    ]
    for source, report in zip(sources, reports):
        lines += [
            f"## {source.name}",
            "",
            f"- how fetched: {source.how}",
            f"- date filter: {source.date_filter}",
            f"- licence: {source.licence}",
            f"- believed human-written because: {source.human}",
            f"- documents fetched {report.docs}, with a usable sentence {report.docs_with_sentences}, "
            f"usable sentences {report.candidates}, selected {report.selected} "
            f"(at most {source.doc_cap} per document)",
            f"- requests sent {report.requests}, answered from cache {report.cache_hits}",
        ]
        if report.error:
            lines.append(f"- UNAVAILABLE OR PARTIAL: {report.error}")
        if report.failed:
            lines.append(
                f"- PARTIAL: {report.failed} requests gave up and their pages are missing, "
                f"e.g. {'; '.join(s[:140] for s in report.failure_samples)}"
            )
        if report.budget_stops:
            lines.append(
                f"- PARTIAL: the request budget stopped the fetch {report.budget_stops} time(s)"
            )
        if report.docs == 0 and not report.error:
            lines.append("- UNAVAILABLE: the source returned no usable document")
        lines.append("")
    return "\n".join(lines)


def parse_args(argv: list[str] | None) -> argparse.Namespace:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--out", required=True, help="the corpus directory (outside the repo)")
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--per-source", type=int, default=600)
    ap.add_argument(
        "--source-cap",
        action="append",
        default=[],
        metavar="NAME=N",
        help="a different cap for one source (repeatable), e.g. wikipedia=800",
    )
    ap.add_argument(
        "--sources",
        default=",".join(ROUND1),
        help="comma-separated names; the round-1 five by default, round 2 adds "
        + ", ".join(s.name for s in ROUND2),
    )
    ap.add_argument(
        "--budget",
        action="append",
        default=[],
        metavar="NAME=N",
        help="a request budget: wikibooks, wikivoyage, egov or progit (repeatable)",
    )
    ap.add_argument(
        "--exclude-from",
        metavar="SENTENCES_TSV",
        help="drop every sentence found in this earlier corpus's sentences.tsv",
    )
    ap.add_argument("--wiki-requests", type=int, default=Budgets.wikipedia)
    ap.add_argument("--wikinews-requests", type=int, default=Budgets.wikinews)
    ap.add_argument("--kokkai-requests", type=int, default=Budgets.kokkai)
    ap.add_argument("--max-requests", type=int, default=500)
    ap.add_argument("--delay", type=float, default=1.0, help="seconds between requests (>= 1)")
    ap.add_argument(
        "--wikimedia-delay",
        type=float,
        default=WIKIMEDIA_DELAY,
        help="the starting delay for wikipedia.org / wikinews.org, which answer 429 to faster "
        "requests from a generic User-Agent (it still doubles on every 429)",
    )
    ap.add_argument(
        "--cache-only",
        action="store_true",
        help="send nothing: rebuild sentences.tsv from the cache (a missing page is skipped)",
    )
    return ap.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    logging.basicConfig(level=logging.INFO, format="%(message)s", stream=sys.stderr)
    args = parse_args(argv)
    out = Path(args.out)
    wanted = [n for n in args.sources.split(",") if n]
    unknown = sorted(set(wanted) - {s.name for s in SOURCES})
    if unknown:
        log.error("fetch: unknown source %s", ", ".join(unknown))
        return 2
    try:
        ensure_outside_repo(out)
        out.mkdir(parents=True, exist_ok=True)
    except OSError as err:
        log.error("fetch: %s", err)
        return 2
    if min(args.delay, args.wikimedia_delay) < 1.0:
        log.error("fetch: the delays must be at least 1 second")
        return 2
    chosen = [s for s in SOURCES if s.name in wanted]
    fetcher = Fetcher(
        out / "http-cache",
        0 if args.cache_only else args.max_requests,
        args.delay,
        host_delays={h: args.wikimedia_delay for h in WIKIMEDIA_HOSTS},
    )
    budgets = Budgets(args.wiki_requests, args.wikinews_requests, args.kokkai_requests)
    named = {k: int(v) for k, _, v in (b.partition("=") for b in args.budget)}
    if set(named) - {"wikibooks", "wikivoyage", "egov", "progit"}:
        log.error("fetch: unknown budget name in %s", args.budget)
        return 2
    budgets = replace(budgets, **named)
    known = read_known_texts(Path(args.exclude_from)) if args.exclude_from else frozenset()
    caps = {k: int(v) for k, _, v in (c.partition("=") for c in args.source_cap)}
    results = [
        run_source(s, fetcher, args.seed, budgets, caps.get(s.name, args.per_source))
        for s in chosen
    ]
    rows = merge([r for r, _ in results], known)
    runstore.write_table(
        out / "sentences.tsv",
        COLUMNS,
        [(r.sid, r.source, r.doc, r.date, r.licence, r.text) for r in rows],
    )
    reports = [rep for _, rep in results]
    runstore.write_atomically(
        out / "MANIFEST.md", manifest(chosen, reports, args.seed, len(rows)) + "\n"
    )
    for rep in reports:
        print(
            f"{rep.name}: docs {rep.docs}, usable sentences {rep.candidates}, selected "
            f"{rep.selected}, requests {rep.requests}"
            + (f"  [{rep.error}]" if rep.error else "")
        )
    print(f"{len(rows)} sentences -> {out / 'sentences.tsv'}; live requests {fetcher.requests}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
