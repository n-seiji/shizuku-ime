"""The stratified subset keeps the source mix and chooses by document hash."""

from __future__ import annotations

from collections import Counter

from typist.subset import quotas, subset


def make(counts: dict[str, int]) -> tuple[list[str], list[dict[str, str]]]:
    lines, meta = [], []
    for source, n in counts.items():
        for k in range(n):
            lines.append(f"{source}\tv\twhole\t{k}\tg{k}\tア")
            meta.append({"id": f"{len(lines)}.1", "sid": f"{source}-{k}", "source": source, "doc": f"{source}:{k // 3}"})
    return lines, meta


def test_quotas_follow_the_mix_and_add_up_to_the_size() -> None:
    got = quotas({"a": 500, "b": 300, "c": 200}, 250)
    assert got == {"a": 125, "b": 75, "c": 50}
    assert sum(quotas({"a": 7, "b": 7, "c": 7}, 10).values()) == 10


def test_a_source_with_fewer_sentences_than_its_share_gives_all_it_has() -> None:
    assert quotas({"a": 2, "b": 998}, 100)["a"] <= 2


def test_the_subset_is_deterministic_and_renumbers_ids() -> None:
    lines, meta = make({"a": 60, "b": 40})
    rows, out_meta = subset(lines, meta, 20)
    assert (rows, out_meta) == subset(lines, meta, 20)
    assert [m[0] for m in out_meta] == [f"{n}.1" for n in range(1, 21)]
    assert Counter(m[2] for m in out_meta) == {"a": 12, "b": 8}


def test_sentences_of_a_document_stay_together() -> None:
    lines, meta = make({"a": 90})
    _, out_meta = subset(lines, meta, 30)
    docs = Counter(m[3] for m in out_meta)
    assert sorted(docs.values()).count(3) >= 9
