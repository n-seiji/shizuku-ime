"""The parsers of the source modules, on small hand-made responses (no network)."""

from __future__ import annotations

import bz2
import io
import json
import zipfile

import tarfile

from typist import (
    fetch,
    src_aozora,
    src_egov,
    src_kokkai,
    src_livedoor,
    src_progit,
    src_tatoeba,
    src_wiki,
)


def zipped(name: str, data: bytes) -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        z.writestr(name, data)
    return buf.getvalue()


def test_aozora_strips_header_ruby_notes_and_footer() -> None:
    text = (
        "題名\r\n著者\r\n-------------------------------------------------------\r\n"
        "【テキスト中に現れる記号について】\r\n"
        "-------------------------------------------------------\r\n"
        "｜吾輩《わがはい》は猫である。［＃改ページ］\r\n\r\n　名前はまだ無い。\r\n"
        "底本：「何か」\r\n"
    )
    assert src_aozora.strip_aozora(text) == ["吾輩は猫である。", "名前はまだ無い。"]


def test_aozora_chooses_modern_orthography_free_works_by_the_listed_author() -> None:
    def work(wid: str, kind: str, copyright_: str) -> dict[str, str]:
        return {
            "作品ID": wid,
            "姓": "夏目",
            "名": "漱石",
            "文字遣い種別": kind,
            "作品著作権フラグ": copyright_,
            "人物著作権フラグ": "なし",
            "役割フラグ": "著者",
            "テキストファイルURL": f"https://www.aozora.gr.jp/cards/1/files/{wid}.zip",
        }

    index = [work("1", "旧字旧仮名", "なし"), work("2", "新字新仮名", "あり"), work("3", "新字新仮名", "なし")]
    got = src_aozora.choose_works(index, 0, (("夏目漱石", 2),))
    assert [w["作品ID"] for w in got] == ["3"]


def test_aozora_text_zip_is_decoded_from_shift_jis() -> None:
    raw = zipped("a.txt", "吾輩は猫である。".encode("cp932"))
    assert src_aozora.read_text_zip(raw) == "吾輩は猫である。"


def test_kokkai_speech_loses_the_speaker_prefix_and_remarks() -> None:
    speech = "○山田委員長　これより会議を開きます。（拍手）\r\n　次に議題に入ります。"
    assert src_kokkai.clean_speech(speech) == [
        "これより会議を開きます。",
        "次に議題に入ります。",
    ]


def test_kokkai_skips_the_header_record() -> None:
    records = {
        "speechRecord": [
            {"speaker": "会議録情報", "speech": "x", "speechID": "h"},
            {"speaker": "山田", "speech": "○山田君　質問します。", "speechID": "a_001", "date": "2010-01-02"},
        ]
    }
    docs = src_kokkai.speech_docs(json.dumps(records).encode())
    assert [(d.doc_id, d.date, d.paragraphs) for d in docs] == [("a_001", "2010-01-02", ("質問します。",))]


def test_tatoeba_keeps_sentences_dated_before_the_cutoff_only() -> None:
    rows = (
        "1\tjpn\t古い文です。\ta\t2012-01-01 00:00:00\t2013-01-01 00:00:00\n"
        "2\tjpn\t新しい文です。\ta\t2023-01-01 00:00:00\t\\N\n"
        "3\tjpn\t直した文です。\ta\t2012-01-01 00:00:00\t2023-05-01 00:00:00\n"
        "4\tjpn\t日付不明です。\ta\t\\N\t\\N\n"
    )
    docs = src_tatoeba.tatoeba_docs(rows)
    assert [d.doc_id for d in docs] == ["1"]
    assert src_tatoeba.unpack(bz2.compress(rows.encode())) == rows


def test_wikinews_date_comes_from_the_template_else_the_revision() -> None:
    assert src_wiki.wikinews_date("{{日付|2005年7月2日}}本文", "2022-01-01T00:00:00Z") == "2005-07-02"
    assert src_wiki.wikinews_date("本文", "2022-01-01T00:00:00Z") == "2022-01-01"


def genre_work(wid: str, author: str, ndc: str, updated: str = "2015-01-01") -> dict[str, str]:
    return {
        "作品ID": wid,
        "人物ID": author,
        "姓": author,
        "名": "",
        "文字遣い種別": "新字新仮名",
        "作品著作権フラグ": "なし",
        "人物著作権フラグ": "なし",
        "役割フラグ": "著者",
        "分類番号": ndc,
        "公開日": "2010-01-01",
        "テキストファイル最終更新日": updated,
        "テキストファイルURL": f"https://www.aozora.gr.jp/cards/1/files/{wid}.zip",
    }


def test_aozora_genre_takes_the_class_a_few_works_per_author_and_nothing_revised_late() -> None:
    index = [
        genre_work("1", "甲", "NDC 913"),
        genre_work("2", "甲", "NDC 913"),
        genre_work("3", "甲", "NDC 913"),
        genre_work("4", "乙", "NDC K913 913"),
        genre_work("5", "丙", "NDC 914"),
        genre_work("6", "丁", "NDC 913", updated="2023-02-01"),
        genre_work("7", "夏目漱石", "NDC 913"),
    ]
    index[-1]["姓"], index[-1]["名"] = "夏目", "漱石"
    novel = src_aozora.Genre("aozora-novel", ("913",), 10, 2)
    got = src_aozora.choose_genre_works(index, 0, novel)
    assert sorted(w["作品ID"] for w in got if w["人物ID"] == "甲") in (["1", "2"], ["1", "3"], ["2", "3"])
    assert {w["作品ID"] for w in got} - {"1", "2", "3"} == set()  # no child, no essay, no late revision, no round-1 author
    kids = src_aozora.Genre("aozora-children", ("K",), 10, 2)
    assert [w["作品ID"] for w in src_aozora.choose_genre_works(index, 0, kids)] == ["4"]


