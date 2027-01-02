---
paths:
  - "tools/**"
  - "src/simulate.rs"
  - "src/cli.rs"
  - "src/composer.rs"
  - "src/composer/**"
  - "mise.toml"
---

# Test and measurement tools

## Checks

`mise tasks` has the descriptions. These checks run headless, start no IME, and leave the installed Shizuku and its memory alone: `cargo test`, `cargo test --release` (debug assertions run only in the first), and `mise run` `scenarios`, `scenarios-learning`, `characterization`, `wysiwyg`, `dev-words`, `main-queue`, `kkc-compare`. Run them, fix what the change broke and run them again without asking. Warnings fail only in CI (`RUSTFLAGS=-Dwarnings`, `.github/workflows/ci.yml`), not in a local build.

- `scripts/check-kkc.sh` (the CI gate) holds top-1/3/9 at 100% on `tools/golden/fresh.jsonl.gz` only; `typed.jsonl.gz` is already below (top-3 98.27%).
- By hand, `./target/release/shizuku --simulate*` / `--kkc-*` need `SHIZUKU_DICTIONARY=$PWD/dictionary`.
- `mise run dogfood` and `mise run typist` (`tools/typist/README.md`) record each run outside the repo. Before a `chore: release` commit, run dogfood and explain any broken clause or higher score.

## A behaviour change is done when

- a line in `tools/scenarios.txt` (or a unit test) shows the new behaviour, and the checks above pass;
- the matching `.claude/rules/*.md` file records only what the code cannot say: a limit you chose to leave, a measurement, something tried and dropped, and why.

## Resource measurements

Use a release binary and the same file of synthetic simulator key lines in both runs. Keep the model, preload and learning settings fixed unless they are the variable under test. For a model-enabled run on macOS:

```sh
SHIZUKU_SIM_TIMING=1 SHIZUKU_DICTIONARY="$PWD/dictionary" SHIZUKU_JUDGE_DIR="$PWD/resources/judge" \
  /usr/bin/time -l ./target/release/shizuku --simulate-file "$keys"
```

- Set `keys` to the file path. Check `judge: n` for actual model use. The file mode prints per-key p95 and the final RSS without requiring preload. Single-line `--simulate` needs both timing and preload to print the summary.
- The simulator samples RSS through `ps` at the end (rounded MiB). Restricted access can produce `0 MB`. Treat it as missing. macOS `/usr/bin/time -l` reports peak resident bytes for the process. Compare like measures across repeated runs, including the spread. Neither number measures the installed IME.
- Compare byte counts with `stat -f '%z %N' "$before" "$after"` for two equivalent packages. If only a local bundle is available, label its disk usage separately. Do not install a package for this check.

## Simulator

- `mise run simulate -- 'kyouha<space><enter>'`: real key path, no Cocoa. `SHIZUKU_SIM_LEARNING=1`: English memory on.
- Tokens (1-based): `<pick:N>` (click), `<highlight:N>`, `<live>` / `<space-mode>`, `<commit-all>` (commitComposition), `<click>` (mouseDown), `<sleep:N>` (wait N ms, N >= 0). Header of `src/simulate.rs`.
- `SHIZUKU_SIM_PRELOAD=1`: start the launch warm-up (`src/warmup.rs`) and the judge load in the background like `main.rs` (default off, so the oracles stay deterministic). Only with it, and with `SHIZUKU_SIM_TIMING=1`, `--simulate` prints each key's ms and a `warmup: tables N ms` / `warmup: tables running` line (the output without it is unchanged; `tools/imeeval/simulator.py` parses it strictly).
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
- Since 2026-12-30 also `token` (Enter after every token), `space` (Space, then Enter) and `send` (Enter to commit, Enter to send), 53 paragraphs written before they were measured. From 2027-01-02 a `space` piece that is only English is typed with Shift+Space, the key that opens its candidates (decided by the user): 3 paragraphs, 6 points less with the same binary. Totals before and after that date do not compare; use the shared clauses.
- An Enter meant to commit reaches the app when the text is already committed (English + Space, `Thank you.`). `space` and `send` score it (`stray`: 1 per space or newline too many); for the older splits it is only counted (`early_enters`), so their scores stay comparable.
- Clause score = extra keys. 0: a gold, or numerals only differ (十時 / 10時; kana for kanji does not count; use `a|b`).
- Else retype to the clause, Space: 1 gold by Space, 2 digit key, rank from 10, reading keys + 1 if unlisted (`retype`) or no list (`nolist`, English start). `cut`: chunk committed early, rank estimated.
- Prints totals, clauses fixed / broken since last run (para.sent.clause, status, score); texts only with `--text` (passed: `seed.tsv` is public).
- Output: `$SHIZUKU_DOGFOOD_DIR` (`~/.local/share/shizuku-dogfood/`), never the repo; nothing if the judge did not provably run (worktree: set `SHIZUKU_JUDGE_DIR`).
- Only `--simulate` / `--simulate-file` via `tools/imeeval/simulator.py`. Tests: `uv run --exclude-newer "7 days" --with pytest pytest tools/imeeval tools/dogfood tools/typist`.

## Typist

`mise run typist` and `typist-everyday`: see `tools/typist/README.md` (moves, scoring, corpus tools, results location, `SHIZUKU_BIN`). `tools/imeeval/` is the code shared with dogfood.

## Other

- `./target/release/shizuku <flag>`: `--kkc-check` (dictionary reader check), `--kkc-convert <reading>` and `--kkc-bench <reading>` (parity limits 9/5, `KkcCore::open`). `--simulate*`, `--judge-bench`: IME limits (`shared_core`).
- Unknown `--` option (`--version`, `--simulat`): stderr, exit 2 (`src/cli.rs`, `classify`). Non-`--` args (`-psn_…`) start the IME.
- `mise run main-queue`: `platform::run_on_main_boxed` from another thread runs on main, in order; a panic does not stop the rest.
