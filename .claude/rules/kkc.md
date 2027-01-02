---
paths:
  - "src/kkc/**"
  - "src/config.rs"
  - "resources/dev_kana_words.txt"
  - "resources/extra_words.tsv"
---

# Kana-kanji engine

`src/kkc/`: azooKey-compatible engine: `dict` / `louds`, `lattice` (N-best Viterbi), `wise`, `result`, `compare` / `check` (dev). `RustEngine` is the IME's `CandidateEngine`.

## Parity

`KkcCore::open`, `convert_all`, `--kkc-compare`, `--kkc-convert` and most tests match azooKey bit for bit: no extras, `Limits::PARITY`, no kana-symbol filter, `Typo::off()`, left id `None` (`Elem::bos()` unchanged), no carried clause, no `suru_noun_rcid`, no open tail. IME-only behaviour below runs only under `KkcCore::open_with_config` (via `shared_core`).

## Extra words

`lattice::ExtraWords` adds plain lattice nodes (`src=full`, judged).

- `resources/dev_kana_words.txt` (env `SHIZUKU_DEV_KANA_WORDS`): katakana terms, ruby = word, value `EXTRA_WORD_VALUE`, skipped where the dictionary has the word. `リファクタ` otherwise gives 李ふぁ区た.
- `resources/extra_words.tsv` (`reading<TAB>word`, hiragana; env `SHIZUKU_EXTRA_WORDS`): `げっしょ<TAB>月初`. 月末's ids (lcid = rcid `READING_WORD_CID`, mid `READING_WORD_MID`) and score band (`READING_WORD_VALUE`; 月末 -12.42, 年初 -12.28), above all 〜ショ words (期初 -14.76): first without a judge; a judge can overrule. A reading maps to a list.
- `さいばん<TAB>採番`, `はつばん<TAB>発番`: 採番 is second after 裁判 with and without a judge alone, third or fourth in a sentence (番号を採番する): the judge does not know the word. Reported by the user.
- Add only if the dictionary lacks it (`prefix_entries`) and it is a common business word.
- Typo correction never reaches them (`push_corrected` walks the dictionary trie). No file: no extras, silently.

### Standalone nouns (third column)

The dictionary keeps 以下 as a dependent noun (1313) and prices the ordinary noun (1285) at -18.2, which drops it, so `いかを` at the start of a sentence became イカを. In web text, 以下 outnumbers イカ 149 to 3 there. Rows with a value give that ordinary noun a price fitted from counts (`tools/gen_standalone_nouns.py`, at least 25 occurrences; no word is picked by hand).

- Used only when the judge runs, no clause is carried, the context is empty or ends with a sentence break, and the noun is followed to the end by particles or auxiliaries only. Without that last limit `いかをかう`, `いかをやく` and 11 more of 63 seafood inputs turned into 以下.
- `keep_standalone_spelling` keeps the spelling already underlined when it loses by less than `SHORT_LIVE_GAP`.
- Measured: 20 short inputs (`いかを/と/も/です/のみ`, four contexts) 3 -> 20 right; the 63 seafood inputs commit the same text as before. Dogfood, dev and everyday do not move, and neither did 569 unseen web spans, so this is a fix for short commits, not a general gain.
- Cost: `いかをさばく` and `いかをちゅうもん` now show 以下を until the verb starts to be read, then switch to イカ.

## Kana never converts to a symbol

- `LookupCache::lookup` (`open_with_config`) drops entries with a kana ruby and a symbol-only word (`Entry::is_kana_symbol`: no alphanumeric, or an lcid 5 kaomoji not only kana and kanji): `kakko` -> カッコ. `has_reading` and symbol rubies (`->`, `！？`) are untouched.
- Space offers them: `CandidateEngine::symbols_for` (value order; trailing `。、？！」』` stripped as `body_before_punct` does, then re-appended) feeds `Composer::insert_symbol_word_candidates`, up to `SYMBOL_WORD_MAX`, after engine and emoji, before raw.
- Only when the reading is the whole composition (`korehakakko` offers no `()`).
- `symbols.rs` names and emoji keep slot 4, share `EMOJI_LIMIT`; a few words drop 1 to 3.

## Limits

