//! 打ち間違い (かなとして正しいが語としては誤りの読み) の補正。azooKey の TypoCorrection / Mozc の KeyCorrector と同じく、
//! ユーザーの入力は書き換えず、ラティスに「別の読みの語」を罰則つきで足す。打った読みのままの経路は常に残る。
//!
//! 補正した語のノードは打った範囲を覆い、`ruby` には打った読みを持つ (表記は辞書の語のまま)。そのため、読みをつなぐと入力と一致する
//! 候補だけを残す下流の絞り込みも、確定時の語と読みの組もそのまま使える。
//! 辞書のトライを打った読みに沿ってたどり、たどれる道の途中だけで 1 回の編集 (置換・挿入・脱落) を試す。道が辞書に無ければ、そこで打ち切る。
#![forbid(unsafe_code)]

use super::dict::Dictionary;
use super::louds::Louds;

/// 補正の種類。罰則の基準値が違う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// ジ↔ヂ、ズ↔ヅ
    Voicing,
    /// ッ の脱落 (がこう -> がっこう)
    TsuIns,
    /// 余分な ッ (がっっこう、がっこっう)
    TsuDel,
    /// ン の脱落 (あない -> あんない)
    NIns,
    /// ん + あ行 -> ん + な行 (Mozc)
    NVowel,
    /// オ段 + ウ、エ段 + イ の脱落 (おとさん -> おとうさん)
    Long,
    /// 同じ母音の脱落 (おきい -> おおきい)
    VowelDup,
    /// 1 モーラの脱落 (おつかれさです -> おつかれさまです)
    Omit,
    /// 1 文字の重複 (おねねがい -> おねがい)
    Dup,
    /// ンン / ッッ の重複。確実に誤りなので罰則なし
    Collapse,
}

impl Kind {
    /// 罰則の基準値 (語の長さと品詞の分は含まない)。同じ道に複数の種類で届いたとき、軽い方を残す順にも使う。
    fn base(self) -> f32 {
        match self {
            Kind::Collapse => 0.0,
            Kind::Voicing => 2.0,
            Kind::TsuIns => 2.5,
            Kind::TsuDel => 4.5,
            Kind::NIns => 3.0,
            Kind::NVowel => 2.5,
            Kind::Long => 2.5,
            Kind::VowelDup => 4.0,
            Kind::Omit => 4.5,
            Kind::Dup => 4.0,
        }
    }
}

/// 規則の有効・無効 (ビット)。
pub mod rule {
    pub const VOICING: u32 = 1;
    pub const TSU: u32 = 1 << 1;
    pub const N_INS: u32 = 1 << 2;
    pub const N_VOWEL: u32 = 1 << 3;
    pub const LONG: u32 = 1 << 4;
    pub const VOWEL_DUP: u32 = 1 << 5;
    pub const OMIT: u32 = 1 << 6;
    pub const DUP: u32 = 1 << 7;
    pub const COLLAPSE: u32 = 1 << 8;
    pub const ALL: u32 = (1 << 9) - 1;
}

/// 補正の設定。規則が 1 つも有効でなければ何も足さない (差分テストと計測は `off`)。
#[derive(Debug, Clone, Copy)]
pub struct Typo {
    rules: u32,
}

/// 1 経路に入れてよい補正した語の数 (文章全体)
pub const MAX_PER_SENTENCE: usize = 2;

/// 審判にかけるとき、補正を使った語 1 つにつき engine のスコアからさらに引く値。審判の対数尤度の差は罰則より大きく振れるので、並べ替えでも補正が正しい読みに勝たないようにする。
const JUDGE_EXTRA: f32 = 8.0;

impl Typo {
    pub const fn off() -> Self {
        Self { rules: 0 }
    }

    pub fn new(rules: u32) -> Self {
        Self { rules: rules & rule::ALL }
    }

    /// 審判に渡す engine のスコアから引く値 (補正を使った語の数 `typos` 分)。
    pub fn judge_penalty(&self, typos: usize) -> f32 {
        JUDGE_EXTRA * typos as f32
    }

    pub fn is_on(&self) -> bool {
        self.rules != 0
    }

    fn has(&self, bit: u32) -> bool {
        self.rules & bit != 0
    }

