//! 文節の差し替え候補。先頭の全文候補の 1 文節を、別の全文候補の同じ読みの文節に替えた文を作る (IME だけ)。
//!
//! 全文候補は経路ごとに文節の切れ目 (`elem::is_clause`) を持つが、並びに出るのは上位だけなので、
//! 1 文節だけ違う正解が並びのどこにも無いことがある (A の文節 1 と B の文節 2 が正しいのに、A も B も正しくない)。
//! ラティスが持つ全件 (`Converted::pool`) から、読みの範囲が同じで表記が違う文節を拾って差し替える。
#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use unicode_normalization::UnicodeNormalization;

use super::dict::Dictionary;
use super::elem::{is_clause, is_kanji, Elem};
use super::result::{path_value, Cand, Source};

/// 1 つの文節: 読みの範囲 (読みの先頭からの音数) と、`data` の中の語の範囲。
struct Span {
    start: usize,
    end: usize,
    from: usize,
    to: usize,
}

/// `data` を文節に分ける。切れ目の判定は `Lattice::reg_candidate_data` と同じ。
fn spans(data: &[Rc<Elem>]) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut at = 0;
    for (i, e) in data.iter().enumerate() {
        if i == 0 || is_clause(data[i - 1].rcid, e.lcid) {
            out.push(Span { start: at, end: at, from: i, to: i });
        }
        at += e.ruby_len;
        if let Some(last) = out.last_mut() {
            last.end = at;
            last.to = i + 1;
        }
    }
    out
}

fn text_of(data: &[Rc<Elem>]) -> String {
    data.iter().map(|e| e.word.as_str()).collect()
}

/// 重複を見る鍵。互換正規化 (NFKC) を通すので、全角と半角の数字・英字は同じ表記になる (３回 と 3回)。
pub(super) fn key(text: &str) -> String {
    text.replace('\u{1F}', "").nfkc().collect()
}

/// かな・漢字を含む文節か。記号・句読点・ASCII・数字だけの文節は、文節として数えず、差し替えもしない。
fn is_content(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '\u{3041}'..='\u{3096}' | '\u{30A1}'..='\u{30FA}' | '\u{3005}' | '\u{3400}'..='\u{9FFF}'))
}

/// 直近の変換の先頭 (`best`) と、ラティスの全文経路 (`pool`)。`RustEngine::swapped_candidates` が使う。
pub(super) struct Base {
    pub revision: u64,
    pub best: Cand,
    pub pool: Vec<Cand>,
    pub start_rcid: usize,
    /// 審判にかけるとき候補の前に付ける、確定した文節の表記 (文脈はその分だけ短くする。頭を付けて変換したときだけ。それ以外は空)。
    pub lead: String,
    /// 作った結果 (候補一覧を開き直しても、`last` に同じ候補を重ねて足さない)。
    pub made: Option<Vec<(usize, String)>>,
}

/// 数字や英字、記号の変換には追加しない。末尾の句読点はそのまま残す。
pub(super) fn can_supplement(c: &Cand) -> bool {
    let body = c.text.trim_end_matches(|ch| super::TRAILING_PUNCT.contains(ch));
    !body.is_empty() && body.chars().all(|ch| matches!(ch, 'ぁ'..='ゖ') || (is_kanji(ch) && !super::implausible::is_numeral(ch)))
        && super::words_before_punct(&c.data).iter().all(|w| w.ruby.chars().all(|ch| matches!(ch, 'ァ'..='ヶ' | 'ー')))
}

/// 先頭の漢字語を一つだけかなに開いた既存の全文経路。全てかなの形は既に一覧にある。
pub(super) fn kana_spelling<'a>(base: &'a Base, seen: &HashSet<String>) -> Option<&'a Cand> {
    let words = &base.best.data;
    if words.iter().filter(|e| e.word.contains(is_kanji)).take(2).count() < 2 {
        return None;
    }
    let mut choice: Option<&Cand> = None;
    for (i, word) in words.iter().enumerate().filter(|(_, w)| w.word.contains(is_kanji)) {
        let mut text = text_of(&words[..i]);
        text.push_str(&super::wise::to_hiragana(&word.ruby));
        text.push_str(&text_of(&words[i + 1..]));
        if seen.contains(&key(&text)) {
            continue;
        }
        if let Some(cand) = base.pool.iter().find(|c| c.text == text && !c.is_corrected())
            && choice.is_none_or(|old| cand.value > old.value)
        {
            choice = Some(cand);
        }
    }
    choice
}

/// `best` の 1 文節を `pool` の別の全文候補の同じ範囲の文節に替えた候補を、value の高い順に最大 `cap` 件。
/// `seen` (`key` の鍵) にある表記は作らない。打ち間違いの補正を含む候補は使わない (補正の個数の上限を数え直さないため)。
/// かな・漢字を含む文節が 2 つ未満の `best` (1 文節の読み、記号で区切られただけの読み) では何も作らない。差し替える文節も差し替え先もかな・漢字を含むものだけ
/// (記号や ASCII に替えた文、全角にしただけの文は同音語の一覧や raw の仕事)。
/// value は `best` の value に、差し替えの前後の経路の差 (`path_value`) を足したもの: 文節の境目の連接コストと意味連接コストが両隣と合う。
pub(super) fn swapped(dict: &Dictionary, base: &Base, seen: &HashSet<String>, cap: usize) -> Vec<Cand> {
    let best = &base.best;
    if cap == 0 {
        return Vec::new();
    }
    let spans_of = |data: &[Rc<Elem>]| -> Vec<Span> { spans(data).into_iter().filter(|s| is_content(&text_of(&data[s.from..s.to]))).collect() };
    let mine = spans_of(&best.data);
    if mine.len() < 2 {
        return Vec::new();
    }
    let by_range: HashMap<(usize, usize), &Span> = mine.iter().map(|s| ((s.start, s.end), s)).collect();
    let base_value = path_value(dict, base.start_rcid, &best.data);
    let mut made: HashSet<String> = HashSet::new();
    let mut out: Vec<Cand> = Vec::new();
    for other in base.pool.iter().filter(|c| !c.is_corrected()) {
        for s in spans_of(&other.data) {
            let Some(b) = by_range.get(&(s.start, s.end)) else {
                continue;
            };
            let mut data: Vec<Rc<Elem>> = best.data[..b.from].to_vec();
            data.extend_from_slice(&other.data[s.from..s.to]);
            data.extend_from_slice(&best.data[b.to..]);
            let text = text_of(&data);
            let k = key(&text);
            if seen.contains(&k) || !made.insert(k) {
                continue;
            }
            let value = best.value + path_value(dict, base.start_rcid, &data) - base_value;
            out.push(Cand::new(text, value, data, Source::Full));
        }
    }
    out.sort_by(|a, b| b.value.total_cmp(&a.value));
    out.truncate(cap);
    out
}