- `Limits` (N-best / full cap): `Limits::PARITY`, `Limits::IME` (`src/kkc/mod.rs`).
- Readings of at most `Limits.short_reading` chars (converted katakana) cap at `DEFAULT_FULL_COUNT`: more are compound splits (官時) pushing homophones out.
- `JUDGE_RESERVE` (only from `open_with_config`): when the judge answers, the next best whole-sentence paths (`Converted::pool`) are scored too. Without a judge they are dropped, because in engine order they only push the kana forms out (raising `full` itself to 30 lost もんだいありません from the list). Typist dev extra keys 3397 -> 3155, CI of the score difference [-0.0065, -0.0012]; everyday unchanged. Judged-key median 9.1 -> 12.0 ms, p95 11.5 -> 14.5 ms. `MAX_NODES` 640 -> 448 pays for the memory: peak RSS 142 -> 136 MB. Readings of 2 and 3 kana get it too (their head is only 5 candidates, so で買え for でかえ never reached the judge): typist everyday 206 -> 194, fast 978 -> 976, judged-key p95 unchanged. Paths that split a word into one-kanji words the first candidate does not have (夏|記 for なつき) are left out: they pushed the one-word homophones (ナツキ) back, fast 983 with them.
- Revived words (`Elem::revived`, IME with a judge only): azooKey drops words valued below `THRESHOLD`, and the dictionary puts words of unknown frequency at a floor just under it (about -18.2), ordinary ones included (図形, 端, 浜べ). They come back only when the judge scores the conversion; if it gives nothing the reading is converted again without them, so the judge-less order is unchanged. They fill their own `REVIVED_FULL_COUNT` slots: sharing the slots pushed out candidates a digit used to pick (dev 2971 shared, 2911 with 5 own slots; 10 slots 2942). One-kanji words are raised to the drop limit, or they never reach the judge. The list stays within `JUDGE_RESERVE`, raised 15 -> 20 to make room. Typist dev 3091 -> 2911, heldout 3314 -> 3172 (16 sentences better, 34 worse: most gains are a retype avoided, most losses one more digit pick), everyday 184 -> 171, fast 981 -> 858, dogfood 111 -> 48. Not memoised: the memo grew peak RSS by about 4 MB. Tried and dropped: reviving two-kanji words of two morae or fewer (everyday +2), raising multi-character words by 2 or 4 (fast +40), forbidding splits into the revived words' parts (no effect).
- On the 922-sentence dev set, giving every ordinary path priority over revived words in the judge reserve made three more sentences unreachable (10 → 13). Deferring only alternatives with the same preceding words and readings, and keeping the ordinary top three eligible for the wider pruning gap, cut extra keys from 2911 to 2843 (7 better, 0 worse, 10 unreachable). Compared with the engine before word revival, 19 sentences still cost more keys, down from 21.
- What is left is ranking, not generation: with no pruning and four times the paths the first candidate is right no more often. A linear model fitted on every signal at hand (dictionary value, log-likelihood with and without context, EOS, script counts) gets 6480 of 7047 dev chunks by cross-validation, the current weights 6482.
- `KkcCore` reuses one `lattice::Scratch` (`regs`): a multi-MB `Vec` per key grew RSS several MB per key (macOS malloc).
- 1000 dev rows (vs 9 / judged 9 / cap 5): judged top-1 582 -> 608; judge median ~9 -> ~16ms.

## Candidate list assembly

- `RustEngine::convert`: `TOP_N` engine candidates + variants (judge-reranked), then a tail from `main[TOP_N..]` up to `MAX_SHOWN`: whole-reading, deduped, no ASCII-only (the composer adds loanwords).
- `kkc/variants.rs`: for なそう + (だ/です/な/に/だった), convert with ない and swap a verb+ない's ない for なそう. At most `NASOU_MAX` outside `MAX_VARIANTS`, never all-hiragana.
- Guard: none if the ない conversion has a one-word adjective (儚い), so 吐かなそう never takes はかなそう.
- `promote_derived` lifts the first verb form (new or full: 見なそう) above the judge when the top is not one; several: judge order (no judge: ない order). Only full slots move for these derived forms.
- `Composer::claim_slot`: an emoji or loanword takes its slot, removing a later engine copy (`EngineRank` lives on each candidate, so engine indices do not shift). Except for the spellings below, the tail keeps engine order; `last` matches, so `words` works.

After a carried clause, a single-word first Full candidate with kanji and okurigana can compete with dictionary words and single-word FirstClause candidates anywhere in the displayed list. They must cover the same reading and have the same okurigana. They share the leading path's engine score because a standalone dictionary value lacks its connection costs. The existing judge call compares the spellings in context (イラストを描く, 手紙を書く). Without a judge, the order stays unchanged. Corrected and preferred derived forms keep their original ranking rules.

## Clause swap (IME only)

`src/kkc/swap.rs`, built when the candidate list opens (Space), not per key: a sentence whose one clause is wrong and whose right combination is not among the listed whole sentences got no list entry (the user retyped). The best candidate's clause is replaced by the same-range clause of another whole sentence.

