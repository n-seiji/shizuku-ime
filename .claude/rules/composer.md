---
paths:
  - "src/composer.rs"
  - "src/composer/**"
  - "src/english_split.rs"
  - "src/english_split/**"
  - "src/session.rs"
  - "src/session/**"
  - "src/symbols.rs"
  - "src/emoji.rs"
  - "resources/dev_words.txt"
---

# Composer and English split

`src/composer.rs` owns the phases (Composing / Converting / Dangling / ...), the candidate list and the pending romaji. `preedit()` is the underline, `commit_preview()` what Enter commits. No engine result: hiragana + katakana candidates. The Space candidate list (`begin_conversion`, `advance`, `select_candidate`, and the slots for English words, emoji, symbols and raw) is in `src/composer/candidates.rs`.

During conversion, panel clicks and highlights apply only to candidates in the current `Stage::Selecting` list. Esc keeps the list for reconversion. A later panel event cannot restart conversion or commit the reading.

## Live suggestions

During live editing, show one suggestion only when Down is pressed. Prefer a recent continuation from this app, then an alternative spelling (English or kana, or another kanji with the same okurigana), then a confident continuation from the local model. Down or a matching click commits the suggestion. Enter commits the underline. Space keeps its usual conversion or spacing behavior. The next edit, cancellation or mode change clears the old suggestion.

## English prefixes

After an ASCII word with a letter and a trailing space, or at the start of a line in an English-heavy app, show a dictionary prefix as typed (`git me`, `npm i`). Enter commits that spelling without teaching it as a standalone word. As soon as the prefix no longer matches, the original kana reading is still available. With no such context, `gi` stays ぎ. A pending letter following a letters-only developer word keeps the head readable (`gitw` then `gitを`).

## Pending `n`

- A pending `n` in Kana editing shows as ん (`pending_kana`); the reading, live conversion and Enter include it.
- The next key still replaces it (`mina` -> みな); Backspace reconverts without it.
- Not when Enter's flush would make the text English; `Controller::commit_preview` (WYSIWYG oracle) covers that.

## Punctuation after an English head

- In Mixed (`english_split`), `. , ! ? [ ]` become 。、！？「」.
- Ending in one, the next text key commits as Enter would, then starts fresh (`closed_by_punct_after_english_head`, Space and live).
- English-only (`Tokyo.`) or ending in an ASCII consonant kana (`artifactwok.`): ASCII punctuation.

## Lowercase head + particle

`english_split::split` (`artifactwo` -> artifactを).

- A `dev_words.txt` head of any length splits, even if its kana is a headword (`gitwo`), when the rest starts with one of `TAILS`.
- Guard `crosses_headword`: no prefix of the whole kana longer than the head's may be a headword (`has_reading`), so `jointo` stays Japanese. Prefixes of headwords are not checked: `todonotumar` shows todoの… until the headword is complete.
- A learned or 4+ letter dictionary head also needs a non-Japanese reading, plus the guard (`meritto` -> メリット).
- Measured on 4-8 letter words of /usr/share/dict/words + と/を/が/に/は/で/の: 28 of 524,629 inputs change.

**Known limits**
- A few of those 28 give odd kana (`pinewo`, `arenani` -> あれ何).

## Dev-word head + noun

A dev-word head also splits before a dictionary noun (`devkankyou` -> dev環境, `stgkankyoude` -> stg環境で).

- The rest must start with a headword of `NOUN_MIN_KANA` (3)+ kana (`has_reading`), then nothing, a `TAILS` particle or another 2+ kana headword (`starts_with_noun`; かんきょ + う is not a noun).
- The head must end where a whole-reading kana unit ends (`unit_ends`): `domineito` is not dom + いねいと, while `apikankyou` splits after a|pi.
- Dev words only: the list promises a non-everyday reading. `crosses_headword` applies (`mainichikankyou` -> 毎日環境). A 4+ letter dictionary head, a learned word or a non-word spelling still needs a particle (`wildfire`); `build` is a dev word, so `buildkankyou` -> build環境.
- The noun's keys must not be an English word: `gitmain` stays English.
- Bounded so lookups per key do not grow: memoized, noun of at most `NOUN_MAX_KANA` (10) kana, at most `MAX_NOUNS` (2) in a row.
- Digits after the first letter only on this path: `k8sni` -> k8sに.

## `-` after a lowercase head

- `-` is never in a lowercase split (`english_split::is_typed_word`): `devsa-ba-`, `pre-commit` are unchanged by it.
- After an English head + kana (the Mixed phase made by the split or the acronym fold, last segment kana without ASCII kana), `-` is a long vowel and the reading reconverts (`Composer::hyphen_continues_kana` -> `punct_continues_kana`): `gitwo-` -> gitをー; `tokenga-do` -> tokenがーど (Space: tokenガード).

## Digit dev words

- Letters after a digit dev word stay English (`Composer::is_english_charset`): `es6g` commits as typed, like `gitg`.
- A particle or noun split takes over: `ec2de` -> ec2で.
- `split_at` judges a trailing `n` as ん, as Enter does: `devtesuton` is not dev + てすと + n.

## Katakana word after a non-kana head

- A head with l q v x that does not convert to kana (`null`), or whose rest has no particle, splits before a 3+ kana reading containing a small kana, if the remainder is natural kana (`starts_with_katakana_word`): `nulltyekkuga` -> nullチェックが.
- Guard: not when the typed rest is an English word or its start (`ceilingfan`).
- A trailing `n` is ん while typing and on Enter. `-` is not part of this split.

## Underline equals commit

- A pending consonant other than `n` after a split (`artifactwok`): Enter appends it as typed (`Settle::Mixed` keeps `pending`; `fix_english_split` appends it to each candidate).
- Underline and Enter share one split (`Composer::shown_split`: pending romaji or leftover consonant as pending, not a lone `n`; else the finished one): `<live>gitwok<space><esc>` stays gitをk.
- `Composer::english_split` memoizes per finished / not finished, keyed by typed text (`split_memo`), since one key asks several times. Dropped on commit, the only time the English memory changes.
- A whole English word typed as English shows unsplit (`gitignore`), as `settle` does.
- Live keeps no split that cuts it either (`shows_whole_word`, shared by `preedit` and `sync_live_split`; `refresh` judges a whole word before building a live split): `<live>maintain<enter>` is maintain, not main + たいん.

