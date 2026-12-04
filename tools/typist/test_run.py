"""run.py end to end against the fake binary in tools/conftest.py (its conversion commits the
typed keys, so an ASCII target is typed with no correction)."""

from pathlib import Path
from types import SimpleNamespace

import pytest
from imeeval import runstore

from typist import run
from typist.inputs import UNVERIFIED_ASPECT

ROW = "日常\t基本\tchunk\t1\tabcd\tab|cd\n"


def write_input(tmp: Path, text: str = ROW) -> str:
    path = tmp / "in.tsv"
    path.write_text(text, encoding="utf-8")
    return str(path)


def only_run(fake: SimpleNamespace) -> Path:
    (path,) = (fake.data / "runs").iterdir()
    return path


def test_a_clean_sentence_scores_zero_and_the_run_is_written_outside_the_repo(
    fake: SimpleNamespace, capsys: pytest.CaptureFixture[str]
) -> None:
    assert run.main([write_input(fake.tmp)]) == 0
    out = capsys.readouterr().out
    assert "done 1  gave_up 0  unreachable 0" in out
    assert "extra keys 0 / minimal keys" in out
    summary = runstore.read_summary(only_run(fake) / "summary.tsv")
    assert (summary["score"], summary["judge"], summary["done"]) == (
        "0.0000",
        "required",
        "1",
    )


def test_typed_text_is_saved_and_printed_only_with_text(
    fake: SimpleNamespace, capsys: pytest.CaptureFixture[str]
) -> None:
    run.main([write_input(fake.tmp)])
    run_dir = only_run(fake)
    (row,) = runstore.read_table(run_dir / "sentences.tsv")
    assert (row["want"], row["got"]) == ("", "")
    assert all(
        a["committed"] == "" and a["marked"] == ""
        for a in runstore.read_table(run_dir / "actions.tsv")
    )
    run.main([write_input(fake.tmp), "--text"])
    newest = max((fake.data / "runs").iterdir())
    (row,) = runstore.read_table(newest / "sentences.tsv")
    assert (row["want"], row["got"]) == ("abcd", "abcd")


def test_the_actions_log_has_the_key_line(fake: SimpleNamespace) -> None:
    run.main([write_input(fake.tmp)])
    run_dir = only_run(fake)
    (row,) = runstore.read_table(run_dir / "sentences.tsv")
    assert row["keys"].replace("<enter>", "") == "abcd"
    moves = [a["move"] for a in runstore.read_table(run_dir / "actions.tsv")]
    assert moves[0].startswith("type") and moves.count("enter") == row["keys"].count(
        "<enter>"
    )


def test_a_target_the_binary_cannot_produce_is_unreachable_and_still_scored(
    fake: SimpleNamespace, capsys: pytest.CaptureFixture[str]
) -> None:
    assert run.main([write_input(fake.tmp, "日常\t基本\tchunk\t1\tabxd\tab|cd\n")]) == 0
    out = capsys.readouterr().out
    assert "unreachable 1" in out and "extra keys 0 " not in out


def test_the_results_directory_must_be_outside_the_repository(
    fake: SimpleNamespace, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv(
        "SHIZUKU_TYPIST_DIR", str(run.REPO_ROOT / "tools" / "typist" / "results")
    )
    assert run.main([write_input(fake.tmp)]) == 2
    assert not (run.REPO_ROOT / "tools" / "typist" / "results").exists()


def test_the_seed_option_changes_the_chunking(fake: SimpleNamespace) -> None:
    text = "日常\t基本\tchunk\t1\tabcdefghijkl\ta|b|c|d|e|f|g|h|i|j|k|l\n"
    lines = set()
    for seed in range(4):
        run.main([write_input(fake.tmp, text), "--seed", str(seed)])
    for path in (fake.data / "runs").iterdir():
        (row,) = runstore.read_table(path / "sentences.tsv")
        lines.add(row["keys"])
    assert len(lines) > 1


def test_unverified_readings_are_counted_apart(
    fake: SimpleNamespace, capsys: pytest.CaptureFixture[str]
) -> None:
    text = (
        "日常\t基本\tchunk\t1\tabcd\tab|cd\n"
        f"prepared\t{UNVERIFIED_ASPECT}\twhole\t2\tabxd\tab|cd\n"
    )
    assert run.main([write_input(fake.tmp, text)]) == 0
    out = capsys.readouterr().out
    assert "reading not verified: 1 sentences, unreachable 1" in out
    summary = runstore.read_summary(only_run(fake) / "summary.tsv")
    assert (summary["unverified_unreachable"], summary["verified_score"]) == (
        "1",
        "0.0000",
    )


def test_the_summary_records_the_input_path_and_actions_have_a_candidates_column(
    fake: SimpleNamespace,
) -> None:
    path = write_input(fake.tmp)
    run.main([path, "--text"])
    run_dir = only_run(fake)
    assert runstore.read_summary(run_dir / "summary.tsv")["input_path"] == str(Path(path).resolve())
    assert "candidates" in runstore.read_table(run_dir / "actions.tsv")[0]


@pytest.fixture(autouse=True)
def plain_same_word(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(run, "sudachi_same_word", lambda: lambda a, b: a == b)


def test_notation_extra_is_recorded_per_sentence_and_in_the_summary(fake: SimpleNamespace) -> None:
    run.main([write_input(fake.tmp, "日常\t基本\tchunk\t1\tabxd\tab|cd\n")])
    run_dir = only_run(fake)
    (row,) = runstore.read_table(run_dir / "sentences.tsv")
    summary = runstore.read_summary(run_dir / "summary.tsv")
    assert row["notation_extra"] == "0"
    assert int(summary["notation_extra"]) + int(summary["other_extra"]) == int(summary["extra_keys"])
