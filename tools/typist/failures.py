#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["SudachiPy", "sudachidict_core"]
# [tool.uv]
# exclude-newer = "7 days"
# ///
"""Lists, for a typist run made with --text, every correction step of the sentences that cost
extra keys, as a TSV to triage by hand.

    uv run --script tools/typist/failures.py RUN_DIR [--out FILE] [--meta dev.meta.tsv] [--input INPUT.tsv]

One row per episode (the keys from the start of a chunk until its text is committed) that was not
a plain Enter, of each sentence with extra keys > 0. The file stays outside the repo and is never redistributed, so the text is
written; the file goes to RUN_DIR/failures.tsv by default, outside the repository. Columns:

  id, source, sentence_extra, status         the sentence (ids as in sentences.tsv)
  episode                                    1-based episode in the sentence
  typed_tokens, typed_reading                the token range [a,b) first typed in the episode (the
                                             chunk the next three columns and `candidates` are about)
                                             and its katakana tokens
  tokens, reading                            the range that was committed in the episode (a single
                                             token after a clear+retype) and its katakana tokens
  target                                     the text committed in the episode (the target chunk)
  first_output                               the underline right after the chunk was first typed
  last_output                                the underline right after the last chunk typed in the
                                             episode (what `kind` compares with the target)
  first_candidate                            the first candidate of the list Space opened ("")
  path                                       enter | pick | clear+retype | kana F7 | kana F6 | stuck
                                             (a retyped chunk joins its parts: clear+retype+kana F7)
  rank                                       the 1-based rank of the candidate picked from the
                                             first list of the episode
  in_list                                    yes (the first list had a candidate that continues the
                                             target) | no (it had none) | na (no list was opened)
  reachable                                  list | retype | kana | no (the typist never got there)
  kind                                       notation (the underline and the target are the same word
                                             written differently) | other (a different word, or the
                                             rest of a stuck sentence) | n-a (the underline was the
                                             target); see episodes.py
  fix_keys                                   keys of the episode above its baseline (the keys of
                                             the committed tokens plus the Enter of a baseline chunk end); a stuck episode
                                             carries the rest of the sentence's extra keys, an
                                             `unattributed` row (episode 0) any other rest, so the
                                             rows of a sentence add up to sentence_extra
  candidates                                 the first candidates of the list
  sentence                                   the target sentence
"""

from __future__ import annotations

import argparse
import logging
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # tools/

from imeeval import runstore

from typist.episodes import SHOWN_CANDIDATES, SameWord, Step, attribute
from typist.inputs import SentenceInput, parse_input
from typist.tasks import task_for
from typist.kinds import sudachi_same_word

log = logging.getLogger("typist.failures")
COLUMNS = (
    "id", "source", "sentence_extra", "status", "episode", "typed_tokens", "typed_reading",
    "tokens", "reading", "target", "first_output", "last_output", "first_candidate", "path", "rank", "in_list",
    "reachable", "kind", "fix_keys", "candidates", "sentence",
)  # fmt: skip


class FailuresError(ValueError):
    """The run cannot be triaged (the message says why)."""


def step_of(row: dict[str, str]) -> Step:
    cands = tuple(row["candidates"].split("|")) if row["candidates"] else ()
    return Step(row["move"], row["keys"], row["marked"], row["committed"], cands)


def failure_rows(
    sentences: list[dict[str, str]],
    actions: list[dict[str, str]],
    inputs: dict[str, SentenceInput],
    meta: dict[str, str],
    same_word: SameWord,
    seed: int = 0,
) -> list[tuple[object, ...]]:
    """Rows whose fix_keys add up to the sentence's extra keys (see episodes.py)."""
    by_id: dict[str, list[Step]] = {}
    for a in actions:
        by_id.setdefault(a["id"], []).append(step_of(a))
    rows: list[tuple[object, ...]] = []
    for s in sentences:
        extra = int(s["extra"])
        if extra <= 0:
            continue
        tokens = inputs[s["id"]].tokens
        ends = task_for(inputs[s["id"]], seed).chunk_ends
        for c in attribute(extra, by_id.get(s["id"], []), tokens, ends, same_word):
            if c.path == "enter" and not c.fix_keys:
                continue
            ep = c.episode
            ta, tb = ep.first_type if ep else (0, 0)
            a, b = ep.last_type if ep else (0, 0)
            rows.append(
                (
                    s["id"], meta.get(s["id"], s["scene"]), extra, s["status"], c.number,
                    f"{ta}-{tb}" if ep else "", "".join(tokens[ta:tb]),
                    f"{a}-{b}" if ep else "", "".join(tokens[a:b]),
                    ep.target if ep else "", ep.first_output if ep else "",
                    ep.last_output if ep else "",
                    ep.candidates[0] if ep and ep.candidates else "",
                    c.path, c.rank, c.in_list, c.reachable, c.kind, c.fix_keys,
                    "|".join(ep.candidates[:SHOWN_CANDIDATES]) if ep else "",
                    s["want"].split("|")[0],
                )
            )  # fmt: skip
    return rows


def load_meta(path: Path | None) -> dict[str, str]:
    return {r["id"]: r["source"] for r in runstore.read_table(path)} if path else {}


def parse_args(argv: list[str] | None) -> argparse.Namespace:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("run", help="a run directory made with --text")
    ap.add_argument("--out", help="default: RUN_DIR/failures.tsv")
    ap.add_argument("--meta", help="the sidecar of the input (id -> source)")
    ap.add_argument("--input", help="the input TSV (default: input_path of summary.tsv)")
    return ap.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    logging.basicConfig(level=logging.INFO, format="%(message)s", stream=sys.stderr)
    args = parse_args(argv)
    run_dir = Path(args.run)
    try:
        summary = runstore.read_summary(run_dir / "summary.tsv")
        input_path = Path(args.input or summary.get("input_path", ""))
        inputs = {
            s.ident: s for s in parse_input(input_path.read_text(encoding="utf-8"))
        }
        same_word = sudachi_same_word()
        sentences = runstore.read_table(run_dir / "sentences.tsv")
        actions = runstore.read_table(run_dir / "actions.tsv")
        if any(int(s["extra"]) > 0 for s in sentences) and not any(
            a["committed"] for a in actions
        ):
            raise FailuresError("the run was made without --text: no typed text to list")
        rows = failure_rows(
            sentences, actions, inputs, load_meta(Path(args.meta) if args.meta else None), same_word,
            int(summary.get("seed", "0")),
        )
    except (FailuresError, OSError, KeyError, ValueError) as err:
        log.error("failures: %s", err)
        return 2
    out = Path(args.out) if args.out else run_dir / "failures.tsv"
    runstore.write_table(out, COLUMNS, rows)
    print(f"{len(rows)} correction episodes in {len({r[0] for r in rows})} sentences -> {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