## Stray consonant after Japanese text

`hogehogehoeks` -> ほげほげほえks: one typo no longer turns a long Japanese composition into raw English.

- A consonant that cannot become kana (`Segment::has_ascii_kana`) signals English only through `Composer::stray_consonant_is_english`. `is_typing_english` (underline) and `settle` (Enter and the other flushes) share it, so underline and Enter agree.
- Clean units are counted from the start (`Composer::clean_japanese_units` -> `english_split::clean_run`): one `Segment::Kana` each (`kyo`, ん; a sokuon っ is its own unit, so `katta` is 3).
- A `-` that became ー is a unit: `ra-mennwotabetaiks` -> らーめんをたべたいks.
- The count stops at the first ASCII kana, a non-letter segment (digit, symbol), or a foreign small kana (ぁぃぅぇぉゎ; ゃゅょ not after an i-row kana: `ceilingfan` = せいぃん).
- With `english_split::JAPANESE_RUN_MIN` (4)+ clean units the typo stays kana, consonants where typed. Live and Space convert the reading; punctuation follows the Japanese rule (`hogehogehoeks.` -> ほげほげほえks。).
- Fewer than 4 units: English as before (`merges`; `hogeksdesu` -> hogeksです).
- A known form stays English at any length (`english_split::is_known_form`): a known word, + `s es d ed ing er ers ly`, ies / ied from y, ing / ed / er after a dropped e or a doubled consonant, or a compound of two known words of 4+ letters (`maintainers`, `datasource`).
- `is_known_form` is false above `english_split::KNOWN_FORM_MAX_LEN` (51 = two 24-letter words + a 3-letter ending; a test fails if the data outgrows it), and `is_known_form_with_tail` checks the head before converting the rest, so the per-key cost does not grow with the typed length.
- A known form + the start of a `TAILS` or `NOUN_FOLLOWERS` word stays English while typed (`is_known_form_with_tail`: `commandg`, `commandnado`); `commandkara` splits as before.
- A prefix of a dictionary or dev word stays English (`is_english_prefix`, `is_dev_word_prefix`: `appointm`). A learned word has no prefix check.
- `english_split::split`, unknown-head branch (a consonant-ending head that is no known word): same count and `is_known_form`. `kyouhaiitenkidesuneksdesu` stays kana.
- Backspace that empties the pending romaji puts the last failed consonant back into it (`Composer::thaw_failed_consonant`, Kana / English typing without a `Literal` segment): `hogehogehoeks<bs>a` -> ほげほげほえか.
- `fold_acronym` still refuses a composition holding an ASCII kana: an acronym typed after the typo stays typed letters (`hogehogehoeksURL` -> ほげほげほえksURL).
- A digit or symbol after 4+ units does not make a later stray consonant English on any flush (`hogehoge(x)` -> ほげほげ（x）). With fewer than 4 units, the Space, digit and symbol flushes treat leftover ASCII kana as English (`min(x` + `)`, `a11y<space>`), but only when the typing is letters only (`is_english_charset`) or the leftover ASCII kana ends the composition (`Composer::ends_with_ascii_kana`).
- A unit written in letters inside a number (`kyouha5kmhasitta`, `7kgdatta`): Enter keeps it Japanese (`今日は5km走った`) because the typing has a digit. Space, digit and symbol flushes do too while kana follows the leftover letters, so `.` gives `今日は5km走った。`.
- A unit after digits when the letters are the start of a composition (digit-first typing: Session commits the digits, the composition holds only the letters). "Digits precede" is `CandidateEngine::digits_precede` (the line of the committed context ends in ASCII digits, `context::trailing_digits`), or a digit segment inside the composition right before the letters. Two parts, both in `Composer`:
  - Unit table (`romaji_converter::UNITS`: km cm mm kg mg ml dl kl px pt ms ns kb mb gb tb hz kcal cc dpi fps rpm bpm ppm). When the letters typed right after the digits are exactly a unit, `end_unit_after_digits` rewrites them as one ASCII `Segment::Kana` per letter and clears the pending romaji, so the next letter starts new romaji: `10cmaru` -> 10cmある (not c + ま + る), `kyouha3kgaru` -> 今日は3kgある, `haba10pxni` -> 幅10pxに, `10mmaru` -> 10mmある, `30mshodo` -> 30msほど. Backspace takes one letter at a time (`cm` -> `c`). `cuts_unit` stops the English split from cutting inside a finished unit (`10rpmoru` is not rp + もる). A longer unit stays typeable because nothing follows the unit (`kb` then `ps` is `kbps`, English).
  - Table rule: 2+ letters, and the first two letters are not the start of a romaji table key, so no reading can begin with them (`3mai` 3枚, `3gatu` 3月, `10kai` 10回, `3mann` stay). Doubled consonants (mm, cc, ppm) are fine because a sokuon never begins a reading after a digit. `kw` is out (kwa). A unit test (`romaji_converter` tests) checks every entry. Single-letter units (m g l) are not in the table.
  - `Composer::unit_then_kana` (used by `stray_consonant_is_english`): when the composition starts with a finished unit (ASCII kana spelling a table unit) followed only by clean kana (`english_split::clean_run` covers all of it: no leftover ASCII, no loanword fragment such as ぃ ぇ), the unit letters are not the signal of English, whatever the clean unit count: `10cmkitta` -> 10cm切った. Only table units trigger it; any other leading consonant (`5gkaisenn`, `3dmoderu`, `3stage`, `3dmodel`) is unchanged. A letter after the unit that failed to become kana (`3kbyte`: y) keeps the English result on underline and Enter. A pending romaji consonant waits like after an acronym (`10cmkit` -> 10cmきt, `PChat` -> PCはt), so the underline does not flip back to typed letters on every consonant of `10cmkitta` (cmき -> cmきt -> cmきっt -> cm切った; before: cmき -> cmkit -> cmkitt -> cm切った). The cost: English that reads as kana plus one consonant after a unit (`5msec` -> 5msえc, `3mbit` -> 3mbいt). So does a loanword fragment after the unit (`5mbfile`, `1pxline`, `100pxwide` stay raw). Known English forms still win. Underline and Enter share the test.
