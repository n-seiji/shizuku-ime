//! 直前に確定した文節 (`Tail`) と、それを次の変換の頭に付けて変換し直すときの切り分け。
//!
//! 文節ごとに確定すると、次の変換は審判の文脈と最後の語の連接 ID しか受け取れず、確定せずに打ち続けたときより外す (に|ついて → 付いて)。
//! そこで確定した文節の読みと表記も持ち回り、次の読みの前に付けて一緒に変換する (`KkcCore::convert_carried`)。
//! 持つのはメモリ上だけで、ログにもトレースにも出さない。
#![forbid(unsafe_code)]

use std::fmt;
use std::rc::Rc;

use super::dict;
use super::elem::{is_clause, Elem, Rcid};
use super::lattice::{CandidateData, Lattice};
use super::result::{self, path_value, Cand, Converted, Source};
use super::KkcCore;

/// 持ち回す文節の読みの最大文字数。確定した候補が 1 語で長い読みを覆うと (全部ひらがなの文など)、次の変換の格子がその分だけ大きくなるので、文節らしい長さに限る。
/// これを超える確定は連接 ID だけを持つ。
pub const CARRY_MAX_READING: usize = 12;

/// 直前に確定した文字列の最後の文節。`rcid` は最後の語の右の連接 ID。`clause` は文節の (表記, カタカナの読み) で、持てないときは None。
/// 表記と読みは利用者の入力そのものなので、`Debug` は文字数しか出さない。
#[derive(Clone, PartialEq, Eq)]
pub struct Tail {
    rcid: Rcid,
    clause: Option<Clause>,
}

#[derive(Clone, PartialEq, Eq)]
struct Clause {
    surface: String,
    reading: String,
}

impl Tail {
    /// 連接 ID だけの tail (文節を持ち回さない)。
    pub fn after(rcid: Rcid) -> Self {
        Self { rcid, clause: None }
    }

    /// 文節 (`surface` の表記、`reading` のカタカナの読み) つきの tail。空の表記や読みは文節として持たない。
    pub fn with_clause(rcid: Rcid, surface: String, reading: String) -> Self {
        let clause = (!surface.is_empty() && !reading.is_empty()).then_some(Clause { surface, reading });
        Self { rcid, clause }
    }

    pub fn rcid(&self) -> Rcid {
        self.rcid
    }

    /// 文節の表記 (U+1F なし)。
    pub fn surface(&self) -> Option<&str> {
        self.clause.as_ref().map(|c| c.surface.as_str())
    }

    /// 文節のカタカナの読み。
    pub fn reading(&self) -> Option<&str> {
        self.clause.as_ref().map(|c| c.reading.as_str())
    }
}

impl fmt::Debug for Tail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("Tail");
        s.field("rcid", &self.rcid);
        match &self.clause {
            Some(c) => s.field("clause_chars", &(c.surface.chars().count(), c.reading.chars().count())),
            None => s.field("clause_chars", &None::<usize>),
        };
        s.finish()
    }
}

/// `data` の最後の文節の先頭の添字 (最後の文節の切れ目 `is_clause` の位置。先頭の語は切れ目として数える)。
fn last_clause_start(data: &[Rc<Elem>]) -> usize {
    (1..data.len()).rev().find(|&i| is_clause(data[i - 1].rcid, data[i].lcid)).unwrap_or(0)
}

/// カタカナ・ひらがな・長音だけか (持ち回す読みは、次の読みの前に付けて格子に入れるので、かなだけに限る)。
fn is_kana_reading(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| matches!(c, '\u{3041}'..='\u{3096}' | '\u{30A1}'..='\u{30FA}' | '\u{30FC}'))
}

/// 確定した候補の語列 `data` から作る tail。連接 ID は最後の語のもの。
/// 最後の文節の読みと表記は、かなだけの読みで `CARRY_MAX_READING` 以内、打ち間違いの補正を含まないときだけ持つ (補正した語の読みは打った読みなので、頭に付けると格子がもう一度補正することになる)。語がなければ None。
pub fn from_committed(data: &[Rc<Elem>]) -> Option<Tail> {
    let last = data.last()?;
    let clause = &data[last_clause_start(data)..];
    let reading: String = clause.iter().map(|e| e.ruby.as_str()).collect();
    let surface: String = clause.iter().map(|e| e.word.replace('\u{1F}', "")).collect();
    let carry = !clause.iter().any(|e| e.typo) && is_kana_reading(&reading) && reading.chars().count() <= CARRY_MAX_READING;
    Some(if carry { Tail::with_clause(Rcid(last.rcid), surface, reading) } else { Tail::after(Rcid(last.rcid)) })
}

