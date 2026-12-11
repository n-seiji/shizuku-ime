---
paths:
  - "src/context.rs"
  - "src/outbound.rs"
  - "src/english_memory.rs"
  - "src/controller.rs"
  - "src/session.rs"
  - "src/config.rs"
---

# Context memory, learning, outbound

## Context store

`src/context.rs`: per-app (bundle id) text typed through Shizuku, corrected by the host's text when a composition starts (next section).

- Process memory only: 10 apps, last 100 chars. Dropped after 12h of uptime without input (sleep not counted).
- Host text is read only at composition start (next section); nothing is read or recorded when learning is not allowed.
- Enter is kept as `\n` so Backspace stays in step. Only a pass-through Backspace pops a char; Enter, cursor keys, shortcuts, commitComposition keep it.
- `Controller` passes it per key to `Session::set_context`; the judge scores after the whole text (last 32 tokens, `\n` as space).

## Host text at composition start

Text that did not come through Shizuku (a mention completion, another input source, a paste, a click that moved the cursor) is not in the store. `Controller::sync_host_context` reads it at the start of a composition, about once per composition.

- When: phase Empty, nothing pending, and the key is `TypeRomaji`, `StartLiteral` or `TypeText` in `keymap::action_for(Empty, key)` (letters, punctuation, marks, hyphen). Two consequences:
  - Also read for a punctuation or mark key that `Session` then inserts directly without starting a composition (`.` after ASCII text, `<-`): the controller decides from the key, before the session.
  - Not read for digits and other symbols (direct inserts), Space, Enter, Backspace, `CommitThenRestart` (the commit has not reached the host yet; `Session` advances the context itself), or a symbol the romaji table takes as a letter (`n'`; `Composer::accepts_romaji` needs pending romaji, so a composition is already running).
- Never per key inside a composition. Gate: `context_app`, so no call under secure input, in `PASSWORD_MANAGERS` or without a bundle id. One synchronous host call, answer not cached.
- `TextClient::text_before_cursor(max_chars)`: `None` (default, fake clients, hosts that answer nothing) leaves everything as before.
- `ContextStore::sync_host(app, text, now)` takes the host's current line (after the last `\n`, `\r`, U+2028 or U+2029; last 100 chars) and compares it with the stored current line:
  - Host line empty: nothing changes, store and `tail` stay (including cursor location 0). Hosts with a hidden textarea (Google Docs, xterm.js, CodeMirror) always answer empty or 0 and would otherwise wipe the context every composition.
  - Stored line is a suffix of the host line: keep, `tail` too.
  - Host line is a strict prefix of the stored line: kept too (see `rel=2` below).
  - Otherwise (host line not empty and different, including an empty stored line): the app's text becomes the host line and `tail` is dropped.
  - Votes for `is_english_app` are never taken from host text. Expired (12h) entries lose their text and votes as in `record` (both go through `ContextStore::take_entry` / `put_entry`: lookup, staleness, eviction).
- Trace `host-context ms=<float> ok=0|1 chars=<n> replaced=0|1 rel=<0-3|->` (numbers only; `ok=0`, `rel=-` when the host answered nothing). `rel`: 0 stored line is a suffix of the host line, or both empty (kept); 1 host line empty (kept); 2 host line is a strict prefix of the stored line (kept: a host that has not applied the last insert yet looks the same, and replacing would drop a correct context and tail; the cost is that moving back inside the typed line keeps the old context, as before this feature); 3 any other mismatch (replaced). In a real-machine trace, `rel=2` right after commits means the host lags.
- Limits: a replace drops the earlier lines (the judge sees only the current line); a kept store keeps only what Shizuku typed, even if the host line is longer; a host that answers empty never corrects a store that is really stale; hosts that return nothing or a wrong string behave as before or, if the string differs, replace the store with it; only the text before the selection start is read; no timeout on the host call (latency is measured through `ms`).
- Simulator: `<host:TEXT>` sets the fake host's text before the cursor (`src/simulate.rs`, `testing.md`).

## Half-width at composition start