- Limits: a unit at the very end stays English on a punctuation or Space flush (`<live>kyouha5km.` -> `kyouha5km.`, same shape as `a11y`; making it Japanese would turn the `.` of `10kg.` in English text into 。). Uppercase units (`GB`) are a Literal that stays English with ASCII punctuation (`2GB.`). Single-letter units (`10m`, `5g`, `2l`) are not in the table: `3maru` reads ま + る and `5gkaisenn` stays raw, like every non-table letter after digits. An English word that starts with a table unit and then reads as clean kana changes after a digit (`3cmake` -> 3cmあけ); of the 13 lexicon entries that start with a unit (loanwords.tsv + dev_words.txt) 3 change after `10`: `klondike` -> 10klおんぢけ, `mbabane` -> 10mbあばね, `tbilisi` -> 10tbいぃし. Same word without digits is unchanged. A second unit in one composition is not covered: `unit_then_kana` wants the unit at the start, and the clean unit count stops at the digit (`10cmto20cmaru` -> 10cmと20cmaru, as before).
- Worse than main, same shape as `kyouha5kmhasitta`: English that converts cleanly to kana, then a digit, then letters that leave a consonant, then kana, follows the underline on a flush instead of going raw (`<live>win10pro.` -> Win10p路。, `win10pro<space>` -> Win10p路, `a11yha.` -> あ11yは。, `<live>sore3rddesu.` -> それ3rっです。). That is what Enter gives; the two cannot be told apart. About 1.9% of random English + digits + English strings; of 24 product names only `win10pro`.
- Compositions with a head (acronym fold, English split, digit dev word) are not covered: `clean_japanese_units` stops at the first segment that is not kana. Not decided, unchanged from main:
  - One pending consonant stays as typed after the head (`URLmohogehogek` -> URLもほげほげk).
  - A second one gives the typed keys, because the fold is given up or the composition is English (`URLmohogehogeks`, `devkankyouhogeks`).
  - The `-` path keeps kana (`APIsa-ba-hogeks` -> APIさーばーほげks, `gitwo-hogehogeks`).
  - A digit after the head's kana makes the rest kana typing, so the rule applies there as in a kana-only composition (`APIwo3hogehogeks` -> APIを3ほげほげks).

**Known limits**
- A typo within the first 3 units is still raw (`sorehaks`).
- A text whose first 4 units hold a loanword small kana is still raw (`kyouhafairuwohirakuks`: ふぁ ends the count at 3).
- An unlisted English word with 4+ clean units becomes kana (`incorrect` -> いんこっれct). Add it to `dev_words.txt`; F10 still commits the typed text.
- Measured on every 8th 6-12 letter word of /usr/share/dict/words (20,183): 567 turn to kana (`apparently`, `succinct`), 3 go the other way (`householder`).
- A typo string already in the English memory stays known, so it stays English.
- Japanese whose romaji is a known form is still raw with a typo (`jirasitest`).
- The Backspace rule does not cover letters still pending after the Backspace (`opensearchw<bs>a` -> おぺんせあrcは).
- It does not cover a key that followed ん either (`appointment<bs>a` -> あっぽいんtめんあ), nor a Backspace out of a Space conversion (`hogehogehoeks<space><bs>a`).
- The second stray consonant after a head gives the typed keys, not kana (see above).

## Uppercase acronym + particle

`english_split::split_acronym`: 2+ uppercase letters then lowercase keys (`URLmo`; also after a lowercase split, `githubwoAPIdetataku`).

- The run must start with one of `english_split::TAILS` and convert to kana; a trailing romaji stays typed, a lone `n` is ん.
- Guard: no split when the run, or run minus one `s`, is English by `Composer::is_english_word_raw` (`PCmode`), or the lowercased whole is. Only once complete: `PCmod` shows `PCもd`.
- Exceptions: an `s` stem that is a particle splits (`PCdemos` -> PCでもs); a run that is wholly a particle (`english_split::PARTICLES`, not ので) splits (`PCdemo` -> PCでも).
- Guard: no acronym after an English letter (`Tokyo` + `URL`) or kana ending in an ASCII letter or digit (`macOSde`).
- Left alone: `Xwo`, runs neither particle nor noun (`URLs`). A word that starts with an uppercase letter is the next section; `IPhonewo` (an uppercase letter after an English letter) is not split.

**Known limits**
- A digit committed before the composition is not seen: `1OSde` -> 1OSで.

## Capitalised word + particle

`Rustde` -> Rustで, `Slackwo` -> Slackを, `GitHubnipururikuesuto` -> GitHubにプルリクエスト (`Composer::acronym_run`: a head that starts with an uppercase letter and is ASCII letters; typed casing is kept).

- A capital first letter means English is being typed, so the head must be a known word. `Composer::split_acronym_run` lowercases the run and calls `english_split::split_by` with `known_head_only`: only the dev-word / learned / 4+ letter dictionary head branch, not the unknown consonant-ending head or the relaxed (l q v x) branch. The split must reach past the last uppercase letter.
- No split when the lowercased run is itself an English word (`is_english_word_raw`: `Customer`, `History`, `Nowhere`, `Tomorrow` stay typed). `Insignia`, `Smother`, `Whatnot` stay typed because no known head cuts them.
- A pending final `n` is judged finished, as the lowercase path does: `Rustden` -> Rustでん.
- Rides the acronym fold (`fold_acronym`): head `Literal`, tail kana segments, Mixed typing, so underline, Enter, Space, live, punctuation and kana before it (`kyouhaRustwokaku` -> きょうはRustをかく, live 今日はRustを書く) behave as for `URLmo`. An all-caps head is tried first and keeps the acronym rule. `has_folded_acronym` also accepts such a `Literal` of 2+ letters.
- When the head ends in exactly one uppercase letter after a lowercase one, that letter starts a new word, so no split right after it (`PowerShell`, `UserShell`, `PowerShe` stay typed). Two or more trailing capitals still split (`MySQLwo`, `MacOSde`, `NestJSde`, `OpenAIno`).
- Guards as for acronyms: not after an English letter or kana ending in an ASCII letter (`macOSde`). `TokyoURLmo` is unchanged because the second pass tries `TokyoURL` as one head and `tokyourl` is not a known word; `OpenAPIde` splits through that same pass. Kana before it splits however short: `moRustde` -> もRustで.
- `IPhonewo`, `VSCodede` do not split: the leading uppercase run (`IP`, `VSC`) is taken as an acronym head first and `split_acronym` refuses it.
- A head that starts lowercase is out of scope: `iPhonewo` -> いPhoneを (the lowercase `i` is kana い, then `Phone` is a known word; not pinned in `scenarios.txt`).
- Backspace pops kana one at a time, like the lowercase split (`Rustde<bs>` -> Rust), not one key as for an acronym (`unfold_acronym` is skipped for it in `backspace`).

