"""Choosing typable sentences out of documents."""

from __future__ import annotations

from typist.corpus import Doc, select, split_sentences, usable


def doc(doc_id: str, *paragraphs: str, source: str = "s") -> Doc:
    return Doc(source, doc_id, "t", "u", "2020-01-01", "L", tuple(paragraphs))


def test_sentences_are_cut_at_terminators_and_keep_closing_brackets() -> None:
    got = split_sentences("彼は言った。「行こう。」そして去った！残り")
    assert got == ["彼は言った。", "「行こう。」", "そして去った！"]


def test_a_tail_without_a_terminator_is_dropped() -> None:
    assert split_sentences("見出しだけ") == []


def test_usable_accepts_a_plain_sentence_and_normalises_it() -> None:
    assert usable("今日は２０日です。") == "今日は20日です。"


def test_usable_rejects_by_length() -> None:
    assert usable("短い。") is None
    assert usable("あ" * 60 + "。") is None


def test_usable_rejects_what_the_typist_cannot_type() -> None:
    assert usable("これは……だめな文です。") is None
    assert usable("空白 を含む文章です。") is None


def test_usable_rejects_urls_and_mostly_ascii() -> None:
    assert usable("詳しくは http://example.com を見てください。") is None
    assert usable("This is an English sentence only。") is None


def test_usable_rejects_unbalanced_brackets_and_a_leading_closer() -> None:
    assert usable("「行こうと言ったのは彼です。") is None
    assert usable("」と彼は言いました。") is None


def test_select_caps_per_document_and_drops_repeats() -> None:
    text = "".join(f"{n}番目の文章はこれです。" for n in range(10))
    rows = select([doc("a", text), doc("b", text)], seed=0, doc_cap=3, source_cap=100)
    assert [r.doc for r in rows].count("s:a") == 3
    assert len({r.text for r in rows}) == len(rows)


def test_select_is_stable_for_one_seed_and_changes_with_another() -> None:
    text = "".join(f"{n}番目の文章はこれです。" for n in range(30))
    first = select([doc("a", text)], 1, 5, 100)
    assert first == select([doc("a", text)], 1, 5, 100)
    assert first != select([doc("a", text)], 2, 5, 100)


def test_select_caps_the_source_without_letting_one_document_dominate() -> None:
    docs = [
        doc(f"d{i}", "".join(f"{i}と{n}の文章はこれです。" for n in range(5)))
        for i in range(20)
    ]
    rows = select(docs, 0, 5, 40)
    assert len(rows) == 40
    assert len({r.doc for r in rows}) > 10
