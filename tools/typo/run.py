#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Run a typo file through the release simulator and score it.

    uv run --script tools/typo/run.py FILE... [--bin PATH] [--judge] [--out DIR] [--baseline STATE.tsv]
                                      [--timing FILE] [--bless] [--prefix] [--jobs N] [--class-ref DIR]

FILE lines are `gold<TAB>keys`, `gold<TAB>keys<TAB>stratum` (hand-written spelling-knowledge rows) or
`gold<TAB>keys<TAB>kind<TAB>position[<TAB>stratum]` (position is the 0-based index of the slipped key).
Several FILEs are scored together. --bin PATH (or SHIZUKU_BIN) picks the binary, default target/release/shizuku;
SHIZUKU_DICTIONARY, when set, is used as is. Each input runs through `shizuku --simulate` as
  live   `<live>KEYS<enter>`  -> the committed text
  space  `KEYS<space>`        -> the candidate list (or the raw text when no list opens)
  probe  `KEYS`               -> the underlined text in Space mode (before Space), used to class it
Classes (from the probe): english (preedit has no kana), stranded (an ASCII letter before the last
character), pending (only the last character is an ASCII letter, a consonant waiting), valid-kana.
Extra keystrokes (space mode): 0 when the gold is first, 1 for #2, 2 for #3..9, the rank from 10 up,
and when the gold is absent the cost of repairing by hand, (keys after the slip) * 2 + 1; the
cheaper of the two is taken. `live cost` is 0 when live is right, else the hand repair cost.
For up to 20 sampled variants `<live>KEYS<bs>` is also recorded (state key `bs:KEYS`).
The WYSIWYG oracle (--check-preedit over `<live>KEYS<enter>` lines) is run on the file; WYSI lines
are counted.
Reports: per kind, per stratum (count, live correct, gold rank on Space), per class, and the totals of the
non-orig rows both unweighted and survivor-weighted (SURVIVOR_WEIGHT).
--prefix: FILE is prefixes.tsv; every line is typed live without Enter and the underlined text after
the last key is recorded. Against --baseline, each difference is a "flash".
--bless rewrites FILE's gold column with what live commits now (for correct.tsv).
--baseline compares this run's state.tsv with a saved one and counts inputs that changed.
Writes DIR/results.tsv, DIR/state.tsv, DIR/summary.txt; never into the repository.
"""

from __future__ import annotations

import argparse
import ast
import os
import re
import subprocess
import sys
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, replace
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from gen import STRATUM  # noqa: E402

REPO = Path(__file__).resolve().parents[2]
BIN = Path(os.environ.get("SHIZUKU_BIN") or REPO / "target/release/shizuku")
VALID_KANA_WEIGHT = 3  # users Backspace a stranded consonant themselves, so what reaches conversion skews to valid kana
SURVIVOR_WEIGHT = f"weight {VALID_KANA_WEIGHT} for class valid-kana and for stratum mora-swap, 1 for stranded / english / pending"
JUDGE_DIR = "/Users/sijis/ghq/github.com/n-seiji/shizuku-ime/resources/judge"
_CAND = re.compile(r"\s(?=\d+\.)")
_JUDGE_LOST = re.compile(r"judge: (?:not configured|model unavailable|model load panicked|unavailable)")


@dataclass(frozen=True)
class Row:
    gold: str
    keys: str
    kind: str
    pos: int
    stratum: str = ""


@dataclass(frozen=True)
class Out:
    final: str
    composing: str | None
    cands: tuple[str, ...]
    selected: int  # 0-based, -1 none

    @property
    def shown(self) -> str:
        return self.composing if self.composing is not None else self.final


def default_out() -> Path:
    base = os.environ.get("SHIZUKU_DOGFOOD_DIR") or str(Path.home() / ".local/share/shizuku-dogfood")
    return Path(base) / "typo"


def read_rows(path: Path) -> list[Row]:
    rows = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip("\n") or line.startswith("#"):
            continue
        f = line.split("\t")
        f[0] = f[0].replace("\\n", "\n")
        if len(f) == 3:
            rows.append(Row(f[0], f[1], "spell", -1, f[2]))
        elif len(f) >= 4:
            rows.append(Row(f[0], f[1], f[2], int(f[3]), f[4] if len(f) > 4 else STRATUM.get(f[2], f[2])))
        else:
            rows.append(Row(f[0], f[1], "orig", -1, "orig"))
    return rows


def rust_str(s: str) -> str:
    try:
        return ast.literal_eval(s)
    except (ValueError, SyntaxError):
        return s[1:-1]


def env_for(judge: bool) -> dict[str, str]:
    env = dict(os.environ)
    env.setdefault("SHIZUKU_DICTIONARY", str(REPO / "dictionary"))
    env.pop("SHIZUKU_JUDGE_DIR", None)
    if judge:
        env["SHIZUKU_JUDGE_DIR"] = JUDGE_DIR
    return env


def simulate(keys: str, env: dict[str, str]) -> Out:
    p = subprocess.run([str(BIN), "--simulate", keys], capture_output=True, text=True, env=env, timeout=60)
    if p.returncode != 0:
        raise RuntimeError(f"simulate failed for {keys!r}: {p.stderr.strip()[:200]}")
    if "SHIZUKU_JUDGE_DIR" in env and _JUDGE_LOST.search(p.stdout + p.stderr):
        raise RuntimeError("the judge did not load")
    final, composing, cands, selected = "", None, (), -1
    for line in p.stdout.splitlines():
        if line.startswith("final: "):
            final = rust_str(line[7:])
        elif line.startswith("still composing: "):
            composing = rust_str(line[17:])
        elif re.match(r"\s+1\.", line):
            parts = _CAND.split(line.strip())
            cands = tuple(x[x.index(".") + 1 :] for x in parts)
            selected = next((i for i, c in enumerate(cands) if c.endswith("*")), -1)
            cands = tuple(c[:-1] if c.endswith("*") else c for c in cands)
    return Out(final, composing, cands, selected)


def classify(preedit: str) -> str:
    if not preedit:
        return "english"
    if not any(ord(c) > 0x7F for c in preedit) and any(c.isalpha() for c in preedit):
        return "english"
    if any(c.isascii() and c.isalpha() for c in preedit[:-1]):
        return "stranded"
    if preedit[-1].isascii() and preedit[-1].isalpha():
        return "pending"
    return "valid-kana"


def hand_cost(row: Row) -> int:
    after = len(row.keys) - row.pos if row.pos >= 0 else len(row.keys)
    return after * 2 + 1


def rank_cost(rank: int, row: Row) -> int:
    base = {1: 0, 2: 1}.get(rank, 2 if 3 <= rank <= 9 else rank)
    return min(base, hand_cost(row)) if rank else hand_cost(row)


@dataclass(frozen=True)
class Result:
    row: Row
    cls: str
    preedit: str
    live: str
    first: str
    rank: int
    live_ok: bool
    space_cost: int
    live_cost: int
    bs: str | None


def run_one(row: Row, judge: bool, with_bs: bool) -> Result:
    env = env_for(judge)
    live = simulate(f"<live>{row.keys}<enter>", env).final
    space = simulate(f"{row.keys}<space>", env)
    preedit = simulate(row.keys, env_for(False)).shown
    bs = simulate(f"<live>{row.keys}<bs>", env).shown if with_bs else None
    if space.cands:
        first = space.cands[space.selected] if space.selected >= 0 else space.cands[0]
        rank = space.cands.index(row.gold) + 1 if row.gold in space.cands else 0
    else:
        first = space.shown
        rank = 1 if first.strip() == row.gold else 0
    return Result(row, classify(preedit), preedit, live, first, rank, live == row.gold,
                  rank_cost(rank, row), 0 if live == row.gold else hand_cost(row), bs)


def bucket(rank: int) -> str:
    return "absent" if rank == 0 else "1" if rank == 1 else "2-9" if rank < 10 else "10+"


def weight(r: "Result") -> int:
    return VALID_KANA_WEIGHT if r.cls == "valid-kana" or r.row.stratum == "mora-swap" else 1


def rates(results: list["Result"]) -> list[str]:
    rs = [r for r in results if r.row.kind != "orig"]
    lines = [f"{'overall (non-orig rows)':<28}{'n':>6}{'live ok':>9}{'rank1':>8}{'in list':>9}{'absent':>8}   ({SURVIVOR_WEIGHT})"]
    for name, w in (("unweighted", lambda r: 1), ("survivor-weighted", weight)):
        tot = sum(w(r) for r in rs) or 1
        p = lambda f: f"{100 * sum(w(r) for r in rs if f(r)) / tot:.1f}%"
        lines.append(f"{name:<28}{tot:>6}{p(lambda r: r.live_ok):>9}{p(lambda r: r.rank == 1):>8}{p(lambda r: r.rank > 0):>9}{p(lambda r: r.rank == 0):>8}")
    return lines


def table(results: list[Result], key) -> list[str]:
    groups: dict[str, list[Result]] = defaultdict(list)
    for r in results:
        groups[key(r)].append(r)
    lines = [f"{'group':<22}{'n':>5}{'live ok':>9}{'live cost':>10}{'rank1':>7}{'2-9':>6}{'10+':>6}{'absent':>8}{'space cost':>11}"]
    for name in sorted(groups) + ["ALL"]:
        rs = results if name == "ALL" else groups[name]
        b = [bucket(r.rank) for r in rs]
        lines.append(
            f"{name:<22}{len(rs):>5}{sum(r.live_ok for r in rs):>9}{sum(r.live_cost for r in rs):>10}"
            f"{b.count('1'):>7}{b.count('2-9'):>6}{b.count('10+'):>6}{b.count('absent'):>8}{sum(r.space_cost for r in rs):>11}"
        )
    return lines


def simulate_file(rows: list[Row], judge: bool, extra: list[str], timing: bool = False) -> list[str]:
    tmp = Path(os.environ.get("TMPDIR", "/tmp")) / f"typo-run-{os.getpid()}.txt"
    tmp.write_text("".join(f"<live>{r.keys}<enter>\n" for r in rows), encoding="utf-8")
    try:
        env = env_for(judge) | ({"SHIZUKU_SIM_TIMING": "1"} if timing else {})
        p = subprocess.run([str(BIN), "--simulate-file", str(tmp), *extra], capture_output=True, text=True, env=env, timeout=1800)
    finally:
        tmp.unlink(missing_ok=True)
    return p.stdout.splitlines()


def wysi(rows: list[Row]) -> tuple[int, list[str]]:
    bad = [l for l in simulate_file(rows, False, ["--check-preedit"]) if l.startswith("WYSI")]
    return len(bad), bad


def esc(text: str) -> str:
    return text.replace("\\", "\\\\").replace("\n", "\\n").replace("\t", "\\t")


def load_state(path: Path) -> dict[str, tuple[str, ...]]:
    return {l.split("\t")[0]: tuple(l.split("\t")[1:]) for l in path.read_text(encoding="utf-8").splitlines() if l}


def compare(state: dict[str, tuple[str, ...]], baseline: Path, label: str) -> list[str]:
    base = load_state(baseline)
    state = {esc(k): tuple(map(esc, v)) for k, v in state.items()}
    diff = [k for k, v in state.items() if k in base and base[k] != v]
    return [f"vs baseline {baseline}: {len(diff)} of {len(state)} {label} changed"] + [
        f"  {k}: {base[k]} -> {state[k]}" for k in diff[:40]]


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("file", type=Path, nargs="+")
    ap.add_argument("--bin", type=Path)
    ap.add_argument("--class-ref", type=Path, metavar="DIR", help="take every row's class (and so its survivor weight) from DIR/results.tsv, "
                    "a run of another build, so two builds are weighted by the same mistakes; a corrector changes the underline, "
                    "and with it the class, of the very rows it fixes")
    ap.add_argument("--judge", action="store_true")
    ap.add_argument("--out", type=Path, default=default_out())
    ap.add_argument("--baseline", type=Path)
    ap.add_argument("--timing", type=Path)
    ap.add_argument("--bless", action="store_true")
    ap.add_argument("--prefix", action="store_true")
    ap.add_argument("--jobs", type=int, default=8)
    args = ap.parse_args()
    global BIN
    if args.bin:
        BIN = args.bin.resolve()
    if not BIN.is_file():
        sys.exit(f"{BIN} is missing (cargo build --release)")
    if args.bless and len(args.file) != 1:
        sys.exit("--bless takes exactly one FILE")
    rows = [r for f in args.file for r in read_rows(f)]
    args.out.mkdir(parents=True, exist_ok=True)
    env = env_for(args.judge)

    if args.prefix:
        with ThreadPoolExecutor(args.jobs) as pool:
            outs = list(pool.map(lambda r: simulate(f"<live>{r.keys}", env).shown, rows))
        state = {r.keys: (o,) for r, o in zip(rows, outs)}
        (args.out / "state.tsv").write_text("".join(f"{esc(k)}\t{esc(v[0])}\n" for k, v in state.items()), encoding="utf-8")
        out = [f"prefix underline, {len(rows)} prefixes, judge={'on' if args.judge else 'off'}"]
        out += [f"  {r.keys} -> {o}" for r, o in zip(rows, outs) if o != r.keys][:60]
        out.append(f"underline differs from the typed keys: {sum(o != r.keys for r, o in zip(rows, outs))}")
        if args.baseline:
            out += compare(state, args.baseline, "prefixes (flashes)")
        text = "\n".join(out)
        (args.out / "summary.txt").write_text(text + "\n", encoding="utf-8")
        print(text)
        return

    bs_keys = {r.keys for r in rows if r.kind != "orig"}
    bs_keys = set(sorted(bs_keys)[:: max(1, len(bs_keys) // 20)][:20])
    with ThreadPoolExecutor(args.jobs) as pool:
        results = list(pool.map(lambda r: run_one(r, args.judge, r.keys in bs_keys), rows))
    if args.class_ref:
        ref = {l.split("\t")[1]: l.split("\t")[5] for l in (args.class_ref / "results.tsv").read_text(encoding="utf-8").splitlines() if l.count("\t") == 12}
        results = [replace(r, cls=ref.get(r.row.keys, r.cls)) for r in results]
    if args.bless:
        args.file[0].write_text("".join(f"{res.live.replace(chr(10), chr(92) + 'n')}\t{res.row.keys}\n" for res in results), encoding="utf-8")
        print(f"rewrote the gold column of {args.file[0]} ({len(results)} rows)")
        return
    (args.out / "results.tsv").write_text(
        "".join(
            f"{esc(r.row.gold)}\t{r.row.keys}\t{r.row.kind}\t{r.row.pos}\t{r.row.stratum}\t{r.cls}\t{esc(r.preedit)}\t{esc(r.live)}\t{esc(r.first)}\t{r.rank}\t{r.live_cost}\t{r.space_cost}\t{weight(r)}\n"
            for r in results
        ), encoding="utf-8")
    state = {r.row.keys: (r.live, r.first, r.preedit) for r in results}
    state |= {f"bs:{r.row.keys}": (r.bs,) for r in results if r.bs is not None}
    (args.out / "state.tsv").write_text("".join(f"{esc(k)}\t" + "\t".join(map(esc, v)) + "\n" for k, v in state.items()), encoding="utf-8")

    out = [f"input {' '.join(map(str, args.file))}  bin={BIN}  judge={'on' if args.judge else 'off'}  rows={len(results)}", "",
           *rates(results), "", "per stratum", *table(results, lambda r: r.row.stratum),
           "", "per kind", *table(results, lambda r: r.row.kind),
           "", "per class", *table(results, lambda r: r.cls),
           "", "per kind x class", *table(results, lambda r: f"{r.row.kind}/{r.cls}")]
    if any(r.row.kind == "orig" for r in results):
        out += ["", f"live != gold (orig rows): {sum(r.row.kind == 'orig' and not r.live_ok for r in results)}"]
    n, bad = wysi(rows)
    out += ["", f"WYSI (check-preedit, live): {n}"] + [f"  {l}" for l in bad[:10]]
    if args.baseline:
        out += ["", *compare(state, args.baseline, "inputs (live, first candidate, Space underline, bs)")]
    if args.timing:
        t = [l for l in simulate_file(read_rows(args.timing), args.judge, [], True) if l.startswith(("timing:", "judge: n="))]
        out += ["", f"timing over {args.timing} (live):", *t]
    text = "\n".join(out)
    (args.out / "summary.txt").write_text(text + "\n", encoding="utf-8")
    print(text)


if __name__ == "__main__":
    main()