- Live typing does nothing extra. `convert_from` only keeps `RustEngine.swap` (`swap::Base`: the first returned candidate, the lattice's whole-sentence paths `Converted::pool` (moved, not copied; parity output unchanged, `compare.rs` ignores the field), the start id). The digit path keeps none.
- `CandidateEngine::swapped_candidates(revision, shown)`, called by `Composer::begin_conversion` (only for a list from the reading itself: Composing / Reverted, not a kept list), builds, judges and returns `(index, text)`. It appends each swap's elements to `last`, so the index continues after `convert`'s candidates and `words` / `committed_tail` work for a picked swap (`Source::Engine(EngineRank(index))`). Called again for the same revision, it returns the same candidates. It returns nothing unless `shown` contains the first candidate verbatim (head + engine text, arrow replacement, ...), the revision is the last one, and the judge answers.
- Base T: the first candidate `convert` returned (judge-first: judged and promoted). Clauses: `elem::is_clause(prev.rcid, node.lcid)` on `Cand.data`, range in kana from `ruby_len`. For each other pool path and each of its clauses with the same range and different text as a clause of T: T with it replaced. One swap only.
- General conditions: a clause counts only if it holds kana or kanji (a symbol / punctuation / ASCII / digit clause is neither counted for "at least two clauses" nor swapped nor a replacement: `kyou@` adds nothing); duplicates by `swap::key` = NFKC (３回 = 3回, so 今日は３回呼ぶ is not new); no typo-corrected path; `SWAP_MAX` best engine values go to the judge.
- Value: `T.value + path_value(new) - path_value(T)` (`result::path_value`: element values + connection costs from the start id + clause mm costs = the lattice's `Cand.value`, test `a_swapped_value_is_the_lattice_value_of_the_same_path`).
- Judge: T and the swaps in one call, only to order the swaps (highest total first). No judge: no swaps. Cost: one call on Space (26 of 30 sentences; median 1.5 ms, max 7.2), none while typing. Two floors on the total (`SWAP_JUDGE_GAP`; `SWAP_SHORT_JUDGE_GAP` when the swapped clause holds a short word the first candidate lacks, `short_words`); see Junk measured below. A gap of 12 left 4 better typist sentences of 10 and still let 5 unnatural entries of 6 through (see Measured).
- The composer appends them after everything else in the list (engine, kana fallback, raw, loanwords, emoji, symbols), so the old list is a prefix of the new one (test `clause_swaps_are_appended_after_the_whole_list_and_move_nothing`, composer-level; 300 lists, judge on and off: 0 violations). Digit picks and Space counts of old candidates do not change.
- The judge ms the simulator prints accumulates until read (`judge::take_last_ms`).

Measured (dev corpus, 922 sentences, judge on; old = main at fe924d3; typist = `fix__typist-partial-pick`, old 3979):
- Dogfood whole-sentence clauses (1675): retype 177 -> 166, rank 272 -> 283, match 1202 -> 1202, score 9747 -> 9398.
- Typist dev extra keys 3979 -> 3839 (-140, CI of the score difference [-0.0040, -0.0007]); better 10, worse 0, same 912.
- Variants tried (typist extra keys; better sentences; worse 0 in all): a judge gap of 12 against T: 3944 (4); gap 20: 3900 (8); gap 30: 3839 (10), the same as no gap. `SWAP_MAX` 8 with gap 12: 3887 (7). The first version (swaps built per key, `SWAP_MAX` 8, `prune_implausible` gaps): 3856 (9).
- Candidate list (300 readings + Space: 180 scenario words, 120 typed everyday sentences): swaps in 86 lists, 305 entries (1.02 per list); the old list is a prefix of the new one in all 300, judge on and off (off: no swaps). By hand on the gap-20 sample (53 entries) about a fifth were natural alternatives (御 / ご, 言う / いう notation); the rest read wrong.
- Live typing (60 sentences, 1368 judged keys, two rounds): judged-key median 8.2 / 8.1-8.2 ms (old / new), p95 9.8 / 9.8. The first version (per key) was median 10.1-10.9, p95 17-18 on 200 sentences.
- Checks: the six `mise` checks without a judge, and `scenarios`, `characterization`, `learning_scenarios` with the judge, are unchanged.

**Known limits**
- Most swaps are not natural sentences (about four in five). The judge floors above (`SWAP_JUDGE_GAP`, `SWAP_SHORT_JUDGE_GAP`) drop the far ones; what is left is bounded by `SWAP_MAX` and by sitting after everything else. They skip `prune_implausible` and `MAX_SHOWN` (a list can be 4 entries longer than before) but go through `implausible::writes_function_as_content` and `splits_word_into_kanji` against the first candidate.
- One swap, same-range clauses only; 166 of 1675 clauses stay retype.
- A swap sits at the end of the list: reached by Space presses (rank 10 and later) or the arrows.

## Extra kana spelling on Space

After the clause swaps, Space can append one existing full path that writes a single kanji word from the first candidate in hiragana and leaves the rest unchanged. This requires no extra judge call. Existing positions stay fixed, but moving up from the first entry can reach a different last entry.

In experiment 20's 20,000 verification inputs, this rule added 726 entries and restored 3 reference spellings, all from one source file. In experiment 20b's 40,000 inputs, it added 1,358 entries and restored 5 reference spellings across 4 files. Neither set lost a reference spelling.

We tried and removed the short-word combination fallback (`alternative`). It improved 3 dev sentences, but its 1,073 additions across the two verification sets restored no reference spellings.

## Pruning implausible composites

`prune_implausible` drops composites (2+ words, a trailing `。、？！」』` run not counted: `words_before_punct`) far behind the best Full.

- Always kept: the top; one-word (`kaku` keeps 32); `Additional` (but not the combining-mark rule below); the hiragana or katakana reading (`append_tail` drops its `Additional` twin; pruning it lost みず). Ranks 2 and 3 (`PRUNE_KEEP`) go only when they swap in a short word and the judge total is `PRUNE_TOP_JUDGE_GAP` behind; the gap rules below do not apply to them.
- Why not one gap: junk (賈詡にします) and rare real words (較正します) both sit 15 to 22 behind, at equal dictionary values (賈詡, 厚生 -12.1); the swapped word's reading length differs.
- `is_short_word`: at most `SHORT_RUBY` kana of reading, with a letter, kanji, digit or katakana, not hiragana-only (not ます, 、; katakana so 確認しマス is strict); or one kanji read in 2 morae or fewer (a contracted sound counts as one mora: 強 供 教 in 山田さんは強休みです; 3-mora kun readings such as 兎 迎 薬 are ordinary words and stay out).
- The last word does not count as short when it is an unfinished inflection (明日は空い, もう着い: kanji + okurigana, not ending in an う-row kana), because the rest is still to be typed. Exempting every okurigana word brings back 書くにします and 確認し増す.
- A swap only if the best Full lacks it at that offset (`short_words`): shared 本 (ほんをこうせいします) is no swap.
- Judged: `Judged.totals` from `judge::rerank` (engine + log-likelihood). Swap: drop beyond `PRUNE_JUDGE_GAP`; no swap: beyond `PRUNE_JUDGE_GAP_LONG`.
- Corrected totals carry `JUDGE_EXTRA`: gap minus its value, competing mostly among themselves (intended).
- Unjudged (tail, head FirstClause): kept only with no swap, within `PRUNE_VALUE_GAP` of the best Full value.
- No judge result: engine values and `PRUNE_VALUE_GAP` for all. Scenarios need >= 12 (第10世代, pick 16 of `daijuusedai`).
- `strip_digit_prefix` (`11` + がつは) subtracts the removed digit word's value so head and tail share a scale; the subtracted value differs per candidate (1(1295) is -10.0, 1(1288) is -14.0), so heads shift by different amounts: the judge gets the candidates in engine order, but its scores (and so its result order) can change. Heads that start with the digits (see Digits before the reading) are not shifted.
- `本物の審判で_的外れな合成候補は落ち_稀でも実在する語は残る` (test-only `judge::rerank_test_model` / `has_test_model`: real model from `SHIZUKU_JUDGE_DIR` or `resources/judge`, else skip) asserts drops kakunisimasu, gessyo, hachisedai (八畝第, 八畝台; 八畝だ位 never appears) and keeps rare words, `kaku.`, a shared short word, a 、, an English head (`convert_after_english_head`).

Measured (577 typo words, sentences, seed chunks; judge on):
- Mean length: 21.4 unpruned, 6.8 single gap 12, 8.4 this rule (p95 18, max 30). Golden: 18.5 -> 10.1.
- With raw: kakunisimasu 27 -> 12, gessyo 26 -> 8, hachisedai 27 -> 11. Dogfood 67, unchanged.
- Golden top-1 dropped: 20 of 1320 (single gap 12: 26 of 1319).
- Loose-gap sweep (before shared-word rule): 20 7.3, 25 8.2, 30 8.6, 40 9.2, none 9.8. Farthest real words 21.8 (進級連絡して), 29.6 (本を較正します); hence 35.
- Typo eval (2118 rows): in-list 115 judged (base 113), 68 unjudged (base 68).
- `SHIZUKU_SIM_TIMING` (1288 keys): median 7.0 -> 7.3 ms, judge keys 12.4 -> 12.3 ms (noise).

**Known limits**
- Not done: a 1-kanji word of 4 or more kana as short.
- A FirstClause candidate in the head drops the rest of the reading on commit. Rare on long readings (15 Full slots push it to the tail filter); possible on short ones (cap 5).

### Shape rules (`src/kkc/implausible.rs`)

Compared with the first candidate (`entries[0]`, Full), for every entry but the top, in `prune_implausible` (before the `Additional` / reading-form exemption, so those are only exempt from the shape rules, not from the combining-mark rule) and, after the judge, for clause swaps. They read ids and the judge total only; no judge call is added.

- Function slot (`writes_function_as_content`): the first candidate has a noun particle (`elem::is_noun_particle`: case particles が で と に へ を から より, binding particles は も and the classical や, the attributive の; adverbial particles まで ほど など, sentence-final and conjunctive particles are not in it) as a hiragana word, or as the hiragana tail of a content word (結果が, 画面の). The tail is all the trailing hiragana of the word, okurigana included (遊びに gives び + に), and the slot is at most `SLOT_RANGE_MAX` kana. A word of the candidate inside the slot with `SLOT_WORD_MAX` kana of reading and no hiragana in its surface is junk (結果画, 図書館出, 免許ノ, 契約之), unless the first candidate has the same word there, or its `lcid` is a noun suffix for person or place names (`NAME_SUFFIX_CIDS`) or a verb continuative form (`CID_VERB_STEM`: 母親似). It applies only when the judge total is `SLOT_JUDGE_GAP` or more behind the first candidate, or the candidate has no total: 田舎出の人 (10.4 behind), 牛すじ煮 (10.5), 東大出の社員 (6.3), MIT出 (6.2) stay; the junk of the class (結果画, 免許ノ) is 15 or more behind.
- What it leaves alone on purpose: 2-kana words (資料等, 5分程, 東京から大阪迄, 今後共); words with okurigana (貸し, 刷る, 合っ: 一棟貸し and 方法で合っ are real); slots of 3 or more kana (なそう, ありません: 翁草); か ない や (AI化, 無い, クレープ屋 are real: not noun particles). Suffix cids 1297-1305 as a whole (画 出 煮 派 are 1298, the id of the junk 結果画) cannot be excluded: that costs 77 J on the labeled lists; the judge gap does the separating.
- A one-word list is judged by this rule only after an English head (`convert_after_english_head`: Git野 Git乗 Git之). The same list for `no` alone (野 乃) stays.
- Kanji split (`splits_word_into_kanji`): two adjacent one-kanji words (at most `PAIR_WORD_MAX` kana each; not numerals, counters (`CID_COUNTER`), person / place name suffixes or particle ids) at a range where the first candidate has no such pair: 本|板 for 本番, 変数|銘, 説|族が. 十|人, 年|第 (1921年第二) and 人|程 are not pairs; 翁|草 (3 kana) is not. It applies only when the judge total is `PAIR_JUDGE_GAP` or more behind (or missing): the real compounds the dictionary only has as two words, 西川 (9.1 behind), 金物 (4.6), 山路 (14.5), 滝壺 (14.7), 手脚 (18.2), stay; excluding all suffix cids instead drops the rule from 45 J to 10.
- Combining dakuten / handakuten in the text (`の゙`): dictionary variants nobody writes; dropped in any case, `Additional` included.
- Not run on the digit path (`3ninnde`: the top is not Full there, so 人出 stays at rank 2).
- With a carried clause (`Left context`) the candidates are already stripped of the clause (`strip_prefix`) before `prune_implausible` and the swap floors run, so word offsets start at the typed reading on both sides; totals come from the judge call with the clause as `lead` (context without it, candidate with it), the same for every entry, so the gaps compare like with like. Appended plain-conversion candidates outside the spelling comparison have no total and are judged by shape only.

Junk measured (356 fixed lists = 1 bunsetsu, 2 bunsetsu, whole sentence of 130 everyday sentences, judge on, every candidate labeled G good / O odd / J junk by hand; labels and tools outside the repo): J per list 2.42 -> 0.83 (J 861 -> 295), G 2183 -> 2166 (-17, 0.8%), O 668 -> 610, entries 10.43 -> 8.63 per list, gold in list 351 and gold on top 314 unchanged; the plain hiragana, katakana and raw forms stay in every list. Steps (J/list, cumulative): function slot (first version) 1.47; swap judge floor 30 1.16; combining marks and short kanji 1.00; kanji split 0.90; ranks 2-3 floor 0.84; narrowed slot 0.86; swap short-word floor 22 0.73; judge-gap conditions on the slot and split rules and `PRUNE_TOP_JUDGE_GAP` 20 -> 22 (review of real words: 田舎出の人 母親似 牛すじ煮 MIT出 西川 滝壺) 0.83. The thresholds were fitted on the same lists they are scored on. On the other half of the sentences (not used while fitting) the rules were checked separately by the reviewer.

Real-candidate check on typist sentences (token-aligned chunk windows of the typist corpus, base binary vs this one, counting entries only the base list had that are a substring of the target sentence; 5 seeds x 2300 dev windows + 700 everyday windows, about 14800 removed entries, before the judge-gap conditions): 9 entries, 0.06%: 滝壺 and は憲章 / は凍死 style words that the dictionary only has as two one-kanji words, 省の関係者 (省 しょう, a ministry), 侘びしい感動 and 二モスクワ大学 (short-word gaps), しか置い and 平成十八年 (ranks 2-3 gap; a numeral variant of 平成18年). Found and fixed on the way: 浙江省都の (name suffix), 保育園に迎 / の兎の (3-mora kun readings), 資料等 (2-kana slot), 方法で合っ / 一棟貸し (okurigana). `mise run typist-everyday` (283 sentences): extra keys 203 -> 203, no sentence changed. Typist on the first 240 dev sentences (of 922): 889 -> 881, one sentence better, none worse. Both typist runs are from before the judge-gap conditions of the review round, which only keep more candidates.
Latency: no judge call is added per key (the shape rules read ids only; the swap floors drop candidates before the judge sees them on Space, 777 -> 773 judge calls over 1224 keys of 40 whole sentences); judged-key median 17.0 / 16.9 ms (base, two runs) vs 16.7 / 16.6 ms. After the review round the shape rules for swaps run after the judge call, so the swap call judges up to `SWAP_MAX` (4) candidates again as before this branch.

Tried and left out (offline, on the labeled lists): `PRUNE_KEEP` 1 (J -127 for G -27; 2: -81 for -16), short-word gap on swaps at 12 (J -94 for G -24), a long gap below 35 for composites without a short word (G -16 to -114 for J -31 to -100), a katakana word replacing a non-katakana word (G -44 for J -4: アタマ サイフ ナゴヤ are real notation), hiragana + katakana inside one word (G -10 for J -7: たヤツ イタい), a split of one word into 2+ words anywhere (G -45 for J -172), numerals or counters as non-short words (more J kept: 五連絡 for ご連絡, +2 J and 15 unlabeled).

Exempt from every gap: the first candidate with only its digits written as kanji numerals (`is_kanji_numeral_form`: 15時から / 十五時から). The word split can differ (十|五|時から), so the whole text is compared. 五連絡 for ご連絡 is still dropped, because the first candidate has no digits. 11 of 10,456 lists on the typist chunks changed.

**Known limits of these rules**
- About 295 J of 3071 entries remain (0.83 per list): one-kanji substitutions at ranks 2-3 within the gap (電気台が), junk whole-sentence composites with a small judge gap, typo-corrected candidates (`corr`), partial `Word` / `FirstClause` entries, and the slot / split junk that sits within its judge gap.
- A pruned head candidate can come back as a clause swap (`swapped_candidates` only knows the shown texts): 4 of 356 lists.
- The rules compare with the first candidate. When it is wrong at a slot (a rare noun read as particles), real alternatives with 1-kana words can be dropped; the okurigana, 2-kana, 3-kana, suffix-id and judge-gap guards exist for the cases found.

## Trailing punctuation

- Ending in `。、？！」』` after kana or ー: nodes starting in that run use `OPEN_N_BEST` instead of `Limits.n_best` (`RustEngine::convert` -> `KkcCore::convert_all_open_tail` -> `Lattice::run(.., open_from)`).
- Why: at 30 (IME) or 9 paths per node the final mark's nodes kept mostly the same text split differently, dropping the right one; こうえんをきく: 184 whole-reading candidates; with 。: 4.
- Raised, not removed: each mark has several elements, so `！？！？` would double paths per char.
- Then `result::process` (`Limits.full`, clause mids). Scores are at least the capped ones; the no-judge top may differ from `convert_all`'s.

## Left context (`Tail`)

For text read from the host without a matching committed clause, `particle_tail` can recover one trailing hiragana particle after kanji or katakana. It requires a dictionary match for the written particle and its part of speech. The rest of the host text remains judge context. This is a guess about word boundaries and does not recover the whole preceding clause.

`src/kkc/tail.rs`. What the next conversion gets from the last commit: `Tail { rcid, clause }`, kept in `ContextStore` (context.md). `rcid` is the `rcid` of the committed candidate's last `Elem`; `clause` is the last clause of the commit: surface (no U+1F) and katakana reading, the elements after the last `elem::is_clause` boundary of the candidate's `data` (`tail::from_committed`). `Debug` prints lengths only; never log or trace it.

- Rcid only (`Tail::after`): `rcid` in `convert_all_open_tail(reading, open_from, left)` -> `Lattice::start_after` replaces only the start `rcid` (lcid, mid stay BOS): head words add `cc(left, lcid)`. 受付 + とう -> 等, not 塔. Used for the 〜なそう conversion, the plain conversion below and the fallback; `suru_noun_rcid` (English head) is rcid only.
- No clause (`rcid` only) when the clause has a typo-corrected word (its ruby is the typed reading), has a non-kana ruby (`3` + 回), or is longer than `CARRY_MAX_READING` (a one-word candidate over a long reading would grow every next lattice; about 98% of the dev bunsetsu fit, counted by vowels).
- `RustEngine::convert` (not `convert_after_head` / `convert_after_english_head`; not when the context ends in ASCII digits, which take the digit path; only when the reading starts with kana and `context` ends with the clause surface): `KkcCore::convert_carried` converts `clause reading + typed reading` from BOS (`open_from` shifted by the clause length), keeps only whole-sentence paths whose words spell the clause in both word and ruby (`tail::split_prefix`) and strips it. The same split serves the digit path (`strip_one`, `3つ`).
- Split: whole elements inside the clause are removed; an element that spans the boundary (について after a committed に) is replaced by its remainder with the same ids and value (`Full` candidates only; partial candidates are dropped, and so are paths where a typo-corrected word lies in the clause). The digit path uses the same split with `Prefix::digits`: the digits must be spelled by the first word alone (`1` + `1` + 月 is not used) and that word may be a typo-corrected one, as before this change. Nothing left (no path spells the clause in word and ruby together): plain conversion with `start_after(rcid)`, as before.
- The filter runs in `result::process_keeping`, before the whole-sentence cut (`full_count`, from the typed reading's length, so a short reading still gets 5): paths with another prefix would take the slots. `process` is `process_keeping` with no filter; parity unchanged.
- Values: every candidate (main, first clause, pool) gets the same shift, `path_value` of the removed elements of the first whole-sentence candidate that has any (a spanning one removes none; 0 if no candidate has). The shift is one constant per conversion on purpose: the order is then exactly the joint (uncommitted) order, e.g. the spanning について (ついて) stays above に + 付いて (test `a_word_that_spans_the_boundary_is_cut_and_the_ranking_is_the_joint_one`); subtracting each candidate's own prefix value (the digit path's way) lets the removed words' values reorder candidates that share the prefix (1番 became 1版 there), and a spanning word has no removed value to subtract. The shift puts values near a plain conversion's, so 〜なそう variants (plain, `start_after`), `prune_implausible` and the tail compare on one scale.
- Judge: `Inner.lead` = the clause surface. The judge gets the context without the surface and `surface + candidate`, so the whole text is tokenised as when typed without committing; the displayed and returned texts are stripped. With the stripped text and the full context, the judge tokenised the boundary differently (行く after 迎えに stayed いく: everyday 809 of 825 right; with the whole text 825). `swapped_candidates` does the same (`swap::Base.lead`).
- List: head, then the reading forms (hiragana and katakana, taken from the plain conversion as on the digit path), then the stripped tail, then the plain conversion's whole-reading candidates (the stripped paths all start with the clause, so the single-word homophones of 書く / 描く / 欠く would be gone with one lattice: `kyouha<enter>kaku<space>` was 32 candidates, 12 with the joint lattice alone, 32 again with the plain tail). So two lattices per key after a commit. The clause swap (`pool`) works on the stripped paths, start id `rcid`; a path whose first word was cut out of a spanning word (ついて from について keeps について's ids, so `path_value` would use a connection that does not exist) is left out of the pool, and a first candidate that is not in the pool gets no swap.
- `RustEngine::committed_tail(revision, index, committed)`: a `Tail` only if the joined surfaces are a suffix of the commit. The clause is the last clause of the candidate's stripped `data`, so a commit that begins in the middle of a clause (今日 and は committed one after the other) carries は alone.
- `CandidateEngine::carried_kana` (the clause's kana, 0 if not used): live conversion counts it with the typed reading (composer.md, Live after a committed clause).
- Guard: no tail unless the commit ends in a word char (`Composer::commit_tail`, `context::ends_with_word`: kana, kanji, katakana, ー, 々). With an id after a mark, 27 to 71 of 1320 golden tops change, with regressions (岐阜 -> 義父).
- `CommitThenRestart` advances the context first (`Session::handle`, if context may be remembered).

Measured (per-bunsetsu harness outside the repo: 913 dev sentences, 5906 bunsetsu, live conversion, judge on; a = Enter after each bunsetsu, b = same keys without commit, the underline after the bunsetsu; counts of correct bunsetsu):
- dev: a 5119 -> 5303 (b 5305, whole-sentence 5333, both unchanged); 255 bunsetsu better, 71 worse (61 of the 71 are also wrong uncommitted). The first bunsetsu of a sentence is unchanged (no tail).
- everyday.tsv (254 sentences, 855 bunsetsu): a 790 -> 825 (b 825); 42 better, 7 worse. Judge off: 769 -> 791 (b 794).
- Lost before: kana function words turned into kanji (に|ついて -> 付いて, かも|しれない -> 知れない, いう|こと -> 事), kanji words left in kana (見に|行った -> いった), homophones (を|送ります -> 贈ります).
- Keys typed after a commit that leaves a tail (`SHIZUKU_SIM_TIMING`, 24 keys of one sentence, median of 3 runs per key): judge off median 0.35 -> 1.15 ms, max 1.5 -> 3.7 ms; judge on median 6.1 -> 7.2 ms, max 12.8 -> 14.7 ms. After a commit that ends in a mark (no tail) the keys are unchanged (0.65 / 0.60 ms off, 9.1 / 9.0 ms on).

**Known limits**
- The tail survives cursor movement (Control / Up / Down / Escape and mouse clicks do not clear it, as before), so a reading typed elsewhere in the app is converted as a continuation of the last committed clause; with the clause (reading and surface, and the judge's lead) that pull is stronger than the connection id alone was. It is dropped by any pass-through character, Backspace, Enter pass-through, 12 h idle (context.md).
- One-kana readings are not live-converted after a commit: a person committing clause by clause who types one kana means a particle or a kana (今日は + に gave 二, さきほどの + け gave 毛), and Backspace on a converted one-char word removes its whole reading. Two kana or more convert as typed without a commit (きに -> 気に); the same Backspace rule still applies to those (`kyouha<enter>ame<bs>` leaves 今日は, as typing 今日は雨 uncommitted does). A 1-kana reading Space-converts as before.
- Only the last clause is carried (two carried: no better). A clause committed in kana (the user took みに) stays kana in front: みに + いった gives みに行った at best.
- The first candidate is the joint one: a clause the user committed against the engine's order is not re-judged; a word the engine would have read differently with the committed clause (受付 after 私: 受け付け) follows the uncommitted result.
- A clause over `CARRY_MAX_READING` is not carried (rcid only).

`cargo test --release measure_left_id -- --ignored --nocapture` (golden, IME limits, no judge; reference is one-shot top-1, so self-consistency, not accuracy; boundaries after non-word text skipped; rcid only):
- Every boundary after a word char: 687 -> 811 of 871 (127 gained, 3 lost).
- Clause boundaries only: 349 -> 354 of 384 (8 gained, 3 lost).

## Digits before the reading

- ASCII digits ending the context line (`context::trailing_digits`; not after a space) + kana reading: `RustEngine::convert` converts both, keeps candidates starting with the typed digits (not 十一), strips them: `11` + がつは -> 月は. None left: plain conversion. Judge unchanged.
- The digits are kept in one of two forms (`strip_digit_prefix`, built on `tail::strip_prefix`, which the carried clause shares): a digit-only word (`11` + 月) whose value is subtracted, or the head of one dictionary word that starts with the typed digits in word and ruby (`3つ` / `3ツ`, `3つの`, `3つ目`), only in whole-reading candidates (`Source::Full`; partial first-clause candidates and dictionary extras such as `0ジ` are dropped). The latter is replaced by the same word without the digits (つ / ツ, ruby_count adjusted, ids and base unchanged) and keeps its dictionary value. The digit-word candidates keep their order (the subtracted value differs per candidate, and sorting by it turns 1番 into 1版); a word-with-digits candidate is merged in by value after the subtraction. Before this, such a word was dropped and `3tu<space>` gave ツ, 津 before つ. Only 1-9 have such words in the dictionary (`10つ` does not exist).
- On the digit path the hiragana and katakana of the reading are always in the list: the candidates that start with the digits can use up `MAX_SHOWN` before the plain conversion's reading forms are added, so when such a candidate exists they are appended (through `append_tail`, so the cap and duplicate checks are its own) right after the head, before the other tails. Lists without one are unchanged.
- Limits: whole-reading candidates that continue with another word (`1つ` + 部) also come first, so `1tubu<space>` is 粒 つ部 つ無 つ不 つぶ …; the plain つぶ moves from 2nd to 5th. Without the judge the digit-start candidates keep their raw value (3つ: -9.8) while the others are compared after the subtraction (3ツ: -20.2), so they fill the head with odd compounds (`1tuari`: all nine first are つ-compounds, `1tusyoukai`: つ賞会 つ照会 in 2nd-9th); the judge's pruning removes most. `Ntuitati` ついたち moves 1-2 places down. With the judge `1tume` .. `5tume` give つ目 where main gave つめ (the dictionary word `Nつ目`). With the judge, pruning of the plain candidates is stronger where a digit-start candidate exists, because its unshifted value raises the best total (`3tude`: ツで and 津で are gone; `1tunoriyuu`: ツの理由 gone). Measured against main: entries main had that the branch lacks, judge on 189 keys / 762 entries, judge off 136 keys / 725, mostly junk compounds and a partial つ.
- `counter_texts` records, before `strip_digit_prefix` removes the digit word, the shown text of every whole-reading candidate that is [digit-only word, one `CID_COUNTER` word (+ trailing punctuation)], or the same with noun particles after the counter (3 + 度 + に) or inside it (3 + 時に: one word, lcid `CID_COUNTER`, rcid a particle; `elem::is_noun_particle`: 147-156, 261-263, 368, read off the dictionary, no id.def). The forms with a particle are dropped when a whole-reading candidate is [digit word, one particle or auxiliary word] (3 + かも; `elem::is_particle_or_auxiliary`: a postfix id below 561). After judge, `promote_derived` and pruning, `convert_from` keeps the revision in `counter_revision` when the FIRST returned candidate is one of them; the composer asks `CandidateEngine::counter_follows_digits(revision)` (see composer.md, Live counter after digits). `CID_COUNTER` is the part-of-speech id read off the dictionary entries of 日 分 年 回 枚 円 匹; the repo has no id.def. Sound-changed counters are not all in it: `3punn` is 分/プン in class 560, a general class (青/アオ is in it too), so `Npunn` stays ぷん in live (Space gives 分), as do `Npiki`, `Npai`, `Npenn`; `3biki` is hiragana even on Space, `3bonn` without a judge (with the judge Space lists 本 first, but 本/ボン is class 1285).
- Symbols-only, or text before the run ending in a symbol, kanji, digit or letter (`1。`), converts whole, so `「」` stays paired.
- `words()` keeps punctuation. 〜なそう variants append each mark's top element (`append_punct`, approximate).

## Typo tolerance (`src/kkc/typo.rs`)

Penalised alternatives in the lattice (azooKey TypoCorrection / Mozc KeyCorrector); the as-typed path stays.

- `Typo::new(rule::ALL)` unless `config.typo_correction` is off (env `SHIZUKU_TYPO=off`, read by `Config`).
- `Lattice::build` calls `typo::fixes` per start: one trie walk (LOUDS `find_child`), at most one edit.
- Edits: ジ↔ヂ / ズ↔ヅ (`Voicing`); ッ missing (`TsuIns`) / extra (`TsuDel`); ン missing before non-ア-row (`NIns`); ン + ア行 -> ナ行 (`NVowel`); ウ after オ段 / イ after エ段 (`Long`); doubled vowel (`VowelDup`); missing mid mora (`Omit`); repeated kana (`Dup`); ンン / ッッ (`Collapse`, 0). An insert is skipped if the next char is already it.
- `Elem::corrected`: dictionary word, `ruby` = typed (so `words()`, live Backspace, `ensure_reading_match` hold), `base` = value - `Typo::penalty` (`Kind::base` + 6 / dict length, +2 for 後置). `Elem.typo` marks it. Cheaper duplicate wins; as-typed always wins.
- `Typo::allows_len`: short words skip Omit / Dup / VowelDup.
- `MAX_PER_SENTENCE` per path, counted on each `Reg` (`typos`), so an over-limit path takes no slot.
- `result::process`: `TYPO_FULL_COUNT` corrected beside `full_count` (corrected 構内 must not push out 来ない). Same text: as-typed kept. Not used by `ensure_reading_match`, `variants::generate`, single-word or `append_tail` extras.
- `RustEngine::convert_from` splits them off `main` before head / variants / tail and appends them as judge slots: they never displace as-typed ones.
- Judge: `JUDGE_EXTRA` per corrected word; log-likelihood swings more than the penalty (else correct 禁煙 -> 近年).
- No judge: `demote_corrected` puts them last, except one above every as-typed value (がこう -> 学校); not with a 〜なそう form (`preferred`).
- Measure: `mise run typo-eval`. Penalties and judge cost are constants.

**Known limits**
- Dropped: ー insertion (らめん): no fixes, one more changed correct input. `Omit` can supply ー (`konpyutawo` -> コンピュータを).
