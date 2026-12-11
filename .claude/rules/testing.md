---
paths:
  - "tools/**"
  - "src/simulate.rs"
  - "src/cli.rs"
  - "src/composer.rs"
  - "mise.toml"
---

# Test and measurement tools

## Simulator

- `mise run simulate -- 'kyouha<space><enter>'`: real key path, no Cocoa. `SHIZUKU_SIM_LEARNING=1`: English memory on.
- Tokens (1-based): `<pick:N>` (click), `<highlight:N>`, `<live>` / `<space-mode>`, `<commit-all>` (commitComposition), `<click>` (mouseDown), `<host:TEXT>` (the host's text before the cursor is now exactly TEXT), `<sleep:N>` (wait N ms, N >= 0). Header of `src/simulate.rs`.
- `<host:TEXT>`: `\n` and `\r` are line breaks, TEXT cannot hold `>`, `<host:>` is an empty document. Later inserts and pass-through keys are appended to it (Backspace pops), so it behaves like a document. Without the token the fake host answers nothing (`None`), so older scenarios are unchanged. The final `committed` string never includes TEXT. See `context.md` "Host text at composition start".
- `SHIZUKU_SIM_PRELOAD=1`: start the launch warm-up (`src/warmup.rs`) and the judge load in the background like `main.rs` (default off, so the oracles stay deterministic). Only with it, and with `SHIZUKU_SIM_TIMING=1`, `--simulate` prints each key's ms and a `warmup: tables N ms` / `warmup: tables running` line (the output without it is unchanged; `tools/dogfood/simulator.py` parses it strictly).
- `SHIZUKU_SIM_TIMING=1` (`--simulate*`): time percentiles, RSS. Judge off by default (deterministic oracles); `SHIZUKU_JUDGE_DIR` loads it. Trace adds `keyTime`, `judge` (ms only).

## WYSIWYG oracle

`mise run wysiwyg`: scenario files with `--check-preedit` (also for `--simulate`). After each underlined key (pending romaji too), the prefix + Enter in a fresh simulator must commit the underline. Independent of `Composer::preedit` / `commit_preview`; memory off. Failure: `WYSI` plus the keys.

Rule: the underline is what Enter commits.
- Known English (learned, `dev_words.txt` incl. `git`, 4+ letter dictionary word; `/` before allowed): raw.
- Dev word with digits after the first letter (`base64`, `utf8`): English only on a whole match (`base6` -> ばせ6).
- A digit continuing it joins the English composition (`Composer::digit_continues_dev_word`). Without that the digit would commit the word and Enter would pass through as a newline. `git1`: `git` + `1`.
- Otherwise a trailing consonant follows the kana (`kyout` -> きょうt); no kana (`k`, `kk`): raw.
- A stray consonant in the middle stays kana too once 4+ clean units precede it (`hogehogehoeks` -> ほげほげほえks); with fewer, or a known form (`merges`), it is English. See composer.md "Stray consonant after Japanese text".
- Enter: leftover ASCII kana (`km`) makes it English only if the underline is (`Composer::settle`, `enter`; `is_english_charset`, as `is_typing_english`): `kyouha5km` -> 今日は5km, `min(x`; `kyouhakm` raw.
- Space, digit, symbol flushes: leftover ASCII kana -> English (`min(x` + `)`, `a11y<space>`), unless 4+ clean units precede it (`hogehoge(x)` -> ほげほげ（x）) or, for typing with a digit or symbol, kana follows the leftover letters (`kyouha5kmhasitta.` -> 今日は5km走った。; only a trailing ASCII kana counts, `Composer::ends_with_ascii_kana`).
- Space flushes a pending consonant, commits lowercase-only raw (`kyout<space>` -> `kyout `); not in the oracle.

## Judge bench

`mise run judge-bench -- <testset.tsv>` (`--judge-bench`): engine vs judged top-1, judge ms.
- Lines `reading<TAB>gold1|gold2[<TAB>context]` (text committed before). Context rows also run without it; first-key ms after a context change is separate.
- TSV not committed: make your own. Needs `resources/judge/` or `SHIZUKU_JUDGE_DIR`.

## Dogfood

`mise run dogfood`: `tools/dogfood/seed.tsv` through the real key path, live, judge on.

`mise run dogfood-numbers`: `tools/dogfood/numbers.tsv` the same way: 72 hand-written sentences around numbers, each typed whole with one Enter. The typist commits every 1 to 3 tokens, so a unit, a counter after an English head or a symbol between digits never sits in one composition there; this file is where those are measured.
- 30 `whole` (one sentence, one Enter; the 2026-11-15 prototype's, to reproduce it), 11 `chunk` (Enter every 1-3 tokens; covers all 30), 3 `punct` (Enter after 、。？！).
- Clause score = extra keys. 0: a gold, or numerals only differ (十時 / 10時; kana for kanji does not count; use `a|b`).
- Else retype to the clause, Space: 1 gold by Space, 2 digit key, rank from 10, reading keys + 1 if unlisted (`retype`) or no list (`nolist`, English start). `cut`: chunk committed early, rank estimated.
- Prints totals, clauses fixed / broken since last run (para.sent.clause, status, score); texts only with `--text` (passed: `seed.tsv` is public).
- Output: `$SHIZUKU_DOGFOOD_DIR` (`~/.local/share/shizuku-dogfood/`), never the repo; nothing if the judge did not provably run (worktree: set `SHIZUKU_JUDGE_DIR`).
- Only `--simulate` / `--simulate-file` via `tools/imeeval/simulator.py`. Tests: `uv run --exclude-newer "7 days" --with pytest pytest tools/imeeval tools/dogfood tools/typist`.

## Typist

`mise run typist`: an automatic typist (`tools/typist/`, no LLM) types each sentence in live conversion and corrects it the way a person would. Score = total extra keys / total minimal keys.

- Details (moves, scoring, corpus tools, comparing runs): `tools/typist/README.md`.
- `mise run typist-everyday`: the same typist on `tools/typist/everyday.tsv`, 283 hand-written sentences in 11 kinds (chat, polite mail, developer text with English words, numbers, katakana words, proper nouns, questions, long, fragments, daily, work).
- Results go to `$SHIZUKU_TYPIST_DIR` (`~/.local/share/shizuku-typist/`), never the repo. Converted text only with `--text`; the typed keys (which spell the reading) are always recorded. Corpus text is never committed.
- `tools/imeeval/` is the code shared with dogfood (kana, simulator launcher, run store, numeral notation), imported with `tools/` on the path.
- `SHIZUKU_BIN` points every `imeeval` user at another binary. The launcher drops every other `SHIZUKU_*` variable, so a knob such as `SHIZUKU_TYPO=off` needs a wrapper script that execs the binary.

## Other

- `./target/release/shizuku <flag>`: `--kkc-check` (dictionary reader check), `--kkc-convert <reading>` and `--kkc-bench <reading>` (parity limits 9/5, `KkcCore::open`). `--simulate*`, `--judge-bench`: IME limits (`shared_core`).
- Unknown `--` option (`--version`, `--simulat`): stderr, exit 2 (`src/cli.rs`, `classify`). Non-`--` args (`-psn_…`) start the IME.
- `mise run main-queue`: `platform::run_on_main_boxed` from another thread runs on main, in order; a panic does not stop the rest.