/// 次の読みの前に付ける、確定した文節。`word` は表記 (U+1F なし)、`ruby` はカタカナの読み。
pub struct Prefix<'a> {
    pub word: &'a str,
    pub ruby: &'a str,
    /// 確定した数字 (数字経路)。頭は先頭の 1 語だけが綴り (数字が何語かに分かれた経路は使わない)、その語は打ち間違いを補正した語でもよい。
    digits: bool,
}

impl<'a> Prefix<'a> {
    /// 確定した文節。
    pub fn clause(word: &'a str, ruby: &'a str) -> Self {
        Self { word, ruby, digits: false }
    }

    /// 確定した数字 (表記も読みも数字そのもの)。
    pub fn digits(digits: &'a str) -> Self {
        Self { word: digits, ruby: digits, digits: true }
    }
}

/// `split_prefix` の結果。`elems` は頭を外した残りの語 (先頭は、頭をまたぐ語を頭の分だけ削った残りのことがある)。`removed` は丸ごと外した語の数。`split` は削った語があるか。
pub struct Rest {
    pub elems: Vec<Rc<Elem>>,
    pub removed: usize,
    pub split: bool,
}

/// 語の文字列 `whole` (U+1F は読み飛ばす) と、まだ置いていない頭 `want` の比べ方。
enum Cmp<'w, 'p> {
    /// 同じ。
    Same,
    /// 語は頭の先頭部分で、頭の残りがある。
    Inside(&'p str),
    /// 語は頭で始まり、語の残り (先頭の U+1F は捨てる) がある。
    Past(&'w str),
    Differ,
}

fn compare<'w, 'p>(whole: &'w str, want: &'p str) -> Cmp<'w, 'p> {
    let mut word = whole.char_indices().filter(|&(_, c)| c != '\u{1F}').peekable();
    let mut head = want.char_indices();
    loop {
        match (word.peek().copied(), head.next()) {
            (None, None) => return Cmp::Same,
            (None, Some((at, _))) => return Cmp::Inside(&want[at..]),
            (Some((at, _)), None) => return Cmp::Past(&whole[at..]),
            (Some((_, a)), Some((_, b))) if a == b => {
                word.next();
            }
            _ => return Cmp::Differ,
        }
    }
}

/// `data` が `prefix` で始まるとき、頭を外した残り。表記と読みが同じ語の境目で終わるか、1 語の途中 (について の に) で終わるもの。
/// 文節の頭の中に打ち間違いを補正した語があるもの (読みは打った読みなので、頭が別の綴りの補正かもしれない)、残りが空のものは None。数字の頭は `Prefix::digits` のとおり。
pub fn split_prefix(data: &[Rc<Elem>], prefix: &Prefix<'_>) -> Option<Rest> {
    let (mut word, mut ruby) = (prefix.word, prefix.ruby);
    if word.is_empty() || ruby.is_empty() {
        return None;
    }
    for (i, e) in data.iter().enumerate() {
        if e.typo && !prefix.digits {
            return None;
        }
        match (compare(&e.word, word), compare(&e.ruby, ruby)) {
            (Cmp::Same, Cmp::Same) => {
                let elems = data[i + 1..].to_vec();
                return (!elems.is_empty()).then_some(Rest { elems, removed: i + 1, split: false });
            }
            (Cmp::Inside(_), Cmp::Inside(_)) if prefix.digits => return None,
            (Cmp::Inside(w), Cmp::Inside(r)) => (word, ruby) = (w, r),
            (Cmp::Past(w), Cmp::Past(r)) => {
                let mut remainder = Elem::new(w.to_string(), r.to_string(), e.lcid, e.rcid, e.mid, e.base);
                remainder.typo = e.typo;
                remainder.revived = e.revived;
                let mut rest = vec![Rc::new(remainder)];
                rest.extend_from_slice(&data[i + 1..]);
                return Some(Rest { elems: rest, removed: i, split: true });
            }
            _ => return None,
        }
    }
    None
}

/// 頭を外した候補。`value` はそのまま (どれだけ引くかは呼び出し側が決める)。`removed` は外した語 (丸ごと外したもの)、`split` は 1 語を削ったか。
/// 語を削る (頭が 1 語の途中で終わる) のは全文の候補だけ: 読みの一部だけの候補や、辞書にない語は、頭に不要な文字を置くことになる。
pub struct Stripped {
    pub cand: Cand,
    pub removed: Vec<Rc<Elem>>,
    pub split: bool,
}

pub fn strip_prefix(mut cand: Cand, prefix: &Prefix<'_>) -> Option<Stripped> {
    let rest = split_prefix(&cand.data, prefix)?;
    if rest.split && cand.source != Source::Full {
        return None;
    }
    let removed = cand.data[..rest.removed].to_vec();
    let text: String = rest.elems.iter().map(|e| e.word.as_str()).collect();
    cand.text = text.strip_prefix('\u{1F}').map_or(text.clone(), str::to_string);
    cand.ruby_count = rest.elems.iter().map(|e| e.ruby_len).sum();
    cand.data = rest.elems;
    Some(Stripped { cand, removed, split: rest.split })
}

impl KkcCore {
    /// `prefix` を `hiragana` の前に付けて一緒に変換し、`prefix` で始まる候補だけを、頭を外して返す。
    /// 文節ごとに確定したときも、続けて打ったときと同じ全文の順位になる。残る候補がなければ `main` は空 (呼び出し側が頭なしの変換にする)。
    ///
    /// 絞るのは全文候補の上限で切る前 (`result::process_keeping`): 頭が違う経路に枠を取られない。上限は頭を除いた読みの長さで決める (短い読みは 5)。
    /// 値は全候補から同じ値 (頭の語を丸ごと外した最初の全文候補の、頭の分) を引く。候補ごとに頭の分を引くと、頭の語の値で並びが入れ替わり (数字経路では 1番 が 1版 になった)、続けて打ったときの順位が変わる。語をまたぐ候補には引く値もない。
    /// 引くのは、頭の語の値と連接コストが、頭を付けない変換 (`convert_all_open_tail`) の値と同じ桁になるようにするため (〜なそう の変種や間引きが、同じ物差しで比べる)。
    pub(super) fn convert_carried(&self, prefix: &Prefix<'_>, hiragana: &str, open_from: Option<usize>) -> Converted {
        let lead = prefix.ruby.chars().count();
        let katakana = dict::to_katakana(&format!("{}{hiragana}", prefix.ruby));
        let chars: Vec<char> = katakana.chars().collect();
        let mut scratch = self.scratch.borrow_mut();
        let mut lat = Lattice::build(&self.dict, &mut self.cache.borrow_mut(), &self.extra, &self.typo, &chars, &mut scratch);
        lat.run(&self.dict, self.limits.n_best, open_from.map(|n| n + lead));
        let keep = |d: &CandidateData| split_prefix(&d.data, prefix).is_some();
        let mut converted = result::process_keeping(&self.dict, &lat, &katakana, self.limits.full_for(chars.len() - lead), &keep);
        lat.recycle(&mut scratch);
        let strip = |cands: Vec<Cand>| -> Vec<Stripped> { cands.into_iter().filter_map(|c| strip_prefix(c, prefix)).collect() };
        let main = strip(std::mem::take(&mut converted.main));
        let shift = main.iter().find(|s| s.cand.source == Source::Full && !s.removed.is_empty()).map_or(0.0, |s| path_value(&self.dict, 0, &s.removed));
        let shifted = |cands: Vec<Stripped>| -> Vec<Cand> {
            cands
                .into_iter()
                .map(|mut s| {
                    s.cand.value -= shift;
                    s.cand
                })
                .collect()
        };
        converted.main = shifted(main);
        converted.first_clause = shifted(strip(std::mem::take(&mut converted.first_clause)));
        // 文節の差し替え (`swap`) は語の id から連接コストを引き直すので、語を削った候補 (ついて は について の id のまま) は使わない。
        converted.pool = shifted(strip(std::mem::take(&mut converted.pool)).into_iter().filter(|s| !s.split).collect());
        converted
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::composer::CandidateEngine;
    use crate::judge::Judged;
    use crate::kkc::RustEngine;

    const CONTENT: usize = 1288;
    const PARTICLE: usize = 200;

    fn elem(word: &str, ruby: &str, id: usize) -> Rc<Elem> {
        Rc::new(Elem::new(word.into(), ruby.into(), id, id, 501, -5.0))
    }

    fn texts(rest: &Rest) -> Vec<(String, String)> {
        rest.elems.iter().map(|e| (e.word.clone(), e.ruby.clone())).collect()
    }

    #[test]
    fn the_last_clause_is_what_follows_the_last_clause_boundary() {
        let data = [elem("今日", "キョウ", CONTENT), elem("は", "ハ", PARTICLE), elem("会議", "カイギ", CONTENT), elem("です", "デス", PARTICLE)];
        let tail = from_committed(&data).unwrap();
        assert_eq!((tail.surface(), tail.reading(), tail.rcid()), (Some("会議です"), Some("カイギデス"), Rcid(PARTICLE)));
        let one = from_committed(&data[..2]).unwrap();
        assert_eq!((one.surface(), one.reading()), (Some("今日は"), Some("キョウハ")), "1 文節ならその全部");
        assert_eq!(from_committed(&[]), None);
        let marked = [elem("打\u{1F}つ", "ウツ", CONTENT)];
        assert_eq!(from_committed(&marked).unwrap().surface(), Some("打つ"), "U+1F は表記に入れない");
    }

    #[test]
    fn a_clause_that_cannot_be_put_before_a_reading_is_not_carried() {
        let corrected = elem("学校", "ガコウ", CONTENT).corrected("ガコウ".into(), 3.0);
        let typo = from_committed(&[Rc::new(corrected)]).unwrap();
        assert_eq!((typo.surface(), typo.rcid()), (None, Rcid(CONTENT)), "補正した語は連接 ID だけ");
        let digits = from_committed(&[elem("3", "3", CONTENT), elem("回", "カイ", PARTICLE)]).unwrap();
        assert_eq!(digits.surface(), None, "かな以外の読みを含む文節");
        let long = "あ".repeat(CARRY_MAX_READING + 1);
        assert_eq!(from_committed(&[elem(&long, &long, CONTENT)]).unwrap().surface(), None, "長すぎる読み");
        let edge = "あ".repeat(CARRY_MAX_READING);
        assert!(from_committed(&[elem(&edge, &edge, CONTENT)]).unwrap().surface().is_some());
    }

    #[test]
    fn the_debug_output_never_shows_the_text() {
        let shown = format!("{:?}", Tail::with_clause(Rcid(7), "秘密の文".into(), "ヒミツノブン".into()));
        assert!(!shown.contains("秘密") && !shown.contains("ヒミツ"), "{shown}");
    }

    #[test]
    fn a_prefix_ends_at_a_word_boundary_or_inside_one_word() {
        let data = [elem("見", "ミ", CONTENT), elem("に", "ニ", PARTICLE), elem("行った", "イッタ", CONTENT)];
        let rest = split_prefix(&data, &Prefix::clause("見に", "ミニ")).unwrap();
        assert_eq!((texts(&rest), rest.removed, rest.split), (vec![("行った".to_string(), "イッタ".to_string())], 2, false));
        // 語の途中: について の に
        let data = [elem("について", "ニツイテ", PARTICLE), elem("話す", "ハナス", CONTENT)];
        let rest = split_prefix(&data, &Prefix::clause("に", "ニ")).unwrap();
        assert_eq!((texts(&rest), rest.removed, rest.split), (vec![("ついて".to_string(), "ツイテ".to_string()), ("話す".to_string(), "ハナス".to_string())], 0, true));
        assert_eq!((rest.elems[0].lcid, rest.elems[0].rcid), (PARTICLE, PARTICLE), "語の ID はそのまま");
        // 丸ごと外した語のあとで、次の語の途中
        let data = [elem("見", "ミ", CONTENT), elem("について", "ニツイテ", PARTICLE)];
        let rest = split_prefix(&data, &Prefix::clause("見に", "ミニ")).unwrap();
        assert_eq!((texts(&rest), rest.removed, rest.split), (vec![("ついて".to_string(), "ツイテ".to_string())], 1, true));
        // 語の U+1F は読み飛ばし、削った残りの先頭の U+1F は捨てる
        let data = [elem("打\u{1F}つ", "ウツ", CONTENT)];
        let rest = split_prefix(&data, &Prefix::clause("打", "ウ")).unwrap();
        assert_eq!(texts(&rest), vec![("つ".to_string(), "ツ".to_string())]);
    }

    #[test]
    fn a_revived_word_keeps_its_separate_slot_after_a_partial_commit() {
        let word = Elem::new("図形".into(), "ズケイ".into(), CONTENT, CONTENT, 501, -18.2).revived().unwrap();
        let rest = split_prefix(&[Rc::new(word)], &Prefix::clause("図", "ズ")).unwrap();
        assert!(rest.elems[0].revived);
    }

    #[test]
    fn a_prefix_that_the_words_do_not_spell_in_both_word_and_reading_is_refused() {
        let data = [elem("見", "ミ", CONTENT), elem("に", "ニ", PARTICLE), elem("行った", "イッタ", CONTENT)];
        for (word, ruby) in [("観に", "ミニ"), ("見に", "ミナ"), ("見", "ミニ"), ("見に行った", "ミニイッタ"), ("", "")] {
            assert!(split_prefix(&data, &Prefix::clause(word, ruby)).is_none(), "{word}/{ruby}");
        }
        // 表記は語の頭と合っても、読みが語の境目と合わない (同じ表記の別の読み)
        let data = [elem("行った", "オコナッタ", CONTENT)];
        assert!(split_prefix(&data, &Prefix::clause("行", "イ")).is_none());
    }

    #[test]
    fn digits_are_matched_by_the_first_word_only_and_may_be_a_corrected_word() {
        // 数字経路: 数字が何語かに分かれた経路 (1 + 1 + 月) は使わない。文節なら使う。
        let split = [elem("1", "1", CONTENT), elem("1", "1", CONTENT), elem("月", "ガツ", CONTENT)];
        assert!(split_prefix(&split, &Prefix::digits("11")).is_none());
        assert!(split_prefix(&split, &Prefix::clause("11", "11")).is_some());
        // 数字から始まる辞書の語 (3つ) が打ち間違いの補正を使った語でも、数字を削って使う (typo は残す)。文節では使わない。
        let corrected = Rc::new(elem("3つ", "3ツ", CONTENT).corrected("3ツ".into(), 3.0));
        let data = [corrected, elem("の", "ノ", PARTICLE)];
        let rest = split_prefix(&data, &Prefix::digits("3")).unwrap();
        assert!(rest.split && rest.elems[0].typo && rest.elems[0].word == "つ");
        assert!(split_prefix(&data, &Prefix::clause("3", "3")).is_none());
    }

    fn judge_none(_: &str, _: &[&str], _: &[f32]) -> Option<Judged> {
        None
    }

    fn engine() -> RustEngine {
        RustEngine::with_core(Rc::new(KkcCore::open_with_config(crate::config::get()).unwrap())).with_judge(judge_none)
    }

    /// `reading` を変換して `shown` を確定したときの tail。
    fn commit(reading: &str, shown: &str) -> Tail {
        let mut e = engine();
        let list = e.convert(1, reading);
        let i = list.iter().position(|t| t == shown).unwrap_or_else(|| panic!("{shown} が候補にない: {list:?}"));
        e.committed_tail(1, i, shown).unwrap()
    }

    fn converted(context: &str, tail: Option<Tail>, reading: &str) -> Vec<String> {
        let mut e = engine();
        e.set_context(context, tail, false);
        e.convert(1, reading)
    }

    #[test]
    fn a_committed_clause_is_converted_together_with_the_reading_that_follows() {
        // 確定した文節を持ち回すと、確定せずに続けて打ったときと同じ変換になる (文節ごとに確定すると外していた)。
        for (before, shown, reading, want) in [
            ("さきほどの", "先ほどの", "けん、", "件、"),
            ("くうこうに", "空港に", "いった。", "行った。"),
            ("さんぽに", "散歩に", "いってくる。", "行ってくる。"),
        ] {
            let tail = commit(before, shown);
            assert!(tail.surface().is_some(), "{shown}: 文節を持つ");
            assert_ne!(converted(shown, Some(Tail::after(tail.rcid())), reading)[0], want, "{reading}: 前提: 連接 ID だけでは外す");
            assert_eq!(converted(shown, Some(tail), reading)[0], want, "{shown} + {reading}");
        }
    }

    #[test]
    fn a_word_that_spans_the_boundary_is_cut_and_the_ranking_is_the_joint_one() {
        let tail = commit("に", "に");
        let carried = converted("に", Some(tail.clone()), "ついて");
        assert_eq!(carried[0], "ついて", "{carried:?}");
        let mut e = engine();
        e.set_context("に", Some(tail), false);
        let list = e.convert(1, "ついて");
        assert_eq!(e.words(1, 0).unwrap(), vec![("ついて".to_string(), "ツイテ".to_string())], "語は に を外した残り");
        // 続けて打ったときの全文候補のうち、に で始まるものを並べた順と同じ。
        let joint: Vec<String> = converted("", None, "について").iter().filter_map(|t| t.strip_prefix('に').map(str::to_string)).collect();
        let n = 3.min(joint.len());
        assert!(n >= 2, "{joint:?}");
        assert_eq!(list[..n], joint[..n]);
    }

    #[test]
    fn the_reading_forms_stay_in_the_list() {
        let tail = commit("さきほどの", "先ほどの");
        let list = converted("先ほどの", Some(tail), "けん、");
        assert!(list.contains(&"けん、".to_string()) && list.contains(&"ケン、".to_string()), "{list:?}");
    }

    #[test]
    fn carried_candidates_cover_exactly_the_typed_reading() {
        // 頭を外したあとの全文候補の語の読みをつなぐと、打った読みそのもの (表示、live の Backspace、全文の判定がこれに頼る)。
        let core = KkcCore::open_with_config(crate::config::get()).unwrap();
        for (word, ruby, reading) in [("先ほどの", "サキホドノ", "けん、"), ("に", "ニ", "ついて"), ("見に", "ミニ", "いった。"), ("以前から", "イゼンカラ", "きにしていた")] {
            let converted = core.convert_carried(&Prefix::clause(word, ruby), reading, None);
            let typed = dict::to_katakana(reading);
            let full: Vec<&Cand> = converted.main.iter().filter(|c| c.source == Source::Full).collect();
            assert!(!full.is_empty(), "{word} + {reading}");
            for c in full {
                assert_eq!(c.ruby(), typed, "{word} + {reading}: {}", c.text);
                assert_eq!(c.ruby_count, typed.chars().count());
                assert_eq!(c.text.replace('\u{1F}', ""), c.data.iter().map(|e| e.word.replace('\u{1F}', "")).collect::<String>());
            }
        }
    }

    #[test]
    fn the_homophones_of_a_single_word_reading_are_all_listed_after_a_committed_clause() {
        // 頭を付けた変換の候補はどれも頭で始まる全文候補だけなので、1 語の同音語は頭なしの変換 (連接 ID だけ) から補う。
        let tail = commit("さきほどの", "先ほどの");
        let plain = converted("先ほどの", Some(Tail::after(tail.rcid())), "かく");
        let carried = converted("先ほどの", Some(tail), "かく");
        assert!(plain.contains(&"欠く".to_string()), "前提: {plain:?}");
        for word in plain.iter().filter(|t| t.chars().count() <= 2).take(12) {
            assert!(carried.contains(word), "{word} が消えた: {carried:?}");
        }
    }

    #[test]
    fn when_no_candidate_starts_with_the_committed_text_the_conversion_is_the_plain_one() {
        // 表記と読みが合わない文節 (辞書の語で綴れない) は、連接 ID だけの変換と同じ
        let tail = commit("さきほどの", "先ほどの");
        let bogus = Tail::with_clause(tail.rcid(), "先ほどの".into(), "ホゲ".into());
        assert_eq!(converted("先ほどの", Some(bogus), "けん、"), converted("先ほどの", Some(Tail::after(tail.rcid())), "けん、"));
    }

    #[test]
    fn a_carried_clause_is_not_used_after_digits_or_when_the_context_does_not_end_with_it() {
        let tail = commit("さきほどの", "先ほどの");
        let plain = |context: &str, reading: &str| converted(context, Some(Tail::after(tail.rcid())), reading);
        assert_eq!(converted("先ほどの3", Some(tail.clone()), "けん、"), plain("先ほどの3", "けん、"));
        assert_eq!(converted("別の文", Some(tail.clone()), "けん、"), plain("別の文", "けん、"));
        assert_ne!(converted("先ほどの", Some(tail.clone()), "けん、"), plain("先ほどの", "けん、"));
        // 読みが記号で始まるときは頭を付けない
        assert_eq!(converted("先ほどの", Some(tail.clone()), "。"), plain("先ほどの", "。"));
    }

    thread_local! {
        static JUDGED: RefCell<(String, Vec<String>)> = const { RefCell::new((String::new(), Vec::new())) };
    }

    fn recording_judge(context: &str, texts: &[&str], _scores: &[f32]) -> Option<Judged> {
        JUDGED.with(|j| *j.borrow_mut() = (context.to_string(), texts.iter().map(|t| t.to_string()).collect()));
        None
    }

    fn identity_judge(context: &str, texts: &[&str], _scores: &[f32]) -> Option<Judged> {
        JUDGED.with(|j| *j.borrow_mut() = (context.to_string(), texts.iter().map(|t| t.to_string()).collect()));
        Some(Judged { likelihood: Vec::new(), order: (0..texts.len()).collect(), totals: vec![0.0; texts.len()] })
    }

    #[test]
    fn clause_swaps_after_a_committed_clause_are_judged_with_the_clause_in_front() {
        let tail = commit("いぜんから", "以前から");
        let mut e = engine().with_judge(identity_judge);
        e.set_context("以前から", Some(tail), false);
        let list = e.convert(1, "けいやくのこうしんじきがちかい");
        let swaps = e.swapped_candidates(1, &list);
        assert!(!swaps.is_empty(), "前提: 差し替えの候補がある: {list:?}");
        let (context, texts) = JUDGED.with(|j| j.borrow().clone());
        assert_eq!(context, "");
        assert!(texts.iter().all(|t| t.starts_with("以前から")), "{texts:?}");
        assert!(swaps.iter().all(|(_, t)| !t.starts_with("以前から")), "表示は文節を外した残り: {swaps:?}");
    }

    #[test]
    fn a_candidate_cut_out_of_a_spanning_word_is_not_a_clause_swap_base_or_replacement() {
        // について の に を外した ついて は、語の id が について のまま。swap の連接コストの再計算には使えない。
        let core = KkcCore::open_with_config(crate::config::get()).unwrap();
        let ni_tsuite = core.convert_all("について").main.iter().find(|c| c.text == "について").and_then(|c| c.data.first().map(|e| (e.lcid, e.rcid))).expect("前提: について は 1 語");
        let converted = core.convert_carried(&Prefix::clause("に", "ニ"), "ついてかくにんする", None);
        let cut = |c: &Cand| c.data.first().is_some_and(|e| e.word == "ついて" && (e.lcid, e.rcid) == ni_tsuite);
        assert!(!converted.pool.is_empty() && !converted.pool.iter().any(cut), "pool に語を削った候補が残っている");
        assert!(converted.main.iter().any(cut), "前提: 表示の候補には語を削ったものがある");
        let mut e = engine().with_judge(identity_judge);
        e.set_context("に", Some(commit("に", "に")), false);
        let list = e.convert(1, "ついてかくにんする");
        assert_eq!(list[0], "ついて確認する", "前提: 先頭は語を削った候補: {list:?}");
        assert!(e.swapped_candidates(1, &list).is_empty());
    }

    #[test]
    fn the_judge_scores_the_whole_text_as_if_the_clause_were_still_uncommitted() {
        // 文脈は確定した文節の手前まで、候補は文節つき。審判は文脈と候補を別々に区切るので、文節の境目の区切りが続けて打ったときと同じになる。
        let tail = commit("さきほどの", "先ほどの");
        let mut e = engine().with_judge(recording_judge);
        e.set_context("今日、先ほどの", Some(tail), false);
        let list = e.convert(1, "けん、");
        let (context, texts) = JUDGED.with(|j| j.borrow().clone());
        assert_eq!(context, "今日、");
        assert!(texts.contains(&"先ほどの件、".to_string()) && texts.iter().all(|t| t.starts_with("先ほどの")), "{texts:?}");
        assert!(list.contains(&"件、".to_string()) && list.iter().all(|t| !t.starts_with("先ほどの")), "表示は文節を外した残り: {list:?}");
    }
}
