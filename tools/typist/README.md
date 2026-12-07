# Typist

An automatic typist, with no LLM, that types sentences into Shizuku in live conversion and corrects them the way a person would. It measures how many extra keys a person needs beyond typing the romaji.

Everything runs through `--simulate`. Results and corpus text go to `$SHIZUKU_TYPIST_DIR` (default `~/.local/share/shizuku-typist/`), never into the repo. The converted text (underline, golds, committed text, candidates) is written only with `--text`; the typed keys are always recorded, and they spell the reading.

## Run

```
mise run typist                      # tools/dogfood/seed.tsv
mise run typist -- --judge off --seed 1 --limit 50 --jobs 8
mise run typist-everyday             # tools/typist/everyday.tsv
```

- `everyday.tsv`: 283 hand-written sentences in 11 kinds the corpus has few of (chat, polite mail, developer text with English words, numbers, katakana words, proper nouns, questions, long sentences, fragments, daily life, work). The readings were made with `prepare.py` and checked by eye one by one, so the rows do not carry `unverified-reading`. The scene column is the kind, and `compare.py` reports per scene when given no `--meta`.

- Input: the six-column TSV of `tools/dogfood/seed.tsv` (`split` is ignored, each sentence is typed alone).
- The whole key line is replayed from `<live>` at every decision, so the same keys always give the same output. `--simulate-file` is not used because it prints no candidate list.
- `--seed N` changes the chunking. `--jobs N` runs N simulator processes at once; `sentences.tsv` and `actions.tsv` were byte-identical for N = 1 and 8 on 40 sentences with the judge on.
- Output: `summary.tsv`, `sentences.tsv`, and `actions.tsv` with every move and its keys.
- `SHIZUKU_BIN` points the typist at another binary, for example an older release. The launcher drops every other `SHIZUKU_*` variable, so a knob such as `SHIZUKU_TYPO=off` needs a wrapper script that execs the binary.

## Moves (`strategy.py`, pure functions of the screen)

1. Type 1 to 3 tokens (the size comes from the seed).
2. Enter when the underline continues the target (a prefix of a gold; numerals either way).
3. Otherwise Space, and pick the first candidate that continues the target: Enter for rank 1, a digit for ranks 2 to 9, Space presses from 10.
4. Otherwise Backspace the chunk away and retype it one token at a time.
5. Last resort: F7 / F6.

- A candidate (or an underline) is taken only if it can be a rendering of the whole reading of the chunk being converted (`strategy.covers_reading`): the IME commits a first-part candidate (`を` for をきて) and drops the rest of the reading. Each kana of the candidate must be in the reading as itself (hiragana = katakana, ー as typed); each run of other characters (kanji, digits, letters, marks) stands for one or more reading characters. Limit: the length of a kanji run is unknown, so `を着` for ヲキテ still passes.
- A candidate is picked only when the rest of the target can still be spelled by the reading not yet typed (`strategy.accepts(..., end)`: 思 for オモイ would leave い with no reading, so it is refused).
- A digit the IME commits by itself in the middle of a chunk (`2` of `2R`) takes only its own token.
- Past 4x the minimal keys + 20 the sentence is `gave_up`. A token no move can produce is `unreachable`.

## Score

Score = total extra keys / total minimal keys, summed over sentences. Minimal keys = the romaji keys + one Enter per baseline chunk. `gave_up` and `unreachable` sentences are scored at retype cost.

Every sentence is cut into episodes (`episodes.py`: from the start of a chunk to its commit). The episode costs sum to the sentence's extra keys; a stuck episode carries the retype cost. Each has a `kind`:

- `notation`: the last underline and the committed target are the same word written differently (`kinds.py`: SudachiPy normalised forms equal, or equal readings with one side having no kanji).
- `other`: anything else.
- `n-a`: the underline was the target.

`run.py` writes `notation_extra` per sentence and `notation_extra` / `other_extra` in `summary.tsv`.

## Making input from plain sentences (`prepare.py`)

A uv script (SudachiPy + sudachidict_core, `exclude-newer = "7 days"`, pinned by `prepare.py.lock`) that turns one sentence per line into the six-column TSV.