    /// 補正した語の value から引く値。短い語ほど重く、助詞・助動詞 (後置の語) はさらに重い。`dict_len` は辞書の読みの文字数。
    pub fn penalty(kind: Kind, dict_len: usize, postfix: bool) -> f32 {
        let base = kind.base();
        if kind == Kind::Collapse {
            return 0.0;
        }
        let short = 6.0 / dict_len.max(1) as f32;
        base + short + if postfix { 2.0 } else { 0.0 }
    }

    /// この種類で補正してよい辞書の読みの最短の長さ。短い語に広げると、どの語にも当たってしまう。
    fn min_len(kind: Kind) -> usize {
        match kind {
            Kind::Voicing => 2,
            Kind::Collapse => 1,
            Kind::Omit | Kind::Dup | Kind::VowelDup => 4,
            _ => 3,
        }
    }

    pub fn allows_len(kind: Kind, dict_len: usize) -> bool {
        dict_len >= Self::min_len(kind)
    }
}

/// 辞書のトライのノードと、そこまでに覆った打った文字数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    /// トライを選ぶ先頭の文字 (辞書側)
    pub first: char,
    pub node: usize,
    /// 覆った打った文字数 (1 以上)
    pub typed_len: usize,
    pub kind: Kind,
}

const SMALL: &str = "ァィゥェォャュョヮッ";

fn is_small(c: char) -> bool {
    SMALL.contains(c)
}

fn is_kana(c: char) -> bool {
    ('\u{30A1}'..='\u{30F4}').contains(&c)
}

/// 母音 (a i u e o)。ン ッ ー は None。
fn vowel_of(c: char) -> Option<char> {
    const A: &str = "アカガサザタダナハバパマヤラワァャヮ";
    const I: &str = "イキギシジチヂニヒビピミリィ";
    const U: &str = "ウクグスズツヅヌフブプムユルゥュヴ";
    const E: &str = "エケゲセゼテデネヘベペメレェ";
    const O: &str = "オコゴソゾトドノホボポモヨロヲォョ";
    [(A, 'a'), (I, 'i'), (U, 'u'), (E, 'e'), (O, 'o')].iter().find(|(s, _)| s.contains(c)).map(|&(_, v)| v)
}

fn vowel_char(v: char) -> char {
    match v {
        'a' => 'ア',
        'i' => 'イ',
        'u' => 'ウ',
        'e' => 'エ',
        _ => 'オ',
    }
}

fn voicing_swap(c: char) -> Option<char> {
    match c {
        'ジ' => Some('ヂ'),
        'ヂ' => Some('ジ'),
        'ズ' => Some('ヅ'),
        'ヅ' => Some('ズ'),
        _ => None,
    }
}

fn n_row(c: char) -> Option<char> {
    match c {
        'ア' => Some('ナ'),
        'イ' => Some('ニ'),
        'ウ' => Some('ヌ'),
        'エ' => Some('ネ'),
        'オ' => Some('ノ'),
        _ => None,
    }
}

/// ッ が入りうる次の文字 (カ・サ・タ・パ行)
fn takes_tsu(c: char) -> bool {
    "カキクケコサシスセソタチツテトパピプペポ".contains(c)
}

struct Walk<'a> {
    dict: &'a Dictionary,
    typo: &'a Typo,
    t: &'a [char],
    ids: Vec<u8>,
    out: Vec<Fix>,
}

/// `t` (カタカナ化済みの打った読み。先頭が語の始まり) の先頭から始まる語への、1 回の編集つきの辞書の道。
/// 返すのは編集を使った道だけで、打った読みのままの道 (`Dictionary::prefix_nodes`) は含まない。
pub fn fixes(dict: &Dictionary, typo: &Typo, t: &[char]) -> Vec<Fix> {
    if !typo.is_on() || t.is_empty() {
        return Vec::new();
    }
    let mut w = Walk { dict, typo, t, ids: t.iter().map(|&c| dict.char_id(c)).collect(), out: Vec::new() };
    if let Ok(Some(trie)) = dict.trie(t[0]) {
        w.explore(&trie, t[0], 1, 0, None);
    }
    if typo.has(rule::VOICING) {
        if let Some(sw) = voicing_swap(t[0]) {
            if let Ok(Some(trie)) = dict.trie(sw) {
                if let Some(n) = trie.find_child(1, dict.char_id(sw)) {
                    w.explore(&trie, sw, n, 1, Some(Kind::Voicing));
                }
            }
        }
    }
    let mut out = std::mem::take(&mut w.out);
    // 同じ道は 1 つに (罰則の軽い方を残す)
    out.sort_by(|a, b| (a.first, a.node, a.typed_len).cmp(&(b.first, b.node, b.typed_len)).then(a.kind.base().total_cmp(&b.kind.base())));
    out.dedup_by(|b, a| (a.first, a.node, a.typed_len) == (b.first, b.node, b.typed_len));
    out
}

