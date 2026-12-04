---
paths:
  - "src/judge.rs"
  - "src/gguf.rs"
  - "src/tokenizer.rs"
  - "tools/gen_judge_model.py"
---

# Judge, GGUF reader, tokenizer

## Judge

`src/judge.rs`: rinna/japanese-gpt2-xsmall (GPT-2, 6 layers), q8_0. `RustEngine::convert` reorders `Source::Full` by log-likelihood + engine score (live and Space).

- Small batches: NEON sdot (`platform::q8_dot_rows`); large: per-layer dequant + Accelerate sgemm. Shared-prefix KV cache across keys.
- `preload` on a background thread; workers QOS_USER_INTERACTIVE. Keys before load: engine order.
- App Nap off only while composing (`Environment::set_composing` -> `platform::Activity`).
- ~43MB long-lived buffers (not KV) `mlock`ed (`platform::lock_memory`) so idle cannot compress them. Failure: logged once, unlocked; trace `judge-locked mb=N ok=1|0`.
- No network. `Resources/judge` (`SHIZUKU_JUDGE_DIR`).
- Shapes checked at load: mismatch = no judge, logged once, no per-key panic. Scoring panic: KV cache dropped, engine order.

Measured (M-series, release):
- `/usr/bin/time -l ./target/release/shizuku --simulate '<252 romaji chars><enter>'`, max RSS (3 runs): ~58MB, judge ~134MB. Footprint 48 / 118MB (1 run, 30/15). Old 9/5: ~41 / ~116MB.
- `--judge-bench`, 1000 dev rows, 30/15: median 16.2ms, p95 28.8ms, max 84ms.

## GGUF

`src/gguf.rs` (`#![forbid(unsafe_code)]`): parses header (v2 / v3), metadata (only `general.alignment`), tensor infos.
- `Gguf::read` streams one tensor into the judge's buffers in 1MB reads cut at block boundaries (`seek` / `read_exact`, no mmap); never the whole file.
- F32 and Q8_0 only (`tools/gen_judge_model.py`). Bad input: fixed-message `Err`, no panic.

## Tokenizer

`src/tokenizer.rs`: `tokenizer.json` (Unigram, Precompiled charsmap, Metaspace); same ids as `tokenizers` 0.21 `encode(text, false)`. Other pipelines: no judge. `tools/tokenizer_ids.jsonl` pairs; test skips without `resources/judge/tokenizer.json`.