def test_a_work_with_two_genre_classes_belongs_to_the_genre_of_its_first_class_only() -> None:
    index = [genre_work("1", "甲", "NDC 913 914"), genre_work("2", "乙", "NDC 914 913")]
    novel = src_aozora.Genre("aozora-novel", ("913",), 10, 2)
    essay = src_aozora.Genre("aozora-essay", ("914", "915"), 10, 2)
    assert [w["作品ID"] for w in src_aozora.choose_genre_works(index, 0, novel)] == ["1"]
    assert [w["作品ID"] for w in src_aozora.choose_genre_works(index, 0, essay)] == ["2"]


def test_egov_list_keeps_recent_unrepealed_acts_in_force_before_the_cutoff() -> None:
    def law(lid: str, promulgated: str, enforced: str, repeal: str = "None") -> dict[str, object]:
        return {
            "law_info": {"law_id": lid, "promulgation_date": promulgated},
            "revision_info": {
                "law_title": f"法{lid}",
                "amendment_enforcement_date": enforced,
                "repeal_status": repeal,
            },
        }

    raw = json.dumps(
        {
            "next_offset": 3,
            "laws": [
                law("a", "2001-01-01", "2020-04-01"),
                law("b", "1950-01-01", "2020-04-01"),
                law("c", "2001-01-01", "2020-04-01", repeal="Repeal"),
                law("d", "2001-01-01", "2023-04-01"),
            ],
        }
    ).encode()
    laws, nxt = src_egov.parse_list(raw)
    assert [d["id"] for d in laws] == ["a"] and nxt == 3


def test_egov_sentences_drop_ruby_and_refuse_a_doctype() -> None:
    xml = "<law><Paragraph><Sentence>国は<Ruby>責任<Rt>せきにん</Rt></Ruby>を負う。</Sentence></Paragraph></law>"
    assert src_egov.law_sentences(xml.encode()) == ["国は責任を負う。"]
    try:
        src_egov.law_sentences(b"<!DOCTYPE x><law/>")
    except ValueError:
        return
    raise AssertionError("a DOCTYPE must be refused")


def make_ldcc(files: dict[str, str]) -> bytes:
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tar:
        for name, text in files.items():
            data = text.encode()
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    return buf.getvalue()


def test_livedoor_reads_categories_and_drops_articles_dated_after_the_cutoff() -> None:
    article = "http://example.invalid/a/1\n2012-03-06T13:00:00+0900\n題名\n本文一行目です。\n\n本文二行目です。\n"
    raw = make_ldcc(
        {
            "text/it-life-hack/it-life-hack-1.txt": article,
            "text/it-life-hack/LICENSE.txt": "licence",
            "text/peachy/peachy-2.txt": article,
            "text/smax/smax-3.txt": article.replace("2012-03-06", "2023-03-06"),
        }
    )
    docs = src_livedoor.livedoor_docs(raw, "livedoor-tech", src_livedoor.TECH)
    assert [(d.doc_id, d.date, d.title, d.paragraphs) for d in docs] == [
        ("it-life-hack-1", "2012-03-06", "題名", ("本文一行目です。", "本文二行目です。"))
    ]


def test_progit_keeps_japanese_prose_and_drops_comments_code_and_markup() -> None:
    text = "\n".join(
        [
            "//////////////////////////",
            "This English original is a comment.",
            "//////////////////////////",
            "==== 見出し",
            "これは`git commit`で記録する*重要な*手順です。(((index)))",
            "----",
            "$ git status",
            "----",
            "* 箇条書きの項目も文章です。",
            "image::images/a.png[図]",
            "詳細は<<ch01,第1章>>を見てください。",
        ]
    )
    assert src_progit.strip_asciidoc(text) == [
        "これはgit commitで記録する重要な手順です。",
        "箇条書きの項目も文章です。",
        "詳細は第1章を見てください。",
    ]


def test_progit_commit_and_tree_listings_are_read() -> None:
    commits = json.dumps([{"sha": "abc", "commit": {"committer": {"date": "2022-10-16T09:45:12Z"}}}])
    assert src_progit.parse_commit(commits.encode()) == ("abc", "2022-10-16")
    tree = json.dumps({"truncated": False, "tree": [{"path": "README.asc"}, {"path": "book/01/a.asc"}]})
    assert src_progit.book_files(tree.encode()) == ["book/01/a.asc"]


def test_round_two_sources_are_named_and_not_in_the_default_selection() -> None:
    names = {s.name for s in fetch.ROUND2}
    assert {"wikibooks", "wikivoyage", "egov-law", "progit-ja", "livedoor-life"} <= names
    assert names.isdisjoint(fetch.ROUND1)
    assert {s.name for s in fetch.SOURCES} >= names | set(fetch.ROUND1)


def test_merge_drops_sentences_of_an_earlier_corpus(tmp_path) -> None:  # type: ignore[no-untyped-def]
    from typist.corpus import Row

    def row(text: str) -> Row:
        return Row("s-" + text, "s", "s:1", "", "", text)

    got = fetch.merge([[row("甲。"), row("乙。")]], frozenset({"甲。"}))
    assert [r.text for r in got] == ["乙。"]
