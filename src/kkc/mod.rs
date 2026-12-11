//! azooKey 互換のかな漢字変換 (Swift 版 AzooKeyKanaKanjiConverter v0.11.2 の Rust 移植)。
//!
//! 辞書ファイル形式 (`dict` / `louds`)、ラティスと N-best Viterbi (`lattice`)、動的エントリ (`wise`)、
//! 候補の組み立て (`result`) を持つ。IME から使うのは `RustEngine`。
#![forbid(unsafe_code)]

pub mod check;
pub mod compare;
pub mod dict;
pub mod elem;
pub mod lattice;
pub mod live_backspace;
pub mod louds;
pub mod result;
mod implausible;
pub mod swap;
pub mod tail;
pub mod typo;
pub mod variants;
pub mod wise;

use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;

use crate::composer::CandidateEngine;
use crate::judge::Judged;

pub use dict::{DictError, Dictionary};
pub use result::Converted;

/// ラティスの保持数と文章全体の候補数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// 各ノードで保持する N-best の数
    pub n_best: usize,
    /// 文章全体を変換した候補の上限
    pub full: usize,
    /// この文字数 (カタカナ化した読み) 以下の読みでは `full` ではなく `DEFAULT_FULL_COUNT` を使う。
    /// 短い読みで全文候補を増やすと、複合語の切り分け (官時 艦時 ...) が並んで本物の同音語を押し出すため。
    pub short_reading: usize,
}

impl Limits {
    /// 読みの文字数 `len` のときの全文候補の上限。
    pub fn full_for(&self, len: usize) -> usize {
        if len <= self.short_reading {
            result::DEFAULT_FULL_COUNT.min(self.full)
        } else {
            self.full
        }
    }

    /// azooKey と同じ (本番の `ConvertRequestOptions.N_best` = 9、全文候補 5)。差分テストと計測用。
    pub const PARITY: Limits = Limits { n_best: 9, full: result::DEFAULT_FULL_COUNT, short_reading: 0 };
    /// IME 用。経路を多く残し、審判にかける全文候補を増やす。
    pub const IME: Limits = Limits { n_best: 30, full: 15, short_reading: 3 };
}

/// 審判で並べ替える先頭の候補数 (派生候補はこの外に足す)
const TOP_N: usize = 15;
/// IME に返す engine 候補の最大数。先頭 (TOP_N + 派生候補) の後ろに、読み全体を覆う候補だけを engine の順で足す
const MAX_SHOWN: usize = 30;

/// 候補一覧を開くときに足す、文節を差し替えた候補 (`swap`) の最大数。審判にかける数で、engine の value が高い順。
/// 8 と 24 は同じ結果で、4 では 9 文節のうち 1 文節少ない (dev の全文入力)。多くは表示に値しない合成なので、少ない方を採る。
const SWAP_MAX: usize = 4;

/// 辞書と辞書引きのメモ。コントローラ (入力クライアント) 間で共有する。
pub struct KkcCore {
    dict: Dictionary,
    cache: RefCell<lattice::LookupCache>,
    /// 変換間で使い回す regs のバッファ (`lattice::Scratch`)
    scratch: RefCell<lattice::Scratch>,
    /// 辞書にない語 (`dev_kana_words.txt` のカタカナ語と `extra_words.tsv` の読みつきの語)。`open` は空のまま (azooKey と同じ結果を保つ)。上限 (`Limits`) も `open` は PARITY、`open_with_config` は IME。
    extra: lattice::ExtraWords,
    /// 打ち間違いの補正。`open` は off (azooKey と同じ結果を保つ)、`open_with_config` は設定のとおり。
    typo: typo::Typo,
    limits: Limits,
    /// `suru_noun_rcid` の結果 (辞書は変わらないので 1 度だけ引く)。
    suru_noun: std::cell::OnceCell<Option<elem::Rcid>>,
}

impl KkcCore {
    /// 辞書だけで開く (差分テストや計測は辞書にないカタカナ語の影響を受けない)。
    pub fn open() -> Result<Self, DictError> {
        Self::open_with_extra(lattice::ExtraWords::default(), Limits::PARITY, false, typo::Typo::off())
    }

    /// 辞書にないカタカナ語の一覧 (設定の `dev_kana_words_path`) も使って開く。IME 本体用。
    pub fn open_with_config(config: &crate::config::Config) -> Result<Self, DictError> {
        Self::open_with_extra(lattice::ExtraWords::from_files(config.dev_kana_words_path.as_deref(), config.extra_words_path.as_deref()), Limits::IME, true, if config.typo_correction { typo::Typo::new(typo::rule::ALL) } else { typo::Typo::off() })
    }

    fn open_with_extra(extra: lattice::ExtraWords, limits: Limits, skip_symbols: bool, typo: typo::Typo) -> Result<Self, DictError> {
        let cache = if skip_symbols { lattice::LookupCache::skipping_symbols() } else { lattice::LookupCache::new() };
        Ok(Self { dict: Dictionary::open_default()?, cache: RefCell::new(cache), scratch: RefCell::new(lattice::Scratch::default()), extra, typo, limits, suru_noun: std::cell::OnceCell::new() })
    }

    /// 一覧の語を文字列で渡して開く (テスト用)。
    #[cfg(test)]
    pub fn open_with_words(words: &str) -> Result<Self, DictError> {
        Self::open_with_extra(lattice::ExtraWords::parse(words), Limits::PARITY, false, typo::Typo::off())
    }

    /// IME と同じに仮名の読みの記号語を変換から外して開く (テスト用。上限は IME)。
    #[cfg(test)]
    pub fn open_skipping_symbols() -> Result<Self, DictError> {
        Self::open_with_extra(lattice::ExtraWords::default(), Limits::IME, true, typo::Typo::off())
    }

    /// IME の上限で、打ち間違いの補正を `rules` で有効にして開く (テスト用)。
    #[cfg(test)]
    pub fn open_with_typo(rules: u32) -> Result<Self, DictError> {
        Self::open_with_extra(lattice::ExtraWords::default(), Limits::IME, true, typo::Typo::new(rules))
    }

    /// 上限を指定して開く (テスト用)。
    #[cfg(test)]
    pub fn open_with_limits(limits: Limits) -> Result<Self, DictError> {
        Self::open_with_extra(lattice::ExtraWords::default(), limits, false, typo::Typo::off())
    }

    #[cfg(test)]
    pub fn limits(&self) -> Limits {
        self.limits
    }

    #[cfg(test)]
    pub fn has_extra_words(&self) -> bool {
        !self.extra.is_empty()
    }

    /// 読みがそのまま辞書の見出しにあるか。トライを 1 本たどるだけで、ラティスは作らない。動的な語は見ない。
    pub fn has_reading(&self, hiragana: &str) -> bool {
        !self.headwords(&dict::to_katakana(hiragana)).is_empty()
    }

    /// その読みで始まる辞書の見出しがあるか (あぴー → アピール)。読みそのものが見出しでなくてもよい。動的な語は見ない。辞書が読めなければ false。
    pub fn has_reading_prefix(&self, hiragana: &str) -> bool {
        self.dict.has_reading_prefix(&dict::to_katakana(hiragana)).unwrap_or(false)
    }

    /// 「〜する」が続く名詞 (サ変名詞) の右の連接 ID。辞書の見出し「ヘンコウ」のうち、語が「変更」で value が最大の要素のもの。
    /// 英単語 (merge, commit) のあとの続きを、名詞のあととして変換するのに使う (`CandidateEngine::convert_after_english_head`)。引けなければ None。
    pub fn suru_noun_rcid(&self) -> Option<elem::Rcid> {
        *self.suru_noun.get_or_init(|| {
            let best = self.headwords("ヘンコウ").into_iter().filter(|e| e.word == "変更").max_by(|a, b| a.value.total_cmp(&b.value))?;
            Some(elem::Rcid(best.rcid as usize))
        })
    }

    /// カタカナの読み `katakana` で、表記が漢字 `kanji` 1 字の見出しが辞書にあるか。live 変換の Backspace が読みを切り分けるのに使う。
    pub fn has_kanji_reading(&self, katakana: &str, kanji: char) -> bool {
        let mut buf = [0u8; 4];
        let kanji: &str = kanji.encode_utf8(&mut buf);
        self.headwords(katakana).iter().any(|e| e.word == kanji)
    }

    /// カタカナの読みがちょうど一致する辞書の見出し。動的な語は見ない。辞書が読めなければ空。
    /// 記号語も含めて引く (`has_reading` の判定が、記号語しかない読みで変わらないように、変換の `skip_symbols` は効かせない)。
    fn headwords(&self, katakana: &str) -> Vec<dict::Entry> {
        self.dict.prefix_entries(katakana).map(|v| v.into_iter().filter(|e| e.ruby == katakana).collect()).unwrap_or_default()
    }

    /// 読み全体がちょうど `hiragana` の、仮名の読みの記号語 (`Entry::is_kana_symbol`)。辞書の value の高い順で、同じ表記は 1 つ。
    /// 変換からは外した語 (`skip_symbols`) を、Space の候補に出すために引く。ラティスは作らない。辞書が読めなければ空。
    pub fn symbol_words(&self, hiragana: &str) -> Vec<String> {
        let katakana = dict::to_katakana(hiragana);
        let mut found: Vec<dict::Entry> = self.dict.prefix_entries(&katakana).map(|v| v.into_iter().filter(|e| e.ruby == katakana && e.is_kana_symbol()).collect()).unwrap_or_default();
        found.sort_by(|a, b| b.value.total_cmp(&a.value));
        let mut out: Vec<String> = Vec::new();
        for e in found {
            if !out.contains(&e.word) {
                out.push(e.word);
            }
        }
        out
    }

    /// 読み全体を変換する。結果の全件 (`mainResults` / `firstClauseResults`)。毎回ラティスを作り直す。
    pub fn convert_all(&self, reading: &str) -> Converted {
        self.convert_all_open_tail(reading, None, None)
    }

    /// `left` は直前に確定した語の右の連接 ID。None なら文頭 (BOS) から始める (`convert_all` と同じ)。
    pub fn convert_all_open_tail(&self, reading: &str, open_from: Option<usize>, left: Option<elem::Rcid>) -> Converted {
        if reading.is_empty() {
            return Converted::default();
        }
        let katakana = dict::to_katakana(reading);
        let chars: Vec<char> = katakana.chars().collect();
        let mut scratch = self.scratch.borrow_mut();
        let mut lat = lattice::Lattice::build(&self.dict, &mut self.cache.borrow_mut(), &self.extra, &self.typo, &chars, &mut scratch);
        if let Some(left) = left {
            lat.start_after(left);
        }
        lat.run(&self.dict, self.limits.n_best, open_from);
        let converted = result::process(&self.dict, &lat, &katakana, self.limits.full_for(chars.len()));
        lat.recycle(&mut scratch);
        converted
    }
}

/// 辞書を開けなかったときに、次に開き直すまで空ける時間。コントローラ (入力クライアント) が増えるたびに
/// 開き直すと、辞書が無い環境で毎回ディスクを探しログを出すので、この間は結果 (失敗) を使い回す。
/// 辞書を入れ直したときは IME が再起動するので、長く空けても困らない。
const REOPEN_AFTER_FAILURE: std::time::Duration = std::time::Duration::from_secs(300);

/// 共有コアを持つ入れ物。失敗した時刻を覚え、`REOPEN_AFTER_FAILURE` の間は開き直さず、失敗のログは 1 度だけ。
struct CoreSlot<T> {
    core: Option<Rc<T>>,
    failed_at: Option<std::time::Instant>,
    logged: bool,
}

impl<T> CoreSlot<T> {
    const fn new() -> Self {
        Self { core: None, failed_at: None, logged: false }
    }

    fn get(
        &mut self,
        now: std::time::Instant,
        open: impl FnOnce() -> Result<T, String>,
        log: impl FnOnce(&str),
    ) -> Option<Rc<T>> {
        if self.core.is_none() {
            if let Some(failed) = self.failed_at {
                if now.saturating_duration_since(failed) < REOPEN_AFTER_FAILURE {
                    return None;
                }
            }
            match open() {
                Ok(core) => {
                    self.core = Some(Rc::new(core));
                    self.failed_at = None;
                }
                Err(e) => {
                    self.failed_at = Some(now);
                    if !std::mem::replace(&mut self.logged, true) {
                        log(&format!("dictionary unavailable; conversion falls back to kana: {e}"));
                    }
                    return None;
                }
            }
        }
        self.core.clone()
    }
}

thread_local! {
    static CORE: RefCell<CoreSlot<KkcCore>> = const { RefCell::new(CoreSlot::new()) };
}

/// スレッドごとの共有コア。開けなかったときは `None` (ログは 1 度だけ。再試行は `REOPEN_AFTER_FAILURE` 以上空ける)。
/// エンジンが `None` でも、composer はかな候補で変換を続けられる。
pub fn shared_core() -> Option<Rc<KkcCore>> {
    CORE.with(|c| {
        c.borrow_mut().get(
            std::time::Instant::now(),
            || KkcCore::open_with_config(crate::config::get()).map_err(|e| e.to_string()),
            crate::platform::log,
        )
    })
}

/// 全文候補の並べ替え。(文脈, 文字列, engine のスコア) -> 良い順の添字と合計、使えなければ `None`。本番は `judge::rerank`。
type Judge = fn(&str, &[&str], &[f32]) -> Option<Judged>;

/// 2 つの文の比較。(文脈, 文, 比べる文) -> 前者の対数尤度 - 後者の対数尤度、使えなければ `None`。本番は `judge::margin`。
type Compare = fn(&str, &str, &str) -> Option<f64>;

/// `prefers_text` が英語を選ぶのに要る、審判の対数尤度の差。
const MARGIN: f64 = 4.0;

/// `rejects_english` が日本語の読みを選ぶのに要る、審判の対数尤度の差 (読み - 英字)。
/// 測った範囲では、英語として打つ語 (issue, line, rename…) は差が -1.3 以上、日本語の文節 (imago, anode, kiwano…) は -3 以下に分かれた。
const VETO_MARGIN: f64 = 2.0;

/// Rust 実装のかな漢字変換エンジン。
pub struct RustEngine {
    core: Option<Rc<KkcCore>>,
    judge: Judge,
    compare: Compare,
    /// 審判に渡す文脈 (アプリで直前に確定した文字列)。メモリ上だけで、ログにも書かない。
    context: String,
    /// いまのアプリが英語を打つアプリか (`context::ContextStore::is_english_app`)。行頭でも審判に聞くかの判断に使う。
    english_app: bool,
    /// 直近の変換の revision と、返した候補ごとの `Candidate.data`。`words` が読む。
    last: Option<(u64, Vec<Vec<Rc<elem::Elem>>>)>,
    /// 直近の変換が数字経路で、返した第 1 候補が数字 + 助数詞 1 語だけのとき、その revision。`counter_follows_digits` が読む。
    counter_revision: Option<u64>,
    /// 直前に確定した文節 (最後の語の右の連接 ID と、読み・表記)。変換の左端に置く。メモリ上だけで、ログにも書かない。
    tail: Option<tail::Tail>,
    /// 直近の変換の先頭と全文経路。候補一覧を開くときの文節の差し替え (`swapped_candidates`) の元で、変換のたびに置き換わる。
    swap: Option<swap::Base>,
}

impl RustEngine {
    pub fn new() -> Self {
        Self { core: shared_core(), judge: crate::judge::rerank, compare: crate::judge::margin, context: String::new(), english_app: false, last: None, counter_revision: None, tail: None, swap: None }
    }

    #[cfg(test)]
    pub fn with_core(core: Rc<KkcCore>) -> Self {
        Self { core: Some(core), judge: crate::judge::rerank, compare: crate::judge::margin, context: String::new(), english_app: false, last: None, counter_revision: None, tail: None, swap: None }
    }

    /// 審判を差し替える (テスト用。実際の並べ替え経路を fake で通す)。
    #[cfg(test)]
    pub fn with_judge(mut self, judge: Judge) -> Self {
        self.judge = judge;
        self
    }

    /// 2 文の比較を差し替える (テスト用)。
    #[cfg(test)]
    pub fn with_compare(mut self, compare: Compare) -> Self {
        self.compare = compare;
        self
    }
}

/// `order` が `0..n` の並べ替えか (審判の返り値が壊れていても、候補が欠けたり重なったりしないように)。
fn is_permutation(order: &[usize], n: usize) -> bool {
    let mut seen = vec![false; n];
    order.len() == n && order.iter().all(|&k| k < n && !std::mem::replace(&mut seen[k], true))
}

/// 上位の全文候補から派生候補 (`variants`) を作り、最後の全文候補の直後に全文候補として足す。
/// 先頭の `top` (打ち切り済み) は動かさない。スコアは元の候補から `PENALTY` 引く。審判がなければ元の全文候補の後ろに並ぶ。
/// 読みが 〜なそう (+ 短い続き) で終わるときは、〜ない を変換して ない を なそう に替えた候補も足す (`nasou_candidates`)。
/// 戻り値は 〜なそう の動詞形 (すでにあるものも含む) の表記を、最優先の順に並べたもの (`promote_derived` が使う)。
/// `left` は全文候補と同じ左端。ない 変換のスコアが全文候補と同じ物差しで並ぶように、同じ連接 ID から変換する。
fn add_variants(core: &KkcCore, top: &mut Vec<result::Cand>, katakana: &str, trailing_punct: &str, left: Option<elem::Rcid>) -> Vec<String> {
    let full: Vec<usize> = (0..top.len()).filter(|&i| top[i].source == result::Source::Full).collect();
    let Some(&last_full) = full.last() else {
        return Vec::new();
    };
    // 派生候補の元にするのは打った読みどおりの候補だけ (打ち間違いの補正を使った候補からは作らない)
    let full_typed: Vec<usize> = full.iter().copied().filter(|&i| !top[i].is_corrected()).collect();
    let origins: Vec<&[Rc<elem::Elem>]> = full_typed.iter().take(variants::ORIGINS).map(|&i| top[i].data.as_slice()).collect();
    let mut exclude: HashSet<String> = top.iter().map(|c| c.text.replace('\u{1F}', "")).collect();
    let made = variants::generate(&origins, &exclude, &|ruby| core.headwords(ruby));
    let mut cands: Vec<result::Cand> = made
        .into_iter()
        .map(|(k, v)| {
            let value = top[full_typed[k]].value - variants::PENALTY;
            result::Cand::new(v.text, value, v.data, result::Source::Full)
        })
        .collect();
    exclude.extend(cands.iter().map(|c| c.text.replace('\u{1F}', "")));
    let (added, preferred) = nasou_candidates(core, katakana, trailing_punct, &exclude, left);
    cands.extend(added);
    top.splice(last_full + 1..last_full + 1, cands);
    preferred
}