**Known limits**
- Rare unlisted compounds whose head is a known word split even when typed alone, as the lowercase path does (`Pipewood`, `Greenwood` -> Greenをおd, `Skidded`, `Evernote` -> Everのて); about 0.6% of 3,000 sampled dictionary words.
- `VitaminCde` does not split (the `C` starts a new word, see above).
- The head must be in the word lists: `TypeScript` splits, `IPhone`, `MacBook` do not unless their lowercase form is a known word.
- A head that is a dev word splits like the lowercase one even when it is also an English word: `Iamhere` -> Iamへれ (`iam` is a dev word, as `iamhere` -> iamへれ).
- Live keeps a 2-kana or shorter tail hiragana (`LIVE_MIN_KANA`, the acronym rule): `<live>Rustdewo` -> Rustでを where `rustdewo` gives rust出を.
- Live, after Backspace in a tail holding ー typed with `-` (`Rustdepa-sa-wokaku<bs><bs>`): the rest shows hiragana, and keys typed after it stay letters (`...<bs><bs>ku` -> Rustでぱーさーをku), as for `APIdepa-sa-wokaku<bs><bs>ku`; the lowercase split re-converts.
- A Japanese word with a capital first letter (`Inputto`, `Jointo`) stays typed English, as before.

## Acronym + noun

`PRsakusei` -> PR作成, `USBmemoriwo` -> USBメモリを.

- `split_acronym` reuses `starts_with_noun` and every guard above; one `has_reading` and one `is_english_keys` closure per call bound lookups.
- Guard `english_split::looks_english`: no split when the run (minus `d` / `ed` / `s` / `es` / `ing`) is a prefix of a table word (`URLconfig`). No exception: `USBmemori` stays raw (memorial).
- Guard: no split when the run splits as English word + particle by `split` (`URLsessionwo`: 4+ letter or dev word, then `TAILS`); `set` + `tei` and `sakuseiwo` are not affected.
- Shows once the reading is a qualifying headword (`CIkank` stays typed). The engine's typo correction may convert a near-headword first (`CIkankyo` -> CI環境).

**Known limits**
- False positives: an English word missing from the table whose CV spelling is a 3+ kana headword (`URLdecode` -> URLで子で). The dictionary cannot tell.

## Acronyms with digits

- `english_split::is_acronym`: uppercase letter, then uppercase and digits, 2+ chars (`G7no` -> G7の).
- Digits are `Literal` segments in `push_literal`, so fold / unfold / Backspace / `keep` and all rules are unchanged.
- Not acronyms: `4K`, `IPv6`; the next two sections give them a head of their own.
- `iOS17ni` -> いOS17に, like `iOSde` -> いOSで (`OS17` is the acronym after the kana い).
- Kana ending in a digit stops it (`kyou7G7no`). 2-kana nouns do not split (`S2sen`).

## Word with digits + particle

`Vue3wotukau` -> Vue3を使う, `IPv6nitaiousuru` -> IPv6に対応する, `Windows11ga`, `Python3desu`, `OAuth2wo`, `Base64de`, `K8sde`, `kyouhaVue3wo`, `APItoVue3wo`.

- `Composer::acronym_run` has a third head shape next to the uppercase run and the letters-only word: a chain of `Literal` letters and digits that starts with an uppercase letter and ends at the last digit (`english_split::is_versioned_word`). The lowercase keys inside it (`ue` of Vue3) are part of the head, not the tail.
- It rides the acronym rule, not the capitalised-word one: `split_acronym` (the tail starts with a `TAILS` particle or a noun, whole-word and tail English guards, `PARTICLES` exceptions), and Backspace unfolds one key at a time like `G7no` (`AcronymRun::splits_as_acronym`). The digit ends the head, so no known head is searched for.
- Guard `Composer::knows_versioned_head`: the letters before the digits must be a known word, as for `Rust` (a capital first letter means English is being typed): a dev word, a 4+ letter dictionary word or a learned word, or the whole spelling a dev word (`ipv6`), also with a plural or ending (`Windows`, `is_known_form`) and 3 letter words (`Web`, `Win`, `VERSIONED_WORD_MIN_LEN`). `Foo2wo`, `Xyzzy3ni` and `Tokyo2020no` (tokyo is not in the word lists, as `Tokyode`) stay typed.
- `Composer::head_extension`: lowercase keys right after the digits that make the whole a dev word belong to the head (`K8s` + `ni`: `k8s` is a dev word). `Log4j` is not one, so `Log4jni` stays typed.
- A head that is not an all-caps acronym (versioned word, unit, one capital) keeps a pending consonant like an acronym does, so the underline does not flip between typed letters and kana on every consonant (`Vue3wot` -> Vue3をt, `Vue3wotu` -> Vue3をつ; `PChat` -> PCはt). The cost is the same as for acronyms: English that starts like a particle splits and keeps its leftover (`3Dhat` -> 3Dはt, `98Gtony` -> 98Gとny, `Vue3demo` -> Vue3でも, `4Chan` -> 4Cはん).
- Unchanged guards: no head after an English letter or kana ending in an ASCII letter (`macOS15de` -> まcOS15de stays: the `c`), no split when the rest is an English word (`Vue3note`, `Mac2024model`) or does not read as kana (`Phase2starts`, `IPv6only`), `Windows11Pro`, `Python3.12`, `Web3.0` and `Area51` have no particle.
- Measured on every input of 16 words x 8 tails ({wo ni de ga no desu wotukau nitaiousuru}) x {alone, after `kyouha`, after `APIto`} x 3 endings x live/not x judge on/off (288 per word): Vue3 IPv6 IPv4 Python3 Web3 Win11 Windows11 Node20 Java21 Rails7 Next14 K8s OAuth2 Base64 0 -> 288 of 288 no longer raw, `macOS15` and `Log4j` 0 -> 0.

