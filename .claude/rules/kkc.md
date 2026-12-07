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

`KkcCore::open`, `convert_all`, `--kkc-compare`, `--kkc-convert` and most tests match azooKey bit for bit: no extras, `Limits::PARITY`, no kana-symbol filter, `Typo::off()`, left id `None` (`Elem::bos()` unchanged), no `suru_noun_rcid`, no open tail. IME-only behaviour below runs only under `KkcCore::open_with_config` (via `shared_core`).

## Extra words

`lattice::ExtraWords` adds plain lattice nodes (`src=full`, judged).

- `resources/dev_kana_words.txt` (env `SHIZUKU_DEV_KANA_WORDS`): katakana terms, ruby = word, `Elem` -13.5, skipped where the dictionary has the word. `リファクタ` otherwise gives 李ふぁ区た.
- `resources/extra_words.tsv` (`reading<TAB>word`, hiragana; env `SHIZUKU_EXTRA_WORDS`): `げっしょ<TAB>月初`. 月末's ids (lcid = rcid 1285, mid 380), value -12.4 (月末 -12.42, 年初 -12.28), above all 〜ショ words (期初 -14.76): first without a judge; a judge can overrule. A reading maps to a list.
- Add only if the dictionary lacks it (`prefix_entries`) and it is a common business word.
- Typo correction never reaches them (`push_corrected` walks the dictionary trie). No file: no extras, silently.

## Kana never converts to a symbol

- `LookupCache::lookup` (`open_with_config`) drops entries with a kana ruby and a symbol-only word (`Entry::is_kana_symbol`: no alphanumeric, or an lcid 5 kaomoji not only kana and kanji): `kakko` -> カッコ. `has_reading` and symbol rubies (`->`, `！？`) are untouched.
- Space offers them: `CandidateEngine::symbols_for` (value order; trailing `。、？！」』` stripped as `body_before_punct` does, then re-appended) feeds `Composer::insert_symbol_word_candidates`, up to `SYMBOL_WORD_MAX` (30), after engine and emoji, before raw.
- Only when the reading is the whole composition (`korehakakko` offers no `()`).
- `symbols.rs` names and emoji keep slot 4, share `EMOJI_LIMIT` (5); a few words drop 1 to 3.

## Limits

- `Limits` (N-best / full cap): `Limits::PARITY` 9 / 5, `Limits::IME` 30 / 15.
- Readings of at most 3 chars (`Limits.short_reading`, converted katakana) cap at 5: more are compound splits (官時) pushing homophones out.
- `KkcCore` reuses one `lattice::Scratch` (`regs`): a multi-MB `Vec` per key grew RSS several MB per key (macOS malloc).
- 1000 dev rows (vs 9 / judged 9 / cap 5): judged top-1 582 -> 608; judge median ~9 -> ~16ms.

## Candidate list assembly

- `RustEngine::convert`: `TOP_N` (15) engine candidates + variants (judge-reranked), then a tail from `main[15..]` up to `MAX_SHOWN` (30): whole-reading, deduped, no ASCII-only (the composer adds loanwords).
- `kkc/variants.rs`: for なそう + (だ/です/な/に/だった), convert with ない and swap a verb+ない's ない for なそう. At most `NASOU_MAX` (2) outside `MAX_VARIANTS` (3), never all-hiragana.
- Guard: none if the ない conversion has a one-word adjective (儚い), so 吐かなそう never takes はかなそう.
- `promote_derived` lifts the first verb form (new or full: 見なそう) above the judge when the top is not one; several: judge order (no judge: ない order). Only full slots move, so `EngineRank` indices hold.
- `Composer::claim_slot`: an emoji or loanword takes its slot, removing a later engine copy (`EngineRank` lives on each candidate, so engine indices do not shift). Tail: engine order, unjudged; `last` matches, so `words` works.

## Clause swap (IME only)

`src/kkc/swap.rs`, called from `RustEngine::convert_entries`: a sentence whose one clause is wrong and whose right combination is not among the listed whole sentences got no list entry (the user retyped). Now the best candidate's clause is replaced by the same-range clause of another whole sentence.

