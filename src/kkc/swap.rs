//! 文節の差し替え候補。先頭の全文候補の 1 文節を、別の全文候補の同じ読みの文節に替えた文を作る (IME だけ)。
//!
//! 全文候補は経路ごとに文節の切れ目 (`elem::is_clause`) を持つが、並びに出るのは上位だけなので、
//! 1 文節だけ違う正解が並びのどこにも無いことがある (A の文節 1 と B の文節 2 が正しいのに、A も B も正しくない)。
//! ラティスが持つ全件 (`Converted::pool`) から、読みの範囲が同じで表記が違う文節を拾って差し替える。
#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::dict::Dictionary;
use super::elem::{canonical_key, is_clause, Elem};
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

/// 重複を見る表示 (`append_tail` と同じ鍵)。
pub(super) fn key(text: &str) -> String {
    canonical_key(&text.replace('\u{1F}', ""))
}

/// `best` の 1 文節を `pool` の別の全文候補の同じ範囲の文節に替えた候補を、value の高い順に最大 `cap` 件。
/// `seen` にある表記 (先頭の枠と tail) は作らない。打ち間違いの補正を含む候補は使わない (補正の個数の上限を数え直さないため)。
/// 1 文節だけの `best` では差し替えが全文の入れ替えになるので何も作らない (同音語の一覧は別の仕組み)。
/// value は `best` の value に、差し替えの前後の経路の差 (`path_value`) を足したもの: 文節の境目の連接コストと意味連接コストが両隣と合う。
/// `start_rcid` は変換の左端の連接 ID (`Lattice::start_after`)。
pub(super) fn swapped(dict: &Dictionary, start_rcid: usize, best: &Cand, pool: &[Cand], seen: &HashSet<String>, cap: usize) -> Vec<Cand> {
    if cap == 0 || best.is_corrected() {
        return Vec::new();
    }
    let base = spans(&best.data);
    if base.len() < 2 {
        return Vec::new();
    }
    let by_range: HashMap<(usize, usize), &Span> = base.iter().map(|s| ((s.start, s.end), s)).collect();
    let base_value = path_value(dict, start_rcid, &best.data);
    let mut made: HashSet<String> = HashSet::new();
    let mut out: Vec<Cand> = Vec::new();
    for other in pool.iter().filter(|c| !c.is_corrected()) {
        for s in spans(&other.data) {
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
            let value = best.value + path_value(dict, start_rcid, &data) - base_value;
            out.push(Cand::new(text, value, data, Source::Full));
        }
    }
    out.sort_by(|a, b| b.value.total_cmp(&a.value));
    out.truncate(cap);
    out
}
