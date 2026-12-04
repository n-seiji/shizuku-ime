# CLAUDE.md

Guidance for Claude Code (claude.ai/code) in this repository. Keep this file short: it is loaded into every session. Details live in `.claude/rules/*.md`, which load by themselves when a matching file is read or edited (see "Where the details are").

## Project Overview

Shizuku is a macOS Input Method Engine (IME) written entirely in Rust (no Swift). It converts romaji to kana, converts kana to kanji with a Rust port of azooKey's conversion engine, re-ranks full-sentence candidates with a small on-device language model (the judge), and remembers the English words you commit.

## Rules

- Never log or print user text (readings, candidates, surrounding text). The trace (`src/trace.rs`) never records typed text.
- The underlined text is what Enter commits (`mise run wysiwyg` checks it).
- Parity paths match azooKey and must not change: `KkcCore::open`, `convert_all`, `--kkc-convert`, `--kkc-compare`. IME-only behaviour goes through `KkcCore::open_with_config` (`shared_core`). `mise run kkc-compare` top-1/3/9 must stay at 100%.
- Committed kanji choices are not learned. Only the judge's context, the connection id of the last committed word and the English memory carry over.
- New `unsafe` only in `src/platform.rs`; `src/imk_client.rs` and the Objective-C class declaration in `src/imk.rs` are the only other places with it. Everything else is `#![forbid(unsafe_code)]` or has none.
- `cargo build --release` must stay free of warnings.
- No dependency version published less than 7 days ago (`mise run release-age`).
- Never run `installer` against the real `~/Library/Input Methods` to test a package.
- Before the `chore: release` commit, run `mise run dogfood` and read the difference from the previous run: a broken clause, or a higher score, needs an explanation before releasing.
- When behaviour changes, update the matching `.claude/rules/*.md` file, not this one. Add a line here only if every session needs it.

## Commands

Tasks are defined in `mise.toml`. Details and options: `.claude/rules/testing.md`, `.claude/rules/packaging.md`.

Build
- `cargo build --release` - the Rust binary only
- `mise run judge-model` - download the judge model into `resources/judge/` (41MB, gitignored). Run it before `mise run app`; without it the app works on the engine's order
- `mise run app` - build and package `output/Shizuku.app`
- `mise run logs` - stream the IME's NSLog output
- `mise run reset-memory` - delete the English memory

Test
- `cargo test` and `cargo test --release` - unit tests
- `mise run scenarios` - replay `tools/scenarios.txt` headless; a line whose expectation does not hold fails
- `mise run scenarios-learning` - same for `tools/learning_scenarios.txt` with the English memory on (memory goes to a temp dir)
- `mise run wysiwyg` - the same files with `--check-preedit` (underline = commit)
- `mise run kkc-compare` - the Rust engine against the Swift golden data in `tools/golden/`
- `mise run simulate -- 'kyouha<space><enter>'` - one key sequence through the real key path without Cocoa
- `mise run dogfood` - type `tools/dogfood/seed.tsv` in live conversion with the judge and score the extra keystrokes (pass `SHIZUKU_JUDGE_DIR` in a worktree without `resources/judge/`)
- `mise run typo-eval`, `mise run judge-bench -- <testset.tsv>`, `mise run main-queue`, `mise run release-age` - narrower checks
- Tools' own tests: `uv run --exclude-newer "7 days" --with pytest pytest tools/dogfood`

Running `./target/release/shizuku --kkc-*` / `--simulate*` by hand needs `SHIZUKU_DICTIONARY=$PWD/dictionary` (the mise tasks set it).

### Dictionary location
Order: `SHIZUKU_DICTIONARY` (an invalid value is an error, no silent fallback) -> `<exe>/../Resources/dictionary` (app bundle) -> the repo's `dictionary/` **only in debug builds and tests**. Release binaries never fall back to the repo, so a missing bundle copy shows up in dev installs.

If the dictionary cannot be opened, the failure is logged once (NSLog), reopening is retried at most every 5 minutes, and conversion degrades to hiragana / katakana / raw candidates.

## Architecture

One key goes `imk.rs` -> `session.rs` -> `composer.rs` -> `kkc/` (+ `judge.rs`), and comes back as `Effect`s that `imk.rs` executes.

