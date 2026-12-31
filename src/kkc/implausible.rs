//! 語の並びの形から、誰も書かない候補を見分ける (`prune_implausible` と文節の差し替えが使う)。どれも、先頭の候補と比べて決める。
//! 審判の合計が先頭に近い候補を残す条件 (`SLOT_JUDGE_GAP`、`PAIR_JUDGE_GAP`) は呼び出し側 (`mod.rs`) が持つ。
//!
//! - 名詞のあとの助詞の位置に、1 音の漢字・カタカナの語 (画・出・ヲ・之) を書いた候補: 結果が に対する 結果画、図書館で に対する 図書館出、の に対する 之。
//! - 漢字 1 字の語を 2 つ並べて、1 語の位置を割った候補: 本番 に対する 本|板、変数名 に対する 変数|銘。
#![forbid(unsafe_code)]

use std::rc::Rc;

use super::elem::{is_hiragana, is_kanji, is_noun_particle, is_particle_or_auxiliary, is_postfix, Elem, CID_COUNTER};

/// 助詞の位置を調べる語の読みの長さ (音数) の上限。1 音の語だけ: 2 音の 等 (など)、程 (ほど)、迄 (まで) は助詞の別表記として実在し、1 音の 画 (が)、出 (で)、煮 (に)、之 (の) は誰も書かない。
const SLOT_WORD_MAX: usize = 1;
/// 漢字 1 字の語を 2 つ並べた候補を調べる語の読みの長さ (音数) の上限。3 音の字 (翁|草) は実在の稀な語を 2 語に切っただけのことがある。
const PAIR_WORD_MAX: usize = 2;
/// 助詞の位置と見なす範囲の長さ (音数) の上限。ありません・てもいい・なそう のような長い助動詞の連なりの中の 無い / 良い / 翁草 の 草 は別の語として残す。
const SLOT_RANGE_MAX: usize = 2;
/// 名詞,接尾,人名 (1302) と 名詞,接尾,地域 (1303) の品詞 ID。辞書の語の lcid から読んだ値で、リポジトリには id.def がない。浙江省都の の 都、西川 の 川 は助詞と読みが重なるが実在する。
const NAME_SUFFIX_CIDS: std::ops::RangeInclusive<usize> = 1302..=1303;
/// 動詞の連用形 (名詞になるもの: 母親似) の品詞 ID。辞書の語の lcid から読んだ値。読みが助詞と重なっても実在する。
const CID_VERB_STEM: usize = 625;

/// 最良の候補の、名詞のあとに付く助詞 (`is_noun_particle`: 格助詞、係助詞、連体の の。副助詞 (まで ほど など)、終助詞、接続助詞は含まない) の範囲: (読みの先頭からの開始, 終了)。
/// 助詞のひらがなの語はその語全体、内容語 + 助詞の 1 語 (結果が、画面の) は語の末尾のひらがなの連なり全部 (送り仮名も含むので 遊びに は び + に)。長さ `SLOT_RANGE_MAX` 音以下のものだけ。
/// 副助詞・終助詞・接続助詞の読みは接尾辞や形容詞と重なる実在の語 (化 内 屋) があるので、含めない。
fn function_ranges(words: &[Rc<Elem>]) -> Vec<(usize, usize)> {
    let mut at = 0;
    let mut found = Vec::new();
    for w in words {
        let end = at + w.ruby_len;
        let hiragana_only = w.word.chars().all(is_hiragana);
        if hiragana_only && is_noun_particle(w.lcid) {
            found.push((at, end));
        } else if !hiragana_only && !is_postfix(w.lcid) && is_noun_particle(w.rcid) {
            let run = w.word.chars().rev().take_while(|&c| is_hiragana(c)).count();
            if run > 0 {
                found.push((end - run, end));
            }
        }
        at = end;
    }
    found.retain(|&(from, to)| to - from <= SLOT_RANGE_MAX);
    found
}