**Known limits**
- `macOS15`, `Log4j`: stay typed (the `c` guard; `log4j` is not a dev word).
- `iPhone15no` -> いPhone15の, as `iPhonewo` -> いPhoneを (the lowercase `i` is kana い).
- A tail that is wholly a `PARTICLES` word splits even when it is an English word, as `PCdemo` -> PCでも: `Vue3demo` -> Vue3でも, `Web3site` -> Web3して, `Node20made` -> Node20まで.
- An English identifier whose letters are a known word, then digits, then text that starts with a particle and reads as kana, splits: of 300 random `Capitalised dictionary word + 1-2 digits + dictionary word` strings 2 changed (`Curb94deluding` -> Curb94でぅぢんg; the English word list has no `deluding`). Random letters (`Xqzf3...`) never change: the head is unknown.

## Unit after digits + particle

`16GBno` -> 16GBの, `youryouha16Hzni` -> 容量は16Hzに, `16GBizyou` -> 16GB以上, `4Kwo` -> 4Kを, `5Gga` -> 5Gが, `3Dno`, `16Wdesu`.

- A head right after a number (`Composer::follows_digit(start)`: a digit kana segment before it in the composition, or committed digits, `digits_precede()`) can be one uppercase letter (K, W, G, D) or a letters-only word whose lowercase is in `romaji_converter::UNITS` (`english_split::is_unit_head`: GB, MB, Hz, Gb). It rides the acronym rule (`after_number` of `split_acronym`): a particle or a 3+ kana noun, as `2GBno`.
- One capital letter splits only before a particle (`4Kwo`, `16Wdesu`), not before a noun: `W` + `inga` is also `Winga` (`3Winga`, `3Gitto` stay typed). `16Wkitta` and `4Kizyou` stay typed for the same reason; `GB` / `Hz` take nouns (`16GBizyou`, `16Hzkitta`).
- A known capitalised word keeps its own rule after a number: `3Rustde` -> 3Rustで, `2024Slackwo`, `10GitHubni` (`split_acronym_run` asks `split_capitalised_word` first and reads the head as a unit only when it does not split). Checked on 14,432 inputs (41 capitalised words x 11 tails x 8 contexts incl. committed digits and digits after `kyouha` x Enter / Space x live / not): only `Chan` / `Chat` and the unit words (Hz Gb Mb) changed.
- `Composer::head_extension`: after one uppercase letter, lowercase keys that make the whole a table unit belong to the head (`H` + `zno` -> Hz + の, `G` + `bni` -> Gb + に). Longest unit wins; the search is bounded by the longest unit (`UNIT_MAX_LEN`).
- The digit kana before the head no longer stops it (`acronym_run` guard "kana ending in an ASCII letter or digit"), only for these unit heads (`AcronymRun::after_leftover`): `kyouha1OSde` (OS is not a unit), `kyou7G7no` (G7 is not) and `kyouha3Rustde` (the capitalised rule does not use the exemption) stay typed.
- Not after a number, a single capital stays the first letter of a word (`Kwo`, `kyouhaKwo` unchanged).
- Measured (10 units x 3 numbers x 8 tails {aru no kitta hodo izyou tariru ni desu} x {digit first, after `youryouha`} x 3 endings x live/not x judge on/off = 576 per unit): GB MB KB TB 216 -> 432 no longer raw (`no ni desu kitta izyou tariru`), Hz 0 -> 432, W V A K L 0 -> 216 (`no ni desu`), `4K 5G 3D 2D 8K` 0 -> 36 of 96.

**Known limits**
- `aru`, `hodo` stay typed: they are neither a `TAILS` particle nor a 3+ kana noun, as `2GBaru` and `HTTP2aru` (`16GBaru`, `16Hzhodo`). Lowercase units take any kana (`10gbaru`) through `end_unit_after_digits`; uppercase ones do not.
- A letter that would extend a one-capital head into a unit (`Km`, `Kg`, `Mm`) is also how a particle starts, so the head is extended only when it does not split without the extension (`Composer::acronym_run`): `4Kmo` -> 4Kも, `4Kmonita-wokatta` -> 4Kモニターを買った, `4Kga` -> 4Kが, but `16Hzno` -> 16Hzの, `10Kmmo` -> 10Kmも.
- One capital letter right after a number followed by a word that starts like a particle splits: `4Chan` -> 4Cはん, `3Chatto` -> 3Cハッと (`3Chat` stays typed: `hat` is an English word). Nothing separates it from `4Kno`; an English word of 4+ letters is not cut (`4Kmodel`). Random `digits + capital + dictionary word` (600 strings, seed 1): a few percent change (`13Unoa` -> 13Uのあ, `61Vmorin` -> 61Vモリン, `3Dhat` -> 3Dはt); dropping the one-letter heads would remove all of them and keep GB / Hz.
- `kHz`, `MHz`, `GHz` (an uppercase run + lowercase + unit) are not covered: only a single capital + lowercase is extended. A unit whose second letter starts a particle hides the particle (`3Pto` stays typed).

## Digits after a head + kana

`APIwo3kaiyobu` -> APIを3かいよぶ (live APIを3回呼ぶ), `gitde2kaikomittosita`, `Rustde3kaiyobu`, `kyouhaURLmo3mai`: one rule for the lowercase split, the acronym fold and the capitalised word.

