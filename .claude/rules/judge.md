---
paths:
  - "src/judge.rs"
  - "src/gguf.rs"
  - "src/tokenizer.rs"
  - "tools/gen_judge_model.py"
---

# Judge, GGUF reader, tokenizer

## `src/judge.rs`

`src/judge.rs` - On-device judge: rinna/japanese-gpt2-xsmall (GPT-2, 6 layers) kept as q8_0 blocks. `RustEngine::convert` scores every `Source::Full` candidate by log-likelihood and reorders them together with the engine score (live and Space modes). Small batches use an integer dot product (NEON sdot, `platform::q8_dot_rows`), larger ones dequantize per layer into Accelerate sgemm; a shared-prefix KV cache spans keystrokes; the model loads on a background thread at startup (`preload`) and workers run at QOS_USER_INTERACTIVE, and App Nap is held off only while a composition is in progress (`Environment::set_composing` -> `platform::Activity`, begun when the session leaves Empty and ended when it returns to Empty). After the load, the long-lived buffers (q8 weights and scales, f32 tensors, dequant scratch; about 43MB, not the KV cache) are `mlock`ed via `platform::lock_memory` so the OS cannot compress them while the IME idles between compositions (a failure is logged once and the judge runs unlocked; trace `judge-locked mb=N ok=1|0`). Keys typed before the load finishes just use the engine order. No network, and the model files are looked up under `Resources/judge` (`SHIZUKU_JUDGE_DIR` overrides). Every tensor shape is checked at load (a mismatch means no judge, logged once, never a per-key panic); a panic while scoring drops the KV cache and that key keeps the engine order.

Measured on an M-series Mac (release build): peak RSS (`/usr/bin/time -l ./target/release/shizuku --simulate '<252 romaji chars><enter>'`, maximum resident set size, 3 runs each) is about 58MB without the judge and about 134MB with it (`SHIZUKU_JUDGE_DIR` set; peak memory footprint 48MB vs 118MB; 1 run each, IME limits 30/15; the old 9/5 limits gave about 41MB and 116MB). The load never holds the whole model file: `src/gguf.rs` streams each tensor in 1MB reads straight into the judge's q8 / f32 buffers. Judge time over 1000 dev rows (`--judge-bench`, IME limits 30/15): median 16.2ms, p95 28.8ms, max 84ms

## `src/gguf.rs`

`src/gguf.rs` - Minimal GGUF reader for the judge model (`#![forbid(unsafe_code)]`): opening it parses only the header (v2 / v3), metadata (only `general.alignment` is used) and tensor infos through a small buffered read; `Gguf::read` then seeks to one tensor and hands its bytes to a callback in chunks cut at element / block boundaries (`File` + `seek` / `read_exact`, no mmap), so the whole file is never in memory at once. Only F32 and Q8_0 tensors (what `tools/gen_judge_model.py` writes); anything malformed or unsupported is a fixed-message `Err`, never a panic.

## `src/tokenizer.rs`

`src/tokenizer.rs` - The judge's tokenizer: reads `tokenizer.json` (SentencePiece Unigram with a Precompiled charsmap and Metaspace) and returns the same ids as the `tokenizers` crate 0.21 `encode(text, false)` did. The file's pipeline is checked at load (anything else means no judge). `tools/tokenizer_ids.jsonl` holds (input, ids) pairs captured from that crate; the test that compares against it skips when `resources/judge/tokenizer.json` is absent.