- One token per morpheme (`--mode A|B|C`, default C) in its katakana `reading_form`.
- ASCII letters and digits are typed as they are (full-width ones are made half-width first). Kanji numerals take Sudachi's reading. `、。？！「」（）・：〜` are mark tokens.
- Dropped, and counted by reason (`--rejects`): a sentence with a space or other ASCII symbol, an unsupported symbol, mostly symbols, an unknown word whose reading is not kana, a reading `to_keys` cannot spell, or a mark right after an ASCII token (the IME makes that one half-width).
- Sudachi is imported only inside `analyze_with`, so the tests never need it.

Its rows carry the aspect `unverified-reading` (`inputs.UNVERIFIED_ASPECT`), and `run.py` reports them apart (`unverified_*` / `verified_score` in `summary.tsv`), because a dictionary reading can be wrong. Measured on 164 golden sentences (readings of 8+ kana, azooKey top-1 text):

- The joined Sudachi reading matched the golden reading for 78%.
- Typing with Sudachi's tokens scored 0.0593, against 0.0296 with golden's own word readings.
- The 22% whose reading differed cost 186 extra keys against 47. 私 -> ワタクシ and 明日 -> アス are the common cases.

## Corpus (`mise run corpus-fetch`, `mise run corpus-verify`)

The corpus text is never committed. Each source's licence is recorded per sentence and in `MANIFEST.md`; several sources do not allow redistribution, so the fetched text stays on the machine that fetched it.

`fetch.py` collects sentences people wrote before 2022-11 and writes `corpus/sentences.tsv` and `MANIFEST.md`. The default sources are Wikipedia, Wikinews, Aozora Bunko, Kokkai speeches and Tatoeba (`ROUND1`); `--sources` adds the others in `fetch.py` (`ROUND2`: more wiki projects, Aozora by genre, e-Gov law, the livedoor news corpus, Pro Git). `MANIFEST.md` names any source it could not use.

- User-Agent `typist-eval/0.1`, no personal details.
- At least 1 s between requests; the wait grows when a server answers 429.
- Every response is cached under `corpus/http-cache`, and there is a request budget.

`verify.py` keeps only the sentences whose reading two analysers agree on.

- SudachiPy makes the tokens; fugashi + IPAdic must give the identical written-kana reading. UniDic is not used because it shares Sudachi's 私 -> ワタクシ and 明日 -> アス.
- `readings.py` has the rules: は stays ハ, long vowels are not folded.
- Writes `dev.tsv` / `heldout.tsv`, split 50/50 by a hash of the document so one document never feeds both, with `*.meta.tsv` sidecars (id -> source, doc), plus `unverified.tsv`, `disagreements.tsv` and `VERIFY.md` with the agreement per source.

`subset.py INPUT META --size 250 --out dev-fast.tsv` makes a quick input with the same source mix (whole documents, chosen by hash) and its `.meta.tsv`.

## Reading a run

- `compare.py BASE_RUN CAND_RUN [--meta dev.meta.tsv] [--json] [--text]` pairs two runs of the same input and seed: the score before and after in total and per source, better / worse / same counts, the sum of extra-key deltas, a paired bootstrap 95% CI that resamples documents, the ids of the changed sentences, the notation / other split, and the macro score (the mean of the per-source scores).
- `failures.py RUN_DIR [--meta ...]` writes `RUN_DIR/failures.tsv`, one row per correction episode of the sentences with extra keys: reading, target chunk, first underline, first candidate, rank, whether the list had it, whether it was reachable. It needs a run made with `--text`, which also records the candidate list in `actions.tsv` and the input path in `summary.tsv`.

`run.py` and `failures.py` are uv scripts with SudachiPy, for the episode kinds.

## Layout

- `tools/imeeval/`: code shared with dogfood (kana, simulator launcher, run store, numeral notation). It is a package imported with `tools/` on the path: `tools/pytest.ini` has `pythonpath = .`, and the uv-script entry points insert it themselves.
- Tests: `uv run --exclude-newer "7 days" --with pytest pytest tools/imeeval tools/dogfood tools/typist`.