- A digit typed while the composition is head + kana (Mixed, last segment kana without ASCII kana) is a kana segment, as in `kyouha3`. `Session` sends it through `TypeText` (`Composer::digit_continues_kana`, the punctuation condition), instead of `TypeLiteral`. A pending romaji is flushed first, so `URLmon3kai` -> URLもん3かい; a pending ASCII consonant is not kana, so the digit stays typed (`URLmok3`).
- The composition is then `Typing::Kana` (Composing) with the head as the first segment, like after `-`: letters are romaji, the reading is converted after the head (`convert_reading`), live, Space and the typo rule behave as for kana only.
- Unchanged: a digit right after the head (`G7no`, `k8sni`), after a kana ending in an ASCII letter (`APItoipv6wo`, `gitdeutf8ni`), after a kana that stays an ASCII consonant.
- A `.` `,` `:` `/` `-` between two digits stays the typed ASCII character (`3.5`, `1,000`, `3:00`, `3/4`, `1-3`; `kyouha3-4kai` -> 今日は3-4回, `gitno1-3` -> gitの1-3): `Composer::type_text` puts it back when a digit follows [digit][。 、 ： ・ ー], in the kana-only composition too. It also holds when the digits were typed first and so already committed: the composition is that one symbol and `digits_precede()` is true (`2026/12/07ni` -> 2026/12/07に, `2026-12-07`, `03-1234-5678`, `1-3-5`, `3/4wo`; before, the first symbol stayed ・ ー and the later ones became ASCII). `.` `,` `:` typed after committed digits are inserted directly as before and never start a composition. Limit: where no committed context is kept (secure input, password managers, an expired or cleared context: `.claude/rules/context.md`), `digits_precede()` is false, so the first `/` or `-` of digit-first typing stays ・ ー while the later ones are ASCII (`2026・12/07`); the same lack of context turns off the unit and counter rules after committed digits. `3.` alone stays 3。, and kana after it keeps it (`kyouha3.sore` -> 今日は3。それ, `kyouha3-ban` -> 今日は3ー版).
- Backspace over the digit puts the symbol back to 。 (`Composer::reform_symbol_after_digit`; `-` and `/` go back to ー ・, also for the one-symbol composition after committed digits), so the result equals typing the shorter keys.
- After a digit, a Mark key (`:` `/`) also continues the kana (`Composer::kana_after_digit`): a lowercase head is re-split into Mixed by the flush at that key, which would make the key and the rest typed text (`gitwo3:00ni`).
- Backspace: while a kana digit remains (`Composer::kana_after_digit`), it takes the kana-only path (one reading char, reconvert), so the result equals typing the shorter keys. Removing the last digit goes back to Mixed and refolds, as before the digit.

**Known limits**
- The digit-first words `4k 5g 3d 2x 3rd 1st 3days 10users 100mbps` after a head + particle are read as Japanese (`gitwo3days` -> gitを3だys), as in `kyouwo3days`. Alone or after a head without a particle they are unchanged.
- After a digit in a head composition, Mark symbols are full width as in the kana-only composition (`APIwo3(sore)` -> APIを3（それ）, `APIwo3~5` -> APIを3〜5, `APIwo3!5` -> APIを3！5), while without a digit they stay ASCII (`APIwokai(sore)` -> APIを買い(sore)).
- A head + `3.` followed by kana, or `3.` alone, now gives 。 like the kana-only composition (`APIwo3.sorekai` -> APIを3。それ会, was APIを3.それ会; `APIwo3.` -> APIを3。). That follows from the digit becoming a kana digit.
- The engine converts the reading after the head with the English word as a noun on its left, so a segmentation can differ from the kana-only one: `gitga3daiaru` -> gitが3ダイアル (`kyouga3daiaru` -> 強が3台ある), `gitni3nenn` with the judge -> git二三年, `APIni3nenn` -> API二三年 (`soreni3nenn` is right; typing on fixes it: `APIni3nenntukatta` -> APIに3年使った).
- Live Backspace after head + digit + kana removes one reading char (`APIwo3kai<bs>` -> APIを3か), not the whole converted word as `kyouha3kai<bs>` -> 今日は3 does.
- A stray ASCII consonant before Space (`APIde100mbpsni<space>`) commits the typed keys, as `kyouha100mbpsni<space>` does.
- English words with digits typed after a head + particle look worse than before: they were typed text and are now half kana (`gitwoe2etestsita` -> gitを得2得てsツィタ was gitをえ2etestsita, `gitwovue3demigrate` -> gitをゔ絵3で見gラテ was gitをゔえ3demigrate). Also: the digits now read as kana digits and the letters after them as romaji (live: `APItowin10pro` -> APIとWin10p路 was APIとWin10pro, `gitdea11y` -> gitデア11y was gitであ11y, `APIwo4kwo` -> APIを4区ぉ was APIを4kwo). The same words alone, after a head without a particle, or whose letters before the digit stay ASCII (`APItoipv6wo`, `gitdeutf8ni`) are unchanged.
- `iPhone` is い + Phone (see the capitalised word section), so only the part after the particle follows the rule (`<live>iPhonewo3kai` -> 異Phoneを3回). `gitto3kai` is not a split (`gitto` is ぎっと).

## Acronym + long vowel (`-`)

- `-` in the run reads as ー (`english_split::convert_with_hyphen`; no `-` in the romaji table): `PCyu-za-` -> PCゆーざー, `APIsa-ba-ni` -> APIサーバーに.
- Such a run splits only by the noun rule: `split_acronym("URL", "de-")` is None (`URLde-` typed is URLでー since `de` split first).
- Not split: leading `-` (`URL-encoded`), `--`; `URLno2-5` stays URLの2-5 (a symbol between digits stays typed, see "Digits after a head + kana").
- English hyphen guard: no split when the keys without `-` are English (`APIre-do`), a 4+ letter word + particle (`APIre-dowo`), or a 4+ letter word precedes the first `-` (`PCgame-changer`). 3 letters or fewer are not checked (`me-ru`).
- `acronym_run` accepts `-`. A folded run with `-` is re-judged (lowercase key, Backspace, live toggle) only if the acronym rule made it: `fold_acronym` records `(start of the run, head)` in `Composer::hyphen_folds` (dropping entries at or after that start, because the fold replaces everything from there); `clear` empties it. Never guessed from keys.
- Folds by the `-`-less rule (`-` typed after, via `Session` -> `hyphen_continues_kana`) have no entry and Backspace pops kana: `APInosa-ba-gakitte<bs><bs>` -> APIのさーばーがき.
- A recorded fold that no longer splits reverts to typed keys, never kana + raw letters; an earlier fold keeps its kana (`keep`): `<live>DBkankyouyu-za-wotukuru` -> DB環境ユーザーを作る.
- Backspace on a recorded fold: `unfold_acronym` also runs after `-` left `Typing::Kana` (`in_hyphen_fold_kana`), so each press pops one key: `APIsa-ba-wotateru<bs><bs>` -> APIさーばーをたて.
- Live: runs of at most `LIVE_MIN_KANA` (2) kana, ー not counted, stay hiragana (`<live>PCyu-za-`).