- Pool: `Converted::pool` = every unique whole-sentence path the lattice returned (`result::process`'s `whole_sentence_unique`, before `full_count` cuts it; parity output is unchanged, `compare.rs` ignores the field). Not used on the digit path (`plain` is set: digits stripped, other start id).
- Base T: the judge's first Full slot after `promote_derived` (judge-first). Why not the engine's first: the judge top is right elsewhere more often, and a swap only helps when T is right in every other clause. Cost: a second judge call, [T + swaps] (the judge needs 2+ texts; the shared-prefix KV cache covers T). Not measured against engine-first. No judge result (loading, failure, unit-test `no_judge`): no swaps.
- Clauses of a path: `elem::is_clause(prev.rcid, node.lcid)` on `Cand.data` (same cut as `Lattice::reg_candidate_data`), range = kana offsets from `ruby_len`. For each other pool path O and each clause of O with the same range as a clause of T and different text: T with that clause replaced. Single swap only; T with one clause (any swap is a whole other sentence), corrected (typo) T or O: none.
- Value: `T.value + path_value(new) - path_value(T)`, `result::path_value` = element values + connection costs from the start id + clause mm costs, equal to the lattice's `Cand.value` (test `a_swapped_value_is_the_lattice_value_of_the_same_path`). Chosen over "T + difference of the two sources' values": the clause's neighbours change the connection costs.
- `SWAP_MAX` (8): the highest engine values, deduped against the head and tail (`swap::key`). Measured with swaps inside the list: 4 gains 8 of the 9 clauses, 8 and 24 give the same result.
- The swaps are scored by the judge as Full slots (`Entry.judge_total`) and returned apart from the old entries (`convert_parts`). `convert_from` prunes the old entries exactly as without swaps, then `place_swaps` appends the swaps that survive `prune_implausible` (same gaps, judged totals) at the very END of the list, after the reading in hiragana / katakana and the raw text, in judge order, up to `MAX_SHOWN` (swaps are dropped first). No old candidate moves: digit picks and Space counts are as before.
- Why the end: inserted after the judged head slots (before FirstClause and the tail) or among them, the later candidates (hiragana, katakana, tail words) move down and typist sentences got worse (6 worse, mostly +1 key, 580.1 from 2 to 10). Swaps at the head compete with the first candidate (dogfood match -> rank in 2 clauses). At the end: 0 worse.
- `last` holds each swap's elements, so `words` (surface and ruby join to the reading) and `committed_tail` work.

Measured (dev corpus, 922 sentences typed whole, judge on; old = main at fe924d3):
- Dogfood clauses (1675): match 1202 -> 1202, rank 272 -> 281, retype 177 -> 168, score 9747 -> 9482; 9 retype -> rank, none worse. everyday (304 clauses): identical.
- Typist dev: extra keys 3961 -> 3838 of 64909 minimal (-123, 6.10% -> 5.91%; paired CI of the score difference [-0.0035, -0.0007]); 9 sentences better, 0 worse, 913 same.
- Candidate list (300 readings + Space: 180 scenario words, 120 typed everyday sentences): mean 9.60 -> 9.79 (p95 31, max 33 both); 27 lists change, all by additions at the end (56 new entries, 0.19 per list); in no list does an old candidate change place.
- `SHIZUKU_SIM_TIMING` (200 typed sentences, 6721 keys): median 3.8 -> 3.8-3.9 ms, p95 10.8 -> 16.1; keys with the judge (3889): median 9.1 -> 9.9-10.0, p95 11.2 -> 16.8, max 17 -> 22.
- Without a judge the oracles do not change; with the judge `scenarios`, `characterization` and `learning_scenarios` output is identical to old (`kkc-compare` 100%).

**Known limits**
- One swap, same-range clauses only: a right sentence that needs two swaps, or a clause cut differently in every pool path, is still not listed. 168 of 1675 clauses stay retype.
- A swap sits at the end, so the typist reaches it by Space presses (rank 10 and later); the gain at the head position (V2: -194 keys) is mostly given up for 0 regressions.
- The extra judge call (T + swaps) adds ~0.8 ms median and ~5 ms p95 per judged key. One call is not possible: T is the judge's own first slot, so the swaps cannot be built before the first call (an engine-first T would allow one call but changes the base; not tried).

## Pruning implausible composites

`prune_implausible` drops composites (2+ words, a trailing `。、？！」』` run not counted: `words_before_punct`) far behind the best Full.

- Always kept: first `PRUNE_KEEP` (3); one-word (`kaku` keeps 32); `Additional`; the hiragana or katakana reading (`append_tail` drops its `Additional` twin; pruning it lost みず).
- Why not one gap: junk (賈詡にします) and rare real words (較正します) both sit 15 to 22 behind, at equal dictionary values (賈詡, 厚生 -12.1); the swapped word's reading length differs.
- `is_short_word`: at most `SHORT_RUBY` (2) kana of reading, with a letter, kanji, digit or katakana, not hiragana-only (not ます, 、; katakana so 確認しマス is strict).
- A swap only if the best Full lacks it at that offset (`short_words`): shared 本 (ほんをこうせいします) is no swap.
- Judged: `Judged.totals` from `judge::rerank` (engine + log-likelihood). Swap: drop beyond `PRUNE_JUDGE_GAP` (12); no swap: beyond `PRUNE_JUDGE_GAP_LONG` (35).
- Corrected totals carry `JUDGE_EXTRA`: gap minus 8, competing mostly among themselves (intended).
- Unjudged (tail, head FirstClause): kept only with no swap, within `PRUNE_VALUE_GAP` (15) of the best Full value.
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
- Not done: a 1-kanji 3-kana word as short (京は): average moved 0.1.
- A FirstClause candidate in the head drops the rest of the reading on commit. Rare on long readings (15 Full slots push it to the tail filter); possible on short ones (cap 5).

## Trailing punctuation

- Ending in `。、？！」』` after kana or ー: nodes starting in that run use `OPEN_N_BEST` (512) instead of `Limits.n_best` (`RustEngine::convert` -> `KkcCore::convert_all_open_tail` -> `Lattice::run(.., open_from)`).
- Why: at 30 (IME) or 9 paths per node the final mark's nodes kept mostly the same text split differently, dropping the right one; こうえんをきく: 184 whole-reading candidates; with 。: 4.
- Raised, not removed: each mark has several elements, so `！？！？` would double paths per char.
- Then `result::process` (`Limits.full`, clause mids). Scores are at least the capped ones; the no-judge top may differ from `convert_all`'s.

## Left context (`Rcid`)

- `convert_all_open_tail(reading, open_from, left)`, `left: Option<Rcid>` = `rcid` of the committed candidate's last `Elem`, kept in `ContextStore`.
- `Lattice::start_after` replaces only the start `rcid` (lcid, mid stay BOS): head words add `cc(left, lcid)`. 受付 + とう -> 等, not 塔.
- `RustEngine::convert` passes it to the main and ない (〜なそう) conversions; not when the context ends in ASCII digits.
- Only for a reading starting the composition. With a head to its left (English, `Literal`, live `pin`), `Composer::convert_mixed` calls `CandidateEngine::convert_after_head` (default `convert`; `RustEngine`: BOS): the committed word is not its neighbour.
- English head (alphabetic, no `pin`, hiragana next: `english_split` / acronym Mixed): `CandidateEngine::convert_after_english_head` (default `convert_after_head`) starts from `KkcCore::suru_noun_rcid()` (cached top 変更 under ヘンコウ; `None` = BOS): `mergesita` -> mergeした.
- `RustEngine::committed_tail(revision, index, committed)`: id only if the joined surfaces are a suffix of the commit.
- Guard: no id unless the commit ends in a word char (`Composer::commit_tail`, `context::ends_with_word`: kana, kanji, katakana, ー, 々). With an id after a mark, 27 to 71 of 1320 golden tops change, with regressions (岐阜 -> 義父).
- `CommitThenRestart` advances the context first (`Session::handle`, if context may be remembered).

`cargo test --release measure_left_id -- --ignored --nocapture` (golden, IME limits, no judge; reference is one-shot top-1, so self-consistency, not accuracy; boundaries after non-word text skipped):
- Every boundary after a word char: 687 -> 811 of 871 (127 gained, 3 lost).
- Clause boundaries only: 349 -> 354 of 384 (8 gained, 3 lost).

## Digits before the reading

- ASCII digits ending the context line (`context::trailing_digits`; not after a space) + kana reading: `RustEngine::convert` converts both, keeps candidates starting with the typed digits (not 十一), strips them: `11` + がつは -> 月は. None left: plain conversion. Judge unchanged.
- The digits are kept in one of two forms (`strip_digit_prefix`): a digit-only word (`11` + 月) whose value is subtracted, or the head of one dictionary word that starts with the typed digits in word and ruby (`3つ` / `3ツ`, `3つの`, `3つ目`), only in whole-reading candidates (`Source::Full`; partial first-clause candidates and dictionary extras such as `0ジ` are dropped). The latter is replaced by the same word without the digits (つ / ツ, ruby_count adjusted, ids and base unchanged) and keeps its dictionary value. The digit-word candidates keep their order (the subtracted value differs per candidate, and sorting by it turns 1番 into 1版); a word-with-digits candidate is merged in by value after the subtraction. Before this, such a word was dropped and `3tu<space>` gave ツ, 津 before つ. Only 1-9 have such words in the dictionary (`10つ` does not exist).
- On the digit path the hiragana and katakana of the reading are always in the list: the candidates that start with the digits can use up `MAX_SHOWN` before the plain conversion's reading forms are added, so when such a candidate exists they are appended (through `append_tail`, so the cap and duplicate checks are its own) right after the head, before the other tails. Lists without one are unchanged.
- Limits: whole-reading candidates that continue with another word (`1つ` + 部) also come first, so `1tubu<space>` is 粒 つ部 つ無 つ不 つぶ …; the plain つぶ moves from 2nd to 5th. Without the judge the digit-start candidates keep their raw value (3つ: -9.8) while the others are compared after the subtraction (3ツ: -20.2), so they fill the head with odd compounds (`1tuari`: all nine first are つ-compounds, `1tusyoukai`: つ賞会 つ照会 in 2nd-9th); the judge's pruning removes most. `Ntuitati` ついたち moves 1-2 places down. With the judge `1tume` .. `5tume` give つ目 where main gave つめ (the dictionary word `Nつ目`). With the judge, pruning of the plain candidates is stronger where a digit-start candidate exists, because its unshifted value raises the best total (`3tude`: ツで and 津で are gone; `1tunoriyuu`: ツの理由 gone). Measured against main: entries main had that the branch lacks, judge on 189 keys / 762 entries, judge off 136 keys / 725, mostly junk compounds and a partial つ.
- `counter_texts` records, before `strip_digit_prefix` removes the digit word, the shown text of every whole-reading candidate that is [digit-only word, one `CID_COUNTER` word (+ trailing punctuation)], or the same with noun particles after the counter (3 + 度 + に) or inside it (3 + 時に: one word, lcid `CID_COUNTER`, rcid a particle; `elem::is_noun_particle`: 147-156, 261-263, 368, read off the dictionary, no id.def). The forms with a particle are dropped when a whole-reading candidate is [digit word, one particle or auxiliary word] (3 + かも; `elem::is_particle_or_auxiliary`: a postfix id below 561). After judge, `promote_derived` and pruning, `convert_from` keeps the revision in `counter_revision` when the FIRST returned candidate is one of them; the composer asks `CandidateEngine::counter_follows_digits(revision)` (see composer.md, Live counter after digits). `CID_COUNTER` (1300) is the part-of-speech id read off the dictionary entries of 日 分 年 回 枚 円 匹; the repo has no id.def. Sound-changed counters are not all in it: `3punn` is 分/プン in class 560, a general class (青/アオ is in it too), so `Npunn` stays ぷん in live (Space gives 分), as do `Npiki`, `Npai`, `Npenn`; `3biki` is hiragana even on Space, `3bonn` without a judge (with the judge Space lists 本 first, but 本/ボン is class 1285).
- Symbols-only, or text before the run ending in a symbol, kanji, digit or letter (`1。`), converts whole, so `「」` stays paired.
- `words()` keeps punctuation. 〜なそう variants append each mark's top element (`append_punct`, approximate).

## Typo tolerance (`src/kkc/typo.rs`)

Penalised alternatives in the lattice (azooKey TypoCorrection / Mozc KeyCorrector); the as-typed path stays.

- `Typo::new(rule::ALL)` unless `config.typo_correction` is off (env `SHIZUKU_TYPO=off`, read by `Config`).
- `Lattice::build` calls `typo::fixes` per start: one trie walk (LOUDS `find_child`), at most one edit.
- Edits: ジ↔ヂ / ズ↔ヅ (`Voicing`); ッ missing (`TsuIns`) / extra (`TsuDel`); ン missing before non-ア-row (`NIns`); ン + ア行 -> ナ行 (`NVowel`); ウ after オ段 / イ after エ段 (`Long`); doubled vowel (`VowelDup`); missing mid mora (`Omit`); repeated kana (`Dup`); ンン / ッッ (`Collapse`, 0). An insert is skipped if the next char is already it.
- `Elem::corrected`: dictionary word, `ruby` = typed (so `words()`, live Backspace, `ensure_reading_match` hold), `base` = value - `Typo::penalty` (`Kind::base` + 6 / dict length, +2 for 後置). `Elem.typo` marks it. Cheaper duplicate wins; as-typed always wins.
- `Typo::allows_len`: short words skip Omit / Dup / VowelDup.
- `MAX_PER_SENTENCE` (2) per path, counted on each `Reg` (`typos`), so an over-limit path takes no slot.
- `result::process`: `TYPO_FULL_COUNT` (5) corrected beside `full_count` (corrected 構内 must not push out 来ない). Same text: as-typed kept. Not used by `ensure_reading_match`, `variants::generate`, single-word or `append_tail` extras.
- `RustEngine::convert_from` splits them off `main` before head / variants / tail and appends them as judge slots: they never displace as-typed ones.
- Judge: `JUDGE_EXTRA` (8.0) per corrected word; log-likelihood swings more than the penalty (else correct 禁煙 -> 近年).
- No judge: `demote_corrected` puts them last, except one above every as-typed value (がこう -> 学校); not with a 〜なそう form (`preferred`).
- Measure: `mise run typo-eval`. Penalties and judge cost are constants.

**Known limits**
- Dropped: ー insertion (らめん): no fixes, one more changed correct input. `Omit` can supply ー (`konpyutawo` -> コンピュータを).