/// `words` に、`best` で名詞のあとの助詞の位置にある、読みが 1 音でひらがなを含まない語があるか (貸し・刷る のように送り仮名をもつ語、人名・地名の接尾辞、動詞の連用形は、助詞と読みが重なる実在の語のことが多いので対象外。最良にも同じ表記の語が同じ位置にあるものも除く)。
pub(super) fn writes_function_as_content(words: &[Rc<Elem>], best: &[Rc<Elem>]) -> bool {
    let ranges = function_ranges(best);
    if ranges.is_empty() {
        return false;
    }
    let mut at = 0;
    let mut best_at = 0;
    let best_spans: Vec<(usize, usize, &str)> = best
        .iter()
        .map(|w| {
            let span = (best_at, best_at + w.ruby_len, w.word.as_str());
            best_at += w.ruby_len;
            span
        })
        .collect();
    for w in words {
        let end = at + w.ruby_len;
        let candidate = (at, end);
        at = end;
        if w.word.chars().any(is_hiragana) || w.ruby_len > SLOT_WORD_MAX || NAME_SUFFIX_CIDS.contains(&w.lcid) || w.lcid == CID_VERB_STEM {
            continue;
        }
        if !ranges.iter().any(|&(from, to)| from <= candidate.0 && candidate.1 <= to) {
            continue;
        }
        if !best_spans.iter().any(|&(from, to, word)| (from, to) == candidate && word == w.word) {
            return true;
        }
    }
    false
}