**Known limits**
- Removing a key mid-fold gives the fold up; text goes raw: `PRsakuseikitte<bs><bs>ki` -> PRsakuseikitki.
- Particle (の や も で まで より) + `-` noun leaves kana then raw letters on Backspace: `APIde-ta<bs>ga` -> APIでーga.
- The hyphen guard is empirical: loanwords spelling English stay raw (`APIme-ta-`, `meta`); particle + noun with a 4+ letter English first part stays raw (`DBnode-tawokesu`, `node`).
- `-` after a split particle then letters: `URLno-to` -> URLのーと (Space: URLノート).
- Two nouns (`OSme-rumemori`): typed keys show for a key or two.
- An unknown hyphen word with a first part of 3 letters or fewer splits before kana: `sonoPCre-runwo` -> そのPCれーるんを.

## や after an acronym

- Particle after an uppercase acronym only; not in `TAILS` (`papaya` unchanged).
- `URLyaAPI` -> URLやAPI; `PCyaMac` -> PCやMac (Mac is not an acronym, so it stays typed). English guards apply (`USAyard`).
- Not after a noun: `PRsakuseiya` -> PRさくせいや.

**Known limits**
- Unknown words split like any particle run: `URLyahoo` -> URLやほお, like `PChadoop` -> PCはどおp.

## Folding (`fold_acronym`)

- `Composer::fold_acronym` runs after each letter key, Backspace and live toggle: one `Literal` head plus kana segments, so Enter, Space, live conversion and punctuation take the Mixed path.
- A pin before the acronym is kept; only the rest after the pin counts as the part before.
- Kana before the acronym converts in live mode only, cached in `acronym_prefix` while reading and pin length hold; cleared on commit. With an earlier fold, the visible candidates minus the run are used. Only the part after a pin counts.
- Live: `LIVE_MIN_KANA` kana or fewer stay hiragana; converted candidates follow.
- A lowercase key undoes the fold first (`unfold_acronym`, only `Literal`/`Mixed` without pending romaji); the run is re-judged.
- Uppercase, digits and symbols append to every candidate and keep the pin (`keep` in `push_literal`).
- If a later fold cannot be redone while an earlier one remains, `unfold_acronym` rebuilds candidates from the kept part plus the run; Backspace strips the char (`resync_after_backspace`).
- Punctuation makes it `Typing::Kana`; Backspace treats it as English (`has_folded_acronym`) and refolds to `Mixed`.

## Live counter after digits

An exception to the live minimum of 2026-10-28 (a reading of 2 kana or fewer stays hiragana): directly after committed ASCII digits, a reading that starts the composition converts when it is 2 syllables and the first candidate the engine returns is [the digit word, one counter word] or [the digit word, one counter word, particle word(s)]. `5hunn` -> 5分, `3niti` -> 3日, `1987nenn` -> 1987年, also with punctuation after (`3niti.` -> 3日。, `5hunn,` -> 5分、). A one-syllable counter + a one-syllable particle converts the same way: `3doni` -> 3度に, `3ini` -> 3位に, `3koni` -> 3個に, `3dono` -> 3度の; `3zini` -> 3時に with the judge (3次に without: engine order).

