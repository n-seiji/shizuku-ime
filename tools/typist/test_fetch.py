"""The fetch.py orchestration with fake sources: partial failure, merging, the manifest."""

from __future__ import annotations

from typist.corpus import Doc, Row
from typist.fetch import Budgets, Source, SourceReport, manifest, merge, run_source
from typist.fetch_http import FetchError, Fetcher


def source(fetch) -> Source:  # type: ignore[no-untyped-def]
    return Source("s", "how", "date", "lic", "human", 5, fetch)


def fetcher(tmp_path) -> Fetcher:  # type: ignore[no-untyped-def]
    return Fetcher(tmp_path, 10)


def test_a_source_that_raises_is_reported_with_the_reason_and_gives_no_rows(tmp_path) -> None:  # type: ignore[no-untyped-def]
    def boom(f: Fetcher, seed: int, b: Budgets) -> list[Doc]:
        raise FetchError("HTTP 503: https://x/")

    rows, report = run_source(source(boom), fetcher(tmp_path), 0, Budgets(), 100)
    assert rows == [] and "503" in report.error


def test_counts_cover_documents_candidates_and_selected_rows(tmp_path) -> None:  # type: ignore[no-untyped-def]
    docs = [Doc("s", "1", "t", "u", "2020-01-01", "L", ("これは普通の文章です。", "もう一つの文章です。")), Doc("s", "2", "t", "u", "", "L", ("見出し",))]
    rows, report = run_source(source(lambda f, s, b: docs), fetcher(tmp_path), 0, Budgets(), 1)
    assert (report.docs, report.docs_with_sentences, report.candidates, report.selected) == (2, 1, 2, 1)
    assert len(rows) == 1


def test_a_sentence_seen_in_an_earlier_source_is_dropped_from_a_later_one() -> None:
    a = Row("a-1", "a", "a:1", "", "L", "同じ文章です。")
    b = Row("b-1", "b", "b:1", "", "L", "同じ文章です。")
    assert merge([[a], [b]]) == [a]


def test_the_manifest_names_an_unavailable_source() -> None:
    src = source(lambda f, s, b: [])
    text = manifest([src], [SourceReport("s", 0, 0, 0, 0, 3, 0, "FetchError: HTTP 403")], 0, 0)
    assert "UNAVAILABLE OR PARTIAL: FetchError: HTTP 403" in text
    assert "believed human-written because: human" in text
