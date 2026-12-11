# CLAUDE.md

Shizuku is a macOS Input Method Engine (IME) written entirely in Rust (no Swift). It converts romaji to kana, converts kana to kanji with a Rust port of azooKey's conversion engine, re-ranks full-sentence candidates with a small on-device language model (the judge), and remembers the English words you commit.

This file is loaded into every session, so it holds only what every task needs. Behaviour details are in `.claude/rules/*.md` (table at the end).

## Rules

- Never log or print user text (readings, candidates, surrounding text).
- The underlined text is what Enter commits.
- The text before the cursor is read from the host once, when a composition starts, and never under secure input or in a password manager. It stays in memory (`context.md`).
- Parity paths match azooKey and must not change: `KkcCore::open`, `convert_all`, `--kkc-convert`, `--kkc-compare`. IME-only behaviour goes through `KkcCore::open_with_config` (`shared_core`).
- Committed kanji choices are not learned. Only the judge's context, the last committed clause (its connection id, reading and surface, in memory only; `Tail` is never logged) and the English memory carry over.
- New `unsafe` only in `src/platform.rs`. `src/imk_client.rs` and the Objective-C class declaration in `src/imk.rs` are the only other places with it.
- `cargo build --release` stays free of warnings.
- No dependency version published less than 7 days ago (`mise run release-age`).
- Never run `installer` against the real `~/Library/Input Methods` to test a package: it replaces the working install.

## Checks

These run headless, start no IME, and leave the installed Shizuku and its memory alone. Run them, fix what the change broke and run them again without asking.

- `cargo test` and `cargo test --release` - unit tests; debug assertions run only in the first
- `mise run scenarios` - replays `tools/scenarios.txt`; a line whose expectation does not hold fails
- `mise run scenarios-learning` - `tools/learning_scenarios.txt` with the English memory on (in a temp dir)
- `mise run characterization` - `tools/characterization.txt`, the current behaviour pinned; a changed output fails
- `mise run wysiwyg` - the scenario files again, checking underline = commit after every key
- `mise run dev-words` - every word of `resources/dev_words.txt` typed and committed as itself
- `mise run kkc-compare` - the engine against the Swift golden data in `tools/golden/`; top-1/3/9 stay at 100%
- `mise run simulate -- 'kyouha<space><enter>'` - one key sequence through the real key path

By hand, `./target/release/shizuku --simulate*` / `--kkc-*` need `SHIZUKU_DICTIONARY=$PWD/dictionary`.

`mise run dogfood` (live conversion with the judge, scored by extra keystrokes) records each run under `~/.local/share/shizuku-dogfood/` unless `SHIZUKU_DOGFOOD_DIR` is set. Before a `chore: release` commit, run it and explain any broken clause or higher score.

`mise run typist` types sentences in live conversion and scores the extra keys a person would need (`tools/typist/README.md`); like dogfood it records each run, under `~/.local/share/shizuku-typist/`.

Other tasks (`corpus-fetch`, `corpus-verify`, `app`, `judge-model`, `typo-eval`, `judge-bench`, `main-queue`, `logs`, `reset-memory`) are in `mise.toml`.

## A behaviour change is done when

- a line in `tools/scenarios.txt` (or a unit test) shows the new behaviour, and the checks above pass;
- the matching `.claude/rules/*.md` file says what the code now does, including any limit you chose to leave.

## Map

One key goes `imk.rs` -> `session.rs` -> `composer.rs` -> `kkc/` (+ `judge.rs`) and comes back as `Effect`s that `imk.rs` executes. `simulate.rs` drives the same path from `session.rs` down without Cocoa.

| Area | Source | Details |
|---|---|---|
| Composition, underline, English and acronym splits (`gitwo` -> gitを, `URLmo` -> URLも) | `src/composer.rs`, `src/english_split.rs`, `src/session.rs` | `.claude/rules/composer.md` |
| Kana-kanji engine, candidate list, pruning, typo tolerance | `src/kkc/` | `.claude/rules/kkc.md` |
| Judge (rinna/japanese-gpt2-xsmall, q8_0, no network), model reader, tokenizer | `src/judge.rs`, `src/gguf.rs`, `src/tokenizer.rs` | `.claude/rules/judge.md` |
| Per-app context, what is remembered and when it is not allowed | `src/context.rs`, `src/outbound.rs`, `src/english_memory.rs` | `.claude/rules/context.md` |
| IMK callbacks, commit before the cursor moves, Cocoa glue, key trace, live-conversion setting | `src/imk.rs`, `src/controller.rs`, `src/platform.rs` | `.claude/rules/imk.md` |
| Simulator tokens, WYSIWYG rule, dogfood scoring, dev flags | `src/simulate.rs`, `src/cli.rs`, `tools/` | `.claude/rules/testing.md` |
| App bundle, signed `.pkg`, dictionary lookup order, dependency age | `scripts/`, `Cargo.toml`, `.github/` | `.claude/rules/packaging.md` |
| Romaji, script conversion (F6-F10), symbols, loanwords, emoji | `src/keymap.rs`, `src/romaji_converter.rs`, `src/translit.rs`, `src/symbols.rs`, `src/loanword.rs`, `src/emoji.rs` | data in `resources/*.tsv`, generated by `tools/gen_*.py` |

A details file loads by itself when you open a file it covers. Open it yourself when you plan or review a change in that area without opening the source.

Release steps: `docs/releasing.md`.