/// 読みが 〜なそう (+ 続き) で終わるとき、同じ読みの なそう を ない にして変換し、動詞+ない の候補の ない を なそう に替える。
/// 辞書は 翁 (おきな) が 起き+な より強く、おきなそう の候補に 起きなそう が出ないため。エンジンの順位は変えず、審判が他の全文候補と並べる。
/// 該当する読みのときだけ余分に 1 回変換する。`MAX_VARIANTS` とは別枠なので他の派生に押し出されない。
/// 戻り値の 2 つ目は、動詞形の表記を ない 変換の順に並べたもの。`exclude` にある (エンジンがすでに出している) ものも含む。
fn nasou_candidates(core: &KkcCore, katakana: &str, trailing_punct: &str, exclude: &HashSet<String>, left: Option<elem::Rcid>) -> (Vec<result::Cand>, Vec<String>) {
    let Some((negative, tail)) = katakana.strip_suffix(trailing_punct).and_then(variants::nasou_split) else {
        return (Vec::new(), Vec::new());
    };
    let Some(punct_elems) = core.punct_elems(trailing_punct) else {
        return (Vec::new(), Vec::new());
    };
    let exclude: HashSet<String> = exclude.iter().filter_map(|t| t.strip_suffix(trailing_punct)).map(str::to_string).collect();
    let converted = core.convert_all_open_tail(&negative, None, left);
    let alt: Vec<(f32, &[Rc<elem::Elem>])> = converted
        .main
        .iter()
        .take(TOP_N)
        .filter(|c| c.source == result::Source::Full && !c.is_corrected())
        .take(variants::ORIGINS)
        .map(|c| (c.value, c.data.as_slice()))
        .collect();
    let lookup = |ruby: &str| core.headwords(ruby);
    let mut preferred: Vec<String> = variants::nasou_variants(&alt, tail, &HashSet::new(), variants::ORIGINS, &lookup).into_iter().map(|(_, v)| v.text).collect();
    let mut added: Vec<result::Cand> = variants::nasou_variants(&alt, tail, &exclude, variants::NASOU_MAX, &lookup)
        .into_iter()
        .map(|(score, v)| result::Cand::new(v.text, score - variants::PENALTY, v.data, result::Source::Full))
        .collect();
    for c in &added {
        if !preferred.contains(&c.text) {
            preferred.push(c.text.clone());
        }
    }
    added.iter_mut().for_each(|c| append_punct(core, c, trailing_punct, &punct_elems));
    preferred.iter_mut().for_each(|text| text.push_str(trailing_punct));
    (added, preferred)
}

/// 審判がないとき、補正した全文候補を、打った読みのままの候補より後ろに回す (正しく打った読みの並びを変えない)。後ろに回した候補の添字を返し、`ranked` からは外す。
/// 例外は、打った読みのままのどの候補よりも value が高い補正した候補で、先頭に置く (がこう -> 学校)。`allow_lead` が偽なら例外もない。
/// `ranked[j]` は j 番目の全文枠に入る候補の添字、`values` `corrected` は添字ごと。
fn demote_corrected(ranked: &mut Vec<usize>, values: &[f32], corrected: &[bool], allow_lead: bool) -> Vec<usize> {
    let best = ranked.iter().filter(|&&k| !corrected[k]).map(|&k| values[k]).fold(f32::NEG_INFINITY, f32::max);
    let leads = |k: usize| allow_lead && corrected[k] && values[k] > best;
    let mut kept: Vec<usize> = ranked.iter().copied().filter(|&k| leads(k)).collect();
    kept.extend(ranked.iter().copied().filter(|&k| !corrected[k]));
    let demoted = ranked.iter().copied().filter(|&k| corrected[k] && !leads(k)).collect();
    *ranked = kept;
    demoted
}

/// 〜なそう の動詞形 (`preferred`) がある読みで、先頭が動詞形でないとき、動詞形を先頭にする。
/// 審判は 翁草 > 起きなそう と見るが、〜なそう で終わる読みは動詞の否定の方が普通なので審判の上に置く。残りは今の並びのまま。
/// `ranked[j]` は j 番目の全文枠に入る候補の添字 (`texts` の添字)。審判があれば動詞形のうち審判の順で最初のもの、なければ `preferred` の順で最初のもの。
fn promote_derived(ranked: &mut Vec<usize>, texts: &[String], preferred: &[String], judged: bool) {
    let Some(&top) = ranked.first() else {
        return;
    };
    if preferred.is_empty() || preferred.contains(&texts[top]) {
        return;
    }
    let pick = if judged {
        ranked.iter().position(|&k| preferred.contains(&texts[k]))
    } else {
        preferred.iter().find_map(|p| texts.iter().position(|t| t == p)).and_then(|k| ranked.iter().position(|&r| r == k))
    };
    if let Some(p) = pick {
        let k = ranked.remove(p);
        ranked.insert(0, k);
    }
}

/// 先頭の後ろに、`rest` のうち読み全体を覆う候補 (語の読みをつないだものが `katakana` と一致) を engine の順で足す。
/// 表示が先頭や互いに重なるもの、ASCII だけのものは捨て、全体で `MAX_SHOWN` まで。先頭の一部だけを覆う候補は足さない (確定で残りの読みが消えるため)。審判にはかけない。
fn append_tail(top: &mut Vec<result::Cand>, rest: &[result::Cand], katakana: &str) {
    let mut seen: HashSet<String> = top.iter().map(|c| c.text.replace('\u{1F}', "")).collect();
    for cand in rest {
        if top.len() >= MAX_SHOWN {
            break;
        }
        let covers_all = !cand.is_corrected() && cand.ruby() == katakana;
        // ASCII だけ (server, VAN, @hotmail.com など) の候補は足さない。英単語は composer が loanwords.tsv から入れる。記号・絵文字は足す
        // (composer が emoji.tsv の絵文字を入れるときは、この後ろの複製を消して決まった位置に入れる)。
        let has_letter = !cand.text.is_ascii();
        if covers_all && has_letter && seen.insert(cand.text.replace('\u{1F}', "")) {
            top.push(cand.clone());
        }
    }
}

/// 数字を頭に付けて変換した結果から、数字をそのまま (11 のまま) 残した候補だけを残し、その数字を外す。数字だけの候補 (`11` の FirstClause) は外すと空になるので捨てる。
/// 数字は、数字だけの 1 語 (11 + 月) か、数字から始まる辞書の 1 語 (3つ) の頭。後者は全文の候補だけ残し (読みの一部だけの候補や、辞書外の 0ジ は頭に不要な つ / ジ を置く)、数字を除いた語に置き換えて辞書の値のまま使う。
/// 前者の候補は、引く値が候補ごとに違う (1(1295) は -10、1(1288) は -14) ので並べ直さない。後者は引いたあとの値でその間に差し込む。後者があれば true。
fn strip_digit_prefix(mut converted: Converted, digits: &str) -> (Converted, bool) {
    let prefix = tail::Prefix::digits(digits);
    let (mut cands, fused): (Vec<_>, Vec<_>) = std::mem::take(&mut converted.main).into_iter().filter_map(|c| strip_one(c, &prefix)).unzip();
    let has_fused = fused.contains(&true);
    if has_fused {
        let slots: Vec<usize> = (0..cands.len()).filter(|&i| cands[i].source == result::Source::Full).collect();
        let mut taken: Vec<Option<result::Cand>> = cands.into_iter().map(Some).collect();
        let mut take_where = |want: bool| -> VecDeque<result::Cand> { slots.iter().filter(|&&i| fused[i] == want).filter_map(|&i| taken[i].take()).collect() };
        let (mut with_start_word, mut with_digit_only_word) = (take_where(true), take_where(false));
        for &i in &slots {
            let word_first = match (with_start_word.front(), with_digit_only_word.front()) {
                (Some(w), Some(d)) => w.value > d.value,
                (w, _) => w.is_some(),
            };
            taken[i] = if word_first { with_start_word.pop_front() } else { with_digit_only_word.pop_front() };
        }
        cands = taken.into_iter().flatten().collect();
    }
    converted.main = cands;
    (converted, has_fused)
}

/// `strip_digit_prefix` の 1 件。数字を外した候補と、数字から始まる語を使ったか。数字だけの語は、その値を引く。
fn strip_one(c: result::Cand, prefix: &tail::Prefix<'_>) -> Option<(result::Cand, bool)> {
    let tail::Stripped { mut cand, removed, split } = tail::strip_prefix(c, prefix)?;
    if !split {
        cand.value -= removed.iter().map(|e| e.value()).sum::<f32>();
    }
    Some((cand, split))
}

/// 数字を頭に付けた変換のうち、数字だけの語 + 助数詞 (`elem::CID_COUNTER`) 1 語 (3 + 日、3 + 日 + 。) か、助数詞 + 助詞 (3 + 度 + に、3 + 時に の 1 語) で読み全体を置く全文候補の、数字を外した表記。
/// 助数詞のあとに助詞でない語が続く候補 (10 + 部 + ば) は数え方ではない。数字の語が数 (`CID_NUMBER`) かは決め手にならない: 数字は名詞に続いても数になる (10 + ばに = 10馬に)。
fn counter_texts(converted: &Converted, digits: &str) -> HashSet<String> {
    let is_counter = |c: &result::Cand| match c.data.as_slice() {
        [digit, rest @ ..] if digit.word == digits && digit.ruby == digits => match words_before_punct(rest) {
            [word] => word.lcid == elem::CID_COUNTER && (word.rcid == elem::CID_COUNTER || elem::is_noun_particle(word.rcid)),
            [word, particles @ ..] => word.lcid == elem::CID_COUNTER && word.rcid == elem::CID_COUNTER && particles.iter().all(|p| elem::is_noun_particle(p.lcid)),
            [] => false,
        },
        _ => false,
    };
    // 読み全体が助詞・助動詞 1 語 (3 + かも、3 + ては) にもなるなら、助詞付きの形 (3 + 日 + も、3 + 手 + は) は数え方としない: かも と打った人は 日も を求めていない。
    let whole_particle = converted.main.iter().any(|c| {
        c.source == result::Source::Full
            && matches!(c.data.as_slice(), [digit, rest @ ..] if digit.word == digits && digit.ruby == digits && matches!(words_before_punct(rest), [word] if elem::is_particle_or_auxiliary(word.lcid)))
    });
    let with_particle = |c: &result::Cand| matches!(c.data.as_slice(), [_, rest @ ..] if !matches!(words_before_punct(rest), [word] if word.rcid == elem::CID_COUNTER));
    let shown = |c: &result::Cand| c.text.strip_prefix(digits).map(|text| text.replace('\u{1F}', ""));
    converted.main.iter().filter(|c| c.source == result::Source::Full && is_counter(c) && !(whole_particle && with_particle(c))).filter_map(shown).collect()
}

const TRAILING_PUNCT: &str = "。、？！」』";

fn body_before_punct(reading: &str) -> Option<&str> {
    let body = reading.trim_end_matches(|c| TRAILING_PUNCT.contains(c));
    (body.len() < reading.len() && body.chars().next_back().is_some_and(variants::is_kana)).then_some(body)
}

impl KkcCore {
    fn punct_elems(&self, trailing_punct: &str) -> Option<Vec<Rc<elem::Elem>>> {
        trailing_punct.chars()
            .map(|c| {
                let word = c.to_string();
                self.headwords(&word)
                    .into_iter()
                    .filter(|e| e.word == word)
                    .map(|e| elem::Elem::new(e.word, e.ruby, usize::from(e.lcid), usize::from(e.rcid), usize::from(e.mid), e.value))
                    .filter(|e| !e.removed)
                    .max_by(|a, b| a.base.total_cmp(&b.base))
                    .map(Rc::new)
            })
            .collect()
    }
}

fn append_punct(core: &KkcCore, cand: &mut result::Cand, trailing_punct: &str, elems: &[Rc<elem::Elem>]) {
    cand.text.push_str(trailing_punct);
    for e in elems {
        if let Some(prev) = cand.data.last() {
            cand.value += core.dict.cc(prev.rcid, e.lcid);
        }
        cand.value += e.value();
        cand.ruby_count += e.ruby_len;
        cand.data.push(e.clone());
    }
}

impl Default for RustEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl RustEngine {
    /// 確定した文節 `tail` を、次の読みの頭に付けられるか。文脈がその表記で終わっているときだけ付ける。
    fn usable_prefix<'a>(&self, tail: &'a tail::Tail) -> Option<tail::Prefix<'a>> {
        let prefix = tail::Prefix::clause(tail.surface()?, tail.reading()?);
        self.context.ends_with(prefix.word).then_some(prefix)
    }

    /// いまの文脈で、読みの頭に付ける文節。数字で終わる文脈 (数字経路が優先) では無い。
    fn carried_prefix(&self) -> Option<tail::Prefix<'_>> {
        let tail = self.tail.as_ref()?;
        self.usable_prefix(tail).filter(|_| crate::context::trailing_digits(&self.context).is_empty())
    }

    /// 全文候補 (Full) だけを審判で並べ替え、それぞれ元の枠に入れ直す。審判が使えなければ engine の順。
    /// `last` も同じ並びで持つので、添字と語の情報はずれない。
    /// `tail` は読みの左隣の確定した文節。None なら文頭から変換する。`after_english_head` は英単語のあとの読み (`prune_implausible` が助詞の位置の 1 語の一覧も落とす)。
    fn convert_from(&mut self, revision: u64, hiragana: &str, tail: Option<&tail::Tail>, after_english_head: bool) -> Vec<String> {
        let Inner { entries, pool, start_rcid, lead } = self.convert_inner(hiragana, tail);
        let entries = prune_implausible(entries, hiragana, &dict::to_katakana(hiragana), after_english_head);
        self.counter_revision = entries.first().is_some_and(|e| e.counter).then_some(revision);
        // 文節の差し替え (`swap`) は候補一覧を開くときだけ作る。ここでは、先頭と全経路を持っておくだけ (キーごとに増える仕事はない)。
        self.swap = entries
            .first()
            // 頭を付けて変換したとき、先頭が pool にない (語を削った候補) なら差し替えの元にしない
            .filter(|e| lead.is_empty() || pool.iter().any(|c| c.text.replace('\u{1F}', "") == e.cand.text.replace('\u{1F}', "")))
            .filter(|e| e.cand.source == result::Source::Full && e.judge_total.is_some() && !e.cand.is_corrected() && !pool.is_empty())
            .map(|e| swap::Base { revision, best: e.cand.clone(), pool, start_rcid, lead, made: None });
        let texts: Vec<String> = entries.iter().map(|e| e.cand.text.replace('\u{1F}', "")).collect();
        self.last = Some((revision, entries.into_iter().map(|e| e.cand.data).collect()));
        texts
    }

    /// 間引く前の、表示順の候補と審判の合計。
    #[cfg(test)]
    fn convert_entries(&mut self, hiragana: &str, tail: Option<&tail::Tail>) -> Vec<Entry> {
        self.convert_inner(hiragana, tail).entries
    }

    /// `convert_from` の本体。間引く前の、表示順の候補と審判の合計、と、ラティスの全文経路 (数字経路では空)。
    fn convert_inner(&mut self, hiragana: &str, tail: Option<&tail::Tail>) -> Inner {
        let Some(core) = &self.core else {
            return Inner::default();
        };
        if hiragana.is_empty() {
            return Inner::default();
        }
        let body = body_before_punct(hiragana);
        let open_from = body.map(|b| b.chars().count());
        let digits = crate::context::trailing_digits(&self.context);
        // 直前の語の連接 ID は、文脈が数字で終わる間は使わない (数字経路が優先で、その外の変換とも揃える)。
        let left = tail.map(tail::Tail::rcid).filter(|_| digits.is_empty());
        let starts_with_kana = hiragana.chars().next().is_some_and(variants::is_kana);
        // 直前に確定した文節は、文脈がそれで終わっていて、読みがかなで始まるときだけ頭に付けて変換する。数字が先 (数字経路が優先)。
        let carried = tail.and_then(|t| self.usable_prefix(t)).filter(|_| digits.is_empty() && starts_with_kana);
        let mut converted = None;
        let mut carried_used = false;
        let mut has_digit_start_word = false;
        let mut counters = HashSet::new();
        if let Some(prefix) = &carried {
            let c = core.convert_carried(prefix, hiragana, open_from);
            if !c.main.is_empty() {
                converted = Some(c);
                carried_used = true;
            }
        }
        if !digits.is_empty() && starts_with_kana {
            // 直前に確定した数字 (同じ行) は読みの前に付けて変換し、候補から外す (11がつは -> 11月は)。
            let prefixed = format!("{digits}{hiragana}");
            let c = core.convert_all_open_tail(&prefixed, open_from.map(|n| n + digits.chars().count()), None);
            // 数字を取り除く前に、数字 + 助数詞 1 語の候補を控える (3 + 日)。3朝・3犬・3前 は助数詞でない。
            counters = counter_texts(&c, digits);
            let (c, fused) = strip_digit_prefix(c, digits);
            has_digit_start_word = fused;
            converted = Some(c).filter(|c| !c.main.is_empty());
        }
        // 数字経路と文節を頭に付けた変換では、読みそのまま (がつは / ガツハ) の候補と、1 語の同音語の候補が落ちるので、通常変換の全読み候補を末尾に補う。
        let plain = if converted.is_some() { Some(core.convert_all_open_tail(hiragana, open_from, left)) } else { None };
        let mut converted = converted.unwrap_or_else(|| core.convert_all_open_tail(hiragana, open_from, left));
        // 差し替えは数字経路以外 (数字経路の候補は数字を外してあり、始点の連接 ID も違う)。文節を頭に付けた変換の経路は、文節を外してあり、始点は文節の最後の語の rcid
        let pool = if plain.is_none() || carried_used { std::mem::take(&mut converted.pool) } else { Vec::new() };
        // 打ち間違いを補正した全文候補は別にして、打った読みのままの候補だけで main と同じ並びを作る。補正した候補は審判にかける枠として、その後ろに足す
        let (corrected, typed): (Vec<result::Cand>, Vec<result::Cand>) = std::mem::take(&mut converted.main).into_iter().partition(|c| c.source == result::Source::Full && c.is_corrected());
        converted.main = typed;
        let mut top: Vec<result::Cand> = converted.main[..converted.main.len().min(TOP_N)].to_vec();
        let katakana = dict::to_katakana(hiragana);
        let preferred = add_variants(core, &mut top, &katakana, body.map_or("", |b| &hiragana[b.len()..]), left);
        top.extend(corrected);
        let head_len = top.len();
        // 数字から始まる語の候補や、頭を付けた変換の候補が上限を使い切っても、読みそのまま (ひらがな、カタカナ) は候補に残す。
        if let Some(plain) = plain.as_ref().filter(|_| has_digit_start_word || carried_used) {
            let forms: Vec<result::Cand> = plain.main.iter().filter(|c| is_reading_text(&c.text, hiragana, &katakana)).cloned().collect();
            append_tail(&mut top, &forms, &katakana);
        }
        append_tail(&mut top, &converted.main[converted.main.len().min(TOP_N)..], &katakana);
        if let Some(plain) = &plain {
            append_tail(&mut top, &plain.main, &katakana);
        }
        let slots: Vec<usize> = (0..head_len).filter(|&i| top[i].source == result::Source::Full).collect();
        let texts: Vec<String> = slots.iter().map(|&i| top[i].text.replace('\u{1F}', "")).collect();
        let lead = if carried_used { carried.as_ref().map_or("", |p| p.word) } else { "" };
        let judge_texts: Vec<String> = texts.iter().map(|t| format!("{lead}{t}")).collect();
        let refs: Vec<&str> = judge_texts.iter().map(String::as_str).collect();
        let scores: Vec<f32> = slots.iter().map(|&i| top[i].value - core.typo.judge_penalty(top[i].data.iter().filter(|e| e.typo).count())).collect();
        let judge_context = &self.context[..self.context.len() - lead.len()];
        let judged = (self.judge)(judge_context, &refs, &scores).filter(|j| is_permutation(&j.order, slots.len()) && j.totals.len() == slots.len());
        let was_judged = judged.is_some();
        let (mut ranked, slot_totals) = match judged {
            Some(j) => (j.order, j.totals),
            None => ((0..slots.len()).collect(), Vec::new()),
        };
        let mut demoted = Vec::new();
        if !was_judged {
            let values: Vec<f32> = slots.iter().map(|&i| top[i].value).collect();
            let corrected: Vec<bool> = slots.iter().map(|&i| top[i].is_corrected()).collect();
            // 〜なそう の動詞形がある読みは、打った読みが正しい
            demoted = demote_corrected(&mut ranked, &values, &corrected, preferred.is_empty());
        }
        promote_derived(&mut ranked, &texts, &preferred, was_judged);
        // 全文枠の位置に並べ直す。後ろに回した候補が抜けた枠は詰める
        let mut kept = ranked.into_iter();
        let mut order: Vec<usize> = Vec::with_capacity(top.len() + demoted.len());
        for p in 0..top.len() {
            if slots.binary_search(&p).is_err() {
                order.push(p);
            } else if let Some(k) = kept.next() {
                order.push(slots[k]);
            }
        }
        order.extend(demoted.into_iter().map(|k| slots[k]));
        // 審判にかけた枠の合計。かけなかった枠 (先頭の全文以外) は持たない
        let mut totals: Vec<Option<f64>> = vec![None; top.len()];
        for (&i, &total) in slots.iter().zip(&slot_totals) {
            totals[i] = Some(total);
        }
        let mut top: Vec<Option<result::Cand>> = top.into_iter().map(Some).collect();
        let entries = order
            .into_iter()
            .filter_map(|i| {
                let cand = top[i].take()?;
                let counter = counters.contains(&cand.text.replace('\u{1F}', ""));
                Some(Entry { cand, judge_total: totals[i], counter })
            })
            .collect();
        Inner { entries, pool, start_rcid: left.map_or(0, |l| l.0), lead: lead.to_string() }
    }
}

