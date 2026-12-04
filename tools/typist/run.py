#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["SudachiPy", "sudachidict_core"]
# [tool.uv]
# exclude-newer = "7 days"
# ///
"""An automatic typist: types each target sentence through Shizuku's real key path (the headless
simulator, live conversion), corrects with fixed human-like moves until the committed text is the
target, and scores the effort in extra keys. No model is asked anything; every key is logged.

    mise run typist                                   # tools/dogfood/seed.tsv, judge required
    uv run --script tools/typist/run.py INPUT.tsv [--judge required|off] [--seed N]
                                        [--jobs N] [--limit N] [--show N] [--text]

Input: the six-column TSV of tools/dogfood (see inputs.py); the readings are already tokenized.
The moves are in strategy.py, the score in scoring.py. Environment: SHIZUKU_DICTIONARY and, with
--judge required (the default), SHIZUKU_JUDGE_DIR; SHIZUKU_BIN overrides the binary;
SHIZUKU_TYPIST_DIR (default ~/.local/share/shizuku-typist) receives runs/<commit>-<NNN>/:

  summary.tsv    totals and what was run
  actions.tsv    one row per decision: sentence, step, move, keys pressed, phase after it (with
                 --text also the underline, the committed text and the candidate list it opened)
  sentences.tsv  one row per sentence: status, keys, score (written last: a run is complete once
                 it exists)

Typed text (the target, the underline, the committed text) is printed and written only with --text.
--seed N is added to every sentence's seed, which changes the chunking and nothing else.
"""

from __future__ import annotations

import argparse
import logging
import os
import subprocess
import sys
import time
from datetime import UTC, datetime
from pathlib import Path

sys.path.insert(
    0, str(Path(__file__).resolve().parents[1])
)  # tools/, for imeeval and typist

from imeeval import runstore
from imeeval.simulator import (
    SimConfig,
    SimulatorError,
    make_config,
    preflight,
    simulate_keys,
)

from typist.driver import Typing, type_all
from typist.inputs import UNVERIFIED_ASPECT, InputError, SentenceInput, parse_input
from typist.scoring import Score, Totals, score_sentence, totals
from typist.episodes import Step, attribute, kind_totals
from typist.kinds import sudachi_same_word
from typist.strategy import Task
from typist.tasks import task_for

REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_INPUT = REPO_ROOT / "tools" / "dogfood" / "seed.tsv"
SOURCE_PATHS = ("src", "resources", "dictionary", "Cargo.toml", "Cargo.lock")
log = logging.getLogger("typist")


def typist_dir(environ: dict[str, str] | os._Environ[str]) -> Path:
    return runstore.data_dir(environ, "SHIZUKU_TYPIST_DIR", "shizuku-typist")


def ensure_outside_repo(path: Path) -> None:
    if path.resolve().is_relative_to(REPO_ROOT.resolve()):
        raise OSError(f"SHIZUKU_TYPIST_DIR must be outside the repository, got {path}")


def notation_extras(
    tasks: list[Task], typings: list[Typing], scores: list[Score]
) -> list[int]:
    """Per sentence, the extra keys spent on a chunk whose first output was the right word written
    differently (episodes.py); the rest of its extra keys is `other`."""
    same_word = sudachi_same_word() if any(sc.extra for sc in scores) else None
    out = []
    for task, typing, score in zip(tasks, typings, scores):
        if not score.extra or same_word is None:
            out.append(0)
            continue
        steps = [
            Step(a.label, a.keys, a.marked, a.committed, a.candidates)
            for a in typing.actions
        ]
        costs = attribute(score.extra, steps, task.tokens, task.chunk_ends, same_word)
        out.append(kind_totals(costs)[0])
    return out


