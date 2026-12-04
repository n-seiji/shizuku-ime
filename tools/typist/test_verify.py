"""The verified / unverified split and the input files, with both analyzers faked."""

from __future__ import annotations

from pathlib import Path

from imeeval import runstore

from typist.corpus import Row
from typist.inputs import UNVERIFIED_ASPECT, parse_input
from typist.prepare import Morph
from typist.readings import Reading
from typist.verify import check_rows, split_of, write_all

LEXICON = {"猫": "ネコ", "犬": "イヌ"}


def first(text: str) -> list[Morph]:
    return [Morph(c, LEXICON.get(c, c), False, c in "。") for c in text]


def second_agreeing(text: str) -> list[Reading]:
    return [Reading(c, LEXICON.get(c)) for c in text]



def row(sid: str, text: str, doc: str) -> Row:
    return Row(sid, "src", doc, "2020-01-01", "L", text)


def test_a_sentence_is_verified_only_when_the_analyzers_agree() -> None:
    rows = [row("a", "猫犬猫犬。", "d1"), row("b", "猫猫猫猫。", "d2")]
    both = check_rows(rows, first, second_agreeing)
    assert [c.status for c in both] == ["verified", "verified"]
    differing = check_rows(rows, first, lambda t: [Reading(c, "ワン" if c == "犬" else "ネコ" if c == "猫" else None) for c in t])
    assert [c.status for c in differing] == ["differs", "verified"]


def test_prepare_rejections_are_kept_apart_with_their_reason() -> None:
    (c,) = check_rows([row("a", "猫 犬。", "d")], first, second_agreeing)
    assert (c.status, c.reason) == ("rejected", "space")


def test_a_document_is_wholly_in_one_split() -> None:
    assert split_of("src:doc-1") == split_of("src:doc-1")
    assert {split_of(f"src:{n}") for n in range(40)} == {"dev", "heldout"}


def test_written_inputs_parse_and_the_meta_file_maps_ids_to_sources(tmp_path: Path) -> None:
    rows = [row(f"s{n}", "猫犬猫犬。", f"doc{n}") for n in range(20)]
    rows.append(row("bad", "猫犬猫犬。", "docX"))
    checked = check_rows(rows[:-1], first, second_agreeing)
    checked += check_rows(
        rows[-1:], first, lambda t: [Reading(c, "ワン") for c in t]
    )
    write_all(tmp_path, checked)
    dev = parse_input((tmp_path / "dev.tsv").read_text(encoding="utf-8"))
    held = parse_input((tmp_path / "heldout.tsv").read_text(encoding="utf-8"))
    assert len(dev) + len(held) == 20
    assert all(s.aspect == "verified-reading" and s.scene == "src" for s in dev + held)
    meta = runstore.read_table(tmp_path / "dev.meta.tsv")
    assert [m["id"] for m in meta] == [s.ident for s in dev]
    assert all(m["source"] == "src" for m in meta)
    (loose,) = parse_input((tmp_path / "unverified.tsv").read_text(encoding="utf-8"))
    assert loose.aspect == UNVERIFIED_ASPECT
    assert "src" in (tmp_path / "VERIFY.md").read_text(encoding="utf-8")


def test_ipadic_kana_is_field_seven_and_unknown_words_have_none() -> None:
    from typist.verify import ipadic_kana

    assert ipadic_kana("名詞,代名詞,一般,*,*,*,私,ワタシ,ワタシ") == "ワタシ"
    assert ipadic_kana("名詞,一般,*,*,*,*,*") is None
    assert ipadic_kana("名詞,数,*,*,*,*,*") is None


def test_split_names_and_salt_give_a_second_independent_split(tmp_path: Path) -> None:
    docs = [f"src:{i}" for i in range(40)]
    assert split_of("src:1") in ("dev", "heldout")  # round 1 unchanged
    named = [split_of(d, ("explore", "heldout2"), "r2") for d in docs]
    assert set(named) == {"explore", "heldout2"}
    assert named == [split_of(d, ("explore", "heldout2"), "r2") for d in docs]
    assert named != [split_of(d, ("explore", "heldout2")) for d in docs]
    rows = [row(f"s{i}", "猫犬猫犬。", docs[i]) for i in range(len(docs))]
    write_all(tmp_path, check_rows(rows, first, second_agreeing), ("explore", "heldout2"), "r2")
    assert (tmp_path / "explore.tsv").is_file() and (tmp_path / "heldout2.meta.tsv").is_file()
    assert not (tmp_path / "dev.tsv").exists()