/// `convert_inner` の結果。
#[derive(Default)]
struct Inner {
    /// 間引く前の、表示順の候補と審判の合計。
    entries: Vec<Entry>,
    /// ラティスの全文経路 (数字経路では空)。
    pool: Vec<result::Cand>,
    start_rcid: usize,
    /// 候補の前に付けて審判にかけた、確定した文節の表記 (頭を付けて変換したときだけ。それ以外は空)。
    lead: String,
}

/// 表示順の engine 候補 1 件。`judge_total` は審判にかけた全文候補の合計 (engine のスコア + 審判の対数尤度。打ち間違いを補正した語は `JUDGE_EXTRA` 分だけ低い)。
#[derive(Debug, Clone)]
struct Entry {
    cand: result::Cand,
    judge_total: Option<f64>,
    /// 数字経路の、数字 + 助数詞 1 語だけの候補か (`counter_texts`)。
    counter: bool,
}

/// 候補が読みそのまま (ひらがな、カタカナ) か。
fn is_reading_text(text: &str, hiragana: &str, katakana: &str) -> bool {
    let text = text.replace('\u{1F}', "");
    text == hiragana || text == katakana
}

/// 表示順の先頭からこの件数は、広い差 (`PRUNE_TOP_JUDGE_GAP`) の短い語の差し替えでなければ落とさない (審判が最上位に置いたものと、その次点)。先頭の 1 件は常に残す
const PRUNE_KEEP: usize = 3;
/// 文節の差し替えは、審判の合計が差し替え前の先頭の候補よりこれ以上低いものを出さない (手で付けた 356 の一覧で、差が 30 以上の差し替えは 148 件中、自然なもの G が 6 件、残りは不自然)。
const SWAP_JUDGE_GAP: f64 = 30.0;
/// 差し替えた文節に、先頭の候補にない短い語 (`short_words`) があるときの差。短い語の差し替えは同音の 1 字に替えただけの候補が多いので狭い。
const SWAP_SHORT_JUDGE_GAP: f64 = 22.0;
/// 2 位・3 位 (`PRUNE_KEEP` の内側) の、短い語を差し替えた候補を落とす差。それより内側の候補は 12 では 3 割の自然な表記違いを失うので広くとる。
const PRUNE_TOP_JUDGE_GAP: f64 = 22.0;
/// 助詞の位置に 1 音の語を書いた候補 (`implausible::writes_function_as_content`) を落とすのは、審判の合計が先頭よりこれ以上低いときだけ。
const SLOT_JUDGE_GAP: f64 = 12.0;
/// 漢字 1 字の語 2 つに割った候補 (`implausible::splits_word_into_kanji`) も同じ。
const PAIR_JUDGE_GAP: f64 = 20.0;
/// 審判の合計が最良の全文候補よりこれ以上低い、短い漢字語を含む合成候補は落とす (対数尤度の差 12 は、確からしさが 16 万分の 1)
const PRUNE_JUDGE_GAP: f64 = 12.0;
/// 短い漢字語を含まない合成候補 (内容語がどれも 3 音以上) は、稀な語でも実在することが多い (較正します、鍼灸連絡して) ので、もっと離れるまで残す
const PRUNE_JUDGE_GAP_LONG: f64 = 35.0;
/// 審判が動かなかったとき、または審判にかけていない合成候補は、engine の value が最良の全文候補よりこれ以上低いものを落とす
const PRUNE_VALUE_GAP: f64 = 15.0;
/// 読みがこの音数以下の漢字・数字の語は「短い語」。同音の語を差し替えただけの候補 (賈詡にします、偈っしょ、八畝第) はこれを含む
const SHORT_RUBY: usize = 2;
/// 末尾の `。、？！」』` (`append_punct` が足した語) を除いた語。
fn words_before_punct(data: &[Rc<elem::Elem>]) -> &[Rc<elem::Elem>] {
    let n = data.iter().rposition(|e| !e.ruby.chars().all(|c| TRAILING_PUNCT.contains(c))).map_or(0, |p| p + 1);
    &data[..n]
}

/// 読みが 2 音以下で、表記が漢字・数字・英字・カタカナを含む語、または 2 拍以下 (拗音は前の字と合わせて 1 拍) で読む漢字 1 字の語 (ひらがなだけの語と記号は含まない。し・ます・を・にします のような機能語や 、 は短い語ではない)。
/// 拍で数える 1 字の語は音読み (強 供 教) を含み、3 拍の訓読み (兎 うさぎ、迎 むかえ、頭 あたま) を含まない。
fn is_short_word(e: &elem::Elem) -> bool {
    let kana_only = e.word.chars().all(elem::is_hiragana);
    let morae = e.ruby.chars().filter(|c| !matches!(c, 'ャ' | 'ュ' | 'ョ')).count();
    (e.ruby_len <= SHORT_RUBY && e.word.chars().any(char::is_alphanumeric) && !kana_only) || (e.word_len == 1 && morae <= SHORT_RUBY && e.word.chars().all(elem::is_kanji))
}

/// 短い語の (読みの先頭からの音数, 表記)。同じ位置に同じ語があるかで、最良の候補と見比べる。
fn short_words(words: &[Rc<elem::Elem>]) -> Vec<(usize, &str)> {
    let mut at = 0;
    let mut found = Vec::new();
    for w in words {
        if is_short_word(w) {
            found.push((at, w.word.as_str()));
        }
        at += w.ruby_len;
    }
    found
}

/// 明らかに違う候補を表示から外す。外すのは句読点を除いて 2 語以上でできた合成候補だけで、次は残す。
/// 先頭の `PRUNE_KEEP` 件、1 語で読み全体を覆う候補 (同音語の一覧は読みが 1 語のときの正解そのもの。`kaku.` の 各。 も同じ)、`Additional`、読みそのままのひらがな・カタカナ (出どころが全文でも `Additional` でも。`append_tail` は同じ表示の複製を捨てるので、ひらがなが全文候補として残っていることがある)。
/// 先頭の候補と形を比べて落とすもの (結合文字の濁点、助詞の位置に書いた 1 音の内容語、漢字 1 字の語を並べて割った語) は `implausible`。2 位・3 位は、短い語を差し替えて審判の合計が `PRUNE_TOP_JUDGE_GAP` 離れたものだけ落とす。
/// 審判の合計が使える候補は最良の全文候補と比べる。差の上限は、最良の候補にない短い語 (同じ位置に同じ語がない。`ほんをこうせいします` の 本 は最良にもあるので数えない) を含めば `PRUNE_JUDGE_GAP`、含まなければ `PRUNE_JUDGE_GAP_LONG`。
/// 審判が動いたのに合計を持たない合成候補 (tail の語句候補、先頭の FirstClause) は、そういう短い語を含まず engine の value が `PRUNE_VALUE_GAP` 以内のものだけ残す。
/// 審判が動かなかったとき (読み込み中・失敗) は、すべて engine の value を `PRUNE_VALUE_GAP` で比べる。
fn prune_implausible(entries: Vec<Entry>, hiragana: &str, katakana: &str, after_english_head: bool) -> Vec<Entry> {
    let full = || entries.iter().filter(|e| e.cand.source == result::Source::Full);
    let best_total = full().filter_map(|e| e.judge_total).fold(f64::NEG_INFINITY, f64::max);
    let judged = best_total.is_finite();
    let best_value = full().map(|e| f64::from(e.cand.value)).fold(f64::NEG_INFINITY, f64::max);
    let best = full().filter(|e| e.judge_total.is_some()).max_by(|a, b| a.judge_total.partial_cmp(&b.judge_total).unwrap_or(std::cmp::Ordering::Equal)).or_else(|| full().next());
    let best_short = best.map(|e| short_words(words_before_punct(&e.cand.data))).unwrap_or_default();
    let first = entries.first().filter(|e| e.cand.source == result::Source::Full).map(|e| e.cand.data.as_slice());
    let keep: Vec<bool> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let words = words_before_punct(&e.cand.data);
            let plain = e.cand.source == result::Source::Additional || is_reading_text(&e.cand.text, hiragana, katakana);
            if i > 0 {
                // 結合文字の濁点・半濁点が付いた候補 (の゙) は、辞書の異体で誰も書かない。
                if e.cand.text.contains(['\u{3099}', '\u{309A}']) {
                    return false;
                }
                // 先頭の候補と形を比べる (`implausible`): 順位によらず落とす。1 語の一覧 (の -> 野 乃) は、英単語のあとの助詞 (Git野) のときだけ。
                // 審判の合計が先頭に近いもの (田舎出の人、西川) は、実在の語のことが多いので残す。合計のない候補は形だけで決める。
                let total_gap = e.judge_total.map(|t| best_total - t);
                let slot = |f: &[Rc<elem::Elem>]| (words.len() > 1 || after_english_head) && total_gap.is_none_or(|g| g >= SLOT_JUDGE_GAP) && implausible::writes_function_as_content(&e.cand.data, f);
                let split = |f: &[Rc<elem::Elem>]| total_gap.is_none_or(|g| g >= PAIR_JUDGE_GAP) && implausible::splits_word_into_kanji(&e.cand.data, f);
                if !plain && first.is_some_and(|f| slot(f) || split(f)) {
                    return false;
                }
            }
            if words.len() <= 1 || plain {
                return true;
            }
            let swapped = short_words(words).iter().any(|w| !best_short.contains(w));
            if i < PRUNE_KEEP {
                // 2 位・3 位は、短い語を差し替えただけで審判の合計が大きく離れたものだけ落とす。
                return i == 0 || !swapped || e.judge_total.is_none_or(|total| total >= best_total - PRUNE_TOP_JUDGE_GAP);
            }
            let near_value = f64::from(e.cand.value) >= best_value - PRUNE_VALUE_GAP;
            match e.judge_total {
                Some(total) => total >= best_total - if swapped { PRUNE_JUDGE_GAP } else { PRUNE_JUDGE_GAP_LONG },
                None if judged => !swapped && near_value,
                None => near_value,
            }
        })
        .collect();
    entries.into_iter().zip(keep).filter_map(|(e, k)| k.then_some(e)).collect()
}

impl CandidateEngine for RustEngine {
    /// 組成の先頭の読み。直前に確定した語 (`set_context` の連接 ID) の続きとして変換する。
    fn convert(&mut self, revision: u64, hiragana: &str) -> Vec<String> {
        let tail = self.tail.clone();
        self.convert_from(revision, hiragana, tail.as_ref(), false)
    }

    /// 英単語や固定した語のあとの読み。直前に確定した語の続きではないので、連接 ID を使わず文頭から変換する。
    fn convert_after_head(&mut self, revision: u64, hiragana: &str) -> Vec<String> {
        self.convert_from(revision, hiragana, None, false)
    }

    /// 英単語のあとの読み。英単語を名詞と見なし、その右の連接 ID (`KkcCore::suru_noun_rcid`) の続きとして変換する (merge + した → mergeした)。引けなければ `convert_after_head` と同じ。
    fn convert_after_english_head(&mut self, revision: u64, hiragana: &str) -> Vec<String> {
        let left = self.core.as_ref().and_then(|core| core.suru_noun_rcid()).map(tail::Tail::after);
        self.convert_from(revision, hiragana, left.as_ref(), true)
    }

    fn cancel(&mut self) {
        self.last = None;
        self.counter_revision = None;
        self.swap = None;
    }

    /// 直近の変換 (`revision`) の先頭の 1 文節を別の全文経路の文節に替えた候補を、`last` の後ろに足して (添字, 表記) で返す。候補一覧を開くときだけ呼ぶ。
    /// `shown` は一覧に入れる表記の全部で、先頭の候補 (直近の変換が返した第 1 候補) を含まなければ何も返さない (英単語が前に付く、矢印の置き換えなど、一覧が変換結果そのままでないとき)。
    /// 重複は `swap::key` (全角半角を揃える) で見る。並びは審判の合計の高い順。合計が先頭より `SWAP_JUDGE_GAP` (短い語を差し替えたものは `SWAP_SHORT_JUDGE_GAP`) 以上低いもの、助詞の位置の 1 音の語や漢字 1 字の語 2 つに割ったもの (`implausible`) は出さない。審判が使えなければ何も返さない。
    fn swapped_candidates(&mut self, revision: u64, shown: &[String]) -> Vec<(usize, String)> {
        let (Some(core), Some(base), Some((last_revision, data))) = (&self.core, self.swap.as_mut(), self.last.as_mut()) else {
            return Vec::new();
        };
        if base.revision != revision || *last_revision != revision {
            return Vec::new();
        }
        if let Some(made) = &base.made {
            return made.clone();
        }
        let best_text = base.best.text.replace('\u{1F}', "");
        let mut made: Vec<(usize, String)> = Vec::new();
        if shown.contains(&best_text) {
            let seen: HashSet<String> = shown.iter().map(|t| swap::key(t)).collect();
            let cands = swap::swapped(&core.dict, base, &seen, SWAP_MAX);
            if !cands.is_empty() {
                let mut texts: Vec<String> = vec![best_text];
                texts.extend(cands.iter().map(|c| c.text.replace('\u{1F}', "")));
                let judge_texts: Vec<String> = texts.iter().map(|t| format!("{}{t}", base.lead)).collect();
                let refs: Vec<&str> = judge_texts.iter().map(String::as_str).collect();
                let mut scores: Vec<f32> = vec![base.best.value];
                scores.extend(cands.iter().map(|c| c.value));
                let judge_context = self.context.strip_suffix(base.lead.as_str()).unwrap_or(&self.context);
                let judged = (self.judge)(judge_context, &refs, &scores).filter(|j| is_permutation(&j.order, texts.len()) && j.totals.len() == texts.len());
                if let Some(j) = judged {
                    let floor = j.totals[0] - SWAP_JUDGE_GAP;
                    let short_floor = j.totals[0] - SWAP_SHORT_JUDGE_GAP;
                    let best_short = short_words(words_before_punct(&base.best.data));
                    let mut keep: Vec<(f64, result::Cand)> = cands
                        .into_iter()
                        .zip(j.totals[1..].iter().copied())
                        .filter(|(c, t)| *t >= floor && (*t >= short_floor || !short_words(words_before_punct(&c.data)).iter().any(|w| !best_short.contains(w))))
                        .filter(|(c, t)| {
                            let gap = j.totals[0] - t;
                            let slot = gap >= SLOT_JUDGE_GAP && implausible::writes_function_as_content(&c.data, &base.best.data);
                            let split = gap >= PAIR_JUDGE_GAP && implausible::splits_word_into_kanji(&c.data, &base.best.data);
                            !slot && !split
                        })
                        .map(|(c, t)| (t, c))
                        .collect();
                    keep.sort_by(|a, b| b.0.total_cmp(&a.0));
                    for (_, cand) in keep {
                        made.push((data.len(), cand.text.replace('\u{1F}', "")));
                        data.push(cand.data);
                    }
                }
            }
        }
        base.made = Some(made.clone());
        made
    }

    fn set_context(&mut self, context: &str, tail: Option<tail::Tail>, english_app: bool) {
        self.context.clear();
        self.context.push_str(context);
        self.tail = tail;
        self.english_app = english_app;
    }

    fn counter_follows_digits(&self, revision: u64) -> bool {
        self.counter_revision == Some(revision)
    }

    fn carried_kana(&self) -> usize {
        self.carried_prefix().map_or(0, |p| p.ruby.chars().count())
    }

    fn digits_precede(&self) -> bool {
        !crate::context::trailing_digits(&self.context).is_empty()
    }

    fn has_reading(&self, hiragana: &str) -> bool {
        self.core.as_ref().is_some_and(|core| core.has_reading(hiragana))
    }

    fn has_reading_prefix(&self, hiragana: &str) -> bool {
        self.core.as_ref().is_some_and(|core| core.has_reading_prefix(hiragana))
    }

    fn has_dictionary(&self) -> bool {
        self.core.is_some()
    }

    fn symbols_for(&self, hiragana: &str) -> Vec<String> {
        let Some(core) = self.core.as_ref() else { return Vec::new() };
        // 末尾の 。、？！」』 は変換と同じ規則で外し、記号語の後ろに付け直す (kakko. -> ()。)。
        let body = body_before_punct(hiragana).unwrap_or(hiragana);
        let punct = &hiragana[body.len()..];
        core.symbol_words(body).into_iter().map(|w| format!("{w}{punct}")).collect()
    }

    /// 文脈の今の行 (最後の改行より後ろ) の末尾 (空白を除く) が ASCII のときだけ審判に聞く。文脈なしや日本語の文脈では、日本語として自然な語 (more → 漏れ) も
    /// 差が余裕を超えるので英語にしない。`claude ` のあとの code は 6.7、文脈なしの more は 7.2 で、差だけでは分けられない。
    /// 英語を打つアプリでは、行頭 (空の行・インデントだけ) でも聞く。行の途中が日本語のときは聞かない。
    /// 審判が使えない・失敗したときは false (engine の順のまま)。
    fn prefers_text(&mut self, text: &str, over: &str) -> bool {
        (crate::context::ends_ascii(&self.context) || (self.english_app && crate::context::at_line_start(&self.context)))
            && (self.compare)(&self.context, text, over).is_some_and(|diff| diff >= MARGIN)
    }

    /// 英字より読みの方が文として自然か。審判が使えない・失敗したときは false (英語のまま)。
    fn rejects_english(&mut self, raw: &str, reading: &str) -> bool {
        (self.compare)(&self.context, raw, reading).is_some_and(|diff| diff <= -VETO_MARGIN)
    }

