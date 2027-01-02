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
mod prune;
mod surname;

use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;

use crate::composer::CandidateEngine;
use crate::judge::Judged;
use prune::{is_reading_text, prune_implausible, short_words, words_before_punct, Entry, PAIR_JUDGE_GAP, SLOT_JUDGE_GAP, SWAP_JUDGE_GAP, SWAP_SHORT_JUDGE_GAP};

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

/// 審判が動くときだけ、`Limits::full` に入らなかった全文候補から足して採点する数。審判がなければ、engine の順で下位の合成候補が並ぶだけなので使わない。
const JUDGE_RESERVE: usize = 20;

/// 候補一覧を開くときに足す、文節を差し替えた候補 (`swap`) の最大数。審判にかける数で、engine の value が高い順。
/// 8 と 24 は同じ結果で、4 では 9 文節のうち 1 文節少ない (dev の全文入力)。多くは表示に値しない合成なので、少ない方を採る。
const SWAP_MAX: usize = 4;

/// 辞書と辞書引きのメモ。コントローラ (入力クライアント) 間で共有する。
pub struct KkcCore {
    dict: Dictionary,
    cache: RefCell<lattice::LookupCache>,
    /// 変換間で使い回す regs のバッファ (`lattice::Scratch`)
    scratch: RefCell<lattice::Scratch>,
    /// 追加語と一般名詞の補正値 (`dev_kana_words.txt` のカタカナ語と `extra_words.tsv` の読みつきの語)。`open` は空のまま (azooKey と同じ結果を保つ)。上限 (`Limits`) も `open` は PARITY、`open_with_config` は IME。
    extra: lattice::ExtraWords,
    surnames: surname::Table,
    /// 打ち間違いの補正。`open` は off (azooKey と同じ結果を保つ)、`open_with_config` は設定のとおり。
    typo: typo::Typo,
    limits: Limits,
    /// 審判に足して渡す全文候補の数。`open_with_config` だけ `JUDGE_RESERVE`、ほかは 0。
    judge_reserve: usize,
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
        let mut core = Self::open_with_extra(lattice::ExtraWords::from_files(config.dev_kana_words_path.as_deref(), config.extra_words_path.as_deref()), Limits::IME, true, if config.typo_correction { typo::Typo::new(typo::rule::ALL) } else { typo::Typo::off() })?;
        core.surnames = surname::Table::new(config.surnames_path.clone());
        core.judge_reserve = JUDGE_RESERVE;
        Ok(core)
    }

    fn open_with_extra(extra: lattice::ExtraWords, limits: Limits, skip_symbols: bool, typo: typo::Typo) -> Result<Self, DictError> {
        let cache = if skip_symbols { lattice::LookupCache::skipping_symbols() } else { lattice::LookupCache::new() };
        Ok(Self { dict: Dictionary::open_default()?, cache: RefCell::new(cache), scratch: RefCell::new(lattice::Scratch::default()), extra, surnames: surname::Table::default(), typo, limits, judge_reserve: 0, suru_noun: std::cell::OnceCell::new() })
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
        self.convert_reading(reading, open_from, left, false)
    }

    fn convert_reading(&self, reading: &str, open_from: Option<usize>, left: Option<elem::Rcid>, standalone: bool) -> Converted {
        if reading.is_empty() {
            return Converted::default();
        }
        let katakana = dict::to_katakana(reading);
        let chars: Vec<char> = katakana.chars().collect();
        let mut scratch = self.scratch.borrow_mut();
        let mut lat = lattice::Lattice::build(&self.dict, &mut self.cache.borrow_mut(), &self.extra, &self.typo, &chars, &mut scratch);
        // 食材など同音の名詞は文脈がないと区別できない。審判のない再計算では元の辞書値を使う。
        let adjusted = if standalone && self.cache.borrow().revive {
            lat.standalone_nouns(&self.extra, open_from.unwrap_or(chars.len()))
        } else {
            Vec::new()
        };
        if let Some(left) = left {
            lat.start_after(left);
        }
        lat.run(&self.dict, self.limits.n_best, open_from);
        let full = self.limits.full_for(chars.len());
        let converted = if adjusted.is_empty() {
            result::process(&self.dict, &lat, &katakana, full)
        } else {
            result::process_keeping(&self.dict, &lat, &katakana, full, &|path| path.allows_standalone_noun(&adjusted))
        };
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

pub(crate) fn particle_tail(context: &str) -> Option<tail::Tail> {
    let mut chars = context.chars().rev();
    let last = chars.next()?;
    if !elem::is_hiragana(last) || !chars.next().is_some_and(|c| elem::is_kanji(c) || matches!(c, 'ァ'..='ヶ' | 'ー')) {
        return None;
    }
    let surface = last.to_string();
    let ruby = dict::to_katakana(&surface);
    let particle = shared_core()?.headwords(&ruby).into_iter()
        .filter(|e| e.word == surface && elem::is_noun_particle(usize::from(e.rcid)))
        .max_by(|a, b| a.value.total_cmp(&b.value))?;
    Some(tail::Tail::with_clause(elem::Rcid(usize::from(particle.rcid)), surface, ruby))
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

/// 短い読みの表示を切り替える最小の差。かなとの差だけでは「よると」の途中に「夜」が出るので次点とも比べる。
const SHORT_LIVE_GAP: f64 = 9.0;
/// 句読点まで打てば語の途中で変換してしまう心配が減る。
const SHORT_PUNCT_GAP: f64 = 6.0;

fn short_live_pick(
    context: &str, reading: &str, body: Option<&str>, loanword: bool, texts: &[String], scores: &[f32], j: &Judged,
) -> Option<usize> {
    let (&first, &second) = j.order.first().zip(j.order.get(1))?;
    let best = *j.likelihood.get(first)?;
    let judge_gap = best - *j.likelihood.get(second)?;
    let dict_gap = f64::from(scores[first] - scores[second]);
    let agree = dict_gap > 0.0 && judge_gap > 0.0;
    if loanword && agree {
        return Some(first);
    }
    let gap = judge_gap + dict_gap;
    if let Some(body) = body {
        return (body.chars().count() == 2 && !body.contains('ー')
            && gap >= SHORT_PUNCT_GAP && texts[first].contains(elem::is_kanji)).then_some(first);
    }
    if !crate::context::ends_with_word(context) {
        let start = context.is_empty() || context.ends_with(['。', '？', '！', '\n']);
        return (start && reading.chars().count() == 2 && !reading.contains('ー')
            && agree && gap >= SHORT_LIVE_GAP
            && texts[first].contains(elem::is_kanji)).then_some(first);
    }
    let kana = texts.iter().position(|s| s == reading)?;
    (gap >= SHORT_LIVE_GAP && best - *j.likelihood.get(kana)? >= SHORT_LIVE_GAP
        && texts[first].contains(|c| elem::is_kanji(c) || matches!(c, 'ァ'..='ヺ'))).then_some(first)
}

/// Rust 実装のかな漢字変換エンジン。
pub struct RustEngine {
    core: Option<Rc<KkcCore>>,
    judge: Judge,
    #[cfg(test)]
    injected_judge: bool,
    compare: Compare,
    /// 審判に渡す文脈 (アプリで直前に確定した文字列)。メモリ上だけで、ログにも書かない。
    context: String,
    /// いまのアプリが英語を打つアプリか (`context::ContextStore::is_english_app`)。行頭でも審判に聞くかの判断に使う。
    english_app: bool,
    /// 組成の別の部分の続きを変換している間だけ true。文脈が空でも文頭ではない。
    after_head: bool,
    /// 直近の変換の revision と、返した候補ごとの `Candidate.data`。`words` が読む。
    last: Option<(u64, Vec<Vec<Rc<elem::Elem>>>)>,
    /// 直近の変換が数字経路で、返した第 1 候補が数字 + 助数詞 1 語だけのとき、その revision。`counter_follows_digits` が読む。
    counter_revision: Option<u64>,
    compound_revision: Option<u64>,
    confident_short: bool,
    /// 直前に確定した文節 (最後の語の右の連接 ID と、読み・表記)。変換の左端に置く。メモリ上だけで、ログにも書かない。
    tail: Option<tail::Tail>,
    /// 直近の変換の先頭と全文経路。候補一覧を開くときの文節の差し替え (`swapped_candidates`) の元で、変換のたびに置き換わる。
    swap: Option<swap::Base>,
}

impl RustEngine {
    pub fn new() -> Self {
        Self { core: shared_core(), confident_short: false, judge: crate::judge::rerank, #[cfg(test)] injected_judge: false, compare: crate::judge::margin, context: String::new(), english_app: false, last: None, counter_revision: None, compound_revision: None, tail: None, swap: None, after_head: false }
    }

    #[cfg(test)]
    pub fn with_core(core: Rc<KkcCore>) -> Self {
        Self { core: Some(core), confident_short: false, judge: crate::judge::rerank, injected_judge: false, compare: crate::judge::margin, context: String::new(), english_app: false, last: None, counter_revision: None, compound_revision: None, tail: None, swap: None, after_head: false }
    }

    fn can_judge(&self) -> bool {
        #[cfg(test)]
        if self.injected_judge {
            return true;
        }
        crate::judge::can_rerank()
    }

    /// 審判を差し替える (テスト用。実際の並べ替え経路を fake で通す)。
    #[cfg(test)]
    pub fn with_judge(mut self, judge: Judge) -> Self {
        self.judge = judge;
        self.injected_judge = true;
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

/// 「の公演」と「の + 講演」のように、片方だけが 1 語なら両方を分けたときの辞書点の差を返す。
/// 共通部分の読み・表記と両端の品詞が変わらなければ、品詞連接点は相殺できる。
fn separate_cost(core: &KkcCore, joined: &result::Cand, other: &result::Cand, carried: bool) -> Option<f32> {
    let (mut a, mut b) = (joined.data.as_slice(), other.data.as_slice());
    let same = |(u, v): (&Rc<elem::Elem>, &Rc<elem::Elem>)| u.word == v.word && u.ruby == v.ruby;
    while a.last().zip(b.last()).is_some_and(same) {
        a = &a[..a.len() - 1];
        b = &b[..b.len() - 1];
    }
    let at_start = a.len() == 1;
    while a.first().zip(b.first()).is_some_and(same) {
        a = &a[1..];
        b = &b[1..];
    }
    let (word, replacement) = match (a, b) {
        ([f], [u, v]) if f.lcid == u.lcid && f.rcid == v.rcid && f.ruby.strip_prefix(&u.ruby)? == v.ruby => {
            if u.word.chars().all(elem::is_hiragana) {
                (f.word.strip_prefix(&u.word)?, v)
            } else if v.word.chars().all(elem::is_hiragana) {
                (f.word.strip_suffix(&v.word)?, u)
            } else {
                return None;
            }
        }
        // 確定した助詞を含む見出しは、先頭の助詞を外した後も左の品詞 ID が助詞のまま。
        ([f], [v]) if carried && at_start && elem::is_noun_particle(f.lcid) && f.lcid != v.lcid
            && f.rcid == v.rcid && f.ruby == v.ruby => (f.word.as_str(), v),
        _ => return None,
    };
    if word == replacement.word || word.is_empty() || word.len() != replacement.word.len()
        || !word.chars().all(elem::is_kanji) || !replacement.word.chars().all(elem::is_kanji) {
        return None;
    }
    let original = core.headwords(&replacement.ruby).into_iter()
        .filter(|e| e.word == word && usize::from(e.lcid) == replacement.lcid && usize::from(e.rcid) == replacement.rcid)
        .map(|e| e.value).reduce(f32::max)?;
    Some(replacement.value() - original)
}

/// 1 語にまとまった候補が先頭のときだけ、同じ分け方の辞書点と審判の点で同音語を比べ直す。
fn prefer_homophone(core: &KkcCore, top: &[result::Cand], slots: &[usize], carried: bool, judged: &mut Judged) {
    let Some(&first) = judged.order.first() else { return };
    let best = &top[slots[first]];
    if judged.likelihood.len() != slots.len() || best.source != result::Source::Full || best.is_corrected() {
        return;
    }
    let mut pick = 0;
    let mut gain = 0.0;
    for (i, &k) in judged.order.iter().enumerate().skip(1) {
        let other = &top[slots[k]];
        let lm = judged.likelihood[k] - judged.likelihood[first];
        if lm <= 0.0 || other.source != result::Source::Full || other.is_corrected() {
            continue;
        }
        let Some(relative) = separate_cost(core, best, other, carried) else { continue };
        let score = lm + f64::from(relative);
        if score > gain {
            gain = score;
            pick = i;
        }
    }
    judged.order[..=pick].rotate_right(1);
}

/// 同じ読み・分割で動詞・形容詞・副詞の 1 語だけ表記が違うとき、逆転に必要な点差。
fn spelling_margin(a: &result::Cand, b: &result::Cand) -> Option<f64> {
    // 調整用の両ファイルで、かなから漢字への改善が悪化の 3 倍になる最小の境界。
    const KANJI_MARGIN: f64 = 0.181_234_836_578_369_14;
    if a.data.len() != b.data.len() {
        return None;
    }
    let mut margin = None;
    for (x, y) in a.data.iter().zip(&b.data) {
        if x.ruby != y.ruby {
            return None;
        }
        if x.word == y.word {
            continue;
        }
        if margin.is_some() || !matches!(x.lcid, 561..=867 | 11..=52 | 1281..=1282)
            || x.lcid != x.rcid || x.lcid != y.lcid || x.lcid != y.rcid {
            return None;
        }
        let (kana, kanji, gap) = if x.word.contains(elem::is_kanji) { (y, x, 0.0) } else { (x, y, KANJI_MARGIN) };
        let hira = |c| elem::is_hiragana(c) || c == 'ー';
        if !kanji.word.contains(elem::is_kanji) || !kanji.word.chars().all(|c| hira(c) || elem::is_kanji(c))
            || !kana.word.chars().all(hira) || kana.word != wise::to_hiragana(&kana.ruby) {
            return None;
        }
        margin = Some(gap);
    }
    margin
}

/// 単独名詞のあとに一字足すとき、同じ続きを持つ同音語が僅差なら直前の下線を保つ。
fn keep_standalone_spelling(extra: &lattice::ExtraWords, top: &[result::Cand], slots: &[usize], scores: &[f32], previous: &str, judged: &mut Judged) {
    let Some(&first) = judged.order.first() else { return };
    let best = &top[slots[first]];
    if previous.is_empty() || best.text.starts_with(previous) || best.source != result::Source::Full || best.is_corrected() || judged.likelihood.len() != slots.len() {
        return;
    }
    let Some(head) = best.data.first() else { return };
    let Some(word) = extra.standalone_spelling(&head.ruby, previous) else { return };
    let Some(tail) = best.text.strip_prefix(&head.word) else { return };
    let total = |k: usize| f64::from(scores[k]) + judged.likelihood[k];
    for (i, &k) in judged.order.iter().enumerate().skip(1) {
        let c = &top[slots[k]];
        if c.source == result::Source::Full && !c.is_corrected() && total(first) - total(k) < SHORT_LIVE_GAP
            && c.text.strip_prefix(word) == Some(tail) && c.text.strip_prefix(previous).is_some_and(|s| s.chars().count() == 1) {
            judged.order[..=i].rotate_right(1);
            return;
        }
    }
}

/// 表記だけが競るときは辞書の頻度を重く見る。間引きの合計と他の候補の相対順は保つ。
fn prefer_spelling(top: &[result::Cand], slots: &[usize], scores: &[f32], texts: &[String], previous: &str, judged: &mut Judged) {
    const SPELLING_WEIGHT: f64 = 0.625;
    let Some(&first) = judged.order.first() else { return };
    let best = &top[slots[first]];
    if judged.likelihood.len() != slots.len() || best.source != result::Source::Full || best.is_corrected() {
        return;
    }
    let mut pick = 0;
    let mut gain = 0.0;
    for (i, &k) in judged.order.iter().enumerate().skip(1) {
        let dict = f64::from(scores[k]) - f64::from(scores[first]);
        let score = dict + SPELLING_WEIGHT * (judged.likelihood[k] - judged.likelihood[first]);
        if score <= gain {
            continue;
        }
        let other = &top[slots[k]];
        if other.source == result::Source::Full && !other.is_corrected()
            && spelling_margin(best, other).is_some_and(|margin| score > margin)
        {
            // 元の首位が直前の表記を保っているときだけ、補正による書き換えを防ぐ。
            if texts[first].starts_with(previous) && !texts[k].starts_with(previous) {
                continue;
            }
            gain = score;
            pick = i;
        }
    }
    judged.order[..=pick].rotate_right(1);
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

fn okurigana<'a>(cand: &'a result::Cand, katakana: &str) -> Option<&'a str> {
    let [word] = cand.data.as_slice() else { return None };
    if word.ruby != katakana || word.typo {
        return None;
    }
    let ending = cand.text.trim_start_matches(elem::is_kanji);
    (!ending.is_empty() && ending.len() < cand.text.len() && ending.chars().all(elem::is_hiragana)).then_some(ending)
}

/// 全文経路 `pool` のうち、`shown` に同じ表示がない打った読みどおりの候補を最大 `count` 件。末尾語だけを復活語に替えた候補は空いた枠に足し、それぞれ value の高い順。
/// 先頭の候補にない、漢字 1 字ずつに割った候補 (なつき の 夏|記) は、1 語の同音語を後ろへ押すだけなので除く。
fn judge_reserve(pool: &[result::Cand], shown: &[result::Cand], count: usize) -> Vec<result::Cand> {
    let seen: HashSet<String> = shown.iter().map(|c| c.text.replace('\u{1F}', "")).collect();
    let split = |c: &result::Cand| shown.first().is_some_and(|first| implausible::splits_word_into_kanji(&c.data, &first.data));
    let mut rest: Vec<&result::Cand> = pool.iter().filter(|c| !c.is_corrected() && !split(c) && !seen.contains(&c.text.replace('\u{1F}', ""))).collect();
    rest.sort_by(|a, b| b.value.total_cmp(&a.value));
    // 下限から戻した語には専用枠がある。末尾だけをその語に替えた候補で、別の文頭の経路を押し出さない。
    let repeated = |c: &&result::Cand| {
        let Some((last, prefix)) = words_before_punct(&c.data).split_last() else { return false };
        last.revived && shown.iter().any(|s| {
            words_before_punct(&s.data).split_last().is_some_and(|(end, head)| {
                end.ruby == last.ruby && head.iter().map(|e| (&e.word, &e.ruby)).eq(prefix.iter().map(|e| (&e.word, &e.ruby)))
            })
        })
    };
    let other = rest.iter().copied().filter(|c| !repeated(c));
    other.chain(rest.iter().copied().filter(repeated)).take(count).cloned().collect()
}

/// 先頭の後ろに、`rest` のうち読み全体を覆う候補 (語の読みをつないだものが `katakana` と一致) を engine の順で足す。
/// 表示が先頭や互いに重なるもの、ASCII だけのものは捨て、全体で `MAX_SHOWN` まで。先頭の一部だけを覆う候補は足さない (確定で残りの読みが消えるため)。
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

// 名詞接尾辞のサ変接続と一般。助数詞や人名・地名の接尾辞は除く。
fn is_noun_suffix(word: &dict::Entry) -> bool {
    matches!(word.lcid, 1297 | 1298) && word.word.starts_with(elem::is_kanji)
}

impl KkcCore {
    // 「どの言語か」と「どの言語化」のように末尾だけが違うとき、
    // 一語で載っている複合語の辞書点が文脈による助詞の優位を打ち消すことがある。
    fn prefer_particle(&self, entries: &mut [Entry], reading: &str, lead: &str) {
        let Some(best) = entries.first().filter(|e| e.cand.source == result::Source::Full) else { return };
        let Some(total) = best.judge_total else { return };
        let body = body_before_punct(reading).unwrap_or(reading);
        let punct = &reading[body.len()..];
        let Some(kana) = body.chars().next_back().filter(|&c| elem::is_hiragana(c)) else { return };
        let Some(text) = best.cand.text.strip_suffix(punct) else { return };
        let Some((at, _)) = text.char_indices().next_back().filter(|&(_, c)| elem::is_kanji(c)) else { return };
        if at == 0 && lead.is_empty() { return }
        let (stem, suffix) = text.split_at(at);
        let Some((index, particle)) = entries.iter().enumerate().skip(1).find(|(_, e)| {
            e.cand.text.strip_suffix(punct).and_then(|t| t.strip_suffix(kana)) == Some(stem)
                && e.cand.source == result::Source::Full
                && words_before_punct(&e.cand.data).last().is_some_and(|w| w.word_len == 1 && elem::is_particle_or_auxiliary(w.lcid))
        }) else { return };
        let Some(other) = particle.judge_total else { return };
        // 補正数が同じならペナルティが相殺され、再推論せずに文脈の点だけを比較できる。
        let typos = |e: &Entry| e.cand.data.iter().filter(|w| w.typo).count();
        if typos(best) == typos(particle) && other - f64::from(particle.cand.value) > total - f64::from(best.cand.value)
            && self.headwords(&dict::to_katakana(&kana.to_string())).iter().any(|w| is_noun_suffix(w) && w.word == suffix)
        {
            entries[..=index].rotate_right(1);
        }
    }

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

    /// 全文候補と文脈に応じた同音語を審判で並べ替える。審判が使えなければ engine の順。
    /// `last` も同じ並びで持つので、添字と語の情報はずれない。
    /// `tail` は読みの左隣の確定した文節。None なら文頭から変換する。`after_english_head` は英単語のあとの読み (`prune_implausible` が助詞の位置の 1 語の一覧も落とす)。
    fn convert_from(&mut self, revision: u64, hiragana: &str, tail: Option<&tail::Tail>, after_english_head: bool, previous: &str) -> Vec<String> {
        // この呼び出しで必ず置き換える前回の候補と差し替え用の経路を先に解放する。
        self.cancel();
        let Inner { entries, pool, start_rcid, lead, early } = self.convert_inner(hiragana, tail, previous);
        let mut entries = prune_implausible(entries, hiragana, &dict::to_katakana(hiragana), after_english_head);
        if let Some(core) = self.core.as_ref().filter(|_| !after_english_head && lead.is_empty()) {
            surname::promote(core, hiragana, &mut entries);
        }
        if let Some(core) = self.core.as_ref() {
            core.prefer_particle(&mut entries, hiragana, &lead);
        }
        self.confident_short = early.is_some_and(|text| entries.first().is_some_and(|e| e.cand.text == text));
        self.compound_revision = entries.first().filter(|first| {
            // 「電気科」などの同音語まで自動確定しないよう、文脈と接尾辞の順位が一致する場合だけ使う。
            if lead.is_empty() || !first.cand.text.starts_with(elem::is_kanji)
                || self.noun_suffix(hiragana).as_deref() != Some(first.cand.text.as_str())
            {
                return false;
            }
            let (Some(core), Some(prefix)) = (&self.core, self.carried_prefix()) else { return false };
            let ruby = dict::to_katakana(&format!("{}{hiragana}", prefix.ruby));
            let word = format!("{lead}{}", first.cand.text);
            core.headwords(&ruby).iter().any(|e| e.word == word)
        }).map(|_| revision);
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
        self.convert_inner(hiragana, tail, "").entries
    }

    /// 辞書の値が低くて捨てる漢字の語 (`Elem::revived`) も入れて変換する。審判が採点できなかったときは、それらを入れずに変換し直す (値だけでは良し悪しが分からない)。
    fn convert_inner(&mut self, hiragana: &str, tail: Option<&tail::Tail>, previous: &str) -> Inner {
        let Some(core) = self.core.clone().filter(|c| c.judge_reserve > 0 && self.can_judge()) else {
            return self.convert_once(hiragana, tail, previous);
        };
        core.cache.borrow_mut().revive = true;
        let inner = self.convert_once(hiragana, tail, previous);
        core.cache.borrow_mut().revive = false;
        if inner.entries.iter().any(|e| e.judge_total.is_some()) {
            inner
        } else {
            self.convert_once(hiragana, tail, previous)
        }
    }

    /// `convert_from` の本体。間引く前の、表示順の候補と審判の合計、と、ラティスの全文経路 (数字経路では空)。
    fn convert_once(&mut self, hiragana: &str, tail: Option<&tail::Tail>, previous: &str) -> Inner {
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
        let standalone = converted.is_none() && left.is_none() && !self.after_head && (self.context.is_empty() || self.context.ends_with(['、', '。', '！', '？', '!', '?']));
        let mut converted = converted.unwrap_or_else(|| core.convert_reading(hiragana, open_from, left, standalone));
        // 差し替えは数字経路以外 (数字経路の候補は数字を外してあり、始点の連接 ID も違う)。文節を頭に付けた変換の経路は、文節を外してあり、始点は文節の最後の語の rcid
        let pool = if plain.is_none() || carried_used { std::mem::take(&mut converted.pool) } else { Vec::new() };
        // 打ち間違いを補正した全文候補は別にして、打った読みのままの候補だけで main と同じ並びを作る。補正した候補は審判にかける枠として、その後ろに足す
        let (corrected, typed): (Vec<result::Cand>, Vec<result::Cand>) = std::mem::take(&mut converted.main).into_iter().partition(|c| c.source == result::Source::Full && c.is_corrected());
        let (revived, typed): (Vec<result::Cand>, Vec<result::Cand>) = typed.into_iter().partition(|c| c.source == result::Source::Full && c.is_revived());
        converted.main = typed;
        let mut top: Vec<result::Cand> = converted.main[..converted.main.len().min(TOP_N)].to_vec();
        let katakana = dict::to_katakana(hiragana);
        let preferred = add_variants(core, &mut top, &katakana, body.map_or("", |b| &hiragana[b.len()..]), left);
        let compare_spellings = carried_used && corrected.is_empty() && preferred.is_empty();
        top.extend(corrected);
        let revived_count = revived.len();
        top.extend(revived);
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
        drop(plain);
        drop(converted);
        let reserve_start = top.len();
        // 1 音の読みは同音の 1 語の一覧で、足りない全文候補はない。
        if katakana.chars().count() > 1 {
            let reserve = judge_reserve(&pool, &top, core.judge_reserve.saturating_sub(revived_count));
            top.extend(reserve);
        }
        let spelling = top.first()
            .filter(|c| compare_spellings && c.source == result::Source::Full)
            .and_then(|c| okurigana(c, &katakana).map(|ending| (ending, c.value)));
        let (mut slots, scores): (Vec<usize>, Vec<f32>) = top.iter().enumerate().filter_map(|(i, cand)| {
            if (i < head_len || i >= reserve_start) && cand.source == result::Source::Full {
                let penalty = core.typo.judge_penalty(cand.data.iter().filter(|e| e.typo).count());
                return Some((i, cand.value - penalty));
            }
            let (ending, spelling_prior) = spelling?;
            (matches!(cand.source, result::Source::Word | result::Source::FirstClause)
                && okurigana(cand, &katakana) == Some(ending))
                .then_some((i, spelling_prior))
        }).unzip();
        let texts: Vec<String> = slots.iter().map(|&i| top[i].text.replace('\u{1F}', "")).collect();
        let lead = if carried_used { carried.as_ref().map_or("", |p| p.word) } else { "" };
        let prefixed: Vec<String>;
        let judge_texts = if lead.is_empty() {
            &texts
        } else {
            prefixed = texts.iter().map(|t| format!("{lead}{t}")).collect();
            &prefixed
        };
        let refs: Vec<&str> = judge_texts.iter().map(String::as_str).collect();
        let judge_context = &self.context[..self.context.len() - lead.len()];
        let judged = (self.judge)(judge_context, &refs, &scores).filter(|j| is_permutation(&j.order, slots.len()) && j.totals.len() == slots.len());
        let short = judged.as_ref().and_then(|j| {
            let reading = body.unwrap_or(hiragana);
            if reading.len() > 9 || !reading.chars().all(|c| elem::is_hiragana(c) || c == 'ー') {
                return None;
            }
            let cand = &top[slots[*j.order.first()?]];
            let kana = reading.chars().filter(|&c| c != 'ー').count();
            if kana > 2 || cand.is_corrected() {
                return None;
            }
            // 語中の長音だけでは、続きを打つとひらがなに戻りやすい。末尾の長音か句読点まで待つ。
            let long_vowel = reading.ends_with('ー') || (body.is_some() && reading.contains('ー'));
            let loanword = kana == 2 && long_vowel && cand.source == result::Source::Full && {
                let word = body_before_punct(&katakana).unwrap_or(&katakana);
                matches!(words_before_punct(&cand.data), [w] if w.word == word && w.ruby == word)
            };
            short_live_pick(&self.context, hiragana, body, loanword, &texts, &scores, j)
        });
        let was_judged = judged.is_some();
        let (mut ranked, slot_totals) = match judged {
            Some(mut j) => {
                let first = j.order.first().copied();
                prefer_homophone(core, &top, &slots, carried_used, &mut j);
                if j.order.first().copied() == first {
                    prefer_spelling(&top, &slots, &scores, &texts, previous, &mut j);
                }
                if standalone && j.order.first().copied() == first {
                    keep_standalone_spelling(&core.extra, &top, &slots, &scores, previous, &mut j);
                }
                (j.order, j.totals)
            }
            None => ((0..slots.len()).collect(), Vec::new()),
        };
        let mut demoted = Vec::new();
        if !was_judged {
            top.truncate(reserve_start);
            slots.retain(|&i| i < reserve_start);
            ranked.truncate(slots.len());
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
        // 三人以上を「〜たり」と数える古い読みは、動詞と紛れるので手動選択用に残す。
        if katakana.contains("タリ") {
            let old_count = |i: usize| top[i].data.iter().find(|e| {
                e.ruby.ends_with("タリ") && e.word.strip_suffix('人').and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n >= 3)
            });
            if let Some(count) = order.first().and_then(|&i| old_count(i)) {
                let bare = count.ruby_len == body.unwrap_or(hiragana).chars().count();
                order.sort_by_cached_key(|&i| (old_count(i).is_some(), bare && top[i].text.replace('\u{1F}', "") != hiragana));
            }
        }
        // 審判にかけた枠の合計。かけなかった枠は持たない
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
        let early = short.and_then(|i| texts.into_iter().nth(i));
        Inner { entries, pool, start_rcid: left.map_or(0, |l| l.0), lead: lead.to_string(), early }
    }
}

/// `convert_inner` の結果。
#[derive(Default)]
struct Inner {
    /// 既に採点した短い読みの候補。後段で別の表記が先頭になったら使わない。
    early: Option<String>,
    /// 間引く前の、表示順の候補と審判の合計。
    entries: Vec<Entry>,
    /// ラティスの全文経路 (数字経路では空)。
    pool: Vec<result::Cand>,
    start_rcid: usize,
    /// 候補の前に付けて審判にかけた、確定した文節の表記 (頭を付けて変換したときだけ。それ以外は空)。
    lead: String,
}

impl CandidateEngine for RustEngine {
    /// 組成の先頭の読み。直前に確定した語 (`set_context` の連接 ID) の続きとして変換する。
    fn convert(&mut self, revision: u64, hiragana: &str) -> Vec<String> {
        self.convert_extending(revision, hiragana, "")
    }

    fn convert_extending(&mut self, revision: u64, hiragana: &str, previous: &str) -> Vec<String> {
        let tail = self.tail.clone();
        self.convert_from(revision, hiragana, tail.as_ref(), false, previous)
    }

    /// 英単語や固定した語のあとの読み。直前に確定した語の続きではないので、連接 ID を使わず文頭から変換する。
    fn convert_after_head(&mut self, revision: u64, hiragana: &str) -> Vec<String> {
        self.after_head = true;
        let texts = self.convert_from(revision, hiragana, None, false, "");
        self.after_head = false;
        texts
    }

    /// 英単語のあとの読み。英単語を名詞と見なし、その右の連接 ID (`KkcCore::suru_noun_rcid`) の続きとして変換する (merge + した → mergeした)。引けなければ `convert_after_head` と同じ。
    fn convert_after_english_head(&mut self, revision: u64, hiragana: &str) -> Vec<String> {
        let left = self.core.as_ref().and_then(|core| core.suru_noun_rcid()).map(tail::Tail::after);
        self.convert_from(revision, hiragana, left.as_ref(), true, "")
    }

    fn cancel(&mut self) {
        self.last = None;
        self.counter_revision = None;
        self.compound_revision = None;
        self.swap = None;
    }

    /// 直近の変換 (`revision`) の先頭の 1 文節を別の全文経路の文節に替えた候補を、`last` の後ろに足して (添字, 表記) で返す。候補一覧を開くときだけ呼ぶ。
    /// `shown` は一覧に入れる表記の全部で、先頭の候補 (直近の変換が返した第 1 候補) を含まなければ何も返さない (英単語が前に付く、矢印の置き換えなど、一覧が変換結果そのままでないとき)。
    /// 最後に、先頭候補の漢字語を 1 語だけひらがなにした表記を 1 件まで補う。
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
            let mut seen: HashSet<String> = shown.iter().map(|t| swap::key(t)).collect();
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
            if core.judge_reserve > 0 && swap::can_supplement(&base.best) {
                seen.extend(made.iter().map(|(_, t)| swap::key(t)));
                if let Some(c) = swap::kana_spelling(base, &seen).filter(|c| swap::can_supplement(c)) {
                    made.push((data.len(), c.text.clone()));
                    data.push(c.data.clone());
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

    fn noun_suffix(&self, reading: &str) -> Option<String> {
        let last = self.context.chars().next_back()?;
        if reading.chars().count() != 1 || !(elem::is_kanji(last) || matches!(last, 'ァ'..='ヶ' | 'ー') || last.is_ascii_alphabetic()) {
            return None;
        }
        let words = self.core.as_ref()?.headwords(&dict::to_katakana(reading));
        if words.iter().any(|w| w.word == reading && elem::is_noun_particle(w.lcid.into())) {
            return None;
        }
        words.into_iter().filter(is_noun_suffix)
            .max_by(|a, b| a.value.total_cmp(&b.value)).map(|w| w.word)
    }

    fn confident_short(&self, revision: u64) -> bool {
        self.confident_short && self.last.as_ref().is_some_and(|(r, _)| *r == revision)
    }

    fn completes_compound(&self, revision: u64) -> bool {
        self.compound_revision == Some(revision)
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

    fn surnames_for(&self, hiragana: &str) -> Vec<(String, bool)> {
        self.core.as_ref().map_or_else(Vec::new, |core| core.surnames.lookup(core, hiragana))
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
        let Some(lead) = crate::context::english_lead(&self.context, self.english_app) else { return false };
        (crate::context::at_line_start(lead) || crate::context::ends_ascii(lead))
            && (self.compare)(lead, text, over).is_some_and(|diff| diff >= MARGIN)
    }

    /// 英字より読みの方が文として自然か。審判が使えない・失敗したときは false (英語のまま)。
    fn rejects_english(&mut self, raw: &str, reading: &str) -> bool {
        (self.compare)(crate::context::language_context(&self.context), raw, reading).is_some_and(|diff| diff <= -VETO_MARGIN)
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
mod tests;
