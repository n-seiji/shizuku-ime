#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""One-key typo variants of words.tsv and sentences.tsv.

    uv run --script tools/typo/gen.py [--out DIR] [--seed N] [--word-cap 12] [--sentence-variants 4]

Reads `gold<TAB>romaji` files next to this script and writes DIR/variants.tsv (words and sentences)
and DIR/variants_sentences.tsv, lines `gold<TAB>keys<TAB>kind<TAB>position`. Kinds: del (drop a key),
dup (double a key), swap (transpose two neighbours), near (a QWERTY neighbour instead), extra (an
adjacent key inserted), la / lb (a consonant replaced by the consonant of a mora 1-2 ahead / behind,
`otibaga` -> `otigaga`), mswap (two whole moras transposed, `tokoro` -> `kotoro`). Each kind belongs to
a stratum (STRATUM) and is sampled with the weights in KIND_WEIGHT (from keystroke-log studies: substitution
~55%, insertion ~22%, deletion ~18%, transposition ~5%). A variant is
dropped when it equals the original or reads as the same kana (`kanna` -> `kanna` with one n dropped
before a consonant, `si` -> `shi`).
"""

from __future__ import annotations

import argparse
import os
import random
import re
from pathlib import Path

HERE = Path(__file__).resolve().parent
KINDS = ("del", "dup", "extra", "swap", "near", "la", "lb", "mswap")
STRATUM = {"del": "key-del", "dup": "key-ins", "extra": "key-ins", "swap": "key-swap", "near": "key-sub",
           "la": "key-sub", "lb": "key-sub", "mswap": "mora-swap"}
KIND_WEIGHT = {"near": 0.35, "la": 0.10, "lb": 0.10, "dup": 0.12, "extra": 0.10, "del": 0.18, "swap": 0.03, "mswap": 0.02}
CONSONANT_WEIGHT = 2.0  # consonants are hit wrong about twice as often as vowels
_PRIORITY = ("mswap", "la", "lb", "swap", "dup", "extra", "near", "del")  # the more specific mechanism names a variant
_MORA = re.compile(r"(?:([kstpcgbdzfjhmr])\1)?(?:(?:ky|gy|sh|ch|ts|th|dh|ny|hy|my|ry|by|py|jy|[kgsztdnhbpmrwyfvjcxlq])?[aiueo])|nn?(?![aiueo])|-")
_ROWS = ("qwertyuiop", "asdfghjkl", "zxcvbnm")


def _neighbours() -> dict[str, str]:
    out: dict[str, set[str]] = {}
    for r, row in enumerate(_ROWS):
        for c, ch in enumerate(row):
            near = {row[c - 1]} if c > 0 else set()
            if c + 1 < len(row):
                near.add(row[c + 1])
            for dr, cols in ((-1, (c, c + 1)), (1, (c - 1, c))):
                rr = r + dr
                if 0 <= rr < len(_ROWS):
                    near |= {_ROWS[rr][k] for k in cols if 0 <= k < len(_ROWS[rr])}
            out[ch] = near
    return {k: "".join(sorted(v)) for k, v in out.items()}


NEIGHBOURS = _neighbours()


def _romaji_table() -> dict[str, str]:
    t: dict[str, str] = {}
    rows = {
        "": "あいうえお", "k": "かきくけこ", "s": "さしすせそ", "t": "たちつてと",
        "n": "なにぬねの", "h": "はひふへほ", "m": "まみむめも", "r": "らりるれろ",
        "g": "がぎぐげご", "z": "ざじずぜぞ", "d": "だぢづでど", "b": "ばびぶべぼ",
        "p": "ぱぴぷぺぽ", "f": "ふぁふぃふふぇふぉ", "v": "ゔぁゔぃゔゔぇゔぉ",
    }
    for c, kana in rows.items():
        if c in "fv":
            for v, k in zip("aiueo", ("ふぁ", "ふぃ", "ふ", "ふぇ", "ふぉ") if c == "f" else ("ゔぁ", "ゔぃ", "ゔ", "ゔぇ", "ゔぉ")):
                t[c + v] = k
        else:
            for v, k in zip("aiueo", kana):
                t[c + v] = k
    t |= {"ya": "や", "yu": "ゆ", "yo": "よ", "wa": "わ", "wo": "を", "wi": "うぃ", "we": "うぇ", "nn": "ん", "-": "ー"}
    t |= {"shi": "し", "chi": "ち", "tsu": "つ", "ji": "じ", "ja": "じゃ", "ju": "じゅ", "jo": "じょ", "je": "じぇ"}
    t |= {"sha": "しゃ", "shu": "しゅ", "sho": "しょ", "she": "しぇ", "cha": "ちゃ", "chu": "ちゅ", "cho": "ちょ", "che": "ちぇ"}
    t |= {"tha": "てぁ", "thi": "てぃ", "dha": "でぁ", "dhi": "でぃ", "xtu": "っ", "ltu": "っ", "xtsu": "っ"}
    for small in "xl":
        t |= {small + v: k for v, k in zip("aiueo", "ぁぃぅぇぉ")} | {small + "ya": "ゃ", small + "yu": "ゅ", small + "yo": "ょ"}
    for c, base in {"k": "き", "s": "し", "t": "ち", "n": "に", "h": "ひ", "m": "み", "r": "り", "g": "ぎ", "z": "じ", "d": "ぢ", "b": "び", "p": "ぴ", "c": "ち"}.items():
        for v, k in zip("auo", "ゃゅょ"):
            t[c + "y" + v] = base + k
        t[c + "ye"] = base + "ぇ"
    return t


_TABLE = _romaji_table()
_MAXLEN = max(len(k) for k in _TABLE)


def to_kana(keys: str) -> str | None:
    """Reading of romaji keys on a standard table, None when something is left over."""
    out: list[str] = []
    i = 0
    while i < len(keys):
        ch = keys[i]
        nxt = keys[i + 1] if i + 1 < len(keys) else ""
        if ch == "n" and (not nxt or (nxt not in "aiueoyn'" and nxt.isalpha())):
            out.append("ん")
            i += 1
            continue
        if ch == "n" and nxt == "'":
            out.append("ん")
            i += 2
            continue
        if ch == nxt and ch.isalpha() and ch not in "aiueon":
            out.append("っ")
            i += 1
            continue
        for n in range(min(_MAXLEN, len(keys) - i), 0, -1):
            kana = _TABLE.get(keys[i : i + n])
            if kana is not None:
                out.append(kana)
                i += n
                break
        else:
            return None
    return "".join(out)


def moras(keys: str) -> list[str] | None:
    """Romaji split into moras (`tokoro` -> to ko ro), None when something does not fit."""
    out, i = [], 0
    while i < len(keys):
        m = _MORA.match(keys, i)
        if not m or m.end() == i:
            return None
        out.append(m.group())
        i = m.end()
    return out


def _is_consonant(ch: str) -> bool:
    return ch.isalpha() and ch not in "aiueo"


def edits(keys: str) -> list[tuple[str, str, int]]:
    """Every slip of `keys` as (variant, kind, position), without filtering."""
    out: list[tuple[str, str, int]] = []
    for i, ch in enumerate(keys):
        out.append((keys[:i] + keys[i + 1 :], "del", i))
        out.append((keys[:i] + ch + keys[i:], "dup", i))
        if i + 1 < len(keys) and keys[i + 1] != ch:
            out.append((keys[:i] + keys[i + 1] + ch + keys[i + 2 :], "swap", i))
        for n in NEIGHBOURS.get(ch, ""):
            out.append((keys[:i] + n + keys[i + 1 :], "near", i))
            out.append((keys[:i] + n + keys[i:], "extra", i))
            out.append((keys[: i + 1] + n + keys[i + 1 :], "extra", i + 1))
    ms = moras(keys)
    if ms is None:
        return out
    starts = [sum(len(m) for m in ms[:k]) for k in range(len(ms))]
    for k, m in enumerate(ms):
        if m[0] in "aiueon-":
            continue
        for d in (1, 2):
            for j, kind in ((k + d, "la"), (k - d, "lb")):
                if 0 <= j < len(ms) and ms[j][0] not in "aiueon-" and ms[j][0] != m[0]:
                    out.append((keys[:starts[k]] + ms[j][0] + keys[starts[k] + 1 :], kind, starts[k]))
    for k in range(len(ms) - 1):
        if ms[k] != ms[k + 1]:
            out.append((keys[:starts[k]] + ms[k + 1] + ms[k] + keys[starts[k + 1] + len(ms[k + 1]) :], "mswap", starts[k]))
    return out


def variants(keys: str) -> list[tuple[str, str, int]]:
    """The edits that change what is typed and are not another spelling of the same kana."""
    original = to_kana(keys)
    seen: set[str] = set()
    out: list[tuple[str, str, int]] = []
    for v, kind, pos in sorted(edits(keys), key=lambda e: _PRIORITY.index(e[1])):
        if not v or v == keys or v in seen:
            continue
        if original is not None and to_kana(v) == original:
            continue
        seen.add(v)
        out.append((v, kind, pos))
    return out


def _position_weight(keys: str, kind: str, pos: int) -> float:
    if kind in ("near", "la", "lb") and pos < len(keys) and _is_consonant(keys[pos]):
        return CONSONANT_WEIGHT
    return 1.0


def sample(keys: str, cap: int, seed: int) -> list[tuple[str, str, int]]:
    """Up to `cap` variants drawn without replacement; each kind's total mass is KIND_WEIGHT[kind]."""
    rng = random.Random(f"{seed}:{keys}")
    items = variants(keys)
    mass: dict[str, float] = {}
    for v, kind, pos in items:
        mass[kind] = mass.get(kind, 0.0) + _position_weight(keys, kind, pos)
    scored = []
    for item in items:
        w = KIND_WEIGHT[item[1]] * _position_weight(keys, item[1], item[2]) / mass[item[1]]
        scored.append((rng.random() ** (1.0 / w), item))
    picked = [it for _, it in sorted(scored, key=lambda x: -x[0])[:cap]]
    return sorted(picked, key=lambda x: (KINDS.index(x[1]), x[2], x[0]))