- `src/main.rs`, `src/cli.rs` - entry point; dispatches dev-tool flags, otherwise starts the IME. An unknown `--` option exits with code 2
- `src/platform.rs` - Cocoa / InputMethodKit / libdispatch glue via `objc2`, plus the Accelerate and NEON code the judge calls
- `src/imk.rs` - `ShizukuInputController`: IMK callbacks -> `Session` calls -> `Effect`s. Commits before anything that moves the cursor
- `src/session.rs` - one key's worth of decisions; headless, drives `simulate.rs` and the tests
- `src/keymap.rs`, `src/romaji_converter.rs`, `src/translit.rs`, `src/symbols.rs`, `src/loanword.rs`, `src/emoji.rs` - key classification, romaji -> kana, script conversion (F6-F10), symbol variants, katakana-word -> English candidates, reading -> emoji candidates (data in `resources/*.tsv`, generated by `tools/gen_*.py`); `symbols.rs` also holds a hand-written table of symbol names (こめじるし -> ※, まる -> ○●◎, ...) that `emoji::emoji_for` puts ahead of the emoji, so the symbols take the same candidate slots and cap as emoji
- `src/composer.rs`, `src/english_split.rs` - composition phases, the candidate list, the pending romaji (`preedit()` = underline, `commit_preview()` = what Enter commits), and the English / acronym + Japanese splits (`gitwo` -> gitを, `URLmo` -> URLも, `PCyu-za-` -> PCユーザー)
- `src/kkc/` - azooKey-compatible kana-kanji engine (`dict`, `louds`, `lattice`, `wise`, `result`, `variants`, `typo`); `RustEngine` is the `CandidateEngine` the IME uses
- `src/judge.rs`, `src/gguf.rs`, `src/tokenizer.rs` - the on-device judge (rinna/japanese-gpt2-xsmall, q8_0) that reorders full candidates, its model reader and its tokenizer. No network
- `src/context.rs`, `src/outbound.rs`, `src/english_memory.rs` - per-app memory of typed text (process memory only), when remembering is allowed, and the learned English words
- `src/trace.rs` - optional key-event trace (`defaults write dev.n-seiji.inputmethod.Shizuku ShizukuTrace -bool true`)

Live conversion is one process-wide setting (`ShizukuLiveConversionEnabled`, default off = Space); every controller follows it on its next key / menu open.

Crates: `objc2`, `objc2-foundation`, `regex`, `unicode-segmentation`, `unicode-normalization`, `serde_json`, `rayon` (the judge). The GGUF reader and the tokenizer are in-tree, and the matmuls call Accelerate directly from `platform.rs`.

## Where the details are

Each file loads when you read or edit a file it covers. Read it yourself before changing behaviour in its area from the outside (for example when planning, or when you only searched with grep).

| File | Covers | Loads with |
|---|---|---|
| `.claude/rules/composer.md` | English and acronym splits, pending `n`, fold / unfold, digit keys in the panel, known limits | `src/composer*`, `src/english_split.rs`, `src/session.rs` |
| `.claude/rules/kkc.md` | extra words, limits, candidate assembly, pruning, left context, digits, typo tolerance, measurements | `src/kkc/**` |
| `.claude/rules/judge.md` | scoring, memory and timing figures, GGUF reader, tokenizer | `src/judge.rs`, `src/gguf.rs`, `src/tokenizer.rs` |
| `.claude/rules/context.md` | context memory, half-width punctuation, English-app vote, `Rcid` tail, what is remembered and where | `src/context.rs`, `src/outbound.rs`, `src/english_memory.rs`, `src/controller.rs` |
| `.claude/rules/imk.md` | commit-before-cursor-move, mouse down paths, key routing, where `unsafe` lives | `src/imk.rs`, `src/imk_client.rs`, `src/platform.rs`, `src/input.rs` |
| `.claude/rules/testing.md` | simulator tokens, WYSIWYG rule, dogfood scoring, judge-bench, timing, dev flags | `tools/**`, `src/simulate.rs`, `src/cli.rs`, `mise.toml` |
| `.claude/rules/packaging.md` | signed `.pkg` distribution, dependency age check | `scripts/**`, `Cargo.toml`, `Cargo.lock`, `.github/**` |

Release steps: `docs/releasing.md`.