    fn words(&self, revision: u64, index: usize) -> Option<Vec<(String, String)>> {
        let (r, candidates) = self.last.as_ref()?;
        if *r != revision {
            return None;
        }
        Some(candidates.get(index)?.iter().map(|e| (e.word.clone(), e.ruby.clone())).collect())
    }

    fn has_kanji_reading(&self, katakana: &str, kanji: char) -> bool {
        self.core.as_ref().is_some_and(|core| core.has_kanji_reading(katakana, kanji))
    }

    fn committed_tail(&self, revision: u64, index: usize, committed: &str) -> Option<tail::Tail> {
        let (r, candidates) = self.last.as_ref()?;
        let data = candidates.get(index).filter(|_| *r == revision)?;
        let surface: String = data.iter().map(|e| e.word.replace('\u{1F}', "")).collect();
        (!surface.is_empty() && committed.ends_with(&surface)).then(|| tail::from_committed(data)).flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn with_ctx(context: &str, reading: &str) -> (RustEngine, Vec<String>) {
        let mut e = RustEngine::with_core(Rc::new(KkcCore::open().unwrap())).with_judge(no_judge);
        e.set_context(context, None, false);
        let c = e.convert(1, reading);
        (e, c)
    }

    /// IME と同じ設定 (打ち間違いの補正あり) の engine。
    fn with_ime_ctx(context: &str, reading: &str) -> Vec<String> {
        let mut e = RustEngine::with_core(Rc::new(KkcCore::open_with_config(crate::config::get()).unwrap())).with_judge(no_judge);
        e.set_context(context, None, false);
        e.convert(1, reading)
    }

    #[test]
    fn digits_before_the_reading_help_the_engine_and_are_not_in_candidates() {
        let (e, c) = with_ctx("11", "がつは");
        assert_eq!(c[0], "月は", "{c:?}");
        let i = index_of(&c, "月は");
        let w = e.words(1, i).unwrap();
        assert_eq!(w, vec![("月".to_string(), "ガツ".to_string()), ("は".to_string(), "ハ".to_string())]);
        assert_eq!(with_ctx("/goal 11", "がつは").1[0], "月は");
        assert_eq!(with_ctx("テスト11", "がつは").1[0], "月は");
        assert_eq!(with_ctx("11", "こ").1[0], "個");
        assert_eq!(with_ctx("11", "がつは。").1[0], "月は。");
        assert!(c.iter().all(|t| !t.is_empty()), "{c:?}");
        assert!(with_ctx("15", "じ").1.iter().all(|t| !t.is_empty()));
        // 読みそのままとカタカナは数字経路でも選べる。
        assert!(c.contains(&"がつは".to_string()) && c.contains(&"ガツハ".to_string()), "{c:?}");
    }

    #[test]
    fn a_dictionary_word_that_starts_with_the_digits_is_kept_without_them() {
        // 辞書の 3つ / 3つの は 1 語で数字から始まる。数字を除いた つ / つの が、数字と語を分けた 3 + ツ より先に来る。
        let (e, c) = with_ctx("3", "つ");
        assert_eq!(c[0], "つ", "{c:?}");
        // 数字から始まる語の候補が多くても、読みそのままとカタカナは候補に残る。
        let c = with_ime_ctx("3", "ついじょう");
        assert!(c.contains(&"ついじょう".to_string()) && c.contains(&"ツイジョウ".to_string()), "{c:?}");
        assert_eq!(e.words(1, 0).unwrap(), vec![("つ".to_string(), "ツ".to_string())]);
        assert_eq!(with_ctx("3", "つの").1[0], "つの");
        assert_eq!(with_ctx("9", "つ").1[0], "つ");
        // 全文の候補だけ: 読みの一部だけの つ (3つ + め の 3つ) や、辞書にない 0ジ を先頭に残さない。
        let c = with_ctx("3", "つめ").1;
        assert_eq!(c[0], "つ目", "{c:?}");
        assert!(!c.contains(&"つ".to_string()), "{c:?}");
        let c = with_ctx("0", "じ").1;
        assert!(index_of(&c, "時") < index_of(&c, "ジ"), "{c:?}");
    }

    /// IME と同じ設定の engine で `reading` を変換し、返した第 1 候補が数字 + 助数詞かを聞く。
    fn counter_first(context: &str, reading: &str, judge: Judge) -> bool {
        let mut e = RustEngine::with_core(Rc::new(KkcCore::open_with_config(crate::config::get()).unwrap())).with_judge(judge);
        e.set_context(context, None, false);
        e.convert(1, reading);
        e.counter_follows_digits(1)
    }

    #[test]
    fn the_engine_says_when_it_shows_a_counter_after_the_digits() {
        // 数字 + 助数詞 (3 + にち = 日) は true、名詞 (3 + あさ、10 + ばに = 10馬に) と数字が直前にないときは false。後ろの句読点は数えない。
        for (context, reading) in [("3", "にち"), ("10", "ねん"), ("5", "ふん"), ("3", "いえ"), ("3", "にち。"), ("5", "ふん、")] {
            assert!(counter_first(context, reading, no_judge), "{context}{reading}");
        }
        for (context, reading) in [("3", "あさ"), ("3", "いぬ"), ("10", "ばに"), ("", "にち"), ("3", "かも")] {
            assert!(!counter_first(context, reading, no_judge), "{context}{reading}");
        }
        // 助数詞のあとに助詞が付く (3 + 度 + に、3 + 時に の 1 語) 第 1 候補も数え方。助詞でない語が続く、助詞だけ (3 + に)、助数詞でない名詞 + 助詞 (10 + 馬 + に) は違う。
        for (context, reading) in [("3", "どに"), ("3", "いに"), ("3", "じに"), ("3", "どに。")] {
            assert!(counter_first(context, reading, no_judge), "{context}{reading}");
        }
        for (context, reading) in [("3", "ひに"), ("3", "とに")] {
            assert!(!counter_first(context, reading, no_judge), "{context}{reading}");
        }
        // 時に は 1 語 (左が助数詞、右が助詞)。審判が先頭にしたときに数え方になる。
        assert!(counter_first("3", "じに", prefer_toki_ni));
        // 読み全体が助詞 1 語にもなる かも は、審判が 日も を先頭にしても数え方としない。
        assert!(!counter_first("10", "かも", prefer_ka_mo));
        // 判断するのは、並べ替えのあとに返す第 1 候補。審判が助数詞でない候補を先頭にしたときは false。
        assert!(!counter_first("3", "にち", reverse_judge));
        // revision が違えば false。
        let mut e = RustEngine::with_core(Rc::new(KkcCore::open_with_config(crate::config::get()).unwrap())).with_judge(no_judge);
        e.set_context("3", None, false);
        e.convert(1, "にち");
        assert!(!e.counter_follows_digits(2));
    }

    #[test]
    fn digits_not_at_the_end_of_the_current_line_are_ignored() {
        assert_eq!(with_ctx("", "がつは").1[0], "がつは");
        assert_eq!(with_ctx("11\n", "がつは").1[0], "がつは");
        assert_eq!(with_ctx("11 ", "がつは").1[0], "がつは");
    }

    #[test]
    fn digits_are_not_applied_to_a_non_kana_start() {
        assert_eq!(with_ctx("3", "。").1, with_ctx("", "。").1);
    }

    fn engine() -> RustEngine {
        RustEngine::with_core(Rc::new(KkcCore::open().unwrap()))
    }

    fn ime_engine() -> RustEngine {
        RustEngine::with_core(Rc::new(KkcCore::open_skipping_symbols().unwrap())).with_judge(no_judge)
    }

    fn is_symbol_only(text: &str) -> bool {
        let t = text.replace('\u{1F}', "");
        !t.is_empty() && !t.chars().any(char::is_alphanumeric)
    }

    #[test]
    fn a_kana_reading_converts_to_characters_not_symbols() {
        for reading in ["かっこ", "かける", "ばつ", "やじるし", "かっことじ", "かっこをとじる"] {
            let shown = ime_engine().convert(1, reading);
            assert!(!shown.is_empty(), "{reading}");
            assert!(shown.iter().all(|t| !is_symbol_only(t)), "{reading}: {shown:?}");
        }
        assert_eq!(ime_engine().convert(1, "かっこ")[0], "カッコ");
    }

    #[test]
    fn the_symbols_stay_reachable_as_symbol_words() {
        let core = KkcCore::open_skipping_symbols().unwrap();
        let words = core.symbol_words("かっこ");
        for want in ["（）", "「」", "()"] {
            assert!(words.iter().any(|w| w == want), "{want}: {words:?}");
        }
        assert!(core.symbol_words("かける").contains(&"×".to_string()));
        assert!(words.iter().all(|w| is_symbol_only(w)));
        assert_eq!(words.iter().collect::<std::collections::HashSet<_>>().len(), words.len(), "同じ表記は 1 つ");
        assert!(core.symbol_words("えがお").contains(&"(^o^)".to_string()), "英字の入った顔文字も記号語");
        let kaomoji = core.symbol_words("かおもじ");
        assert!(kaomoji.iter().any(|w| w == "(^ー^)") && kaomoji.iter().any(|w| w == "(-人-)"), "ー や 人 の入った顔文字も記号語");
        assert!(!kaomoji.iter().any(|w| w == "ノ"), "仮名だけの語は記号語にしない");
        assert!(core.symbol_words("きょう").is_empty());
        assert_eq!(ime_engine().symbols_for("かっこ"), words);
    }

    #[test]
    fn typed_symbols_convert_as_with_the_symbol_words_kept() {
        let mut e = ime_engine();
        let mut same_limits = RustEngine::with_core(Rc::new(KkcCore::open_with_limits(Limits::IME).unwrap())).with_judge(no_judge);
        for reading in ["->", "!", "(", "「」", "！？", "。", "1。"] {
            let want = same_limits.convert(1, reading);
            assert_eq!(e.convert(1, reading), want, "{reading}");
        }
    }

    #[test]
    fn symbol_words_are_added_after_the_engine_candidates_and_keep_everything_else_in_place() {
        use crate::composer::{Composer, Source};
        let core = Rc::new(KkcCore::open_skipping_symbols().unwrap());
        for (romaji, reading) in [("kakko", "かっこ"), ("kakeru", "かける"), ("egao", "えがお"), ("ha-to", "はーと"), ("migi", "みぎ"), ("kigou", "きごう"), ("ika", "いか"), ("maru", "まる")] {
            let engine_list = RustEngine::with_core(core.clone()).with_judge(no_judge).convert(1, reading);
            let mut c = Composer::new(RustEngine::with_core(core.clone()).with_judge(no_judge), crate::deps::ProdLexicon);
            c.push_input(romaji, reading, "");
            assert!(c.begin_conversion(), "{reading}");
            let texts: Vec<String> = c.candidates().iter().map(|x| x.text.clone()).collect();
            let from_engine: Vec<&String> = c.candidates().iter().filter(|x| matches!(x.source, Source::Engine(_))).map(|x| &x.text).collect();
            assert_eq!(from_engine.iter().map(|t| t.as_str()).collect::<Vec<_>>(), engine_list.iter().map(String::as_str).collect::<Vec<_>>().get(..from_engine.len()).unwrap(), "{reading}: エンジン候補の順");
            for w in core.symbol_words(reading).iter().take(crate::composer::SYMBOL_WORD_MAX) {
                assert!(texts.contains(w), "{reading}: {w} が候補にない: {texts:?}");
            }
            let first_symbol_word = texts.iter().position(|t| core.symbol_words(reading).contains(t) && !crate::emoji::emoji_for(reading).contains(t));
            let last_engine = texts.iter().rposition(|t| engine_list.contains(t));
            if let (Some(s), Some(e)) = (first_symbol_word, last_engine) {
                assert!(s > e, "{reading}: 記号語がエンジン候補より前にある: {texts:?}");
            }
        }
    }

    #[test]
    fn symbol_words_keep_the_trailing_punctuation_run() {
        let e = ime_engine();
        let with_punct = e.symbols_for("かっこ。");
        for want in ["（）。", "()。"] {
            assert!(with_punct.iter().any(|w| w == want), "{want}: {with_punct:?}");
        }
        assert!(e.symbols_for("かける！").contains(&"×！".to_string()));
        assert!(e.symbols_for("ゆーろ。").contains(&"€。".to_string()));
        assert!(e.symbols_for("かっこ！？").contains(&"()！？".to_string()));
        assert!(e.symbols_for("。").is_empty());
    }

    #[test]
    fn has_reading_still_sees_symbol_words() {
        let core = KkcCore::open_skipping_symbols().unwrap();
        assert!(core.has_reading("かっこ"));
    }

    #[test]
    fn the_parity_conversion_still_has_symbols() {
        let main = KkcCore::open().unwrap().convert_all("かっこ").main;
        assert_eq!(main[0].text, "()");
    }

    #[test]
    fn words_stay_in_step_with_the_candidates_when_symbols_are_skipped() {
        let mut e = ime_engine();
        let shown = e.convert(1, "かっこ");
        for (i, text) in shown.iter().enumerate() {
            let words: String = e.words(1, i).unwrap().iter().map(|(w, _)| w.as_str()).collect();
            assert_eq!(&words.replace('\u{1F}', ""), text, "{i}");
        }
    }

    /// 上位 9 件のうち `want` の添字。
    fn index_of(cands: &[String], want: &str) -> usize {
        cands.iter().position(|c| c == want).unwrap_or_else(|| panic!("{want} が候補にない: {cands:?}"))
    }

    fn order_only(order: Vec<usize>) -> Judged {
        Judged { totals: vec![0.0; order.len()], order }
    }

    fn reverse_judge(_context: &str, texts: &[&str], _scores: &[f32]) -> Option<Judged> {
        Some(order_only((0..texts.len()).rev().collect()))
    }

    fn no_judge(_context: &str, _texts: &[&str], _scores: &[f32]) -> Option<Judged> {
        None
    }

    /// text で終わる候補を先頭にする審判。無ければ並べ替えない。
    fn prefer(texts: &[&str], text: &str) -> Option<Judged> {
        let first = texts.iter().position(|t| t.replace('\u{1F}', "").ends_with(text))?;
        Some(order_only(std::iter::once(first).chain((0..texts.len()).filter(|&i| i != first)).collect()))
    }

    fn prefer_toki_ni(_context: &str, texts: &[&str], _scores: &[f32]) -> Option<Judged> {
        prefer(texts, "時に")
    }

    fn prefer_ka_mo(_context: &str, texts: &[&str], _scores: &[f32]) -> Option<Judged> {
        prefer(texts, "日も")
    }

    fn broken_judge(_context: &str, texts: &[&str], _scores: &[f32]) -> Option<Judged> {
        Some(order_only(vec![0; texts.len()]))
    }

    fn full_slots(core: &KkcCore, reading: &str) -> Vec<usize> {
        let converted = core.convert_all(reading);
        let n = converted.main.len().min(TOP_N);
        (0..n).filter(|&i| converted.main[i].source == result::Source::Full).collect()
    }

    #[test]
    fn judge_reverses_only_the_full_slots_in_the_displayed_order() {
        let core = Rc::new(KkcCore::open().unwrap());
        let slots = full_slots(&core, "かんじ");
        assert!(slots.len() >= 2, "前提: 全文候補が 2 つ以上 ({slots:?})");
        let base = RustEngine::with_core(core.clone()).with_judge(no_judge).convert(1, "かんじ");
        let shown = RustEngine::with_core(core).with_judge(reverse_judge).convert(1, "かんじ");
        assert_eq!(base.len(), shown.len());
        for (pos, &slot) in slots.iter().enumerate() {
            assert_eq!(shown[slot], base[slots[slots.len() - 1 - pos]], "全文候補の枠だけが逆順になる");
        }
        for i in (0..base.len()).filter(|i| !slots.contains(i)) {
            assert_eq!(shown[i], base[i], "全文以外の枠は動かない");
        }
        assert_ne!(shown, base);
    }

    #[test]
    fn a_broken_judge_result_keeps_the_engine_order() {
        let core = Rc::new(KkcCore::open().unwrap());
        let base = RustEngine::with_core(core.clone()).with_judge(no_judge).convert(1, "かんじ");
        let shown = RustEngine::with_core(core).with_judge(broken_judge).convert(1, "かんじ");
        assert_eq!(shown, base);
    }

    #[test]
    fn has_reading_is_true_only_for_an_exact_dictionary_headword() {
        let e = engine();
        assert!(e.has_reading("まで"));
        assert!(e.has_reading("さめ"));
        assert!(!e.has_reading("こっみと"));
        assert!(!e.has_reading("まで\u{3042}\u{3042}\u{3042}x"));
        assert!(!e.has_reading(""));
    }

    #[test]
    fn live_backspace_drops_only_the_reading_of_the_last_displayed_character() {
        let core = Rc::new(KkcCore::open().unwrap());
        let cases = [
            ("せんせい", "先生", 2),
            ("がくせい", "学生", 2),
            ("じんせい", "人生", 2),
            ("かいしゃ", "会社", 2),
            ("じかん", "時間", 2),
            ("とうきょう", "東京", 3),
            ("かいしゃのけん", "会社の件", 2),
        ];
        for (reading, word, want) in cases {
            let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
            let cands = e.convert(1, reading);
            let words = e.words(1, index_of(&cands, word)).unwrap();
            let words: Vec<(&str, &str)> = words.iter().map(|(w, r)| (w.as_str(), r.as_str())).collect();
            let dropped = live_backspace::drop_len(&words, reading, word, |s, k| e.has_kanji_reading(s, k));
            assert_eq!(dropped.map(|d| d.len), Some(want), "{word}");
        }
    }

    #[test]
    fn words_is_none_for_a_stale_revision_or_an_unknown_index() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core).with_judge(no_judge);
        let cands = e.convert(1, "かいしゃ");
        let i = index_of(&cands, "会社");
        assert_eq!(e.words(2, i), None);
        assert_eq!(e.words(1, 99), None);
        assert_eq!(e.words(1, i), Some(vec![("会社".to_string(), "カイシャ".to_string())]));
    }

    #[test]
    fn a_failed_open_is_cached_logged_once_and_retried_only_after_the_interval() {
        use std::cell::{Cell, RefCell};
        use std::time::{Duration, Instant};
        let opens = Cell::new(0);
        let logs = RefCell::new(Vec::new());
        let mut slot: CoreSlot<u32> = CoreSlot::new();
        let t0 = Instant::now();
        let get = |slot: &mut CoreSlot<u32>, at: Instant, ok: bool| {
            slot.get(
                at,
                || {
                    opens.set(opens.get() + 1);
                    if ok { Ok(7) } else { Err("missing".to_string()) }
                },
                |m| logs.borrow_mut().push(m.to_string()),
            )
        };
        assert!(get(&mut slot, t0, false).is_none());
        for i in 1..5 {
            assert!(get(&mut slot, t0 + Duration::from_secs(i), false).is_none());
        }
        assert_eq!(opens.get(), 1, "間隔内は開き直さない");
        assert!(get(&mut slot, t0 + REOPEN_AFTER_FAILURE, false).is_none());
        assert_eq!(opens.get(), 2);
        assert_eq!(logs.borrow().len(), 1, "ログは 1 度だけ");
        assert!(!logs.borrow()[0].contains("かんじ"));
        let core = get(&mut slot, t0 + REOPEN_AFTER_FAILURE * 2, true).expect("開けたら使える");
        assert_eq!(*core, 7);
        assert!(get(&mut slot, t0 + REOPEN_AFTER_FAILURE * 2, false).is_some(), "開けたあとは開き直さない");
        assert_eq!(opens.get(), 3);
    }

    thread_local! {
        static SEEN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn spy_judge(context: &str, _texts: &[&str], _scores: &[f32]) -> Option<Judged> {
        SEEN.with(|s| s.borrow_mut().push(context.to_string()));
        None
    }

    #[test]
    fn 設定した文脈が審判に渡り_空にすると文脈なしに戻る() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core).with_judge(spy_judge);
        e.convert(1, "かんじ");
        e.set_context("机の", None, false);
        e.convert(2, "かんじ");
        e.set_context("", None, false);
        e.convert(3, "かんじ");
        assert_eq!(SEEN.with(|s| s.borrow().clone()), ["", "机の", ""]);
    }

    thread_local! {
        static COMPARED: RefCell<Vec<(String, String, String)>> = const { RefCell::new(Vec::new()) };
    }

    fn margin_of_four(context: &str, text: &str, over: &str) -> Option<f64> {
        COMPARED.with(|c| c.borrow_mut().push((context.to_string(), text.to_string(), over.to_string())));
        Some(MARGIN)
    }

    fn margin_below_four(_context: &str, _text: &str, _over: &str) -> Option<f64> {
        Some(MARGIN - 0.1)
    }

    fn no_margin(_context: &str, _text: &str, _over: &str) -> Option<f64> {
        None
    }

    #[test]
    fn 比べた差が余裕に届いたときだけ英語を選び_審判が使えなければ選ばない() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core).with_compare(margin_of_four);
        e.set_context("claude ", None, false);
        assert!(e.prefers_text("code", "子で"));
        assert_eq!(COMPARED.with(|c| c.borrow().clone()), [("claude ".to_string(), "code".to_string(), "子で".to_string())]);
        e = e.with_compare(margin_below_four);
        assert!(!e.prefers_text("code", "子で"));
        e = e.with_compare(no_margin);
        assert!(!e.prefers_text("code", "子で"));
    }

    #[test]
    fn 文脈が空か日本語で終わるか改行で終わるときは審判に聞かず英語を選ばない() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core).with_compare(margin_of_four);
        let before = COMPARED.with(|c| c.borrow().len());
        for context in ["", "机の", "今日は ", "hello\n", "hello\n\n"] {
            e.set_context(context, None, false);
            assert!(!e.prefers_text("more", "漏れ"), "{context:?}");
        }
        assert_eq!(COMPARED.with(|c| c.borrow().len()), before);
    }

    #[test]
    fn 英語のアプリでは行頭でも審判に聞くが_日本語の行の途中では聞かない() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core).with_compare(margin_of_four);
        for context in ["hello\n", "今日は\n", "", "x\n  "] {
            e.set_context(context, None, true);
            assert!(e.prefers_text("code", "子で"), "{context:?}");
        }
        let before = COMPARED.with(|c| c.borrow().len());
        for context in ["これは", "今日は ", "x\n機能"] {
            e.set_context(context, None, true);
            assert!(!e.prefers_text("more", "漏れ"), "{context:?}");
        }
        assert_eq!(COMPARED.with(|c| c.borrow().len()), before);
        e.set_context("hello", None, true);
        assert!(e.prefers_text("code", "子で"), "ASCII の途中は今まで通り");
    }

    fn margin_minus_two(_context: &str, _text: &str, _over: &str) -> Option<f64> {
        Some(-VETO_MARGIN)
    }

    fn margin_minus_one(_context: &str, _text: &str, _over: &str) -> Option<f64> {
        Some(-VETO_MARGIN + 0.1)
    }

    #[test]
    fn 読みが余裕以上に自然なときだけ英字を退け_審判が使えなければ退けない() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core).with_compare(margin_minus_two);
        assert!(e.rejects_english("imago", "今後"));
        e = e.with_compare(margin_minus_one);
        assert!(!e.rejects_english("imago", "今後"));
        e = e.with_compare(no_margin);
        assert!(!e.rejects_english("imago", "今後"));
    }

    #[test]
    fn 派生候補は全文候補の後ろに足され_審判なしでは元の全文候補が先に並ぶ() {
        let core = Rc::new(KkcCore::open().unwrap());
        let base = core.convert_all("いっとうがし");
        let n_full = base.main.iter().take(TOP_N).filter(|c| c.source == result::Source::Full).count();
        let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
        // 間引く前の並びで見る (間引きは別のテスト)
        let cands: Vec<String> = e.convert_entries("いっとうがし", None).iter().map(|e| e.cand.text.replace('\u{1F}', "")).collect();
        let shown_base: Vec<String> = base.main.iter().take(TOP_N).map(|c| c.text.replace('\u{1F}', "")).collect();
        let i = index_of(&cands, "一棟貸し");
        assert!(i >= n_full, "派生候補は元の全文候補より前に出ない");
        assert_eq!(cands[..n_full], shown_base[..n_full]);
        let added = head_len(&core, "いっとうがし") - shown_base.len();
        assert!(added >= 1 && added <= variants::MAX_VARIANTS, "{added}");
        assert_eq!(cands[n_full + added..shown_base.len() + added], shown_base[n_full..], "全文以外の候補は押し出されない");
    }

    thread_local! {
        static WANT: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
    }

    /// `WANT` の文字列を先頭に、残りは元の順にする審判
    fn want_first_judge(_context: &str, texts: &[&str], _scores: &[f32]) -> Option<Judged> {
        let want = WANT.with(|w| w.get());
        let k = texts.iter().position(|t| *t == want)?;
        let mut order: Vec<usize> = (0..texts.len()).filter(|&i| i != k).collect();
        order.insert(0, k);
        Some(order_only(order))
    }

    fn want_first(want: &'static str) -> Judge {
        WANT.with(|w| w.set(want));
        want_first_judge
    }

    #[test]
    fn 翁が勝つ読みでも_動詞の否定から起きなそうが全文候補として入る() {
        let core = Rc::new(KkcCore::open().unwrap());
        let base = core.convert_all("おきなそう");
        assert!(base.main.iter().all(|c| c.text != "起きなそう"), "エンジン単体では出ない前提");
        let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
        let cands = e.convert(1, "おきなそう");
        let i = index_of(&cands, "起きなそう");
        assert_eq!(i, 0, "動詞形は先頭に出る: {cands:?}");
        assert_eq!(cands.iter().filter(|c| *c == "起きなそう").count(), 1);
        let words = e.words(1, i).unwrap();
        assert_eq!(words.iter().map(|(w, _)| w.as_str()).collect::<String>(), "起きなそう");
        assert_eq!(words.iter().map(|(_, r)| r.as_str()).collect::<String>(), "オキナソウ");
    }

    #[test]
    fn 起きなそうは続き付きの読みでも読み全体を覆う() {
        let core = Rc::new(KkcCore::open().unwrap());
        for (reading, want) in [("おきなそう", "起きなそう"), ("おきなそうです", "起きなそうです"), ("みなそう", "見なそう")] {
            let mut e = RustEngine::with_core(core.clone()).with_judge(want_first(want));
            let shown = e.convert(1, reading);
            assert_eq!(shown[0], want);
            let words = e.words(1, 0).unwrap();
            assert_eq!(words.iter().map(|(_, r)| r.as_str()).collect::<String>(), dict::to_katakana(reading), "{reading}");
        }
    }

    /// 名詞形 (翁草・翁そうだ・皆そう) を先頭にする審判。動詞形は後ろへ回す。
    fn noun_first_judge(_context: &str, texts: &[&str], _scores: &[f32]) -> Option<Judged> {
        let is_noun = |t: &str| t.starts_with('翁') || t.starts_with("皆");
        let mut order: Vec<usize> = (0..texts.len()).collect();
        order.sort_by_key(|&i| !is_noun(texts[i]));
        Some(order_only(order))
    }

    #[test]
    fn 審判が名詞形を好んでも_動詞形が先頭で_残りは審判の順() {
        let core = Rc::new(KkcCore::open().unwrap());
        for (reading, want, noun) in [("おきなそう", "起きなそう", "翁草"), ("おきなそうだ", "起きなそうだ", "翁そうだ"), ("おきなそうです", "起きなそうです", "翁そうです"), ("みなそう", "見なそう", "皆そう")] {
            let mut e = RustEngine::with_core(core.clone()).with_judge(noun_first_judge);
            let shown = e.convert(1, reading);
            assert_eq!(shown[0], want, "{reading}: {shown:?}");
            assert!(index_of(&shown, noun) >= 1, "{reading}: {shown:?}");
            assert_eq!(shown.iter().filter(|t| *t == want).count(), 1, "{reading}");
        }
    }

    #[test]
    fn 末尾に句読点が付いても_動詞形が先頭で_残りは審判の順() {
        let core = Rc::new(KkcCore::open().unwrap());
        for (reading, want, noun) in [("おきなそうだ。", "起きなそうだ。", "翁そうだ。"), ("みなそう！", "見なそう！", "皆そう！")] {
            let mut e = RustEngine::with_core(core.clone()).with_judge(noun_first_judge);
            let shown = e.convert(1, reading);
            assert_eq!(shown[0], want, "{reading}: {shown:?}");
            assert!(index_of(&shown, noun) >= 1, "{reading}: {shown:?}");
            assert_eq!(shown.iter().filter(|t| *t == want).count(), 1, "{reading}");
        }
    }

    #[test]
    fn 先頭を替えても_wordsの添字は表示とずれない() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core).with_judge(noun_first_judge);
        let shown = e.convert(1, "おきなそう");
        for (i, text) in shown.iter().enumerate() {
            let words = e.words(1, i).unwrap();
            assert_eq!(words.iter().map(|(w, _)| w.as_str()).collect::<String>(), *text, "{i}");
        }
    }

    #[test]
    fn 形容詞の読みには動詞形を足さず_先頭も変えない() {
        let core = Rc::new(KkcCore::open().unwrap());
        for reading in ["はかなそう", "あぶなそう", "きたなそう", "すくなそう", "おさなそう", "つたなそう", "はなそう"] {
            let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
            let shown = e.convert(1, reading);
            let top = core.convert_all(reading).main[0].text.replace('\u{1F}', "");
            assert_eq!(shown[0], top, "{reading}: {shown:?}");
            assert!(!shown.iter().any(|t| t == "吐かなそう"), "{reading}: {shown:?}");
        }
    }

    #[test]
    fn 動詞形が先頭か無いときは並びを変えない() {
        let texts: Vec<String> = ["翁草", "起きなそう", "翁そう"].iter().map(|s| s.to_string()).collect();
        let pref = vec!["起きなそう".to_string()];
        let mut r = vec![1, 0, 2];
        promote_derived(&mut r, &texts, &pref, true);
        assert_eq!(r, [1, 0, 2]);
        let mut r = vec![0, 1, 2];
        promote_derived(&mut r, &texts, &[], true);
        assert_eq!(r, [0, 1, 2]);
        promote_derived(&mut r, &texts, &pref, true);
        assert_eq!(r, [1, 0, 2]);
    }

    #[test]
    fn 動詞形が複数あれば_審判の順で最初のもの_審判がなければ_ない変換の順で最初のもの() {
        let texts: Vec<String> = ["翁草", "置きなそう", "起きなそう"].iter().map(|s| s.to_string()).collect();
        let pref = vec!["起きなそう".to_string(), "置きなそう".to_string()];
        let mut r = vec![0, 1, 2];
        promote_derived(&mut r, &texts, &pref, true);
        assert_eq!(r, [1, 0, 2]);
        let mut r = vec![0, 1, 2];
        promote_derived(&mut r, &texts, &pref, false);
        assert_eq!(r, [2, 0, 1]);
    }

    #[test]
    fn 動詞でない否定や読みが違うときは足さない() {
        let core = Rc::new(KkcCore::open().unwrap());
        for reading in ["はなそう", "かなそう", "おなそう", "みなさん", "おきな", "おきない"] {
            let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
            let shown = e.convert(1, reading);
            assert!(!shown.iter().any(|t| t == "歯なそう" || t == "お内そう"), "{reading}: {shown:?}");
            let main = core.convert_all(reading).main;
            let mut top: Vec<result::Cand> = main[..main.len().min(TOP_N)].to_vec();
            let before = top.len();
            add_variants(&core, &mut top, &dict::to_katakana(reading), "", None);
            let added = top.len() - before;
            assert!(added <= variants::MAX_VARIANTS, "{reading}: {added}");
        }
    }

    #[test]
    fn 派生候補の語列は表記も読みも表示と読みに一致する() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core).with_judge(no_judge);
        let cands = e.convert(1, "べっそうのいっとうがし");
        let i = index_of(&cands, "別荘の一棟貸し");
        let words = e.words(1, i).unwrap();
        assert_eq!(words.iter().map(|(w, _)| w.as_str()).collect::<String>(), cands[i]);
        assert_eq!(words.iter().map(|(_, r)| r.as_str()).collect::<String>(), "ベッソウノイットウガシ");
        assert!(words.contains(&("一棟".to_string(), "イットウ".to_string())));
        assert!(words.contains(&("貸し".to_string(), "ガシ".to_string())));
        assert_eq!(e.words(2, i), None, "古い revision は None");
    }

    #[test]
    fn 数詞と助数詞の派生はライブのbackspaceで末尾の字の読みだけを落とす() {
        let core = Rc::new(KkcCore::open().unwrap());
        let cases = [("いっとうがし", "一棟貸し", 1), ("いっとう", "一棟", 2)];
        for (reading, word, want) in cases {
            let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
            let cands = e.convert(1, reading);
            let words = e.words(1, index_of(&cands, word)).unwrap();
            let words: Vec<(&str, &str)> = words.iter().map(|(w, r)| (w.as_str(), r.as_str())).collect();
            let dropped = live_backspace::drop_len(&words, reading, word, |s, k| e.has_kanji_reading(s, k));
            assert_eq!(dropped.map(|d| d.len), Some(want), "{word}");
        }
    }

    /// 先頭 (TOP_N + 派生候補) の長さ。審判なし・tail なしの旧来の返り値の長さと同じ。
    fn head_len(core: &Rc<KkcCore>, reading: &str) -> usize {
        let converted = core.convert_all(reading);
        let mut top: Vec<result::Cand> = converted.main[..converted.main.len().min(TOP_N)].to_vec();
        add_variants(core, &mut top, &dict::to_katakana(reading), "", None);
        top.len()
    }

    thread_local! {
        static SWAP_CALL: Cell<bool> = const { Cell::new(false) };
    }

    /// `SWAP_CALL` が立っている間 (候補一覧を開く呼び出し) は答えない審判。それ以外は `order_only_identity`。差し替えがない一覧を作るのに使う。
    fn no_answer_for_swaps(context: &str, texts: &[&str], scores: &[f32]) -> Option<Judged> {
        if SWAP_CALL.with(Cell::get) { None } else { order_only_identity(context, texts, scores) }
    }

    const SWAP_KEYS: &str = "kouendekodomotachigaasondeiru";
    const SWAP_READING: &str = "こうえんでこどもたちがあそんでいる";

    /// `keys` を打って Space を押したときの一覧の表記。`swaps_off` で、差し替えを作らない同じ一覧になる。
    fn list_after_space(core: &Rc<KkcCore>, judge: Judge, keys: &str, swaps_off: bool) -> (ComposerOver, Vec<String>) {
        let mut c = ComposerOver::new(RustEngine::with_core(core.clone()).with_judge(judge), crate::deps::FakeLexicon::default());
        c.set_live(true);
        type_keys(&mut c, keys);
        SWAP_CALL.with(|f| f.set(swaps_off));
        assert!(c.begin_conversion());
        SWAP_CALL.with(|f| f.set(false));
        let texts = c.candidates().iter().map(|x| x.text.clone()).collect();
        (c, texts)
    }

    #[test]
    fn clause_swaps_are_appended_after_the_whole_list_and_move_nothing() {
        let core = Rc::new(KkcCore::open_with_typo(typo::rule::ALL).unwrap());
        let (_, old) = list_after_space(&core, no_answer_for_swaps, SWAP_KEYS, true);
        let (_, new) = list_after_space(&core, no_answer_for_swaps, SWAP_KEYS, false);
        assert!(new.len() > old.len(), "差し替えた候補が入る: {new:?}");
        assert_eq!(new[..old.len()], old[..], "元の一覧が先頭にそのまま残る (raw の英字も動かない)");
        assert!(new[old.len()..].iter().any(|t| t.starts_with("講演で")), "{new:?}");
        assert!(old.contains(&SWAP_KEYS.to_string()) || old.iter().any(|t| t.is_ascii()), "前提: raw が一覧にある: {old:?}");
        let distinct: HashSet<&String> = new.iter().collect();
        assert_eq!(distinct.len(), new.len());
    }

    #[test]
    fn a_swapped_candidate_selected_from_the_list_commits_the_shown_text() {
        let core = Rc::new(KkcCore::open_with_typo(typo::rule::ALL).unwrap());
        let (_, old) = list_after_space(&core, no_answer_for_swaps, SWAP_KEYS, true);
        for i in old.len()..old.len() + 3 {
            let (mut c, list) = list_after_space(&core, no_answer_for_swaps, SWAP_KEYS, false);
            let Some(want) = list.get(i).cloned() else { break };
            assert!(c.select_candidate(i));
            let done = c.commit();
            assert_eq!(done.text, want);
            assert!(done.tail.is_some(), "{want}: 最後の語の連接 ID が取れる");
        }
    }

    thread_local! {
        static SWAP_GAP: Cell<f64> = const { Cell::new(0.0) };
    }

    /// 先頭を 0、差し替えを `SWAP_GAP` だけ低い合計で返す審判。差し替えを作る呼び出し (先頭 + 差し替えだけ) は `SWAP_CALL` で見分ける。
    fn swaps_at_gap(context: &str, texts: &[&str], scores: &[f32]) -> Option<Judged> {
        if !SWAP_CALL.with(Cell::get) {
            return order_only_identity(context, texts, scores);
        }
        let totals = (0..texts.len()).map(|i| if i == 0 { 0.0 } else { -SWAP_GAP.with(Cell::get) }).collect();
        Some(Judged { order: (0..texts.len()).collect(), totals })
    }

    /// 全差し替えを、先頭より `gap` 低い合計で作ったときの表記。
    fn swaps_with_gap(core: &Rc<KkcCore>, gap: f64) -> Vec<String> {
        let mut e = RustEngine::with_core(core.clone()).with_judge(swaps_at_gap);
        let shown = e.convert(7, SWAP_READING);
        SWAP_GAP.with(|g| g.set(gap));
        SWAP_CALL.with(|f| f.set(true));
        let swaps = e.swapped_candidates(7, &shown);
        SWAP_CALL.with(|f| f.set(false));
        swaps.into_iter().map(|(_, t)| t).collect()
    }

    #[test]
    fn 差し替えは審判の合計が先頭より30離れたら出さず_短い語を替えたものは22で出さない() {
        let core = Rc::new(KkcCore::open_with_typo(typo::rule::ALL).unwrap());
        let near = swaps_with_gap(&core, 5.0);
        assert!(near.iter().any(|t| t.contains('居')), "近ければ 居 (い) の差し替えも出る: {near:?}");
        let mid = swaps_with_gap(&core, 25.0);
        assert!(!mid.is_empty() && mid.iter().all(|t| near.contains(t)), "25 離れても短い語のない差し替えは出る: {mid:?}");
        assert!(mid.iter().all(|t| !t.contains('居')), "短い語 居 を替えたものは 22 を超えたら出ない: {mid:?}");
        assert!(swaps_with_gap(&core, 31.0).is_empty(), "30 を超えたら 1 件も出ない");
    }

    #[test]
    fn 差し替えにも漢字1字の語を2つ並べた形の判定を審判の合計が20離れたときからかける() {
        let core = Rc::new(KkcCore::open_with_typo(typo::rule::ALL).unwrap());
        let swaps = |gap: f64| {
            let mut e = RustEngine::with_core(core.clone()).with_judge(swaps_at_gap);
            let shown = e.convert(7, "ほんばんのさーばーをさいきどうした");
            SWAP_GAP.with(|g| g.set(gap));
            SWAP_CALL.with(|f| f.set(true));
            let made = e.swapped_candidates(7, &shown);
            SWAP_CALL.with(|f| f.set(false));
            made.into_iter().map(|(_, t)| t).collect::<Vec<_>>()
        };
        assert!(swaps(10.0).iter().any(|t| t.starts_with("本板のサーバー")), "10 離れなら 本|板 も出る");
        assert!(swaps(21.0).iter().all(|t| !t.starts_with("本板") && !t.starts_with("本盤")), "21 離れた 本|板 は割った語として落ちる (短い語の 22 には届かない)");
    }

    #[test]
    fn the_engine_returns_swaps_with_words_that_join_to_the_reading() {
        let core = Rc::new(KkcCore::open_with_typo(typo::rule::ALL).unwrap());
        let mut e = RustEngine::with_core(core).with_judge(order_only_identity);
        let shown = e.convert(7, SWAP_READING);
        let swaps = e.swapped_candidates(7, &shown);
        assert!(!swaps.is_empty());
        assert_eq!(e.swapped_candidates(7, &shown), swaps, "開き直しても同じ候補で、`last` に重ならない");
        let katakana = dict::to_katakana(SWAP_READING);
        for (index, text) in &swaps {
            assert!(*index >= shown.len());
            let words = e.words(7, *index).unwrap();
            assert_eq!(&words.iter().map(|(w, _)| w.as_str()).collect::<String>().replace('\u{1F}', ""), text);
            assert_eq!(words.iter().map(|(_, r)| r.as_str()).collect::<String>(), katakana);
            assert!(e.committed_tail(7, *index, text).is_some());
        }
        assert!(e.swapped_candidates(8, &shown).is_empty(), "古い revision");
        e.convert(9, SWAP_READING);
        assert!(e.swapped_candidates(9, &shown[1..]).is_empty(), "第 1 候補が一覧にない");
    }

    #[test]
    fn typing_builds_no_swaps_and_asks_the_judge_once_per_conversion() {
        let core = Rc::new(KkcCore::open_with_typo(typo::rule::ALL).unwrap());
        thread_local! {
            static CALLS: Cell<u32> = const { Cell::new(0) };
        }
        fn counting(context: &str, texts: &[&str], scores: &[f32]) -> Option<Judged> {
            CALLS.with(|c| c.set(c.get() + 1));
            order_only_identity(context, texts, scores)
        }
        let mut e = RustEngine::with_core(core).with_judge(counting);
        CALLS.with(|c| c.set(0));
        let shown = e.convert(1, SWAP_READING);
        assert_eq!(CALLS.with(Cell::get), 1);
        e.swapped_candidates(1, &[]);
        assert_eq!(CALLS.with(Cell::get), 1, "一覧に第 1 候補がなければ審判は呼ばない");
        e.convert(2, SWAP_READING);
        assert!(!e.swapped_candidates(2, &shown).is_empty());
        e.swapped_candidates(2, &shown);
        assert_eq!(CALLS.with(Cell::get), 3, "一覧を開くと 1 回だけ増え、開き直しでは増えない");
    }

    #[test]
    fn with_the_real_judge_a_swap_leaves_symbols_ascii_and_digits_as_they_were() {
        if !crate::judge::has_test_model() {
            eprintln!("skip: no judge model in resources/judge");
            return;
        }
        let core = Rc::new(KkcCore::open_with_typo(typo::rule::ALL).unwrap());
        for reading in ["きょう@", "きょう,あ", "きょうはPRです。", "きょうはJPYをよむ", "きょうは3かいよぶ"] {
            let mut e = RustEngine::with_core(core.clone()).with_judge(crate::judge::rerank_test_model);
            let shown = e.convert(1, reading);
            // 記号と英字は第 1 候補のまま残る (数字は漢数字の文節に替わりうるので除く)。全角半角だけが違う候補は足さない。
            let rest = |t: &str| swap::key(t).chars().filter(|c| !('\u{3041}'..='\u{30FF}').contains(c) && !('\u{4E00}'..='\u{9FFF}').contains(c) && !c.is_ascii_digit()).collect::<String>();
            let keys: HashSet<String> = shown.iter().map(|t| swap::key(t)).collect();
            for (_, text) in e.swapped_candidates(1, &shown) {
                assert_eq!(rest(&text), rest(&shown[0]), "{reading}");
                assert!(!keys.contains(&swap::key(&text)), "{reading}");
            }
        }
    }

    #[test]
    fn a_swapped_value_is_the_lattice_value_of_the_same_path() {
        let core = KkcCore::open_with_typo(typo::rule::ALL).unwrap();
        for reading in ["こうえんでこどもたちがあそんでいる。", "ろぐをみてもげんいんがわからなかった", "せいひんのほしょうきかんはいちねんです"] {
            for left in [None, Some(elem::Rcid(1283))] {
                let converted = core.convert_all_open_tail(reading, None, left);
                assert!(!converted.pool.is_empty());
                for c in &converted.pool {
                    let v = result::path_value(&core.dict, left.map_or(0, |l| l.0), &c.data);
                    assert!((v - c.value).abs() < 1e-3, "{reading}: {v} != {}", c.value);
                }
            }
        }
    }

    #[test]
    #[ignore = "measurement only"]
    fn measure_candidate_counts() {
        let core = Rc::new(KkcCore::open().unwrap());
        for reading in ["かんじ", "こうしょう", "きしゃ", "いっとう", "きょうはいいてんきですね"] {
            let main = core.convert_all(reading).main;
            let whole = main.iter().skip(TOP_N).filter(|c| c.ruby() == dict::to_katakana(reading)).count();
            let shown = RustEngine::with_core(core.clone()).with_judge(no_judge).convert(1, reading).len();
            eprintln!("COUNT main={} whole_past_9={whole} head={} shown={shown}", main.len(), head_len(&core, reading));
        }
    }

    #[test]
    fn homophones_past_the_head_are_shown_and_cover_the_whole_reading() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
        let shown = e.convert(1, "かんじ");
        let head = head_len(&core, "かんじ");
        assert!(shown.len() > TOP_N && shown.len() <= MAX_SHOWN, "{}", shown.len());
        assert!(shown.len() > head, "tail がある");
        let want = dict::to_katakana("かんじ");
        for i in 0..shown.len() {
            let ruby: String = e.words(1, i).unwrap().iter().map(|(_, r)| r.as_str()).collect();
            if i >= head {
                assert_eq!(ruby, want, "tail は読み全体を覆う");
            }
        }
        let unique: HashSet<&String> = shown.iter().collect();
        assert_eq!(unique.len(), shown.len(), "重複なし");
    }

    #[test]
    fn a_sentence_gets_no_partial_cover_candidates_in_the_tail() {
        let core = Rc::new(KkcCore::open().unwrap());
        let reading = "きょうはいいてんきですね";
        let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
        let shown = e.convert(1, reading);
        let want = dict::to_katakana(reading);
        for i in head_len(&core, reading)..shown.len() {
            let ruby: String = e.words(1, i).unwrap().iter().map(|(_, r)| r.as_str()).collect();
            assert_eq!(ruby, want);
        }
    }

    #[test]
    fn the_judge_moves_only_the_head_and_the_tail_keeps_the_engine_order() {
        let core = Rc::new(KkcCore::open().unwrap());
        let head = head_len(&core, "かんじ");
        let plain = RustEngine::with_core(core.clone()).with_judge(no_judge).convert(1, "かんじ");
        let reversed = RustEngine::with_core(core).with_judge(reverse_judge).convert(1, "かんじ");
        assert_eq!(plain.len(), reversed.len());
        assert!(plain.len() > head);
        assert_eq!(plain[head..], reversed[head..], "tail は審判で動かない");
        let (mut a, mut b) = (plain[..head].to_vec(), reversed[..head].to_vec());
        a.sort();
        b.sort();
        assert_eq!(a, b, "先頭は同じ集合のまま");
        assert_ne!(plain[..head], reversed[..head]);
    }

    #[test]
    fn a_tail_candidate_has_its_data() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
        let shown = e.convert(1, "かんじ");
        let i = shown.len() - 1;
        assert!(i >= TOP_N);
        let words = e.words(1, i).unwrap();
        assert_eq!(words.iter().map(|(w, _)| w.as_str()).collect::<String>(), shown[i]);
    }

    fn judged_pool(core: &Rc<KkcCore>, reading: &str) -> Vec<(String, f32)> {
        thread_local! {
            static POOL: RefCell<Vec<(String, f32)>> = const { RefCell::new(Vec::new()) };
        }
        fn record(_context: &str, texts: &[&str], scores: &[f32]) -> Option<Judged> {
            POOL.with(|p| *p.borrow_mut() = texts.iter().map(|t| t.to_string()).zip(scores.iter().copied()).collect());
            None
        }
        RustEngine::with_core(core.clone()).with_judge(record).convert(1, reading);
        POOL.with(|p| p.borrow().clone())
    }

    fn lattice_first(core: &KkcCore, reading: &str) -> (String, f32) {
        let first = core.convert_all(reading).main.into_iter().find(|c| c.source == result::Source::Full).expect("全文候補がある");
        (first.text.replace('\u{1F}', ""), first.value)
    }

    const WIDE_N_BEST: usize = 80;

    fn wide_lattice_full(core: &KkcCore, reading: &str) -> Vec<(String, f32)> {
        let katakana = dict::to_katakana(reading);
        let chars: Vec<char> = katakana.chars().collect();
        let mut lat = lattice::Lattice::build(&core.dict, &mut core.cache.borrow_mut(), &core.extra, &core.typo, &chars, &mut lattice::Scratch::default());
        lat.run(&core.dict, WIDE_N_BEST, None);
        let main = result::process(&core.dict, &lat, &katakana, Limits::PARITY.full).main;
        main.into_iter().filter(|c| c.source == result::Source::Full).map(|c| (c.text.replace('\u{1F}', ""), c.value)).collect()
    }

    const PUNCTUATED: [&str; 12] = [
        "こうえんをきく。",
        "あめがふりそうだからかさをもっていって。",
        "こんにちは。げんきですか？",
        "おおいた！",
        "そういえばきのうはなんしたの？",
        "はしをわたってまっすぐいく。",
        "ばすていまでいっしょにいこう、",
        "おおさかじょ？",
        "きょうはいいてんきですね。",
        "あしたはあめだ。あさってははれだ。",
        "このぷろぐらむはどうさどするの！？",
        "「きょうはあめ」といった。",
    ];

    #[test]
    fn the_connection_cost_to_the_punctuation_orders_the_full_candidates() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core).with_judge(no_judge);
        assert_eq!(e.convert(1, "きょう")[0], "強");
        assert_eq!(e.convert(2, "きょう、")[0], "今日、");
    }

    #[test]
    fn a_split_that_connects_better_to_the_punctuation_is_not_lost_before_it_is_scored() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
        assert_eq!(e.convert(1, "こんにちは。げんきですか？")[0], "こんにちは。元気ですか？");
        assert_eq!(e.convert(2, "おおいた！")[0], "大分！");
        for reading in PUNCTUATED {
            let pool = judged_pool(&core, reading);
            assert!(pool[0].1 >= lattice_first(&core, reading).1 - 1e-4, "{reading}: {pool:?}");
        }
    }

    #[test]
    fn a_punctuated_reading_is_ranked_as_a_lattice_with_room_for_every_path() {
        let core = Rc::new(KkcCore::open().unwrap());
        for reading in ["おおさかじょ？", "ごおんじょ。", "さいれんらく！", "おおいた！", "きょう、"] {
            assert_eq!(judged_pool(&core, reading), wide_lattice_full(&core, reading), "{reading}");
        }
    }

    #[test]
    fn a_candidate_is_never_scored_below_what_the_lattice_gives_the_same_text() {
        let core = Rc::new(KkcCore::open().unwrap());
        for reading in PUNCTUATED {
            let pool = judged_pool(&core, reading);
            let main = core.convert_all(reading).main;
            let mut compared = 0;
            for c in main.iter().filter(|c| c.source == result::Source::Full) {
                let text = c.text.replace('\u{1F}', "");
                if let Some((_, score)) = pool.iter().find(|(t, _)| *t == text) {
                    assert!(*score >= c.value - 1e-4, "{reading} {text}: {score} < {}", c.value);
                    compared += 1;
                }
            }
            assert!(compared >= 1, "{reading}: 比べられる候補がない {pool:?}");
        }
    }

    #[test]
    fn the_judge_scores_the_full_candidates_with_their_trailing_punctuation() {
        let core = Rc::new(KkcCore::open().unwrap());
        for (reading, right) in [("こうえんをきく。", "講演を聞く。"), ("あめがふりそうだからかさをもっていって。", "雨が降りそうだから傘を持っていって。")] {
            let shown = RustEngine::with_core(core.clone()).with_judge(no_judge).convert(1, reading);
            let judged: Vec<String> = judged_pool(&core, reading).into_iter().map(|(t, _)| t).collect();
            assert!(judged.iter().all(|t| t.ends_with('。')), "{judged:?}");
            assert!(judged.contains(&right.to_string()), "{reading}: 正解の候補が審判に届く: {judged:?}");
            assert!(judged.iter().all(|t| shown.contains(t)), "審判にかけた文が表示される: {judged:?} {shown:?}");
        }
    }

    #[test]
    fn a_punctuated_candidate_keeps_the_punctuation_in_its_words() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
        let shown = e.convert(1, "こうえんをきく。");
        let i = index_of(&shown, "公演を聴く。");
        let words = e.words(1, i).unwrap();
        assert_eq!(words.iter().map(|(w, _)| w.as_str()).collect::<String>(), "公演を聴く。");
        assert_eq!(words.iter().map(|(_, r)| r.as_str()).collect::<String>(), "コウエンヲキク。");
        assert_eq!(words.last().map(|(w, r)| (w.as_str(), r.as_str())), Some(("。", "。")));
    }

    #[test]
    fn a_reading_without_kana_before_the_punctuation_converts_as_before() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
        for reading in ["。", "！？", "「」", "『』", "1。", "abc。"] {
            let shown = e.convert(1, reading);
            let want: Vec<String> = core.convert_all(reading).main.iter().map(|c| c.text.replace('\u{1F}', "")).collect();
            assert_eq!(shown, want[..shown.len().min(want.len())], "{reading}");
        }
        let shown = e.convert(2, "「」");
        assert_eq!(shown.first().map(String::as_str), Some("「」"));
        assert!(shown.contains(&"『』".to_string()), "{shown:?}");
    }

    const KANA_WORDS: &str = "# 注釈\nリファクタ\nリベース\nabc\n";

    fn words_engine(words: &str) -> RustEngine {
        RustEngine::with_core(Rc::new(KkcCore::open_with_words(words).unwrap())).with_judge(no_judge)
    }

    #[test]
    fn 一覧のカタカナ語は辞書の語と同じく先頭の候補になる() {
        let mut e = words_engine(KANA_WORDS);
        assert_eq!(e.convert(1, "りふぁくた")[0], "リファクタ");
        assert_eq!(e.convert(2, "りふぁくたする")[0], "リファクタする");
        let core = KkcCore::open_with_words(KANA_WORDS).unwrap();
        let converted = core.convert_all("りふぁくた");
        assert_eq!(converted.main[0].source, result::Source::Full, "審判の対象になる全文候補");
        assert_eq!(converted.main.iter().filter(|c| c.text == "リファクタ").count(), 1, "重複しない");
    }

    const READING_WORDS: &str = "# 注釈\nげっしょ\t月初\n形の合わない行\nカタカナ\t語\nげっしょ\t\n";

    fn reading_words_core() -> KkcCore {
        let mut words = lattice::ExtraWords::default();
        words.add_readings(READING_WORDS);
        KkcCore::open_with_extra(words, Limits::IME, true, typo::Typo::off()).unwrap()
    }

    #[test]
    fn 読みつきの語は辞書にあるどの候補よりも先頭に来る() {
        let core = Rc::new(reading_words_core());
        assert_eq!(core.convert_all("げっしょ").main[0].text, "月初");
        let mut e = RustEngine::with_core(core).with_judge(no_judge);
        assert_eq!(e.convert(1, "げっしょ")[0], "月初");
        assert_eq!(e.convert(2, "げっしょに")[0], "月初に");
        assert_eq!(e.convert(3, "げっしょにみつもりをおくる")[0], "月初に見積もりを送る");
        assert_eq!(e.convert(4, "げっしょのよてい")[0], "月初の予定");
    }

    #[test]
    fn 読みつきの語は辞書にある語を押しのけない() {
        let with = reading_words_core();
        let without = KkcCore::open_skipping_symbols().unwrap();
        for reading in ["げつまつ", "ねんしょ", "きしょ", "げっかん", "きょうはいいてんきですね"] {
            let texts = |c: &KkcCore| c.convert_all(reading).main.iter().map(|x| (x.text.clone(), x.value.to_bits())).collect::<Vec<_>>();
            assert_eq!(texts(&with), texts(&without), "{reading}");
        }
    }

    #[test]
    fn 読みつきの語の行は形が合うものだけ読む() {
        let mut words = lattice::ExtraWords::default();
        words.add_readings(READING_WORDS);
        assert_eq!(words.get("ゲッショ").len(), 1);
        assert_eq!(words.get("ゲッショ")[0].word, "月初");
        assert!(words.get("カタカナ").is_empty());
    }

    #[test]
    fn 一覧を入れても一覧にない読みの結果は変わらない() {
        let with = KkcCore::open_with_words(KANA_WORDS).unwrap();
        let without = KkcCore::open().unwrap();
        for reading in ["きょうはいいてんきですね", "かんじ", "ふぁいるをひらく"] {
            let texts = |c: &KkcCore| c.convert_all(reading).main.iter().map(|x| (x.text.clone(), x.value.to_bits())).collect::<Vec<_>>();
            assert_eq!(texts(&with), texts(&without), "{reading}");
        }
    }

    #[test]
    fn open_は一覧を持たない() {
        assert!(!KkcCore::open().unwrap().has_extra_words());
        assert_ne!(KkcCore::open().unwrap().convert_all("りふぁくた").main[0].text, "リファクタ");
    }

    #[test]
    fn 一覧が無い_読めないときは空のまま() {
        let missing = std::path::Path::new("/nonexistent/dev_kana_words.txt");
        assert!(lattice::ExtraWords::from_files(Some(missing), Some(missing)).is_empty());
        assert!(lattice::ExtraWords::from_files(None, None).is_empty());
    }
    fn full_texts(core: &KkcCore, reading: &str) -> Vec<String> {
        core.convert_all(reading).main.iter().filter(|c| c.source == result::Source::Full).map(|c| c.text.replace('\u{1F}', "")).collect()
    }

    #[test]
    fn ime_limits_keep_whole_sentence_candidate_that_parity_drops() {
        let want = "打ち間違い";
        let ime = KkcCore::open_with_limits(Limits::IME).unwrap();
        assert!(full_texts(&ime, "うちまちがい").iter().any(|t| t == want));
        let parity = KkcCore::open().unwrap();
        assert!(!full_texts(&parity, "うちまちがい").iter().any(|t| t == want));
    }

    #[test]
    fn short_readings_use_the_default_full_count_even_with_ime_limits() {
        let ime = KkcCore::open_with_limits(Limits::IME).unwrap();
        let kanji = full_texts(&ime, "かんじ");
        assert!(kanji.len() <= result::DEFAULT_FULL_COUNT, "{}", kanji.len());
        let all: Vec<String> = ime.convert_all("かんじ").main.iter().map(|c| c.text.replace('\u{1F}', "")).collect();
        assert!(!all.iter().any(|t| t == "官時"), "複合語の切り分けが並ばない");
        assert!(full_texts(&ime, "うちまちがい").iter().any(|t| t == "打ち間違い"), "長い読みは 15 件のまま");
        assert_eq!(Limits::IME.full_for(3), 5);
        assert_eq!(Limits::IME.full_for(4), 15);
        assert_eq!(Limits::PARITY.full_for(2), 5);
        assert_eq!(Limits::PARITY.full_for(20), 5);
    }

    #[test]
    fn parity_core_gives_at_most_the_default_full_count_for_any_length() {
        let parity = KkcCore::open().unwrap();
        assert_eq!(parity.limits(), Limits::PARITY);
        for reading in ["うちまちがい", "きょうはいいてんきですね"] {
            assert!(full_texts(&parity, reading).len() <= result::DEFAULT_FULL_COUNT, "{reading}");
        }
    }

    #[test]
    fn the_ime_entry_point_uses_ime_limits() {
        let core = KkcCore::open_with_config(&crate::config::Config::inert()).unwrap();
        assert_eq!(core.limits(), Limits::IME);
    }

    #[test]
    fn ime_head_is_all_full_and_the_tail_covers_the_whole_reading() {
        let core = Rc::new(KkcCore::open_with_limits(Limits::IME).unwrap());
        let reading = "きょうはいいてんきですね";
        let main = core.convert_all(reading).main;
        assert!(main.len() > TOP_N);
        assert!(main[..TOP_N].iter().all(|c| c.source == result::Source::Full), "先頭 {TOP_N} 件は全文候補だけ");
        let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
        // 間引く前の並びで見る (間引きは別のテスト)
        let shown = e.convert_entries(reading, None);
        let head = head_len(&core, reading);
        assert!(shown.len() > head);
        let want = dict::to_katakana(reading);
        for entry in &shown[head..] {
            let ruby: String = entry.cand.data.iter().map(|e| e.ruby.as_str()).collect();
            assert_eq!(ruby, want, "tail は読み全体を覆う");
        }
    }

    #[test]
    fn judge_reorders_only_the_head_with_ime_limits() {
        let core = Rc::new(KkcCore::open_with_limits(Limits::IME).unwrap());
        let reading = "うちまちがい";
        let slots = full_slots(&core, reading);
        assert!(slots.len() > result::DEFAULT_FULL_COUNT, "前提: IME の全文枠が 5 を超える ({slots:?})");
        let unpruned = |judge: Judge| -> Vec<String> {
            let entries = RustEngine::with_core(core.clone()).with_judge(judge).convert_entries(reading, None);
            entries.iter().map(|e| e.cand.text.replace('\u{1F}', "")).collect()
        };
        let (base, shown) = (unpruned(no_judge), unpruned(reverse_judge));
        let head = head_len(&core, reading);
        assert_eq!(base.len(), shown.len());
        assert_eq!(base[head..], shown[head..], "tail は審判で動かない");
        let (mut a, mut b) = (base[..head].to_vec(), shown[..head].to_vec());
        assert_ne!(a, b);
        a.sort();
        b.sort();
        assert_eq!(a, b, "先頭の中で並べ替わるだけ");
    }

    #[test]
    fn conversions_recycle_the_regs_buffer_instead_of_reallocating_it() {
        let core = KkcCore::open_with_limits(Limits::IME).unwrap();
        assert_eq!(core.scratch.borrow().capacity(), 0);
        core.convert_all("きょうはいいてんきですね");
        let first = core.scratch.borrow().capacity();
        assert!(first > 0, "変換後に buffer が戻る");
        core.convert_all("かんじ");
        assert!(core.scratch.borrow().capacity() >= first, "短い読みでも縮まない");
    }
    /// 受付 (うけつけ) を全文変換した候補の、最後の語の右の連接 ID。
    fn uketsuke_rcid(core: &KkcCore) -> elem::Rcid {
        let converted = core.convert_all("うけつけ");
        let cand = converted
            .main
            .iter()
            .find(|c| c.source == result::Source::Full && c.text.replace('\u{1F}', "") == "受付")
            .expect("前提: 受付が全文候補にある");
        elem::Rcid(cand.data.last().expect("語がある").rcid)
    }

    fn first_full(converted: &Converted) -> String {
        converted.main.iter().find(|c| c.source == result::Source::Full).map(|c| c.text.replace('\u{1F}', "")).expect("全文候補がある")
    }

    fn fingerprint(converted: &Converted) -> Vec<(String, u32, &'static str)> {
        converted.main.iter().map(|c| (c.text.clone(), c.value.to_bits(), c.source.tag())).collect()
    }

    #[test]
    fn a_left_id_moves_the_head_ranking_and_none_is_the_plain_conversion() {
        let core = KkcCore::open().unwrap();
        let left = uketsuke_rcid(&core);
        for reading in ["とう", "とうを", "とうをすま", "きょうはいいてんきですね"] {
            let plain = core.convert_all(reading);
            assert_eq!(fingerprint(&core.convert_all_open_tail(reading, None, None)), fingerprint(&plain), "{reading}: None は文頭からの変換と同じ (text と value のビットまで)");
        }
        let plain = core.convert_all("とう");
        let seeded = core.convert_all_open_tail("とう", None, Some(left));
        assert_ne!(first_full(&plain), "等", "前提: 文頭からだと等は先頭にならない");
        assert_eq!(first_full(&seeded), "等");
        assert_ne!(fingerprint(&seeded), fingerprint(&plain));
    }

    fn engine_after(core: &Rc<KkcCore>, tail: Option<elem::Rcid>) -> RustEngine {
        let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
        e.set_context("受付", tail.map(tail::Tail::after), false);
        e
    }

    #[test]
    fn the_left_id_of_the_committed_word_makes_the_suffix_the_first_candidate() {
        for core in [KkcCore::open().unwrap(), KkcCore::open_with_limits(Limits::IME).unwrap()] {
            let core = Rc::new(core);
            let left = Some(uketsuke_rcid(&core));
            let mut seeded = engine_after(&core, left);
            assert_eq!(seeded.convert(1, "とう")[0], "等");
            assert_eq!(seeded.convert(2, "とうを")[0], "等を");
            let third = seeded.convert(3, "とうをすま");
            assert!(third[0].starts_with("等を"), "{third:?}");
            for reading in ["とう", "とうを", "とうをすま"] {
                let mut bare = RustEngine::with_core(core.clone()).with_judge(no_judge);
                assert_eq!(engine_after(&core, None).convert(1, reading), bare.convert(1, reading), "{reading}: 連接 ID が無ければ文脈の文字列だけでは変わらない");
            }
            assert_ne!(engine_after(&core, None).convert(1, "とう")[0], "等");
        }
    }

    #[test]
    fn digits_before_the_reading_ignore_the_left_id() {
        let core = Rc::new(KkcCore::open().unwrap());
        let left = Some(uketsuke_rcid(&core));
        for reading in ["がつは", "こ"] {
            let mut with_left = engine_after(&core, left);
            with_left.set_context("11", left.map(tail::Tail::after), false);
            let mut without = engine_after(&core, None);
            without.set_context("11", None, false);
            assert_eq!(with_left.convert(1, reading), without.convert(1, reading), "{reading}");
        }
    }

    #[test]
    fn the_nasou_variants_are_scored_from_the_same_left_id_as_the_full_candidates() {
        let core = KkcCore::open().unwrap();
        let left = uketsuke_rcid(&core);
        let katakana = dict::to_katakana("おきなそう");
        let (plain, _) = nasou_candidates(&core, &katakana, "", &HashSet::new(), None);
        let (seeded, _) = nasou_candidates(&core, &katakana, "", &HashSet::new(), Some(left));
        let common = plain.iter().find(|p| seeded.iter().any(|s| s.text == p.text)).expect("前提: 両方に出る候補がある");
        let with_left = seeded.iter().find(|s| s.text == common.text).unwrap();
        let head = common.data.first().expect("語がある");
        let shift = core.dict.cc(left.0, head.lcid) - core.dict.cc(0, head.lcid);
        assert!(shift.abs() > 0.5, "前提: 連接 ID で先頭の連接コストが動く ({shift})");
        assert!((with_left.value - common.value - shift).abs() < 1e-3, "{} - {} は {shift}", with_left.value, common.value);
    }

    #[test]
    fn after_an_english_head_the_reading_is_converted_as_following_a_suru_noun() {
        let core = Rc::new(KkcCore::open().unwrap());
        let rcid = core.suru_noun_rcid();
        assert!(rcid.is_some(), "辞書に ヘンコウ = 変更 がある");
        let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
        assert_eq!(e.convert_after_head(1, "した")[0], "下", "頭のあとの変換 (文頭から) は変わらない");
        assert_eq!(e.convert(1, "した")[0], "下", "先頭の変換も変わらない");
        let after = e.convert_after_english_head(1, "した");
        assert_eq!(after[0], "した", "{after:?}");
        let mut e = RustEngine::with_core(core).with_judge(no_judge);
        e.set_context("", Some(tail::Tail::after(rcid.unwrap())), false);
        assert_eq!(e.convert(1, "した"), after, "変更のあとの変換と同じ");
    }

    #[test]
    fn committed_tail_is_the_last_words_rcid_only_when_the_candidate_ends_the_committed_text() {
        let core = Rc::new(KkcCore::open().unwrap());
        let mut e = RustEngine::with_core(core.clone()).with_judge(no_judge);
        let cands = e.convert(1, "かいしゃのけん");
        let i = index_of(&cands, "会社の件");
        let want = e.last.as_ref().and_then(|(_, c)| c[i].last()).map(|elem| elem::Rcid(elem.rcid));
        assert!(want.is_some());
        assert_eq!(e.committed_tail(1, i, "会社の件").map(|t| t.rcid()), want);
        assert_eq!(e.committed_tail(1, i, "今日は会社の件").map(|t| t.rcid()), want, "候補で終わっていればよい");
        assert_eq!(e.committed_tail(1, i, "会社の件k"), None, "未確定のローマ字が続く");
        assert_eq!(e.committed_tail(1, i, "会社の件。"), None, "確定の後ろに文字が続く");
        assert_eq!(e.committed_tail(1, i, "会社の"), None);
        assert_eq!(e.committed_tail(1, i, ""), None);
        assert_eq!(e.committed_tail(2, i, "会社の件"), None, "古い revision");
        assert_eq!(e.committed_tail(1, 999, "会社の件"), None, "知らない添字");
        e.cancel();
        assert_eq!(e.committed_tail(1, i, "会社の件"), None, "cancel のあと");
    }

    type ComposerOver = crate::composer::Composer<RustEngine, crate::deps::FakeLexicon>;

    fn composer_after(core: &Rc<KkcCore>, tail: Option<elem::Rcid>, live: bool) -> ComposerOver {
        let lexicon = crate::deps::FakeLexicon::default().with_english_word(|w| w == "artifact");
        let mut c = ComposerOver::new(engine_after(core, tail), lexicon);
        c.set_live(live);
        c
    }

    fn type_keys(c: &mut ComposerOver, keys: &str) {
        for ch in keys.chars() {
            c.type_romaji(&ch.to_string());
        }
    }

    #[test]
    fn a_reading_after_an_english_word_does_not_start_from_the_committed_tail() {
        let core = Rc::new(KkcCore::open().unwrap());
        let left = Some(uketsuke_rcid(&core));
        assert_ne!(engine_after(&core, left).convert(1, "にとう"), engine_after(&core, None).convert(1, "にとう"), "前提: 同じ読みが組成の先頭なら連接 ID で順位が動く");
        let candidates = |tail| {
            let mut c = composer_after(&core, tail, false);
            type_keys(&mut c, "artifactnitou");
            c.flush_romaji();
            assert_eq!(c.phase(), crate::composer::Phase::Mixed);
            assert!(c.begin_conversion());
            c.candidates().iter().map(|x| x.text.clone()).collect::<Vec<_>>()
        };
        assert_eq!(candidates(left), candidates(None), "確定");
        let shown = |tail| {
            let mut c = composer_after(&core, tail, true);
            type_keys(&mut c, "artifactnitou");
            c.preedit()
        };
        assert_eq!(shown(left), shown(None), "live の表示");
    }

    #[test]
    fn a_reading_after_a_pinned_word_does_not_start_from_the_committed_tail() {
        let core = Rc::new(KkcCore::open().unwrap());
        let left = Some(uketsuke_rcid(&core));
        let first = |tail| engine_after(&core, tail).convert(1, "とう")[0].clone();
        assert_ne!(first(left), first(None), "前提: 同じ読みが組成の先頭なら連接 ID で先頭が変わる");
        let after_pin = |tail, more: &str| {
            let mut c = composer_after(&core, tail, true);
            type_keys(&mut c, "tounoyoteiwo");
            assert!(c.backspace());
            let pinned = c.display().into_owned();
            type_keys(&mut c, more);
            let shown = c.display().into_owned();
            shown.strip_prefix(pinned.as_str()).unwrap_or_else(|| panic!("固定した {pinned} が先頭にない: {shown}")).to_string()
        };
        assert_eq!(after_pin(left, "tou"), first(None), "固定したあとは文頭から変換する");
        for more in ["tou", "touwo", "touwosuma"] {
            assert_eq!(after_pin(left, more), after_pin(None, more), "{more}");
        }
    }

    #[test]
    fn the_first_reading_of_a_composition_starts_from_the_committed_tail() {
        let core = Rc::new(KkcCore::open().unwrap());
        let left = Some(uketsuke_rcid(&core));
        for live in [false, true] {
            let mut c = composer_after(&core, left, live);
            type_keys(&mut c, "touwo");
            if !live {
                assert!(c.begin_conversion());
            }
            assert_eq!(c.display(), "等を", "live={live}");
        }
    }

    fn typo_core() -> KkcCore {
        KkcCore::open_with_typo(typo::rule::ALL).unwrap()
    }

    fn first_text(core: &KkcCore, reading: &str) -> String {
        core.convert_all(reading).main.iter().find(|c| c.source == result::Source::Full).map(|c| c.text.clone()).unwrap_or_default()
    }

    #[test]
    fn 打ち間違えた読みでも辞書の語が先頭の候補になる() {
        let core = typo_core();
        for (typed, want) in [("つずける", "続ける"), ("がこう", "学校"), ("おとさん", "お父さん"), ("あない", "案内")] {
            let texts: Vec<String> = core.convert_all(typed).main.iter().map(|c| c.text.clone()).collect();
            assert_eq!(texts.first().map(String::as_str), Some(want), "{typed}: {texts:?}");
        }
        // みなの は 皆の としても正しいので、補正した候補は先頭でなくてもよい
        let texts: Vec<String> = core.convert_all("みなの").main.iter().map(|c| c.text.clone()).collect();
        assert!(texts.iter().take(5).any(|t| t == "みんなの"), "{texts:?}");
    }

    #[test]
    fn 補正した候補も読みをつなぐと打った読みになり_語の読みは打った読みのまま() {
        let core = typo_core();
        let converted = core.convert_all("がこうにいく");
        let cand = converted.main.iter().find(|c| c.text.starts_with("学校")).expect("学校 の候補");
        assert!(cand.is_corrected());
        assert_eq!(cand.ruby(), "ガコウニイク");
        assert!(cand.data.iter().any(|e| e.typo && e.word == "学校" && e.ruby == "ガコウ"));
    }

    #[test]
    fn 正しく打った読みの先頭は補正が入っても変わらない() {
        let on = typo_core();
        let off = KkcCore::open_with_typo(0).unwrap();
        for reading in ["おばさん", "ちず", "きょうはいいてんきですね", "がっこうにいく", "こんにちは", "ありがとうございます", "おとうさん", "あんない", "みんなのこえ", "ほんをよむ"] {
            assert_eq!(first_text(&on, reading), first_text(&off, reading), "{reading}");
        }
    }

    #[test]
    fn おばさんは補正されず_おばあさんは候補に残るだけ() {
        let core = typo_core();
        let texts: Vec<String> = core.convert_all("おばさん").main.iter().map(|c| c.text.clone()).collect();
        assert_eq!(texts[0], "おばさん");
    }

    #[test]
    fn 補正を使う語は1つの候補に上限までしか入らない() {
        let core = typo_core();
        for reading in ["がこうにいてあんないをみなのためにつずけるおとさん", "おとさんがこうつずけるあない"] {
            for c in core.convert_all(reading).main {
                assert!(c.data.iter().filter(|e| e.typo).count() <= typo::MAX_PER_SENTENCE, "{reading}");
            }
        }
    }

    #[test]
    fn ちずとちづは辞書にある読みの方へだけ届き_打った方は残る() {
        let core = typo_core();
        let texts = |reading: &str| -> Vec<String> { core.convert_all(reading).main.iter().map(|c| c.text.clone()).collect() };
        assert!(texts("ちづ").iter().take(5).any(|t| t == "地図"), "ちづ -> 地図: {:?}", texts("ちづ"));
        assert_eq!(texts("ちず")[0], "地図");
        assert!(texts("ちづ").iter().any(|t| t == "ちづ"), "打った読みの候補は残る");
        // きず -> 傷、きづ -> 傷 (辞書が キズ だけなら ヅ を ズ に直して届く)
        assert!(texts("きづ").iter().take(5).any(|t| t == "傷"), "{:?}", texts("きづ"));
    }

    #[test]
    fn open_は補正を持たない() {
        let core = KkcCore::open().unwrap();
        assert!(core.convert_all("つずける").main.iter().all(|c| !c.is_corrected()));
        assert!(core.convert_all("がこう").main.iter().all(|c| !c.is_corrected()));
    }

    #[test]
    fn 補正した候補は_末尾に足す候補にも単語の候補にも入らない() {
        let core = typo_core();
        for reading in ["かじ", "かこ"] {
            let converted = core.convert_all(reading);
            let (corrected, typed): (Vec<_>, Vec<_>) = converted.main.iter().partition(|c| c.is_corrected());
            assert!(corrected.iter().all(|c| matches!(c.source, result::Source::Full | result::Source::FirstClause)), "{reading}: 単語の候補には入らない");
            assert!(!typed.is_empty());
        }
        let mut top = Vec::new();
        let rest: Vec<result::Cand> = core.convert_all("かじ").main;
        append_tail(&mut top, &rest, "カジ");
        assert!(top.iter().all(|c| !c.is_corrected()));
    }

    #[test]
    fn 審判がないとき_補正した候補は先頭に出る場合を除いて後ろに回る() {
        // 添字: 0 打った読みのまま -15.2, 1 打った読みのまま -17.6, 2 補正 -14.9, 3 補正 -20.0
        let values = [-15.2, -17.6, -14.9, -20.0];
        let corrected = [false, false, true, true];
        let mut ranked = vec![2, 0, 1, 3];
        let demoted = demote_corrected(&mut ranked, &values, &corrected, true);
        assert_eq!(ranked, vec![2, 0, 1], "-14.9 は打った読みのままのどれよりも高いので先頭");
        assert_eq!(demoted, vec![3]);
        let mut ranked = vec![2, 0, 1, 3];
        let demoted = demote_corrected(&mut ranked, &values, &corrected, false);
        assert_eq!(ranked, vec![0, 1]);
        assert_eq!(demoted, vec![2, 3]);
    }

    fn word(surface: &str, ruby: &str) -> Rc<elem::Elem> {
        Rc::new(elem::Elem::new(surface.to_string(), ruby.to_string(), 0, 0, 0, -5.0))
    }

    /// `words` は (表記, 読み) の並び。候補の表記はそれをつないだもの。
    fn entry(words: &[(&str, &str)], value: f32, source: result::Source, judge_total: Option<f64>) -> Entry {
        let text: String = words.iter().map(|w| w.0).collect();
        let data = words.iter().map(|w| word(w.0, w.1)).collect();
        Entry { cand: result::Cand::new(text, value, data, source), judge_total, counter: false }
    }

    fn texts(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|e| e.cand.text.as_str()).collect()
    }

    /// 先頭 3 件 (最良の合計 -30) を並べたあとに `rest` を足す
    fn with_head(rest: Vec<Entry>) -> Vec<Entry> {
        use result::Source::Full;
        let mut list = vec![
            entry(&[("最", "サイ"), ("良", "リョウ"), ("です", "デス")], -10.0, Full, Some(-30.0)),
            entry(&[("二", "ニ"), ("番", "バン"), ("です", "デス")], -11.0, Full, Some(-31.0)),
            entry(&[("三", "サン"), ("番", "バン"), ("です", "デス")], -12.0, Full, Some(-32.0)),
        ];
        list.extend(rest);
        list
    }

    #[test]
    fn 短い漢字語を含む合成候補は審判の合計が12離れたら落とし_含まない合成候補は35まで残す() {
        use result::Source::Full;
        let list = with_head(vec![
            entry(&[("賈詡", "カク"), ("にします", "ニシマス")], -28.0, Full, Some(-41.0)),
            entry(&[("賈詡", "カク"), ("にします", "ニシマス")], -28.0, Full, Some(-43.5)),
            entry(&[("較正", "コウセイ"), ("し", "シ"), ("ます", "マス")], -28.0, Full, Some(-59.0)),
            entry(&[("較正", "コウセイ"), ("し", "シ"), ("ます", "マス")], -28.0, Full, Some(-66.5)),
        ]);
        let shown = prune_implausible(list, "よみ", "ヨミ", false);
        assert_eq!(shown.iter().map(|e| e.judge_total).collect::<Vec<_>>(), [Some(-30.0), Some(-31.0), Some(-32.0), Some(-41.0), Some(-59.0)]);
    }

    #[test]
    fn 読みが2音以下の漢字_数字_カタカナの語だけを短い語と数える() {
        assert!(is_short_word(&word("偈", "ゲ")));
        assert!(is_short_word(&word("賈詡", "カク")));
        assert!(is_short_word(&word("8", "ハチ")));
        assert!(is_short_word(&word("ゲ", "ゲ")));
        assert!(!is_short_word(&word("較正", "コウセイ")));
        assert!(!is_short_word(&word("し", "シ")), "ひらがなの機能語は短い語ではない");
        assert!(!is_short_word(&word("、", "、")), "記号は短い語ではない");
        assert!(!is_short_word(&word("換字", "カンジ")));
        assert!(is_short_word(&word("強", "キョウ")), "漢字 1 字は 2 拍まで (拗音は 1 拍)");
        assert!(!is_short_word(&word("兎", "ウサギ")), "訓読みの普通の語は短い語ではない");
        assert!(!is_short_word(&word("迎", "ムカエ")));
        assert!(is_short_word(&word("十", "ジュウ")), "漢数字も短い語 (五連絡 の 五 は ご の差し替え)");
        assert!(!is_short_word(&word("強", "キョウジ")), "3 拍");
        assert!(!is_short_word(&word("今日", "キョウ")), "2 字の語は 2 音まで");
    }

    #[test]
    fn 最良の候補にもある短い語は差し替えとは見なさない() {
        use result::Source::Full;
        let list = with_head(vec![entry(&[("本", "ホン"), ("を", "ヲ"), ("較正", "コウセイ")], -28.0, Full, Some(-59.0))]);
        let best = |w: &str| entry(&[(w, "ホン"), ("を", "ヲ"), ("構成", "コウセイ")], -10.0, Full, Some(-30.0));
        let mut same = list.clone();
        same[0] = best("本");
        assert_eq!(prune_implausible(same, "よみ", "ヨミ", false).len(), 4, "本 は最良にもある");
        let mut other = list;
        other[0] = best("品");
        assert_eq!(prune_implausible(other, "よみ", "ヨミ", false).len(), 3, "本 は最良になく、29 離れている");
    }

    #[test]
    fn 先頭の三件は短い語の差し替えでなければ遠くても落とさない() {
        use result::Source::Full;
        let list = vec![
            entry(&[("審判", "シンパン"), ("の", "ノ")], -10.0, Full, Some(-30.0)),
            entry(&[("遠方", "エンポウ"), ("い", "イ")], -40.0, Full, Some(-190.0)),
            entry(&[("遠方", "エンポウ"), ("い", "イ")], -41.0, Full, Some(-191.0)),
            entry(&[("遠方", "エンポウ"), ("い", "イ")], -42.0, Full, Some(-192.0)),
        ];
        assert_eq!(prune_implausible(list, "よみ", "ヨミ", false).len(), 3);
    }

    #[test]
    fn 末尾の句読点は語に数えず_1語の同音語は遠くても残す() {
        use result::Source::{FirstClause, Full};
        let list = with_head(vec![
            entry(&[("各", "カク"), ("。", "。")], -60.0, Full, Some(-99.0)),
            entry(&[("斯く", "カク"), ("。", "。")], -60.0, FirstClause, None),
            entry(&[("郭", "カク"), ("！", "！"), ("？", "？")], -60.0, Full, Some(-99.0)),
            entry(&[("軌間", "キカン"), ("が", "ガ"), ("。", "。")], -60.0, Full, Some(-99.0)),
            entry(&[("遠", "エ"), ("い", "イ"), ("。", "。")], -60.0, Full, Some(-99.0)),
        ]);
        assert_eq!(texts(&prune_implausible(list, "かく。", "カク。", false))[3..], ["各。", "斯く。", "郭！？"]);
    }

    #[test]
    fn 審判が動いたとき_合計を持たない合成候補は短い漢字語がなく_value_が近いものだけ残す() {
        use result::Source::{FirstClause, Full};
        let list = with_head(vec![
            entry(&[("各", "カク"), ("西", "ニシ"), ("ます", "マス")], -11.0, FirstClause, None),
            entry(&[("近所", "キンジョ"), ("です", "デス")], -11.0, FirstClause, None),
            entry(&[("遠所", "エンジョ"), ("です", "デス")], -11.0 - PRUNE_VALUE_GAP as f32 - 1.0, FirstClause, None),
            entry(&[("審判", "シンパン"), ("済み", "ズミ")], -40.0, Full, Some(-40.0)),
        ]);
        let shown = prune_implausible(list, "よみ", "ヨミ", false);
        assert_eq!(texts(&shown)[3..], ["近所です", "審判済み"]);
    }

    #[test]
    fn 審判が動かなかったときは_value_が最良から15以内の合成候補だけ残す() {
        use result::Source::{FirstClause, Full};
        let list = vec![
            entry(&[("最", "サイ"), ("良", "リョウ")], -10.0, Full, None),
            entry(&[("二", "ニ"), ("番", "バン")], -11.0, Full, None),
            entry(&[("三", "サン"), ("番", "バン")], -12.0, Full, None),
            entry(&[("近", "チカ"), ("い", "イ")], -24.5, Full, None),
            entry(&[("遠", "エ"), ("い", "イ")], -25.5, Full, None),
            entry(&[("遠", "エ"), ("い", "イ")], -30.0, FirstClause, None),
        ];
        assert_eq!(texts(&prune_implausible(list, "よみ", "ヨミ", false))[3..], ["近い"]);
    }

    #[test]
    fn 読みそのままのひらがなとカタカナは出どころと遠さによらず残す() {
        use result::Source::{FirstClause, Full};
        let list = with_head(vec![
            entry(&[("よ", "ヨ"), ("み", "ミ")], -60.0, Full, Some(-95.0)),
            entry(&[("ヨ", "ヨ"), ("ミ", "ミ")], -60.0, FirstClause, None),
            entry(&[("読", "ヨ"), ("み", "ミ")], -60.0, Full, Some(-95.0)),
        ]);
        assert_eq!(texts(&prune_implausible(list, "よみ", "ヨミ", false))[3..], ["よみ", "ヨミ"]);
    }

    #[test]
    fn 一語で読み全体を覆う同音語は遠くても全部残す() {
        let mut e = ime_engine().with_judge(no_judge);
        let shown = e.convert(1, "かく");
        for want in ["書く", "描く", "欠く", "掻く", "角", "核", "格", "各"] {
            assert!(shown.iter().any(|t| t == want), "{want} が候補にない: {shown:?}");
        }
    }

    fn totals_judge(_context: &str, texts: &[&str], _scores: &[f32]) -> Option<Judged> {
        // 順位 k の候補の合計を -10 * k にする (最良 0、4 位以降は 20 以上離れる)
        let totals: Vec<f64> = (0..texts.len()).map(|k| -10.0 * k as f64).collect();
        Some(Judged { order: (0..texts.len()).collect(), totals })
    }

    fn order_only_identity(_context: &str, texts: &[&str], _scores: &[f32]) -> Option<Judged> {
        Some(order_only((0..texts.len()).collect()))
    }

    #[test]
    fn 審判の合計を持つとき_離れた合成候補は表示から外れ_語の情報も揃う() {
        let core = Rc::new(KkcCore::open_with_limits(Limits::IME).unwrap());
        let plain = RustEngine::with_core(core.clone()).with_judge(order_only_identity).convert(1, "げっしょ");
        let mut e = RustEngine::with_core(core).with_judge(totals_judge);
        let shown = e.convert(1, "げっしょ");
        assert!(shown.len() < plain.len(), "{} < {}", shown.len(), plain.len());
        assert_eq!(shown[..3], plain[..3]);
        for (i, t) in shown.iter().enumerate() {
            let surface: String = e.words(1, i).unwrap().iter().map(|(w, _)| w.as_str()).collect();
            assert_eq!(&surface, t, "候補と語の情報の添字が揃っている");
        }
    }

    #[test]
    fn 審判がないときも_同音語の全文と読みのカタカナは残る() {
        let mut e = ime_engine().with_judge(no_judge);
        let shown = e.convert(1, "かいとうします");
        for want in ["回答します", "解答します", "解凍します"] {
            assert!(shown.contains(&want.to_string()), "{want}: {shown:?}");
        }
        assert!(shown.contains(&"カイトウシマス".to_string()), "{shown:?}");
    }

    /// 本物の審判と IME と同じ変換で表示する候補。モデルが無い環境では `None`。
    fn shown_with_real_judge(reading: &str) -> Option<Vec<String>> {
        shown_with_real_judge_after(reading, false)
    }

    /// `after_english_head` は読みの左に英単語がある (gitをこうしん の をこうしん)。
    fn shown_with_real_judge_after(reading: &str, after_english_head: bool) -> Option<Vec<String>> {
        if !crate::judge::has_test_model() {
            eprintln!("skip: no judge model in resources/judge");
            return None;
        }
        let core = Rc::new(KkcCore::open_with_typo(typo::rule::ALL).unwrap());
        let mut e = RustEngine::with_core(core).with_judge(crate::judge::rerank_test_model);
        Some(if after_english_head { e.convert_after_english_head(1, reading) } else { e.convert(1, reading) })
    }

    #[test]
    fn 本物の審判で_的外れな合成候補は落ち_稀でも実在する語は残る() {
        let keep = [
            ("こうせいします", ["較正します", "公正します", "厚生します"].as_slice()),
            ("しきゅうれんらくして", &["鍼灸連絡して", "進級連絡して", "新旧連絡して"]),
            ("しんきゅうしました", &["新旧しました"]),
            ("せいさんします", &["成算します"]),
            ("かんじをへんかん", &["監事を変換", "換字を変換"]),
            ("こうべにいく", &["コウベに行く"]),
            ("けんしょうをかくにん", &["謙称を確認"]),
            ("こうしん", &["亢進", "後進", "庚申"]),
            ("かく。", &["各。", "欠く。", "郭。"]),
            ("こうせい。", &["硬性。", "康正。", "校生。"]),
            ("きかんが。", &["軌間が。", "奇観が。"]),
            ("ほんをこうせいします", &["本を較正します", "本を公正します"]),
            ("あさこうせいします", &["朝公正します"]),
            ("はい、こうせいします", &["はい、更生します", "はい、鋼製します"]),
        ];
        let drop = [
            ("かくにします", ["賈詡にします", "各西ます", "斯くにします"].as_slice()),
            ("げっしょ", &["偈っしょ", "毛っしょ", "気っしょ"]),
            ("はちせだい", &["八畝第", "八畝台"]),
        ];
        for (reading, wants) in keep {
            let Some(shown) = shown_with_real_judge(reading) else { return };
            for want in wants {
                assert!(shown.iter().any(|t| t == want), "{reading}: {want} が消えた: {shown:?}");
            }
        }
        let Some(shown) = shown_with_real_judge_after("をこうしん", true) else { return };
        for want in ["を亢進", "を後進", "を庚申"] {
            assert!(shown.iter().any(|t| t == want), "gitをこうしん: {want} が消えた: {shown:?}");
        }
        for (reading, junk) in drop {
            let Some(shown) = shown_with_real_judge(reading) else { return };
            for bad in junk {
                assert!(!shown.iter().any(|t| t == bad), "{reading}: {bad} が残っている: {shown:?}");
            }
        }
    }

    /// 品詞 ID つきの `entry`。`words` は (表記, 読み, 左 ID, 右 ID)。
    fn entry_ids(words: &[(&str, &str, usize, usize)], value: f32, source: result::Source, judge_total: Option<f64>) -> Entry {
        let text: String = words.iter().map(|w| w.0).collect();
        let data = words.iter().map(|w| Rc::new(elem::Elem::new(w.0.to_string(), w.1.to_string(), w.2, w.3, 0, -5.0))).collect();
        Entry { cand: result::Cand::new(text, value, data, source), judge_total, counter: false }
    }

    #[test]
    fn 先頭で助詞の位置に助詞の読みの短い内容語を書いた候補は順位によらず落とす() {
        use result::Source::Full;
        let list = vec![
            entry_ids(&[("結果が", "ケッカガ", 1314, 148)], -10.0, Full, Some(-30.0)),
            entry_ids(&[("結果", "ケッカ", 1314, 1314), ("画", "ガ", 1298, 1298)], -20.0, Full, Some(-45.0)),
            entry_ids(&[("血管", "ケッカ", 1285, 1285), ("が", "ガ", 148, 148)], -21.0, Full, Some(-46.0)),
        ];
        let shown = prune_implausible(list, "けっかが", "ケッカガ", false);
        assert_eq!(texts(&shown), ["結果が", "血管が"], "2 位でも 結果画 は落とす");
    }

    #[test]
    fn 助詞の位置の語でも審判の合計が先頭に近ければ残す() {
        use result::Source::Full;
        let best = || entry_ids(&[("田舎", "イナカ", 1285, 1285), ("で", "デ", 149, 149), ("の人", "ノヒト", 368, 1285)], -10.0, Full, Some(-30.0));
        let city = |total: f64| entry_ids(&[("田舎", "イナカ", 1285, 1285), ("出", "デ", 1285, 1285), ("の人", "ノヒト", 368, 1285)], -20.0, Full, Some(total));
        assert_eq!(prune_implausible(vec![best(), city(-40.0)], "よみ", "ヨミ", false).len(), 2, "10 離れた 田舎出の人 は実在の語");
        assert_eq!(prune_implausible(vec![best(), city(-43.0)], "よみ", "ヨミ", false).len(), 1, "13 離れたら落とす");
    }

    #[test]
    fn 漢字を2つ並べた候補も審判の合計が20以上離れたときだけ落とす() {
        use result::Source::Full;
        let best = || entry_ids(&[("西川", "ニシカワ", 1285, 1285), ("です", "デス", 460, 460)], -10.0, Full, Some(-30.0));
        let split = |total: f64| entry_ids(&[("西", "ニシ", 1285, 1285), ("川", "カワ", 1285, 1285), ("です", "デス", 460, 460)], -20.0, Full, Some(total));
        assert_eq!(prune_implausible(vec![best(), split(-45.0)], "よみ", "ヨミ", false).len(), 2, "15 離れた 西|川 は残す");
        assert_eq!(prune_implausible(vec![best(), split(-51.0)], "よみ", "ヨミ", false).len(), 1, "21 離れたら落とす");
    }

    #[test]
    fn 英単語のあとの助詞は同音の一覧にしない_ただし英単語のあとでなければ残す() {
        use result::Source::Full;
        let list = || {
            vec![
                entry_ids(&[("の", "ノ", 368, 368)], -4.0, Full, Some(-22.0)),
                entry_ids(&[("野", "ノ", 1285, 1285)], -13.0, Full, Some(-36.0)),
                entry_ids(&[("乗", "ノ", 1285, 1285)], -16.0, Full, Some(-42.0)),
            ]
        };
        assert_eq!(texts(&prune_implausible(list(), "の", "ノ", true)), ["の"], "Git野 Git乗 は誰も書かない");
        assert_eq!(texts(&prune_implausible(list(), "の", "ノ", false)), ["の", "野", "乗"], "の だけを打ったときの同音語の一覧は残す");
    }

    #[test]
    fn 結合文字の濁点が付いた候補は落とす() {
        use result::Source::Word;
        let list = with_head(vec![entry(&[("の\u{3099}", "ノ")], -20.0, Word, None), entry(&[("野", "ノ")], -21.0, Word, None)]);
        assert_eq!(texts(&prune_implausible(list, "の", "ノ", false))[3..], ["野"]);
    }

    #[test]
    fn 二位と三位は短い語の差し替えで審判の合計が22離れたときだけ落とす() {
        use result::Source::Full;
        let list = |total: f64| {
            vec![
                entry(&[("今日", "キョウ"), ("は", "ハ"), ("休み", "ヤスミ")], -10.0, Full, Some(-30.0)),
                entry(&[("今日", "キョウ"), ("は", "ハ"), ("休", "ヤスミ")], -12.0, Full, Some(-32.0)),
                entry(&[("強", "キョウ"), ("は", "ハ"), ("休み", "ヤスミ")], -20.0, Full, Some(total)),
            ]
        };
        assert_eq!(prune_implausible(list(-51.0), "よみ", "ヨミ", false).len(), 3, "21 離れは残す");
        assert_eq!(prune_implausible(list(-53.0), "よみ", "ヨミ", false).len(), 2, "23 離れで短い語の差し替え");
    }
}