- Line (after the last `\n`) ends in ASCII: `! ? ( ) { } . , : ;` go half-width (`Session::half_width_at_start`).
- `)` follows the innermost unmatched opener on the line, either width (`context::unmatched_paren`): `（` + `api`, then `)` -> `）`. No opener: the ASCII rule.
- A `)` committing an English composition (`CommitThenInsert`) or typed into one (Dangling, Literal, Mixed) is `）` after `（`: `dev)` -> （dev）, `devwo)` -> （devを）. `Session::closes_full_width` reads `commit_preview` too (`min(x)` stays). No `（`: unchanged.

## English-app votes

- `ContextStore::record`: one vote per insert (any kana / kanji / katakana: Japanese, else any ASCII letter: English; digits, symbols, spaces and newlines: no vote). Counts only, never text.
- `is_english_app`: ≥12 votes (window 32), ≥75% English; passed via `Session::set_context(context, tail, english_app)`.
- Then `RustEngine::prefers_text` (MARGIN 4.0: English beats a kana headword) also runs on a blank line, never mid-Japanese-line.
- `rejects_english` (2.0) never vetoes a `resources/dev_words.txt` word (`Composer::judge_word`: `api`); such words must not be everyday romaji (`node` = ので). Learned and loanword words keep the veto.
- `-` after such a whole word is ー (`api-ru` -> アピール) only if a headword starts with reading + ー (`CandidateEngine::has_reading_prefix`); else commit + `-`. Mid-Japanese (`kyouhaapi`) not covered.

## Left clause (`tail`)

`tail: Option<Tail>` (`src/kkc/tail.rs`): the last word's rcid and, when it can be carried, the last clause of the commit (surface + katakana reading), if the text ends with a committed engine candidate. `Session::set_context` -> `CandidateEngine::set_context`; use: `src/kkc/` (kkc.md, Left context). Process memory only, per app, never on disk; `Debug` shows lengths, never the text; never logged or traced.

- `CandidateEngine::committed_tail` in `Composer::commit`, before `Session::commit` calls `engine.cancel()`; via `Committed.tail`, `Effect::Insert { tail }`.
- `Some` only for a pick or live Enter ending with the candidate's words and a kana, kanji or katakana (`context::ends_with_word`). The clause is dropped (rcid only) for a typo-corrected word, a non-kana reading or more than 12 kana.
- `None`: mark / symbol / digit / letter end, emoji, loanword, raw, kana fallback, English, translit, English segment, suffix (`commit_and_insert`), pass-through.
- `ContextStore::record(app, text, tail, now)` replaces it each write; `pop`, stale clear, eviction and a `sync_host` replace drop it. `tail()` returns a clone (two short strings) per key.
- `get` / `tail` / `is_english_app` share one freshness filter; `Controller::context_state` gates all via `context_app`.
- The engine uses the clause only while the context still ends with its surface (`RustEngine::carried_prefix`).
- Trace: only `english_app=0|1`. Text and id never logged.

## Outbound

`src/outbound.rs`: English and context memory off under secure input or in `PASSWORD_MANAGERS` (they compose normally, remember nothing, and the host text before the cursor is not read). Keys pass through under secure input only.

## What is remembered

- Kanji choices are not learned; only context, the last committed clause (`Tail`: its connection id, reading and surface, in memory) and English memory carry over. The clause is what the next conversion is converted together with, so the next words follow the committed one as if it had not been committed; it is never written to disk.
- `~/Library/Application Support/Shizuku/rust-learning/` (`SHIZUKU_MEMORY_DIR` parent; `SHIZUKU_DISABLE_LEARNING=1` off). A `learning.tsv` there is never read. Processes: last writer wins.
- Dangling -> `english.txt` (`src/english_memory.rs`). F10 not learned.
- Picking the raw word (`done`, `the`: 3+ lowercase, dictionary, not Mixed / Judged) learns it (`Committed.picked`; not commitComposition).
- Learned word with headword kana (done -> どね): English unless vetoed (no judge = English); never an `english_split` head (`donewo`). Space commits `done `; Shift+Space converts.

**Known limits**
- Flicker: a learned word starting a longer one (kite -> kitekudasai) shows English for one key.