- `Composer::counter_after_digits` (in `live_converts_from_start`) asks `CandidateEngine::counter_follows_digits(revision)`. The engine answers from the candidate it actually returned first (after judge, `promote_derived` and pruning), not from a pre-judge candidate: `counter_texts` collects, before `strip_digit_prefix` removes the digit word, the shown text of the whole-reading candidates made of the digit-only word and one word with `elem::CID_COUNTER` as lcid and rcid or, for the particle form, one counter word whose right id is a noun particle (時に is one word with lcid 1300, rcid 151 = に) or a counter word followed by words whose left id is a noun particle (`elem::is_noun_particle`: 格助詞 147-156, は も や 261-263, の 368), ignoring trailing punctuation (`words_before_punct`); `convert_from` stores the revision when the first entry is one of them (kkc.md, Digits before the reading).
- Why this test: any 2-kana noun is one word (the one-word test changed about 5,000 of 16,140 enumerated lines), and the digit word is the numeral for nouns too (`10ばに` = 10馬に, `3あお` = 3青), so `CID_NUMBER` on the digit word says nothing. The class of the word after the digits does.
- Syllables, not kana: a small ゃゅょ / ぁぃぅぇぉ goes with the kana before it (`Composer::syllable_count`), so a single 拗音 (`3syu`) is one unit and `3syuukann` does not flicker through 3種. One syllable (か や は つ) never converts: it cannot be told from a particle or list marker. A reading must start with a kana; `put_hiragana_first`, `converts_before`, the kana-then-literal path, the pin check and any tail after a head keep the plain rule. Underline, `display`, `commit_tail` and Enter use the one test.
- A first candidate that is not an engine candidate (symbol / emoji slot) never converts; loanword units are engine candidates (`3kiro` -> 3キロ, `3doru` -> 3ドル).
- Enumeration 2026-12-07 (every 2-syllable pair of the romaji table + 51 single 拗音/外来音, numbers 3 / 10 / 2026 = 16140 inputs, live + Enter, clean main vs this branch). Changed lines judge off / on: 426 / 401 (counters 80 / 84, other kanji 248 / 234, katakana 95 / 80, kana 0 / 1, letters 3 / 2); with `.` appended 439 / 412. No digit changed. The "other kanji" are dictionary words of the counter class (字 便 文 段 版 本 組 箱 鉢 針 皿 玉 枠 室 節 層 棟 家 山 夜 例 席 ...), units (ドル ミリ トン ポンド ペソ メガ ギガ ...) and a few oddities (つべ, mev, 号機). 家 山 夜 are in that class (3家 3山 3夜).
- Limits:
  - Counter + particle (2026-12-07, judge off / on): the particle must be a noun particle; sentence-final and conjunctive particles (て ぜ ぞ け べ わ つ ね よ ...) do not count, so `3dote` stays 3どて (with all of 助詞 147-370, 794 / 588 lines changed, with 3時て 3区け 3歩ぜ among them). When the whole reading is also one particle or auxiliary word (かも, ては, とに), the forms with a particle do not count (`10kamo` stays 10かも, not 10日も; `counter_texts`, `elem::is_particle_or_auxiliary`). Enumeration of the same 16,140 inputs with the judge: 344 changed lines. Read one by one, about 55% are what a person wants after a number (位 個 度 時 話 部 期 語 区 句 機 歩 次 字), about 30% are doubtful (日 read か, 夜, 手, 打, 派, 里, 差) and about 15% are rare dictionary counters (畝 子 斗 駄: `3sega` -> 3畝が), the same kind the 2-syllable rule already converts (3畝); the dictionary values do not separate them and none is a typo correction. No line that was right in the 828 digit + counter cases became wrong (741 -> 763 right). `3zino` -> 3次の with the judge for N = 3 (Space's first is 次の; 3時の for 10, 25 ...), and `3zini.` -> 3次に。 (with the 。 the judge prefers 次). A bare one syllable (`3zi`, `3do`) stays hiragana.
  - Sound-changed counters stay hiragana in live, judge on or off: `Npunn` (分/プン is in class 560, a general class; 青 is in it too), `1piki` / `6piki` / `10piki`, `1pai` / `6pai` / `8pai`, `1penn`. Space gives 分 for `Npunn`. `3biki` is hiragana even on Space; `3bonn` is hiragana on Space without a judge (with the judge Space lists 本 first, but 本/ボン is class 1285, not the counter class, so live stays 3ぼん).
  - `Nyaku` -> N役 without a judge for every number; with the judge N役 for N = 10, 11, 12, 20, 25, 100, 2026 (also `2yaku.`) and hiragana for 0-9 (Space's first is 訳, not a counter). Never N約. `Ntubu` -> N粒 is a counter by the dictionary. `3tume` / `3tumo` / `3tuno` are not counters and stay hiragana (Space gives the engine order, with the dictionary words `Nつ…` for 1-9).
  - Odd outputs a user may hit at the end of a sentence (dictionary counter-class words): with the judge `Nnann` / `Nnann?` -> N男 / N男？, `Nnai` -> N内, `10toru` -> 10トル, `2026koto` -> 2026言, `10hei` -> 10坪, `Npuri` -> N振り; without a judge `10nano` -> 10ナノ, `3eko` -> 3会古, `3kazi` -> 3ヵ寺.
  - A typo-corrected counter converts too (`counter_texts` does not exclude corrected full candidates): 3ばめ -> 3番目, 10ごき -> 10号機, 10のと -> 10ノット; it equals Space's first candidate.
  - Typing a letter or digit right after a converted counter shows the kana again until the next conversion (`<live>3niti` 3日 -> `5` -> 3にち5 -> `hunn` -> 3日5分; `A` -> 3にちA); the committed text is right.
  - Backspace after a converted 2-syllable counter removes the whole 日 (`<live>3niti<bs>` leaves 3).
  - Digits typed inside the composition (`a10zi` stays あ10じ) and non-kana starts (`3D`, `5km`) are untouched.

## Live after a committed clause

A reading that starts the composition after a committed clause is converted together with it (kkc.md, Left context), so live conversion counts the clause's kana too: `live_converts_from_start` is also true when the typed reading starts with a kana, has at least `CARRIED_MIN_KANA` (2) kana, and `CandidateEngine::carried_kana` + typed kana is over `LIVE_MIN_KANA` (2). So with a clause carried: a reading of 2 or more kana converts (`kini` -> 気に, `eru` -> 得る), a reading of one kana never does (`<live>kyouha<enter>ni<enter>` -> 今日はに, not 今日は二; `sakihodono<enter>ke` stays け; Space still converts it). Typed without committing, the reading is that long and converts; `<live>izennkara<enter>kini<enter>` -> 以前から気に, `syouninnwo` + `eru` -> 承認を得る (a 2-kana reading stayed きに / える). `carried_kana` is 0 with no tail, when the context does not end with the clause, after digits, and in the plain engines; the typed reading must start with a kana, as the engine requires to carry (`。` and `(ko` stay as typed). Only the first reading of the composition: `put_hiragana_first`, the pin check and tails after a head keep `live_converts`.

## Clause swaps after Space

`begin_conversion` builds the list as before (engine, kana fallback, raw, loanwords, emoji, symbols), then appends `CandidateEngine::swapped_candidates(generation, shown)` (see kkc.md, Clause swap): sentences that differ from the engine's first candidate in one clause. They are `Source::Engine(EngineRank(index))` with an index past `convert`'s candidates, so `words` / `committed_tail` serve them. Appended last, no earlier candidate (not even the raw letters) changes place. Only for a list from the reading (Composing / Reverted, no kept list); live typing never asks.

## Digit keys in the panel

- Digits pick 1-9 only while the panel cannot have scrolled (`Composer::digits_pick`); from #10 they are swallowed until the cursor is on #1.
- With ~30 candidates (about 60 for `きごう`) raw is last, so Shift+Space wraps take more presses.

## Symbol names and emoji

- `symbols.rs` holds a hand-written table of symbol names (こめじるし -> ※, まる -> ○●◎). `emoji::emoji_for` puts them ahead of the emoji, so they take the same candidate slots and cap (`EMOJI_LIMIT`).
