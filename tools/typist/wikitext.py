"""MediaWiki wikitext to plain paragraphs (a text-only approximation, for choosing sentences).

Templates, tables, comments, references, tags, file and category links, headings and list lines
are dropped; `[[a|b]]` becomes b; bold and italics marks go. What is left is the prose lines.
"""

from __future__ import annotations

import html
import re

_COMMENT = re.compile(r"<!--.*?-->", re.DOTALL)
_BLOCK_TAGS = re.compile(
    r"<(ref|gallery|math|syntaxhighlight|source|code|pre|nowiki|timeline|imagemap)\b[^>]*?(?:/>|>.*?</\1\s*>)",
    re.DOTALL | re.IGNORECASE,
)
_TAG = re.compile(r"</?[A-Za-z][^>]*>")
_TEMPLATE = re.compile(r"\{\{[^{}]*\}\}")
_TABLE = re.compile(r"\{\|(?:(?!\{\|).)*?\|\}", re.DOTALL)
_MEDIA_LINE = re.compile(
    r"^\[\[(?:file|image|ファイル|画像|category|カテゴリ|[a-z]{2,3}):", re.IGNORECASE
)
_LINK = re.compile(r"\[\[([^\[\]|]*)(?:\|([^\[\]]*))?\]\]")
_EXTERNAL = re.compile(r"\[(?:https?:)?//[^\s\]]*(?:\s+([^\]]*))?\]")
_QUOTES = re.compile(r"'{2,5}")
_NOT_PROSE = "*#;:|!={ <"
_NESTING_LIMIT = 20


def _remove_nested(pattern: re.Pattern[str], text: str) -> str:
    for _ in range(_NESTING_LIMIT):
        stripped = pattern.sub("", text)
        if stripped == text:
            break
        text = stripped
    return text


def strip_wikitext(wikitext: str) -> list[str]:
    text = _COMMENT.sub("", wikitext)
    text = _BLOCK_TAGS.sub("", text)
    text = _remove_nested(_TABLE, text)
    text = _remove_nested(_TEMPLATE, text)
    text = "\n".join(
        line for line in text.split("\n") if not _MEDIA_LINE.match(line.strip())
    )
    text = _LINK.sub(lambda m: m[2] if m[2] is not None else m[1], text)
    text = _EXTERNAL.sub(lambda m: m[1] or "", text)
    text = _TAG.sub("", text)
    text = _QUOTES.sub("", text)
    text = html.unescape(text).replace("\xa0", " ")
    out = []
    for line in text.split("\n"):
        line = line.strip()
        if line and line[0] not in _NOT_PROSE and "[[" not in line and "]]" not in line:
            out.append(line)
    return out