def split_by_reading(
    sentences: list[SentenceInput], scores: list[Score]
) -> tuple[Totals, Totals]:
    """Totals of the sentences whose reading is not verified (prepare.py's), and of the rest."""
    unverified = [
        sc for s, sc in zip(sentences, scores) if s.aspect == UNVERIFIED_ASPECT
    ]
    rest = [sc for s, sc in zip(sentences, scores) if s.aspect != UNVERIFIED_ASPECT]
    return totals(unverified), totals(rest)


def git_state(root: Path) -> tuple[str, bool]:
    def git(*args: str) -> str:
        done = subprocess.run(
            ["git", "-C", str(root), *args],
            capture_output=True,
            encoding="utf-8",
            check=True,
        )
        return done.stdout.strip()

    try:
        return git("rev-parse", "--short", "HEAD"), bool(
            git("status", "--porcelain", "--", *SOURCE_PATHS)
        )
    except (OSError, subprocess.CalledProcessError) as err:
        log.warning("git state unavailable (%s); the run is named nogit", err)
        return "nogit", False


def parse_args(argv: list[str] | None) -> argparse.Namespace:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("input", nargs="?", default=str(DEFAULT_INPUT))
    ap.add_argument("--judge", choices=("required", "off"), default="required")
    ap.add_argument(
        "--seed", type=int, default=0, help="added to every sentence's seed"
    )
    ap.add_argument("--jobs", type=int, default=min(4, os.cpu_count() or 1))
    ap.add_argument(
        "--limit", type=int, default=0, help="type only the first N sentences"
    )
    ap.add_argument(
        "--show", type=int, default=5, help="list the N costliest sentences"
    )
    ap.add_argument(
        "--text", action="store_true", help="print and save the typed text too"
    )
    return ap.parse_args(argv)


def write_run(
    run_dir: Path,
    items: list[tuple[str, str]],
    sentences: list[SentenceInput],
    typings: list[Typing],
    scores: list[Score],
    notation: list[int],
    show_text: bool,
) -> None:
    runstore.write_summary(run_dir / "summary.tsv", items)
    actions = [
        (
            s.ident,
            a.n,
            a.label,
            a.keys,
            a.phase,
            a.marked if show_text else "",
            a.committed if show_text else "",
            "|".join(a.candidates) if show_text else "",
        )
        for s, t in zip(sentences, typings)
        for a in t.actions
    ]
    runstore.write_table(
        run_dir / "actions.tsv",
        ("id", "n", "move", "keys", "phase", "marked", "committed", "candidates"),
        actions,
    )
    rows = [
        (
            s.ident,
            s.scene,
            s.aspect,
            t.status,
            t.reason,
            sc.minimal,
            sc.spent,
            sc.extra,
            t.keys,
            "|".join(s.golds) if show_text else "",
            t.committed if show_text else "",
            nx,
        )
        for s, t, sc, nx in zip(sentences, typings, scores, notation)
    ]
    runstore.write_table(
        run_dir / "sentences.tsv",
        (
            "id",
            "scene",
            "aspect",
            "status",
            "reason",
            "minimal",
            "spent",
            "extra",
            "keys",
            "want",
            "got",
            "notation_extra",
        ),
        rows,
    )


def summary_items(
    config: SimConfig,
    args: argparse.Namespace,
    total: Totals,
    split: tuple[Totals, Totals],
    commit: str,
    dirty: bool,
    seconds: float,
    notation: int,
) -> list[tuple[str, str]]:
    unverified, rest = split
    built = datetime.fromtimestamp(config.binary.stat().st_mtime, UTC)
    return [
        ("commit", commit),
        ("dirty", str(int(dirty))),
        ("binary", str(config.binary)),
        ("binary_built", built.isoformat(timespec="seconds")),
        ("input", Path(args.input).name),
        ("input_path", str(Path(args.input).resolve())),
        ("judge", config.judge),
        ("seed", str(args.seed)),
        ("sentences", str(total.sentences)),
        ("done", str(total.done)),
        ("gave_up", str(total.gave_up)),
        ("unreachable", str(total.unreachable)),
        ("unverified_sentences", str(unverified.sentences)),
        ("unverified_unreachable", str(unverified.unreachable)),
        ("unverified_score", f"{unverified.ratio:.4f}"),
        ("verified_score", f"{rest.ratio:.4f}"),
        ("minimal_keys", str(total.minimal)),
        ("extra_keys", str(total.extra)),
        ("notation_extra", str(notation)),
        ("other_extra", str(total.extra - notation)),
        ("score", f"{total.ratio:.4f}"),
        ("seconds", f"{seconds:.1f}"),
        ("finished_at", datetime.now(UTC).isoformat(timespec="seconds")),
    ]


