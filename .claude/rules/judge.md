---
paths:
  - "src/judge.rs"
  - "src/judge/**"
  - "src/gguf.rs"
  - "src/tokenizer.rs"
  - "src/warmup.rs"
  - "tools/gen_judge_model.py"
---

# Judge, GGUF reader, tokenizer

## Judge

`src/judge.rs`: rinna/japanese-gpt2-xsmall (GPT-2), q8_0. `RustEngine::convert` reorders `Source::Full` by log-likelihood + engine score (live and Space).

- EOS counts `RANK_EOS` in the order and in full in `Judged::totals`, because the pruning gaps were fitted on the full sum. Weights measured (1.0 / 0.75 / 0.5 / 0.25 / 0): `tools/typo/correct.tsv` live cost 394 / 385 / 346 / 386 / 401; engine-rank cost over 7177 dev chunks 2425 / 2407 / 2399 / 2408 / 2424. At 0.25 and below `deployhasita` turns into deploy端.
- `SHORT_WEIGHT`: the order counts the judge twice when the shortest candidate has 4 to 9 characters (`SHORT_CHARS`). First candidates right with weight 2 against 1, by length, dev + everyday chunks: 5-6 +39/-20, 7-9 +22/-8, 10 and more +4/-1, 1-2 +9/-16. Typist everyday 194 -> 184, dev 3120 -> 3091. Weight 2 to 2.5 and other bounds give the same within 10 chunks; 3 is worse on dev.
- Other models, as first candidates wrong over the saved candidate lists (7047 dev / 3262 everyday chunks). This model 541 / 130; rinna small (110M) 527 on dev. Adding zenz-v3.2-xsmall (22.5M, conditioned on the kana, CC BY-SA 4.0): 548 / 139 -> 496 / 115 in its own harness with the best weights picked on the same lists, for about 25 MB more and a second inference per key; alone it is no better than this model, and zenz small (90M) adds little more. Feed zenz without `<s>`: with it the output is garbage.
- Fine-tuning this model to pick the right one of our candidates (8000 web sentences from zenz-v2.5-dataset, cross-entropy, learning rate 3e-5) made it worse: 557 / 135. One written form per sentence is a noisy target. A run with several correct forms, or distillation from a larger model, was not tried.
- Homophones left in dogfood: of 11, this model alone already prefers the right word in 9 (the 110M model 10, the 336M model 9). The engine score overrules it. The dictionary has fused entries (の公演, 追求する, を図る) that carry no semantic connection cost (`dict.mm`), while の + 講演, 追及 + する and を + 測る pay 5 to 9.
- Tried and dropped against that, from dogfood 48, everyday 171, dev 2911, heldout 3172: leaving `dict.mm` out of the order between candidates that differ only in kanji gives 44, 171, 2880, 3225 (61 sentences better, 63 worse over dev and heldout). Also counting engine gaps past 2 at 0.7 gives 40, 165, 2896, 3273, and heldout is worse beyond chance (95% CI +0.0004 to +0.0029). Everyday and dogfood alone would have passed both.
- Tried and dropped: a judge weight of 1.2 or more at every length. It breaks Slackに貼る -> 張る in dogfood (the two totals differ by 0.1), and long candidates gain nothing. Counting the likelihood gain over an empty context (4 weights), fitting the weights (linear and gradient boosting, cross-validated) and passing the English word on the left as context did not beat it either.