impl Walk<'_> {
    /// `node` は辞書の道、`p` は覆った打った文字数。編集を使った (`kind` が Some) 状態は、各ノードを結果に足し、あとは打った文字どおりに進む。
    fn explore(&mut self, tr: &Louds, first: char, node: usize, p: usize, kind: Option<Kind>) {
        if let Some(k) = kind {
            if p >= 1 {
                self.out.push(Fix { first, node, typed_len: p, kind: k });
            }
        }
        if p < self.t.len() {
            if let Some(c) = tr.find_child(node, self.ids[p]) {
                self.explore(tr, first, c, p + 1, kind);
            }
        }
        if kind.is_none() && p >= 1 {
            self.edits(tr, first, node, p);
        }
    }

    fn step(&mut self, tr: &Louds, first: char, node: usize, ch: char, p: usize, kind: Kind) {
        if let Some(c) = tr.find_child(node, self.dict.char_id(ch)) {
            self.explore(tr, first, c, p, Some(kind));
        }
    }

    /// 辞書の語にだけある文字 `ch` を、`p` 文字目の前に補う。次に打った文字が同じ文字なら、補う必要がない (打ったものがそのまま使える) のでしない。
    fn insert(&mut self, tr: &Louds, first: char, node: usize, ch: char, p: usize, kind: Kind) {
        if self.t.get(p) != Some(&ch) {
            self.step(tr, first, node, ch, p, kind);
        }
    }

    fn edits(&mut self, tr: &Louds, first: char, node: usize, p: usize) {
        let prev = self.t[p - 1];
        let next = self.t.get(p).copied();
        let typo = self.typo;
        let next_plain = next.is_some_and(|c| is_kana(c) && !is_small(c) && c != 'ン' && c != 'ー');
        let prev_plain = is_kana(prev) && prev != 'ッ' && prev != 'ン' && prev != 'ー';
        if let Some(nx) = next {
            if typo.has(rule::VOICING) {
                if let Some(sw) = voicing_swap(nx) {
                    self.step(tr, first, node, sw, p + 1, Kind::Voicing);
                }
            }
            if typo.has(rule::COLLAPSE) && nx == prev && (nx == 'ン' || nx == 'ッ') {
                self.explore(tr, first, node, p + 1, Some(Kind::Collapse));
            }
            if typo.has(rule::TSU) && nx == 'ッ' && prev != 'ッ' && p + 1 < self.t.len() {
                self.explore(tr, first, node, p + 1, Some(Kind::TsuDel));
            }
            if typo.has(rule::N_VOWEL) && prev == 'ン' {
                if let Some(row) = n_row(nx) {
                    self.step(tr, first, node, row, p + 1, Kind::NVowel);
                }
            }
            // 末尾の反復は次の語の先頭かもしれない。ここで消すと「結構う」が「結構」に戻る。
            if typo.has(rule::DUP) && nx == prev && prev_plain && !is_small(prev) && p >= 2 && p + 1 < self.t.len() {
                self.explore(tr, first, node, p + 1, Some(Kind::Dup));
            }
        }
        if typo.has(rule::TSU) && prev_plain && next.is_some_and(takes_tsu) {
            self.insert(tr, first, node, 'ッ', p, Kind::TsuIns);
        }
        if typo.has(rule::N_INS) && prev_plain && next_plain && !next.is_some_and(|c| "アイウエオ".contains(c)) {
            self.insert(tr, first, node, 'ン', p, Kind::NIns);
        }
        let next_not_small = !next.is_some_and(is_small);
        if prev_plain && next_not_small {
            if let Some(v) = vowel_of(prev) {
                if typo.has(rule::LONG) {
                    match v {
                        'o' => self.insert(tr, first, node, 'ウ', p, Kind::Long),
                        'e' => self.insert(tr, first, node, 'イ', p, Kind::Long),
                        _ => {}
                    }
                }
                if typo.has(rule::VOWEL_DUP) {
                    self.insert(tr, first, node, vowel_char(v), p, Kind::VowelDup);
                }
            }
        }
        if typo.has(rule::OMIT) && p >= 2 && next_plain && self.t.len() - p >= 2 {
            for child in tr.child_range(node) {
                if let Some(n2) = tr.find_child(child, self.ids[p]) {
                    self.explore(tr, first, n2, p + 1, Some(Kind::Omit));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kkc::dict::to_katakana;

    fn chars(hiragana: &str) -> Vec<char> {
        to_katakana(hiragana).chars().collect()
    }

    fn kinds(rules: u32, hiragana: &str) -> Vec<Kind> {
        let dict = Dictionary::open_default().unwrap();
        let mut k: Vec<Kind> = fixes(&dict, &Typo::new(rules), &chars(hiragana)).into_iter().map(|f| f.kind).collect();
        k.dedup();
        k
    }

    #[test]
    fn 規則が全部切れていると何も足さない() {
        let dict = Dictionary::open_default().unwrap();
        assert!(fixes(&dict, &Typo::off(), &chars("つずける")).is_empty());
        assert!(!Typo::off().is_on());
    }

    #[test]
    fn 母音と行の判定() {
        assert_eq!(vowel_of('コ'), Some('o'));
        assert_eq!(vowel_of('ョ'), Some('o'));
        assert_eq!(vowel_of('セ'), Some('e'));
        assert_eq!(vowel_of('ン'), None);
        assert_eq!(vowel_of('ッ'), None);
        assert_eq!(vowel_of('ー'), None);
        assert_eq!(voicing_swap('ジ'), Some('ヂ'));
        assert_eq!(voicing_swap('ヅ'), Some('ズ'));
        assert_eq!(voicing_swap('サ'), None);
        assert_eq!(n_row('イ'), Some('ニ'));
        assert_eq!(n_row('カ'), None);
    }

    #[test]
    fn ジヅの取り違えは辞書にある読みにだけ届く() {
        // つずける -> ツヅケル (続ける)。ヅ はもう一方の読みにだけある
        assert!(kinds(rule::VOICING, "つずける").contains(&Kind::Voicing));
        // 辞書に ヅ の読みがない語 (きず) には届かない
        let dict = Dictionary::open_default().unwrap();
        let fx = fixes(&dict, &Typo::new(rule::VOICING), &chars("きづ"));
        let found: Vec<String> = fx.iter().flat_map(|f| dict.node_entries(f.first, f.node).unwrap()).map(|e| e.word).collect();
        assert!(found.iter().any(|w| w == "傷"), "きづ -> キズ (傷): {found:?}");
    }

    #[test]
    fn 促音と撥音と長音の脱落() {
        assert!(kinds(rule::TSU, "がこう").contains(&Kind::TsuIns));
        assert!(kinds(rule::N_INS, "あない").contains(&Kind::NIns));
        assert!(kinds(rule::LONG, "おとさん").contains(&Kind::Long));
        assert!(kinds(rule::LONG, "ありがと").contains(&Kind::Long));
        assert!(kinds(rule::TSU, "がっっこう").contains(&Kind::TsuDel) || kinds(rule::COLLAPSE, "がっっこう").contains(&Kind::Collapse));
        assert!(kinds(rule::COLLAPSE, "こんんにちは").contains(&Kind::Collapse));
        assert!(kinds(rule::N_VOWEL, "こんいちは").contains(&Kind::NVowel));
    }

    #[test]
    fn 規則ごとに別の種類だけが出る() {
        for (rules, text, want) in [(rule::VOICING, "つずける", Kind::Voicing), (rule::TSU, "がこう", Kind::TsuIns), (rule::LONG, "おとさん", Kind::Long)] {
            let k = kinds(rules, text);
            assert!(!k.is_empty(), "{text}");
            assert!(k.iter().all(|&x| x == want), "{text}: {k:?}");
        }
    }

    #[test]
    fn 罰則は短い語ほど重く_後置の語はさらに重く_ンンとッッは0() {
        assert!(Typo::penalty(Kind::Long, 3, false) > Typo::penalty(Kind::Long, 6, false));
        assert!(Typo::penalty(Kind::Long, 3, true) > Typo::penalty(Kind::Long, 3, false));
        assert_eq!(Typo::penalty(Kind::Collapse, 2, true), 0.0);
    }

    #[test]
    fn 短い語には脱落と重複の補正を広げない() {
        assert!(!Typo::allows_len(Kind::Omit, 3));
        assert!(Typo::allows_len(Kind::Omit, 4));
        assert!(!Typo::allows_len(Kind::Long, 2));
        assert!(Typo::allows_len(Kind::Voicing, 2));
    }
}
