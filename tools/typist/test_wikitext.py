"""Wikitext to prose lines."""

from __future__ import annotations

from typist.wikitext import strip_wikitext


def test_links_bold_and_references_become_plain_text() -> None:
    wikitext = "'''東京'''は[[日本]]の[[首都|みやこ]]である。<ref>出典</ref>"
    assert strip_wikitext(wikitext) == ["東京は日本のみやこである。"]


def test_templates_tables_and_comments_are_dropped_even_nested() -> None:
    wikitext = "{{Infobox|a={{b|c}}}}\n<!-- memo -->\n{|\n| 表\n|}\n本文です。"
    assert strip_wikitext(wikitext) == ["本文です。"]


def test_headings_lists_and_file_lines_are_not_prose() -> None:
    wikitext = "== 見出し ==\n* 箇条書き\n[[File:a.jpg|thumb|説明[[リンク]]]]\n文です。\n[[Category:猫]]"
    assert strip_wikitext(wikitext) == ["文です。"]


def test_html_entities_are_decoded_and_tags_removed() -> None:
    assert strip_wikitext("A&amp;B<br />です。") == ["A&Bです。"]