def report_lines(
    run_dir: Path,
    total: Totals,
    split: tuple[Totals, Totals],
    seconds: float,
    sentences: list[SentenceInput],
    typings: list[Typing],
    scores: list[Score],
    notation: int,
    show: int,
    show_text: bool,
) -> list[str]:
    lines = [
        f"run: {run_dir}",
        f"sentences {total.sentences}  done {total.done}  gave_up {total.gave_up}  unreachable {total.unreachable}",
        f"extra keys {total.extra} / minimal keys {total.minimal} = {total.ratio:.4f}",
        f"extra keys on notation (the right word written differently) {notation}, on the rest {total.extra - notation}",
        f"time {seconds:.1f}s",
    ]
    unverified, rest = split
    if unverified.sentences:
        lines.insert(
            3,
            f"reading not verified: {unverified.sentences} sentences, unreachable {unverified.unreachable}, "
            f"score {unverified.ratio:.4f}; the rest: {rest.sentences} sentences, score {rest.ratio:.4f}",
        )
    order = sorted(range(len(scores)), key=lambda i: -scores[i].extra)[:show]
    if show and order:
        lines.append(f"costliest sentences ({len(order)}):")
    for i in order:
        s, t, sc = sentences[i], typings[i], scores[i]
        why = f" ({t.reason})" if t.reason else ""
        lines.append(
            f"  {s.ident}  {sc.status}{why}  extra {sc.extra}  minimal {sc.minimal}"
        )
        if show_text:
            lines.append(f"      want {s.golds[0]!r}  got {t.committed!r}")
    return lines


def execute(args: argparse.Namespace, sentences: list[SentenceInput]) -> None:
    runs_dir = typist_dir(os.environ) / "runs"
    ensure_outside_repo(runs_dir)
    config = make_config(args.judge, os.environ, REPO_ROOT, "typist")
    preflight(config)
    tasks = [task_for(s, args.seed) for s in sentences]
    started = time.monotonic()
    typings = type_all(
        tasks,
        lambda keys: simulate_keys(config, keys),
        args.jobs,
        lambda done, count: log.info("sentence %d/%d", done, count),
    )
    seconds = time.monotonic() - started
    scores = [score_sentence(task, typing) for task, typing in zip(tasks, typings)]
    notation = notation_extras(tasks, typings, scores)
    total = totals(scores)
    split = split_by_reading(sentences, scores)
    commit, dirty = git_state(REPO_ROOT)
    run_dir = runstore.create_run_dir(runs_dir, commit)
    items = summary_items(
        config, args, total, split, commit, dirty, seconds, sum(notation)
    )
    write_run(run_dir, items, sentences, typings, scores, notation, args.text)
    print(
        "\n".join(
            report_lines(
                run_dir,
                total,
                split,
                seconds,
                sentences,
                typings,
                scores,
                sum(notation),
                args.show,
                args.text,
            )
        )
    )


def main(argv: list[str] | None = None) -> int:
    logging.basicConfig(level=logging.INFO, format="%(message)s", stream=sys.stderr)
    args = parse_args(argv)
    try:
        sentences = parse_input(Path(args.input).read_text(encoding="utf-8"))
        if args.limit:
            sentences = sentences[: args.limit]
        execute(args, sentences)
    except (InputError, SimulatorError, OSError, ValueError) as err:
        log.error("typist: %s", err)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
