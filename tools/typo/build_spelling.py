#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Build spelling.tsv from spelling_src.tsv.

    uv run --script tools/typo/build_spelling.py --bin PATH [--adopt]

spelling_src.tsv lines are `intended<TAB>correct romaji<TAB>typed romaji<TAB>stratum`. Each correct
spelling is run as `<live>KEYS<enter>` (judge off); a row stays only when the build commits the intended
text, and spelling.tsv gets `gold<TAB>typed<TAB>stratum`. A row also stays when Space puts the intended text first
(katakana words stay hiragana in live mode); its live result is then wrong in every build. Rows that do not are listed with what the
build gave. --adopt keeps those rows with the build's text as the gold instead of dropping them (review
the list first: it is only right when the build's text is the intended one in another script).
"""

from __future__ import annotations

import argparse
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import run  # noqa: E402


def _first(out: run.Out) -> str:
    return out.cands[out.selected] if out.cands and out.selected >= 0 else out.shown


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--bin", type=Path, required=True)
    ap.add_argument("--adopt", action="store_true")
    args = ap.parse_args()
    run.BIN = args.bin.resolve()
    env = run.env_for(False)
    src = [l.split("\t") for l in (HERE / "spelling_src.tsv").read_text(encoding="utf-8").splitlines() if l and not l.startswith("#")]
    with ThreadPoolExecutor(8) as pool:
        got = list(pool.map(lambda r: run.simulate(f"<live>{r[1]}<enter>", env).final, src))
        spaced = list(pool.map(lambda r: _first(run.simulate(f"{r[1]}<space>", env)), src))
    keep, dropped = [], []
    for (gold, correct, typed, stratum), live, first in zip(src, got, spaced):
        if live == gold or first == gold or args.adopt:
            keep.append(f"{gold if first == gold else live}\t{typed}\t{stratum}")
        else:
            dropped.append(f"{gold}\t{correct}\t-> {live}")
    (HERE / "spelling.tsv").write_text("\n".join(keep) + "\n", encoding="utf-8")
    print(f"{len(keep)} rows kept, {len(dropped)} dropped")
    print("\n".join(dropped))


if __name__ == "__main__":
    main()
