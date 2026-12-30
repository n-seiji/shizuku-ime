//! 辞書要素 (`DicdataElement`) と、品詞 ID まわりの定数・判定 (`CIDData` / `MIDData` / `DicdataStore.isClause`)。
#![forbid(unsafe_code)]

use std::sync::OnceLock;

use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

pub const CID_BOS: usize = 0;
pub const CID_SYMBOL: usize = 5;
pub const CID_PROPER_NOUN: usize = 1288;
pub const CID_NUMBER: usize = 1295;
/// 助数詞 (名詞,接尾,助数詞) の品詞 ID。辞書の 日・分・年・回・枚・円・匹 などの lcid / rcid から読み取った値で、リポジトリには id.def がない。
pub const CID_COUNTER: usize = 1300;
pub const CID_EOS: usize = 1316;
/// 名詞のあとに付く助詞の品詞 ID: 格助詞 (が で と に の へ を から より: 147-156)、係助詞 (は も: 261-262、古語の や: 263。並べる や は 366 で含まない)、連体化の の (368)。辞書の語の lcid / rcid から読み取った値。
/// 助詞のうち、述語に付く終助詞・接続助詞 (ぜ ぞ け べ て わ つ ね よ) は含まない。数のあとに付かない。
const NOUN_PARTICLE_CIDS: [std::ops::RangeInclusive<usize>; 3] = [147..=156, 261..=263, 368..=368];
pub const MID_BOS_EOS: usize = 500;
pub const MID_GENERAL: usize = 501;
pub const MID_NUMBER: usize = 452;
pub const MID_SMALL_NUMBER: usize = 361;

/// この値以下のスコアを持つエントリは無視する (`DicdataStore.threshold`)
const THRESHOLD: f32 = -17.0;
/// これより低い値 (-30 の旧字・異体字など) の語は `Elem::revived` でも戻さない。
const REVIVE_MIN: f32 = -20.0;
/// 戻した 1 字の語の値。1 字の語を捨てる境目 (`THRESHOLD` + 2)。
const REVIVED_SINGLE: f32 = THRESHOLD + 2.0;

/// 結合文字・正規化の影響を受けない (1 文字 = 1 grapheme、NFC で不変) と分かっている文字
fn is_simple_char(c: char) -> bool {
    let u = c as u32;
    u < 0x300 || (0x3041..=0x3096).contains(&u) || (0x30A1..=0x30FA).contains(&u) || (0x30FC..=0x30FF).contains(&u) || (0x4E00..=0x9FFF).contains(&u)
}

/// Swift の `String.count` (grapheme cluster 数)。かな・漢字・ASCII だけなら文字数と同じなので速い道を通す。
pub fn count_graphemes(s: &str) -> usize {
    // \r\n は 1 grapheme
    if s.chars().all(is_simple_char) && !s.contains('\r') {
        s.chars().count()
    } else {
        s.graphemes(true).count()
    }
}

/// Swift の `String` の ==/hash は正準等価で比べる (互換漢字 U+FA19 と U+795E は同じ文字列)。
/// 重複排除のキーはこの正規化 (NFC) した文字列を使う。
pub fn canonical_key(s: &str) -> String {
    if s.chars().all(is_simple_char) {
        s.to_string()
    } else {
        s.nfc().collect()
    }
}

/// 直前の語の右の連接 ID (`Elem::rcid`)。変換の左に置くと、先頭の語は BOS ではなくその語に続くものとして数えられる。
/// 品詞の分類番号で文字は含まないが、文脈の一部なのでログにもトレースにも出さない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rcid(pub usize);

/// 辞書の 1 要素。`ruby` はカタカナ。
#[derive(Debug, Clone)]
pub struct Elem {
    pub word: String,
    pub ruby: String,
    pub lcid: usize,
    pub rcid: usize,
    pub mid: usize,
    pub base: f32,
    /// `word.count` (grapheme 数)
    pub word_len: usize,
    /// `ruby.count` (grapheme 数)
    pub ruby_len: usize,
    /// `shouldBeRemoved(data:)` の結果 (value が固定なので作るときに決める)
    pub removed: bool,
    /// 打ち間違いを補正した語か (`ruby` は打った読みで、表記は辞書の語のまま。`kkc::typo`)
    pub typo: bool,
    /// `revived` で戻した語か。
    pub revived: bool,
}

impl Elem {
    pub fn new(word: String, ruby: String, lcid: usize, rcid: usize, mid: usize, base: f32) -> Self {
        let word_len = count_graphemes(&word);
        let ruby_len = if ruby == word { word_len } else { count_graphemes(&ruby) };
        let mut e = Self { word, ruby, lcid, rcid, mid, base, word_len, ruby_len, removed: false, typo: false, revived: false };
        e.removed = e.compute_removed();
        e
    }

