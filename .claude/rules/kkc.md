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

`src/kkc/swap.rs`, built when the candidate list opens (Space), not per key: a sentence whose one clause is wrong and whose right combination is not among the listed whole sentences got no list entry (the user retyped). The best candidate's clause is replaced by the same-range clause of another whole sentence.

- Live typing does nothing extra. `convert_from` only keeps `RustEngine.swap` (`swap::Base`: the first returned candidate, the lattice's whole-sentence paths `Converted::pool` (moved, not copied; parity output unchanged, `compare.rs` ignores the field), the start id). The digit path keeps none.
- `CandidateEngine::swapped_candidates(revision, shown)`, called by `Composer::begin_conversion` (only for a list from the reading itself: Composing / Reverted, not a kept list), builds, judges and returns `(index, text)`. It appends each swap's elements to `last`, so the index continues after `convert`'s candidates and `words` / `committed_tail` work for a picked swap (`Source::Engine(EngineRank(index))`). Called again for the same revision, it returns the same candidates. It returns nothing unless `shown` contains the first candidate verbatim (head + engine text, arrow replacement, ...), the revision is the last one, and the judge answers.
- Base T: the first candidate `convert` returned (judge-first: judged and promoted). Clauses: `elem::is_clause(prev.rcid, node.lcid)` on `Cand.data`, range in kana from `ruby_len`. For each other pool path and each of its clauses with the same range and different text as a clause of T: T with it replaced. One swap only.
- General conditions: a clause counts only if it holds kana or kanji (a symbol / punctuation / ASCII / digit clause is neither counted for "at least two clauses" nor swapped nor a replacement: `kyou@` adds nothing); duplicates by `swap::key` = NFKC (３回 = 3回, so 今日は３回呼ぶ is not new); no typo-corrected path; `SWAP_MAX` (4) best engine values go to the judge.
- Value: `T.value + path_value(new) - path_value(T)` (`result::path_value`: element values + connection costs from the start id + clause mm costs = the lattice's `Cand.value`, test `a_swapped_value_is_the_lattice_value_of_the_same_path`).
- Judge: T and the swaps in one call, only to order the swaps (highest total first). No judge: no swaps. Cost: one call on Space (26 of 30 sentences; median 1.5 ms, max 7.2), none while typing. No threshold on the total: a gap of 12 against T left 4 better typist sentences of 10 and still let 5 unnatural entries of 6 through (see Measured).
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
- Most swaps are not natural sentences (about four in five). Neither the engine value nor the judge total separates them from a real alternative, so they are bounded only by `SWAP_MAX` and by sitting after everything else. They skip `prune_implausible` and `MAX_SHOWN`: a list can be 4 entries longer than before.
- One swap, same-range clauses only; 166 of 1675 clauses stay retype.
- A swap sits at the end of the list: reached by Space presses (rank 10 and later) or the arrows.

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

## Left context (`Tail`)

`src/kkc/tail.rs`. What the next conversion gets from the last commit: `Tail { rcid, clause }`, kept in `ContextStore` (context.md). `rcid` is the `rcid` of the committed candidate's last `Elem`; `clause` is the last clause of the commit: surface (no U+1F) and katakana reading, the elements after the last `elem::is_clause` boundary of the candidate's `data` (`tail::from_committed`). `Debug` prints lengths only; never log or trace it.

- Rcid only (`Tail::after`): `rcid` in `convert_all_open_tail(reading, open_from, left)` -> `Lattice::start_after` replaces only the start `rcid` (lcid, mid stay BOS): head words add `cc(left, lcid)`. 受付 + とう -> 等, not 塔. Used for the 〜なそう conversion, the plain conversion below and the fallback; `suru_noun_rcid` (English head) is rcid only.
- No clause (`rcid` only) when the clause has a typo-corrected word (its ruby is the typed reading), has a non-kana ruby (`3` + 回), or is longer than `CARRY_MAX_READING` (12 kana; a one-word candidate over a long reading would grow every next lattice; about 98% of the dev bunsetsu fit, counted by vowels).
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
- A clause over 12 kana is not carried (rcid only).

`cargo test --release measure_left_id -- --ignored --nocapture` (golden, IME limits, no judge; reference is one-shot top-1, so self-consistency, not accuracy; boundaries after non-word text skipped; rcid only):
- Every boundary after a word char: 687 -> 811 of 871 (127 gained, 3 lost).
- Clause boundaries only: 349 -> 354 of 384 (8 gained, 3 lost).

## Digits before the reading

- ASCII digits ending the context line (`context::trailing_digits`; not after a space) + kana reading: `RustEngine::convert` converts both, keeps candidates starting with the typed digits (not 十一), strips them: `11` + がつは -> 月は. None left: plain conversion. Judge unchanged.
- The digits are kept in one of two forms (`strip_digit_prefix`, built on `tail::strip_prefix`, which the carried clause shares): a digit-only word (`11` + 月) whose value is subtracted, or the head of one dictionary word that starts with the typed digits in word and ruby (`3つ` / `3ツ`, `3つの`, `3つ目`), only in whole-reading candidates (`Source::Full`; partial first-clause candidates and dictionary extras such as `0ジ` are dropped). The latter is replaced by the same word without the digits (つ / ツ, ruby_count adjusted, ids and base unchanged) and keeps its dictionary value. The digit-word candidates keep their order (the subtracted value differs per candidate, and sorting by it turns 1番 into 1版); a word-with-digits candidate is merged in by value after the subtraction. Before this, such a word was dropped and `3tu<space>` gave ツ, 津 before つ. Only 1-9 have such words in the dictionary (`10つ` does not exist).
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