- Splitting fused dictionary entries at the same outer part-of-speech IDs and preferring the judge's whole-text likelihood would fix 3 of 12 diagnostic examples. In 84 manual picks from the dev run, it fixed none and preferred その自信で over その地震で. The ranking stays unchanged.
- On 0.12.0, evening out semantic costs across all paths that differ only in kanji changed the top candidate even outside the group. Of 31 dev sentences that got worse, 20 changed more than the choice of kanji. Restricting the reordering to the leader's group still cost 8 sentences. Use the independent headword values only where one path fuses the homophone with adjacent kana and the other splits them, including a leading particle cut off by the previous commit. The judge must favor the split path. Keep its ranking likelihood separate from pruning totals. This fixed 3 of 324 dogfood clauses (48 -> 42 extra keys), dev 2843 -> 2841, everyday 171 unchanged. On 1,256 previously unused sentences, 3093 -> 3062 (4 better, 1 worse, 27 of the 31 keys saved in one sentence). This sample has now been used for confirmation.
- zenz-v3.2-xsmall replayed over the real key sequence of 0.12.0 plus the fused-entry rule (weight 1.5, picked on dev; app code unchanged). Added to this model: dogfood 42 -> 37 keys, final first candidates wrong 631 -> 581 on dev (92 fixed, 42 broken) and 141 -> 132 on everyday (26 fixed, 17 broken). In place of this model in the ranking: dogfood 115. The unsigned package grows by 35.8 MB, peak memory from 124 to 201 MB and p95 per key from 16.4 to 35.0 ms (BF16, run after this model). Not adopted. A quantized model was not measured.
- Live shows kanji for a reading of 1 or 2 kana only after a committed word, when the first candidate leads both the kana spelling (judge score) and the runner-up (ranking score) by `SHORT_LIVE_GAP`. 9 was picked on dev: 5 added 3 kana-kanji-kana flips and 8 added 1, 9 none, 10 kept half of the fixes. dev 2841 -> 2837 (4 better, 0 worse), everyday 171 -> 169 (2 better, 0 worse), dogfood unchanged: its short words start a sentence, with nothing on the left. Kanji going back to kana while typing rose from 732 to 735 over dev.
- Three more cases show a short reading early, all limited to live; Space order is unchanged. (1) 2 kana plus punctuation, lead 6 (`SHORT_PUNCT_GAP`; dev better/worse at 0, 5, 6, 7: 8/3, 4/1, 4/0, 3/0). (2) 2 kana at a sentence start, lead 9 with dictionary and judge both for it (8 added 4 kana-kanji-kana flips on dev). (3) 2 kana plus ー when the whole reading is one katakana dictionary word and both agree, only at a final ー or punctuation: showing ー inside a word flipped back to hiragana. dogfood 42 -> 40, dev 2837 -> 2831 (6 better, 0 worse), everyday 169, no more flips. Backspace on a shown one-kanji word removes the whole reading. 部屋, 駅, 食べ stay kana: lead 6.5 to 8.5.
- The 11 homophone misses left in dogfood, scored at the real commit: dictionary alone wrong 3, judge alone 2, both 6. Scoring finished sentences (the 9 of 11 above) overstates the judge. Fixing all of them gives 19 keys at best.
- Fine-tuning only the biases and LayerNorm (42,496 values) of this model on 9,717 short web fragments, with every accepted spelling as a right answer (expected-error loss): everyday 171 -> 161 (5 better, 0 worse), dev 2841 -> 2845 (23 better, 17 worse), dogfood 42 -> 43. Not adopted. Right answers pushed past the 9th place cost most on dev.
- Training all 37.4M weights at the same size on 342,330 candidate groups (web text, several right answers, KL to this model, penalty past the 9th place), picked on saved dev chunks. The two picks: dogfood 42 -> 44 / 46, everyday 169 -> 159 / 161, dev 2837 -> 2846 / 2833. Not adopted: dogfood lost うざい to ウザい in both and 貼る to 張る in one. Counting every accepted spelling as right leaves the order among them free, so it drifts. The saved chunks predicted 18 keys fewer on dev, but only 19 of 922 sentences split the way the typist types them: pick models on the typist's own chunks and count answers that drop out of the pruned list.
- The same training plus a KL that keeps this model's ratios among the right answers (weight 2.4), picked on dev by replaying the typist's own keys (the replay matches the real run in all 922 sentences). It stopped at 57% because swap grew by 4 MB; the 50% checkpoint gave dogfood 42 -> 46 (the same うざい and 貼る), everyday 169 -> 157 (6 better, 0 worse), dev 2837 -> 2830 (15 better, 8 worse). Not adopted. A full pass and stronger weights were not tried.
- Same-size training, last round. First candidates fixed / broken over 7,357 dev chunks, q8_0, all weights, not keys. 679 homophone groups, each paired with a context where the other spelling is right: at learning rate 2e-6 for 1 epoch nothing moves (2 / 2, no int8 value changes); at 5e-5 for 20 epochs 606 of the 679 are right, 29 of 160 unseen pairs, and dev is 52 / 92. 68,466 groups of ordinary text (96% already right): 1e-5 best 14 / 9 with homophones 4 / 9; 5e-5 34 / 46. Harder training always broke more right homophones than it fixed, before quantization too. Do not repeat this loss and data at a higher rate.
- Larger rinna models as the judge over the same chunks, fp32: 110M 85 / 72 (homophones 36 / 61), 336M 101 / 63 (42 / 46). Copying either wholesale would break homophones.
- Tried and dropped: weakening the pull toward a spelling already used in an earlier sentence (暑い, then 厚い壁). Over 1.27M lines of web text, keeping the same spelling was right in 12,650 chunks and switching in 2,173. Scoring on the current sentence alone fixed 13 and broke 266. The narrowest version (18%, only with more kanji after the word) took dogfood 40 -> 38 and was 2 / 0 on the tuning text, but 1 / 2 on 9,432 unseen chunks.
- `prefer_homophone` weighs the headword gap 1:1 against the judge. Over 11,846 chunks, 2/3 fixes 6 and breaks 9, 1.25 fixes 7 and breaks 4, 1.5 fixes 9 and breaks 7. Left at 1.
- Tried on paper and dropped: a 1 MB table of which content words occur near each homophone (紙 + 切る), overriding the order only on strong evidence (6 or more co-occurrences, ratio 3). On 1,381,965 unseen web chunks it fixed 184 and broke 78, a real but tiny gain (+0.0077 points), and it fixed 0 of the 11 dogfood homophones: counts for 箸 or 厚い壁 are 3 to 5. Words were split with Sudachi's 202 MB dictionary; ours was not tried.
- Held back: lead 4 instead of 9 at a sentence start when the dictionary has no strong kana word one kana further (safety gap 6). dogfood 40 -> 39 (部屋), dev 2831 -> 2827 and 2,000 unseen sentences 3794 -> 3788, nobody worse, but kana-kanji-kana flips rose by 4 of 2,152. Without the lookahead lead 4 added 64 flips on dev, 39 of them from a final ん read again on the next key. The lookahead also gave up 17 of the 21 fixes.
- `prefer_spelling`: when the first candidate and another differ only in one verb, adjective or adverb written in kana or in kanji (same reading, same split, same ids), they are compared as dictionary gap + 0.625 x judge gap. Kana to kanji also needs a lead over `KANJI_MARGIN` (0.18). Where the two disagree on a verb, the dictionary was right 2.5 times as often as the judge (4,655 to 1,855 over web text); for nouns the judge was better, so nouns are left alone. There is no overall bias toward kana: at an even score kanji is right 41%, and 48% without auxiliary verbs and formal nouns (みる, こと), so a flat bonus for kanji is wrong. On 431,918 unseen web chunks 620 first candidates fixed, 160 broken (kana to kanji 261 / 107, kanji to kana 359 / 53). dogfood 40 -> 39 (作る), dev 2831 -> 2819 (7 better, 1 worse: 言う for いう once after a committed と), everyday 169. While typing on, a correction that would rewrite what is already shown is skipped: without that, flips rose from 820 to 824; with it, 815.
- Small batches: NEON sdot (`platform::q8_dot_rows`); large: per-layer dequant + Accelerate sgemm. Shared-prefix KV cache across keys.
- `judge::continuation` only reads a cached, scored sequence matching the context and marked text. Both softmax paths retain the top token when its probability reaches `MIN_PROBABILITY`. Only Japanese tokens of at least two characters qualify. A cold model, busy cache or miss returns no suggestion without running inference.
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
- `Gguf::read` streams one tensor into the judge's buffers in `READ_CHUNK` reads cut at block boundaries (`seek` / `read_exact`, no mmap); never the whole file.
- F32 and Q8_0 only (`tools/gen_judge_model.py`). Bad input: fixed-message `Err`, no panic.

## Tokenizer

`src/tokenizer.rs`: `tokenizer.json` (Unigram, Precompiled charsmap, Metaspace); same ids as `tokenizers` 0.21 `encode(text, false)`. Other pipelines: no judge. `tools/tokenizer_ids.jsonl` pairs; test skips without `resources/judge/tokenizer.json`.

## Launch warm-up

`src/warmup.rs` (`#![forbid(unsafe_code)]`), `warmup::start()` in `main.rs` after `config::init`, before `judge::preload`. Idempotent (one `AtomicBool`), the thread is never awaited or cancelled, typing does not stop it.
- `warmup-tables`: QOS_USER_INTERACTIVE (the main thread may wait on the LazyLock; a lower class would invert priority). Forces the loanword (`loanword::warm`) and emoji (`emoji::warm`) tables. Separate from `judge-preload` so the model load is not delayed.
- Trace lines (numbers only): `warmup step=tables phase=start|end ms=N`.
- Not done: dictionary page-cache prefetch (a UTILITY thread reading the dictionary files). It was tried and left out: no gain with a warm cache, and its cold-cache case (IME start at login) needs a `sudo purge` before/after that was not run.