    /// 打ち間違いを補正した語。辞書の語と同じ表記・品詞で、`typed` (打った読み) を ruby にして、value から `penalty` を引く。
    pub fn corrected(&self, typed: String, penalty: f32) -> Self {
        let mut e = Self::new(self.word.clone(), typed, self.lcid, self.rcid, self.mid, self.value() - penalty);
        e.typo = true;
        e
    }

    /// `removed` で捨てる語のうち、漢字で始まる語を使えるようにする (IME だけ)。辞書は頻度の分からない語に下限 (-18.2 付近) の値を付けていて、図形・夜 (ヨ)・端のような普通の語もそこにある。
    /// 使うのは審判が採点できるときだけ (`RustEngine::convert_inner`)。審判がなければ値で並べるしかなく、椴 のような語が とど の上に来る。
    /// 1 字の語は、捨てる境目の値にそろえる: 下限のままでは同音の語に負けて、審判にかかる経路に残らない。2 音以下の 2 字以上の語は、戻すと候補が増えるだけで打鍵は減らなかったので戻さない。
    /// 戻さない語なら `None`。
    pub fn revived(&self) -> Option<Self> {
        let single = self.word_len == 1;
        let usable = self.removed && self.value() >= REVIVE_MIN && (single || self.ruby_len >= 3) && self.word.starts_with(is_kanji);
        usable.then(|| Self { base: if single { REVIVED_SINGLE } else { self.base }, removed: false, revived: true, ..self.clone() })
    }

    /// `DicdataElement.value()`: `min(0, base + adjust)`。`adjust` は常に 0 なので持たない。
    pub fn value(&self) -> f32 {
        if self.base < 0.0 {
            self.base
        } else {
            0.0
        }
    }

    /// `DicdataStore.shouldBeRemoved(data:)`
    fn compute_removed(&self) -> bool {
        let d = self.value() - THRESHOLD;
        if d < 0.0 {
            return true;
        }
        let penalty = -2.0f32 / (self.word_len as f32);
        penalty < -d
    }

    /// BOS (始点)
    pub fn bos() -> Self {
        Self::new(String::new(), String::new(), CID_BOS, CID_BOS, MID_BOS_EOS, 0.0)
    }
}

/// 単語の種類 (`DicdataStore.wordTypes`): 3 = BOS/EOS, 0 = 前置, 1 = 内容, 2 = 後置
fn word_types() -> &'static [u8; 1320] {
    static TYPES: OnceLock<[u8; 1320]> = OnceLock::new();
    TYPES.get_or_init(|| {
        let mut t = [2u8; 1320];
        let in_range = |cid: usize, r: &[std::ops::Range<usize>]| r.iter().any(|x| x.contains(&cid));
        let inposition: [std::ops::Range<usize>; 6] = [561..868, 1283..1297, 1306..1310, 11..53, 555..557, 1281..1283];
        for (cid, slot) in t.iter_mut().enumerate() {
            *slot = if cid == CID_BOS || cid == CID_EOS {
                3
            } else if matches!(cid, 1315 | 6 | 557..=560) {
                0
            } else if in_range(cid, &inposition) || matches!(cid, 1314 | 3 | 2 | 4 | 5 | 1 | 9) {
                1
            } else {
                2
            };
        }
        t
    })
}

fn word_type(cid: usize) -> u8 {
    // 範囲外の ID は存在しないはずだが、パニックを避けて後置扱いにする
    word_types().get(cid).copied().unwrap_or(2)
}

/// 助詞・助動詞のような後置の語か (品詞 ID から)
pub fn is_postfix(cid: usize) -> bool {
    word_type(cid) == 2
}

/// ひらがな (U+3041..=U+309F)。
pub fn is_hiragana(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{309F}')
}

/// 漢字 (拡張 A を含む) と 々。
pub fn is_kanji(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9FFF}' | '々')
}

/// 助詞・助動詞か (品詞 ID から)。後置の語のうち、内容語の ID (561 以上) より前にあるもの。接尾辞と助数詞 (1297 以降) は含まない。
pub fn is_particle_or_auxiliary(cid: usize) -> bool {
    is_postfix(cid) && cid < 561
}

/// 名詞のあとに付く助詞か (品詞 ID から)。`is_postfix` は助動詞・接尾辞 (助数詞 1300 も) まで含むので、助詞だけを聞くときはこちら。
pub fn is_noun_particle(cid: usize) -> bool {
    NOUN_PARTICLE_CIDS.iter().any(|r| r.contains(&cid))
}