def read_pairs(path: Path) -> list[tuple[str, str]]:
    rows = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.strip() and not line.startswith("#"):
            gold, keys = line.split("\t")[:2]
            rows.append((gold, keys))
    return rows


PREFIX_WORDS = (
    "admin submit update magnet okta config docker mercari kubectl nginx github commit merge deploy release "
    "review project server client request response kafka postgres redis terraform console package module "
    "import export function variable middleware slack notion figma vercel supabase datadog tesla freee tomcat hadoop"
).split()


LANGUAGE_WORDS = (
    "website websaito webusaito websaitowo webapuri webde webnimo webno "
    "webhook webpack WebSocket node site react rust cache"
).split()


def prefixes(words: list[str], min_length: int = 3) -> list[str]:
    # The baseline is keyed by keystrokes, so shared prefixes count only once.
    rows = {}
    for word in words:
        for n in range(min_length, len(word)):
            keys = word[:n]
            rows.setdefault(keys, f"{word}\t{keys}")
    return list(rows.values())


def default_out() -> Path:
    base = os.environ.get("SHIZUKU_DOGFOOD_DIR") or str(Path.home() / ".local/share/shizuku-dogfood")
    return Path(base) / "typo"


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", type=Path, default=default_out())
    ap.add_argument("--seed", type=int, default=20261128)
    ap.add_argument("--word-cap", type=int, default=20)
    ap.add_argument("--sentence-variants", type=int, default=4)
    args = ap.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)

    def render(pairs: list[tuple[str, str]], cap: int) -> list[str]:
        return [
            f"{gold}\t{v}\t{kind}\t{pos}\t{STRATUM[kind]}"
            for gold, keys in pairs
            for v, kind, pos in sample(keys, cap, args.seed)
        ]

    words = render(read_pairs(HERE / "words.tsv"), args.word_cap)
    sentences = render(read_pairs(HERE / "sentences.tsv"), args.sentence_variants)
    (args.out / "variants.tsv").write_text("\n".join(words + sentences) + "\n", encoding="utf-8")
    (args.out / "variants_sentences.tsv").write_text("\n".join(sentences) + "\n", encoding="utf-8")
    pre = prefixes(PREFIX_WORDS) + prefixes(LANGUAGE_WORDS, min_length=2)
    (HERE / "prefixes.tsv").write_text("\n".join(pre) + "\n", encoding="utf-8")
    print(f"{len(pre)} prefixes -> {HERE / 'prefixes.tsv'}")
    print(f"{len(words)} word variants, {len(sentences)} sentence variants -> {args.out}")


if __name__ == "__main__":
    main()