/// 漢数字か。
pub(super) fn is_numeral(c: char) -> bool {
    matches!(c, '〇' | '一' | '二' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百' | '千' | '万' | '億' | '兆')
}

/// 数字・助数詞・助詞・人名地名の接尾辞のどれでもない、読みが 2 音以下の漢字 1 字の語か (十|人、年|第、人|程 は割った語ではない。翁|草 のように 3 音の字は、実在する稀な語を 2 語に切っただけのことがある)。
fn is_plain_kanji_word(w: &Elem) -> bool {
    let mut chars = w.word.chars();
    matches!((chars.next(), chars.next()), (Some(c), None) if is_kanji(c) && !is_numeral(c)) && w.ruby_len <= PAIR_WORD_MAX && w.lcid != CID_COUNTER && w.rcid != CID_COUNTER && !NAME_SUFFIX_CIDS.contains(&w.lcid) && !is_particle_or_auxiliary(w.lcid)
}

/// 漢字 1 字の語が 2 つ並んだ位置 (読みの先頭からの開始, 終了)。
fn kanji_pairs(words: &[Rc<Elem>]) -> Vec<(usize, usize)> {
    let mut at = 0;
    let mut found = Vec::new();
    for pair in words.windows(2) {
        let end = at + pair[0].ruby_len + pair[1].ruby_len;
        if is_plain_kanji_word(&pair[0]) && is_plain_kanji_word(&pair[1]) {
            found.push((at, end));
        }
        at += pair[0].ruby_len;
    }
    found
}

/// `words` に、先頭の候補 `best` にない、漢字 1 字の語 2 つの並びがあるか。
pub(super) fn splits_word_into_kanji(words: &[Rc<Elem>], best: &[Rc<Elem>]) -> bool {
    let known = kanji_pairs(best);
    kanji_pairs(words).iter().any(|p| !known.contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn elem(word: &str, ruby: &str, lcid: usize, rcid: usize) -> Rc<Elem> {
        Rc::new(Elem::new(word.to_string(), ruby.to_string(), lcid, rcid, 0, -5.0))
    }

    fn kekka_ga() -> Vec<Rc<Elem>> {
        vec![elem("結果が", "ケッカガ", 1314, 148)]
    }

    #[test]
    fn 助詞の位置に書いた短い内容語は見つかる() {
        let best = kekka_ga();
        let junk = vec![elem("結果", "ケッカ", 1314, 1314), elem("画", "ガ", 1298, 1298)];
        assert!(writes_function_as_content(&junk, &best), "結果が の が を 画 と書いた");
        let best = vec![elem("図書館", "トショカン", 1285, 1285), elem("で", "デ", 149, 149), elem("本を", "ホンヲ", 1285, 156)];
        let junk = vec![elem("図書館", "トショカン", 1285, 1285), elem("出", "デ", 1285, 1285), elem("本を", "ホンヲ", 1285, 156)];
        assert!(writes_function_as_content(&junk, &best));
    }

    #[test]
    fn カタカナや之で書いた助詞も見つかる() {
        let best = vec![elem("免許", "メンキョ", 1285, 1285), elem("の", "ノ", 368, 368)];
        assert!(writes_function_as_content(&[elem("免許", "メンキョ", 1285, 1285), elem("ノ", "ノ", 159, 159)], &best), "ノ は助詞の ID だがカタカナ");
        assert!(writes_function_as_content(&[elem("免許", "メンキョ", 1285, 1285), elem("之", "ノ", 162, 162)], &best), "之 は の から遠い");
    }

    #[test]
    fn 同じ助詞の別の表記は残る() {
        let best = vec![elem("10人", "ジュウニン", 1285, 1285), elem("ほど", "ホド", 354, 354)];
        assert!(!writes_function_as_content(&[elem("10人", "ジュウニン", 1285, 1285), elem("程", "ホド", 357, 357)], &best), "程 は ほど の別表記");
    }

    #[test]
    fn 最良と同じ語や長い語や助詞でない位置は対象外() {
        let best = kekka_ga();
        assert!(!writes_function_as_content(&best, &best));
        let best = vec![elem("今日", "キョウ", 1285, 1285), elem("は", "ハ", 261, 261), elem("休み", "ヤスミ", 1285, 1285)];
        let other_content = vec![elem("強", "キョウ", 1285, 1285), elem("は", "ハ", 261, 261), elem("休み", "ヤスミ", 1285, 1285)];
        assert!(!writes_function_as_content(&other_content, &best), "内容語の位置の入れ替えはここでは扱わない");
        let long = vec![elem("暖房", "ダンボウ", 1285, 1285), elem("を着けた", "ヲツケタ", 156, 435)];
        let best = vec![elem("暖房", "ダンボウ", 1285, 1285), elem("をつけた", "ヲツケタ", 156, 435)];
        assert!(!writes_function_as_content(&long, &best), "4 音の助詞の連なりの中は対象外");
    }

    #[test]
    fn 漢字1字の語を2つ並べて1語を割った候補は見つかる() {
        let best = vec![elem("本番", "ホンバン", 1285, 1285), elem("の", "ノ", 368, 368)];
        let split = vec![elem("本", "ホン", 1285, 1285), elem("版", "バン", 1285, 1285), elem("の", "ノ", 368, 368)];
        assert!(splits_word_into_kanji(&split, &best));
        assert!(!splits_word_into_kanji(&best, &best));
        assert!(!splits_word_into_kanji(&split, &split), "先頭の候補にもある並びは対象外");
    }

    #[test]
    fn 数字と助詞は割った語に数えない() {
        let best = vec![elem("10人", "ジュウニン", 1285, 1285), elem("ほど", "ホド", 354, 354)];
        let numeral = vec![elem("十", "ジュウ", 1285, 1285), elem("人", "ニン", 1300, 1300), elem("ほど", "ホド", 354, 354)];
        assert!(!splits_word_into_kanji(&numeral, &best), "十 は数字");
        let particle = vec![elem("十人", "ジュウニン", 1285, 1285), elem("程", "ホド", 357, 357)];
        let after = vec![elem("人", "ニン", 1285, 1285), elem("程", "ホド", 357, 357)];
        assert!(!splits_word_into_kanji(&after, &particle), "程 は助詞");
        let year = vec![elem("年代", "ネンダイ", 1300, 1300)];
        let counter = vec![elem("年", "ネン", 1300, 1300), elem("第", "ダイ", 558, 558)];
        assert!(!splits_word_into_kanji(&counter, &year), "1921年第二 の 年 は助数詞");
    }

    #[test]
    fn 送り仮名をもつ語は助詞の位置にあっても対象外() {
        let best = vec![elem("方法", "ホウホウ", 1285, 1285), elem("で", "デ", 458, 458), elem("あっ", "アッ", 408, 408)];
        let okurigana = vec![elem("方法で", "ホウホウデ", 1285, 149), elem("合っ", "アッ", 829, 829)];
        assert!(!writes_function_as_content(&okurigana, &best), "方法で合っ の 合っ は実在の動詞");
    }

    #[test]
    fn 助詞でも2音の別表記や名詞のあとの助詞でない語は対象外() {
        let best = vec![elem("資料", "シリョウ", 1285, 1285), elem("など", "ナド", 344, 344)];
        assert!(!writes_function_as_content(&[elem("資料", "シリョウ", 1285, 1285), elem("等", "ナド", 1298, 1298)], &best), "資料等 は など の別表記");
        let best = vec![elem("AI", "エーアイ", 1285, 1285), elem("か", "カ", 359, 359)];
        assert!(!writes_function_as_content(&[elem("AI", "エーアイ", 1285, 1285), elem("化", "カ", 1298, 1298)], &best), "か は名詞のあとの助詞ではない (AI化)");
    }

    #[test]
    fn 人名や地名のあとの接尾辞は助詞と読みが重なっても対象外() {
        let best = vec![elem("浙江省", "セッコウショウ", 1292, 1292), elem("と", "ト", 150, 150), elem("の", "ノ", 368, 368)];
        let capital = vec![elem("浙江省", "セッコウショウ", 1292, 1292), elem("都", "ト", 1303, 1303), elem("の", "ノ", 368, 368)];
        assert!(!writes_function_as_content(&capital, &best), "浙江省都の の 都 は省都の接尾辞");
    }
}