/// `DicdataStore.isClause`: 文節の境界か
pub fn is_clause(former: usize, latter: usize) -> bool {
    let latter_type = word_type(latter);
    if latter_type == 3 {
        return false;
    }
    let former_type = word_type(former);
    if former_type == 3 {
        return false;
    }
    if latter_type == 0 || latter_type == 1 {
        return former_type != 0;
    }
    false
}

/// `DicdataStore.includeMMValueCalculation`
pub fn include_mm_value_calculation(e: &Elem) -> bool {
    // 非自立動詞
    if (895..=1280).contains(&e.lcid) || (895..=1280).contains(&e.rcid) {
        return true;
    }
    // 非自立名詞
    if (1297..=1305).contains(&e.lcid) || (1297..=1305).contains(&e.rcid) {
        return true;
    }
    // 内容語かどうか
    word_type(e.lcid) == 1 || word_type(e.rcid) == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_types_follow_cid_tables() {
        assert_eq!(word_type(0), 3);
        assert_eq!(word_type(1316), 3);
        assert_eq!(word_type(6), 0);
        assert_eq!(word_type(558), 0);
        assert_eq!(word_type(1315), 0);
        assert_eq!(word_type(11), 1);
        assert_eq!(word_type(52), 1);
        assert_eq!(word_type(53), 2);
        assert_eq!(word_type(1288), 1);
        assert_eq!(word_type(1297), 2);
        assert_eq!(word_type(1314), 1);
        assert_eq!(word_type(7), 2);
    }

    #[test]
    fn clause_boundaries_follow_word_types() {
        // 内容語 -> 後置機能語 は文節の切れ目でない
        assert!(!is_clause(1288, 200));
        // 内容語 -> 内容語 は切れ目
        assert!(is_clause(1288, 1288));
        // 前置 -> 内容語 は切れ目でない
        assert!(!is_clause(6, 1288));
        // 後置 -> 内容語 は切れ目
        assert!(is_clause(200, 1288));
        // BOS / EOS はどちらに来ても切れ目でない
        assert!(!is_clause(0, 1288));
        assert!(!is_clause(1288, 1316));
    }

    #[test]
    fn include_mm_for_content_and_dependent_words() {
        let mk = |l, r| Elem::new("あ".into(), "ア".into(), l, r, 1, -5.0);
        assert!(include_mm_value_calculation(&mk(1288, 1288)));
        assert!(include_mm_value_calculation(&mk(900, 200)));
        assert!(include_mm_value_calculation(&mk(200, 1300)));
        assert!(!include_mm_value_calculation(&mk(200, 200)));
    }

    #[test]
    fn removal_follows_threshold_and_length_penalty() {
        let mk = |w: &str, v| Elem::new(w.into(), w.into(), 1, 1, 1, v);
        // 値が -17 以下は除く
        assert!(mk("あ", -17.5).removed);
        // d = 3, penalty = -2/1 = -2: -2 < -3 は偽 -> 残る
        assert!(!mk("あ", -14.0).removed);
        // d = 1 (v = -16), 1 文字: -2 < -1 は真 -> 除く
        assert!(mk("あ", -16.0).removed);
        // 同じ値でも 3 文字なら penalty = -0.667 で残る
        assert!(!mk("あいう", -16.0).removed);
    }

    #[test]
    fn 捨てた漢字の語だけを戻し_1字の語は境目の値にそろえる() {
        let mk = |w: &str, r: &str, v| Elem::new(w.into(), r.into(), 1, 1, 1, v).revived().map(|e| (e.removed, e.value()));
        assert_eq!(mk("図形", "ズケイ", -18.2), Some((false, -18.2)));
        assert_eq!(mk("夜", "ヨ", -18.2), Some((false, -15.0)));
        assert_eq!(mk("橋", "ハシ", -9.5), None, "捨てていない語は変えない");
        assert_eq!(mk("階", "ハシ", -30.0), None, "旧字などの値は戻さない");
        assert_eq!(mk("ズケイ", "ズケイ", -18.2), None, "かなの語は戻さない");
        assert_eq!(mk("世画", "ヨガ", -18.2), None, "2 音以下の 2 字の語は戻さない");
    }

    #[test]
    fn grapheme_count_handles_combining_marks() {
        assert_eq!(count_graphemes("かな"), 2);
        assert_eq!(count_graphemes("辻\u{E0100}"), 1);
        assert_eq!(count_graphemes("e\u{301}"), 1);
        assert_eq!(count_graphemes("a\r\nb"), 3);
        assert_eq!(count_graphemes("か\u{3099}"), 1);
    }

    #[test]
    fn canonical_key_unifies_compatibility_ideographs_and_combining_kana() {
        assert_eq!(canonical_key("\u{FA19}"), "\u{795E}");
        assert_eq!(canonical_key("か\u{3099}"), "が");
        assert_eq!(canonical_key("今日"), "今日");
    }
}
