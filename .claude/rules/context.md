---
paths:
  - "src/context.rs"
  - "src/outbound.rs"
  - "src/english_memory.rs"
  - "src/controller.rs"
  - "src/controller/**"
  - "src/session.rs"
  - "src/session/**"
  - "src/config.rs"
---

# Context memory, learning, outbound

## Context store

`src/context.rs`: per-app (bundle id) text typed through Shizuku.

- Process memory only (`MAX_APPS`, `MAX_CHARS`). Dropped after `STALE_AFTER` of uptime without input (sleep not counted).
- Read text before the caret on first input and after a click, host commit or key passed to the app. Continuous typing extends the cursor text with commits, including Enter and Space commits. Fall back to app history if the read is unavailable or late. An empty response after a move means the start of a field. Host text never enters the history. An unknown app, secure input, password manager or disabled learning skips the read and history.
- The store keeps byte offsets for each insertion in those `MAX_CHARS` characters. Live input can suggest the next Japanese segment or a dictionary English word after a space when the same head recurs. Truncation, deletion and expiry update the offsets with the text.
- Enter is kept as `\n` so Backspace stays in step. Only a pass-through Backspace pops a char; Enter, cursor keys, shortcuts, commitComposition keep it.
- `Controller` passes the initial context to `Session::set_context`; the judge scores after the whole text (last `CONTEXT_TOKENS` tokens, `\n` as space).

## Half-width at composition start

- Line (after the last `\n`) ends in ASCII: `! ? ( ) { } . , : ;` go half-width (`Session::half_width_at_start`).
- `)` follows the innermost unmatched opener on the line, either width (`context::unmatched_paren`): `（` + `api`, then `)` -> `）`. No opener: the ASCII rule.
- A `)` committing an English composition (`CommitThenInsert`) or typed into one (Dangling, Literal, Mixed) is `）` after `（`: `dev)` -> （dev）, `devwo)` -> （devを）. `Session::closes_full_width` reads `commit_preview` too (`min(x)` stays). No `（`: unchanged.

## English-app votes

- `ContextStore::record`: one vote per insert (any kana / kanji / katakana: Japanese, else any ASCII letter: English; digits, symbols, spaces and newlines: no vote). Counts only, never text.
- `is_english_app`: ≥`MIN_VOTES` votes (window `WINDOW`), ≥75% English; passed via `Session::set_context(context, tail, english_app)`.
- Then `RustEngine::prefers_text` (`MARGIN`: English beats a kana headword) also runs on a blank line, never mid-Japanese-line.
- `rejects_english` (`VETO_MARGIN`) never vetoes a `resources/dev_words.txt` word (`Composer::judge_word`: `api`); such words must not be everyday romaji (`node` = ので). Learned and loanword words keep the veto.
- `-` after such a whole word is ー (`api-ru` -> アピール) only if a headword starts with reading + ー (`CandidateEngine::has_reading_prefix`); else commit + `-`. Mid-Japanese (`kyouhaapi`) not covered.

## Left clause (`tail`)

`tail: Option<Tail>` (`src/kkc/tail.rs`): the last word's rcid and, when it can be carried, the last clause of the commit (surface + katakana reading), if the text ends with a committed engine candidate. `Session::set_context` -> `CandidateEngine::set_context`; use: `src/kkc/` (kkc.md, Left context). Process memory only, per app, never on disk; `Debug` shows lengths, never the text; never logged or traced.

- `CandidateEngine::committed_tail` in `Composer::commit`, before `Session::commit` calls `engine.cancel()`; via `Committed.tail`, `Effect::Insert { tail }`.
- `Some` only for a pick or live Enter ending with the candidate's words and a kana, kanji or katakana (`context::ends_with_word`). The clause is dropped (rcid only) for a typo-corrected word, a non-kana reading or a clause over `CARRY_MAX_READING`.
- `None`: mark / symbol / digit / letter end, emoji, loanword, raw, kana fallback, English, translit, English segment without a converted Japanese ending, suffix (`commit_and_insert`), pass-through.
- `ContextStore::record(app, text, tail, now)` replaces it each write; `pop`, stale clear, eviction drop it. `tail()` returns a clone (two short strings) per key.
- `get` / `tail` / `is_english_app` share one freshness filter; `Controller::context_state` gates all via `context_app`.
- The engine uses the clause only while the context still ends with its surface (`RustEngine::carried_prefix`).
- Trace: only `english_app=0|1`. Text and id never logged.

## Outbound

`src/outbound.rs`: English and context memory off under secure input or in `PASSWORD_MANAGERS` (they compose normally, remember nothing). Keys pass through under secure input only.

## What is remembered

- Kanji choices are not learned; only context, the last committed clause (`Tail`: its connection id, reading and surface, in memory) and English memory carry over. The clause is what the next conversion is converted together with, so the next words follow the committed one as if it had not been committed; it is never written to disk.
- `~/Library/Application Support/Shizuku/rust-learning/` (`SHIZUKU_MEMORY_DIR` parent, `SHIZUKU_DISABLE_LEARNING=1` off). A `learning.tsv` there is never read. Processes: last writer wins.
- Dangling -> `english.txt` (`src/english_memory.rs`). F10 not learned.
- Picking the raw word (`done`, `the`: 3+ lowercase, dictionary, not Mixed / Judged) learns it (`Committed.picked`; not commitComposition).
- Learned word with headword kana (done -> どね): English unless vetoed (no judge = English); never an `english_split` head (`donewo`). Space commits `done `; Shift+Space converts.

**Known limits**
- Flicker: a learned word starting a longer one (kite -> kitekudasai) shows English for one key.
