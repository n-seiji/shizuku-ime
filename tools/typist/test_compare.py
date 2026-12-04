"""Pairing two runs, the per-source numbers and the document bootstrap."""

from __future__ import annotations

from pathlib import Path

import pytest
from imeeval import runstore

from typist import compare
from typist.compare import CompareError, Pair, Rec, bootstrap, check_comparable, load_run, pair_up, summarize

COLUMNS = ("id", "scene", "aspect", "status", "reason", "minimal", "spent", "extra", "keys", "want", "got")


def make_run(tmp: Path, name: str, extras: dict[str, int], seed: str = "0", scene: str = "wp") -> Path:
    run = tmp / name
    run.mkdir()
    runstore.write_summary(run / "summary.tsv", [("input", "dev.tsv"), ("seed", seed)])
    runstore.write_table(
        run / "sentences.tsv",
        COLUMNS,
        [(i, scene, "x", "done", "", 10, 10 + e, e, "k", "", "") for i, e in extras.items()],
    )
    return run


def rec(ident: str, doc: str, extra: int, source: str = "a") -> Rec:
    return Rec(ident, source, doc, "done", 10, extra, "")


def test_runs_over_different_inputs_or_seeds_are_refused(tmp_path: Path) -> None:
    a = make_run(tmp_path, "a", {"1.1": 0})
    b = make_run(tmp_path, "b", {"1.1": 0}, seed="1")
    with pytest.raises(CompareError, match="seed"):
        check_comparable(a, b)


def test_runs_with_different_sentences_cannot_be_paired() -> None:
    with pytest.raises(CompareError):
        pair_up({"1.1": rec("1.1", "d", 0)}, {"2.1": rec("2.1", "d", 0)})


def test_the_sidecar_gives_source_and_document(tmp_path: Path) -> None:
    run = make_run(tmp_path, "a", {"1.1": 2})
    got = load_run(run, {"1.1": ("kokkai", "kokkai:7")})
    assert (got["1.1"].source, got["1.1"].doc) == ("kokkai", "kokkai:7")
    plain = load_run(run, None)
    assert (plain["1.1"].source, plain["1.1"].doc) == ("wp", "1.1")


def test_summary_counts_better_worse_same_and_scores_per_source() -> None:
    base = {"1.1": rec("1.1", "d1", 4, "a"), "2.1": rec("2.1", "d2", 2, "b"), "3.1": rec("3.1", "d3", 1, "b")}
    cand = {"1.1": rec("1.1", "d1", 1, "a"), "2.1": rec("2.1", "d2", 3, "b"), "3.1": rec("3.1", "d3", 1, "b")}
    s = summarize(pair_up(base, cand), 200)
    assert (s["better"], s["worse"], s["same"], s["extra_delta_sum"]) == (1, 1, 1, -2)
    assert s["better_ids"] == ["1.1"] and s["worse_ids"] == ["2.1"]
    assert s["per_source"]["a"]["score_before"] == 0.4  # type: ignore[index]
    assert s["per_source"]["b"]["score_after"] == 0.2  # type: ignore[index]
    assert s["total"]["score_before"] == 0.2333  # type: ignore[index]


def test_bootstrap_is_reproducible_and_brackets_a_consistent_gain() -> None:
    pairs = [Pair(rec(f"{n}.1", f"d{n}", 3), rec(f"{n}.1", f"d{n}", 1)) for n in range(30)]
    first = bootstrap(pairs, 300)
    assert first == bootstrap(pairs, 300)
    assert first.high < 0 and first.low <= first.high


def test_bootstrap_resamples_documents_not_sentences() -> None:
    # one document holds every change; sentence resampling would give a tight interval
    pairs = [Pair(rec("1.1", "big", 10), rec("1.1", "big", 0))]
    pairs += [Pair(rec(f"{n}.1", f"d{n}", 0), rec(f"{n}.1", f"d{n}", 0)) for n in range(2, 12)]
    ci = bootstrap(pairs, 500)
    assert ci.high >= 0  # a resample without the big document shows no gain


def test_main_prints_a_json_report(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    a = make_run(tmp_path, "a", {"1.1": 3, "2.1": 0})
    b = make_run(tmp_path, "b", {"1.1": 0, "2.1": 0})
    assert compare.main([str(a), str(b), "--json", "--resamples", "50"]) == 0
    assert '"better": 1' in capsys.readouterr().out


def test_macro_score_is_the_mean_of_the_source_scores_and_kinds_split_the_extra_keys() -> None:
    def r(ident: str, source: str, extra: int, notation: int) -> Rec:
        return Rec(ident, source, ident, "done", 10, extra, "", notation)

    base = {"1": r("1", "a", 4, 1), "2": r("2", "b", 0, 0), "3": r("3", "b", 0, 0)}
    cand = {"1": r("1", "a", 2, 0), "2": r("2", "b", 1, 1), "3": r("3", "b", 0, 0)}
    s = summarize(pair_up(base, cand), 50)
    assert s["macro_score"] == {"before": 0.2, "after": 0.125}  # a: 0.4 -> 0.2, b: 0 -> 0.05
    assert s["kinds"] == {"notation_before": 1, "notation_after": 1, "other_before": 3, "other_after": 2}


def test_a_comparison_of_a_run_with_itself_has_no_difference_at_all(tmp_path: Path) -> None:
    run = make_run(tmp_path, "a", {"1.1": 3, "2.1": 0, "3.1": 7})
    pairs = pair_up(load_run(run, None), load_run(run, None))
    s = summarize(pairs, 200)
    assert (s["score_difference"], s["ci95"], s["extra_delta_sum"]) == (0.0, [0.0, 0.0], 0)
    assert (s["better"], s["worse"]) == (0, 0)


def test_resamples_below_one_is_an_argument_error(capsys: pytest.CaptureFixture[str]) -> None:
    with pytest.raises(SystemExit) as exit_info:
        compare.parse_args(["a", "b", "--resamples", "0"])
    assert exit_info.value.code == 2
    assert "resamples" in capsys.readouterr().err
