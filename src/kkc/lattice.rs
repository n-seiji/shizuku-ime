//! ラティスと N-best Viterbi (`FullInputProcessing.swift` / `LatticeNode.swift` / `RegisteredNode.swift`)。
//!
//! 入力は `.direct` (1 文字 = 1 入力) なので、入力 index と surface index は同じで、ノードは surface の
//! 文字位置ごとに並ぶ。スコアは f32 で、Swift と同じ和の順序で足す (ビット一致のため)。
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::rc::Rc;

use super::dict::{to_katakana, Dictionary, CC_MISSING};
use super::elem::{include_mm_value_calculation, is_clause, is_particle_or_auxiliary, Elem, Rcid, CID_PROPER_NOUN, MID_BOS_EOS, MID_GENERAL};
use super::typo::{self, Typo};
use super::wise::wise_dicdata;

/// 辞書を補う追加語と、単独の名詞の値。キーは読み (カタカナ)。
#[derive(Debug, Default)]
pub struct ExtraWords {
    map: HashMap<String, Vec<Rc<Elem>>>,
    /// 読みごとの (表記, 文頭で単独の一般名詞として使う場合の値)。
    standalone: HashMap<String, Vec<(String, f32)>>,
    /// 最長の読みの文字数 (これより長い切り出しは引かない)
    max_chars: usize,
}

/// カタカナ語の一覧の語のスコア。リファクタリング (-13.58) と同じ帯。
const EXTRA_WORD_VALUE: f32 = -13.5;

/// 読みつきの語 (`extra_words.tsv`) のスコア。月末 (-12.42)・年初 (-12.28) と同じ帯で、辞書にある同じ読みの語 (期初 -14.76 など) の上に来る。
const READING_WORD_VALUE: f32 = -12.4;
/// 読みつきの語の品詞 ID。一般名詞 (辞書の 月末 / 月次 / 年初 と同じ lcid = rcid = 1285)。
const READING_WORD_CID: usize = 1285;
/// 読みつきの語の mid。辞書の 月末 と同じ。
const READING_WORD_MID: usize = 380;

impl ExtraWords {
    /// 1 行 1 語の一覧 (`resources/dev_kana_words.txt`)。`#` 始まりと空行は読み飛ばし、カタカナと長音だけの行を語とする。
    pub fn parse(text: &str) -> Self {
        let mut out = Self::default();
        for w in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            if !w.chars().all(|c| ('\u{30A1}'..='\u{30FA}').contains(&c) || c == 'ー') {
                continue;
            }
            out.insert(w.to_string(), Elem::new(w.to_string(), w.to_string(), CID_PROPER_NOUN, CID_PROPER_NOUN, MID_GENERAL, EXTRA_WORD_VALUE));
        }
        out
    }

    /// `読み<TAB>語[<TAB>値]` の行 (`resources/extra_words.tsv`、読みはひらがなと長音) を足す。`#` 始まりと空行、形の合わない行は読み飛ばす。
    pub fn add_readings(&mut self, text: &str) {
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let Some((reading, word)) = line.split_once('\t') else { continue };
            let (word, score) = word.split_once('\t').map_or((word, None), |(w, s)| (w, Some(s)));
            let word = word.trim();
            if word.is_empty() || !reading.chars().all(|c| ('\u{3041}'..='\u{3096}').contains(&c) || c == 'ー') {
                continue;
            }
            let ruby = to_katakana(reading);
            if let Some(score) = score {
                if let Ok(value) = score.parse::<f32>() {
                    if value.is_finite() && value < 0.0 && reading.chars().count() <= MAX_LENGTH {
                        self.standalone.entry(ruby).or_default().push((word.to_string(), value));
                    }
                }
            } else {
                self.insert(ruby.clone(), Elem::new(word.to_string(), ruby, READING_WORD_CID, READING_WORD_CID, READING_WORD_MID, READING_WORD_VALUE));
            }
        }
    }

    fn insert(&mut self, ruby: String, elem: Elem) {
        let n = ruby.chars().count();
        if n == 0 || n > MAX_LENGTH {
            return;
        }
        self.max_chars = self.max_chars.max(n);
        let slot = self.map.entry(ruby).or_default();
        if !slot.iter().any(|e| e.word == elem.word) {
            slot.push(Rc::new(elem));
        }
    }

    /// 一覧のファイルから。無い・読めないときは空 (ログも出さない)。
    pub fn from_files(kana_words: Option<&std::path::Path>, readings: Option<&std::path::Path>) -> Self {
        let read = |p: Option<&std::path::Path>| p.and_then(|p| std::fs::read_to_string(p).ok());
        let mut out = read(kana_words).map(|s| Self::parse(&s)).unwrap_or_default();
        if let Some(s) = read(readings) {
            out.add_readings(&s);
        }
        out
    }

    pub(super) fn standalone_spelling(&self, ruby: &str, previous: &str) -> Option<&str> {
        self.standalone.get(ruby)?.iter().map(|(word, _)| word.as_str())
            .find(|word| previous.strip_prefix(word).is_some_and(|tail| !tail.is_empty()))
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty() && self.standalone.is_empty()
    }

    pub fn get(&self, katakana: &str) -> &[Rc<Elem>] {
        self.map.get(katakana).map_or(&[], Vec::as_slice)
    }
}

/// 辞書のエントリの最大長さ (`DicdataStore.maxlength`)
pub const MAX_LENGTH: usize = 20;

/// `start` から始まる語のうち、打ち間違いを直した読みで辞書にある語を足す。同じ表記・同じ範囲に、打った読みのままの語がすでにあれば足さない (補正した語同士は軽い方を残す)。
#[allow(clippy::too_many_arguments)]
fn push_corrected(nodes: &mut Vec<Node>, from: usize, dict: &Dictionary, cache: &mut LookupCache, typo: &Typo, chars: &[char], start: usize, upper: usize) {
    for fix in typo::fixes(dict, typo, &chars[start..upper]) {
        let end = start + fix.typed_len;
        let found = cache.node_found(dict, fix.first, fix.node);
        if found.is_empty() {
            continue;
        }
        let typed: String = chars[start..end].iter().collect();
        for f in found.iter() {
            if !Typo::allows_len(fix.kind, f.ruby_chars) {
                continue;
            }
            let penalty = Typo::penalty(fix.kind, f.ruby_chars, super::elem::is_postfix(f.elem.lcid));
            let elem = f.elem.corrected(typed.clone(), penalty);
            if elem.removed {
                continue;
            }
            // 同じ語・読み・範囲がすでにあれば、打った読みのままの語を、補正した語同士なら罰則の軽い方を残す
            match nodes[from..].iter().position(|n| n.end == end && n.elem.word == elem.word && n.elem.ruby == elem.ruby) {
                Some(i) if nodes[from + i].elem.typo && nodes[from + i].elem.base < elem.base => nodes[from + i] = Node::new(Rc::new(elem), end, false),
                Some(_) => {}
                None => nodes.push(Node::new(Rc::new(elem), end, false)),
            }
        }
    }
}

/// 1 回の辞書引きの結果の 1 件。`ruby_chars` は ruby のスカラー数 (= ノードの長さ)。
#[derive(Debug, Clone)]
pub struct Found {
    pub elem: Rc<Elem>,
    pub ruby_chars: usize,
}

/// トライのノードごとの辞書引きのメモ。変換のたびに全再計算するが、辞書引きは使い回す。
/// 1 ノードの Elem は 1 度だけ作るので、大きさは辞書のうち実際に引いた部分で頭打ちになる。
pub struct LookupCache {
    map: HashMap<(char, usize), Rc<[Found]>>,
    limit: usize,
    /// true なら、仮名の読みで表記が記号だけの語 (`Entry::is_kana_symbol`) を引かない (IME 用)。ノードごとに 1 度だけ判定し、メモに残るのは残りだけ。
    skip_symbols: bool,
    /// true なら、捨てる漢字の語を戻してラティスに入れる (`Elem::revived`)。戻した語は、メモが太らないように覚えない。`RustEngine::convert_inner` が、審判で並べる変換の間だけ立てる。
    pub(super) revive: bool,
}

const CACHE_LIMIT: usize = 20_000;

impl LookupCache {
    pub fn new() -> Self {
        Self::with_limit(CACHE_LIMIT)
    }

    /// IME 用。仮名の読みの記号語 (かっこ -> `()`) をラティスに入れない。
    pub fn skipping_symbols() -> Self {
        Self { skip_symbols: true, ..Self::new() }
    }

    fn with_limit(limit: usize) -> Self {
        Self { map: HashMap::new(), limit, skip_symbols: false, revive: false }
    }

    /// `substring` (カタカナ化済み・最大 20 文字) の先頭から始まる辞書語すべて (短い順) を、ノードごとの塊で。
    fn lookup(&mut self, dict: &Dictionary, substring: &str) -> Vec<Rc<[Found]>> {
        let nodes = match dict.prefix_nodes(substring) {
            Ok(n) => n,
            Err(err) => {
                log_lookup_failure(&err);
                return Vec::new();
            }
        };
        let mut out = Vec::with_capacity(nodes.len());
        for (first, node) in nodes {
            out.push(self.node_found(dict, first, node));
        }
        out
    }

    /// トライのノード 1 つの辞書引き (メモつき)。
    fn node_found(&mut self, dict: &Dictionary, first: char, node: usize) -> Rc<[Found]> {
        if let Some(v) = self.map.get(&(first, node)) {
            return v.clone();
        }
        // 読めなかったノードも空で覚え、clear まで読み直さない
        let entries = match dict.node_entries(first, node) {
            Ok(e) => e,
            Err(err) => {
                log_lookup_failure(&err);
                Vec::new()
            }
        };
        let skip_symbols = self.skip_symbols;
        let found: Rc<[Found]> = entries
            .into_iter()
            .filter(|e| !(skip_symbols && e.is_kana_symbol()))
            .map(|e| {
                let ruby_chars = e.ruby.chars().count();
                Found { elem: Rc::new(Elem::new(e.word, e.ruby, e.lcid as usize, e.rcid as usize, e.mid as usize, e.value)), ruby_chars }
            })
            .collect();
        if self.map.len() >= self.limit {
            self.map.clear();
        }
        self.map.insert((first, node), found.clone());
        found
    }
}

/// 読み (ユーザーの入力) はログに出さない。毎回出ないよう 1 度だけ。
fn log_lookup_failure(err: &super::dict::DictError) {
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        crate::platform::log(&format!("dictionary lookup failed: {}", err.kind()));
    }
}

impl Default for LookupCache {
    fn default() -> Self {
        Self::new()
    }
}

const NONE: u32 = u32::MAX;

#[derive(Debug)]
pub struct Node {
    pub elem: Rc<Elem>,
    /// 終端の surface index (排他的)
    pub end: usize,
    /// 辞書ではなく `getWiseDicdata` で作ったか
    pub wise: bool,
    /// `elem.lcid` / `elem.removed` の写し (遷移先の走査で Rc をたどらないため)
    lcid: usize,
    removed: bool,
    /// prevs が N 個そろっているとき、その中の最小の total。そろっていなければ -inf。
    /// これ以下の値は入れられない。
    full_min: f32,
    /// このノードに繋がる直前のノード (`RegisteredNode`)。値の降順。
    prevs: Vec<u32>,
}

impl Node {
    fn new(elem: Rc<Elem>, end: usize, wise: bool) -> Self {
        Self { lcid: elem.lcid, removed: elem.removed, elem, end, wise, full_min: f32::NEG_INFINITY, prevs: Vec::new() }
    }
}

/// `RegisteredNode`: `node` を終えた時点の経路。`prev` をたどると始点まで戻れる。
#[derive(Debug, Clone, Copy)]
struct Reg {
    node: u32,
    prev: u32,
    total: f32,
    /// この経路にある、打ち間違いを補正した語の数 (`typo::MAX_PER_SENTENCE` を超える経路は N-best に入れない)
    typos: u8,
}

/// 文節ごとの情報 (`ClauseDataUnit` の使う部分)
#[derive(Debug, Clone)]
pub struct Clause {
    pub mid: usize,
    pub text: String,
    /// この文節を作る `CandidateData.data` の最後の添字 (含む)。未設定は -1。
    pub data_end_index: isize,
}

/// `CandidateData`
#[derive(Debug, Clone)]
pub struct CandidateData {
    /// (文節, その文節の終わりまでの累積スコア)
    pub clauses: Vec<(Clause, f32)>,
    pub data: Vec<Rc<Elem>>,
}

pub struct Lattice {
    /// 添字 0 は始点 (BOS) の番兵ノード
    nodes: Vec<Node>,
    /// start ごとのノード範囲
    ranges: Vec<std::ops::Range<usize>>,
    regs: Vec<Reg>,
    /// EOS に繋がる経路 (上限なし。追加順)
    eos: Vec<u32>,
    surface_count: usize,
}

/// `Lattice::run` の `open_from` 以降も上限を外さないのは、句読点 1 文字に要素が複数あり、句読点が続くと経路が文字ごとに倍々に増えるため (！？！？… で固まる)。
const OPEN_N_BEST: usize = 512;

/// `Lattice` が使う `regs` のバッファを変換の間で持ち回す入れ物。
/// 変換ごとに 6MB 級の Vec を作って捨てると macOS の malloc が返さず RSS が 1 キーあたり数 MB ずつ増えるため、regs のバッファを変換間で使い回す。
#[derive(Default)]
pub struct Scratch {
    regs: Vec<Reg>,
}

impl Scratch {
    #[cfg(test)]
    pub fn capacity(&self) -> usize {
        self.regs.capacity()
    }
}

fn is_function_word(e: &Elem) -> bool {
    !e.removed && !e.typo && is_particle_or_auxiliary(e.lcid) && is_particle_or_auxiliary(e.rcid)
}

impl CandidateData {
    /// 助詞だけの経路と内容語の経路が共存しても、後者には補正を渡さない。
    pub(super) fn allows_standalone_noun(&self, adjusted: &[Rc<Elem>]) -> bool {
        let Some((head, tail)) = self.data.split_first() else { return true };
        if !adjusted.iter().any(|e| Rc::ptr_eq(e, head)) {
            return true;
        }
        let words = super::words_before_punct(tail);
        !words.is_empty() && words.iter().all(|e| is_function_word(e))
    }
}

impl Lattice {
    /// 使い終わった `regs` のバッファを `scratch` に戻す (次の `build` が使い回す)。
    pub fn recycle(mut self, scratch: &mut Scratch) {
        self.regs.clear();
        scratch.regs = self.regs;
    }

    /// `typo` が有効なら、打ち間違いを直した読みの語も罰則つきでノードにする (`kkc::typo`)。
    /// `extra` の語も辞書の語と同じようにノードにする (辞書の語のあとに並べる。`extra` は同じ語・読みが辞書にあれば足さない)。`chars` はカタカナ化済みの読み。
    pub fn build(dict: &Dictionary, cache: &mut LookupCache, extra: &ExtraWords, typo: &Typo, chars: &[char], scratch: &mut Scratch) -> Self {
        let n = chars.len();
        let mut nodes = vec![Node::new(Rc::new(Elem::bos()), 0, false)];
        let mut ranges = Vec::with_capacity(n);
        for start in 0..n {
            let from = nodes.len();
            let upper = (start + MAX_LENGTH).min(n);
            let substring: String = chars[start..upper].iter().collect();
            let found = cache.lookup(dict, &substring);
            for f in found.iter().flat_map(|g| g.iter()) {
                // 読みが切り出した範囲に収まらない語は来ないはずだが、念のため
                if f.ruby_chars == 0 || start + f.ruby_chars > n {
                    continue;
                }
                let revived = if cache.revive { f.elem.revived().map(Rc::new) } else { None };
                nodes.push(Node::new(revived.unwrap_or_else(|| f.elem.clone()), start + f.ruby_chars, false));
            }
            if !extra.is_empty() {
                let mut word = String::new();
                for len in 1..=extra.max_chars.min(upper - start) {
                    word.push(chars[start + len - 1]);
                    let end = start + len;
                    for elem in extra.get(&word) {
                        if nodes[from..].iter().any(|n| n.end == end && n.elem.word == elem.word && n.elem.ruby == elem.ruby) {
                            continue;
                        }
                        nodes.push(Node::new(elem.clone(), end, false));
                    }
                }
            }
            if typo.is_on() {
                push_corrected(&mut nodes, from, dict, cache, typo, chars, start, upper);
            }
            // 機械的に作るエントリ
            let mut segment = String::new();
            for i in start..upper {
                segment.push(chars[i]);
                for e in wise_dicdata(&segment, start..i + 1, chars) {
                    nodes.push(Node::new(Rc::new(e), i + 1, true));
                }
            }
            ranges.push(from..nodes.len());
        }
        let mut regs = std::mem::take(&mut scratch.regs);
        regs.clear();
        let mut lattice = Self { nodes, ranges, regs, eos: Vec::new(), surface_count: n };
        // 始点
        lattice.regs.push(Reg { node: 0, prev: NONE, total: 0.0, typos: 0 });
        for idx in lattice.ranges.first().cloned().unwrap_or(0..0) {
            lattice.nodes[idx].prevs.push(0);
        }
        lattice
    }

    /// 名詞の後ろに少なくとも一語あり、末尾の句読点の手前まで助詞・助動詞だけでつながるか。
    fn has_particle_tail(&self, start: usize, end: usize) -> bool {
        if start >= end {
            return false;
        }
        let mut reaches_end = vec![false; end + 1];
        reaches_end[end] = true;
        for pos in (start..end).rev() {
            reaches_end[pos] = self.nodes_at(pos).iter().any(|n| {
                n.end <= end && reaches_end[n.end] && is_function_word(&n.elem)
            });
        }
        reaches_end[start]
    }

    /// 文頭＋名詞＋助詞・助動詞で集計した値を、同じ条件の一般名詞にだけ使う。
    /// 元の非自立名詞などは残す。run の前に呼び、変更した要素を経路の検査用に返す。
    pub(super) fn standalone_nouns(&mut self, extra: &ExtraWords, body_end: usize) -> Vec<Rc<Elem>> {
        let mut adjusted = Vec::new();
        if extra.standalone.is_empty() || self.ranges.is_empty() {
            return adjusted;
        }
        for i in self.ranges[0].clone() {
            let node = &self.nodes[i];
            let e = &node.elem;
            if e.lcid != READING_WORD_CID || e.rcid != READING_WORD_CID || e.typo || !(e.removed || e.revived) {
                continue;
            }
            let Some(rows) = extra.standalone.get(&e.ruby) else { continue };
            let Some((_, value)) = rows.iter().find(|(w, _)| *w == e.word) else { continue };
            if !self.has_particle_tail(node.end, body_end) {
                continue;
            }
            let noun = Elem::new(e.word.clone(), e.ruby.clone(), e.lcid, e.rcid, e.mid, *value);
            if !noun.removed {
                let noun = Rc::new(noun);
                adjusted.push(noun.clone());
                if e.revived {
                    // 復活済みの語は内容語にも続ける。補正した経路だけを先頭の範囲に足す。
                    let mut added = Node::new(noun, node.end, false);
                    added.prevs.push(0);
                    self.nodes.insert(self.ranges[0].end, added);
                    self.ranges[0].end += 1;
                    for range in &mut self.ranges[1..] {
                        range.start += 1;
                        range.end += 1;
                    }
                } else {
                    self.nodes[i].elem = noun;
                    self.nodes[i].removed = false;
                }
            }
        }
        adjusted
    }

    /// 始点の右の連接 ID を `left` に替え、先頭の語の連接コストを BOS からではなく `left` の語からのものにする。mid は BOS のまま。
    pub fn start_after(&mut self, left: Rcid) {
        Rc::make_mut(&mut self.nodes[0].elem).rcid = left.0;
    }

    pub fn nodes_at(&self, start: usize) -> &[Node] {
        match self.ranges.get(start) {
            Some(r) => &self.nodes[r.clone()],
            None => &[],
        }
    }

    /// `kana2lattice_all` の本体。
    pub fn run(&mut self, dict: &Dictionary, n_best: usize, open_from: Option<usize>) {
        for start in 0..self.surface_count {
            let is_head = start == 0;
            for idx in self.ranges[start].clone() {
                if self.nodes[idx].prevs.is_empty() {
                    continue;
                }
                if self.nodes[idx].removed {
                    continue;
                }
                let elem = self.nodes[idx].elem.clone();
                let w_value = elem.value();
                // 生起確率 (prevs の各要素に対応)
                let values: Vec<f32> = self.nodes[idx]
                    .prevs
                    .iter()
                    .map(|&r| {
                        let prev = self.regs[r as usize];
                        let total = prev.total + w_value;
                        if is_head {
                            total + dict.cc(self.nodes[prev.node as usize].elem.rcid, elem.lcid)
                        } else {
                            total
                        }
                    })
                    .collect();
                // 補正した語の数 (prevs の各要素に対応)
                let typos: Vec<u8> = self.nodes[idx].prevs.iter().map(|&r| self.regs[r as usize].typos.saturating_add(u8::from(elem.typo))).collect();
                let end = self.nodes[idx].end;
                if end == self.surface_count {
                    // updateResultNode
                    for (i, &v) in values.iter().enumerate() {
                        if usize::from(typos[i]) > typo::MAX_PER_SENTENCE {
                            continue;
                        }
                        let prev = self.nodes[idx].prevs[i];
                        let id = self.push_reg(idx, prev, v, typos[i]);
                        self.eos.push(id);
                    }
                } else {
                    self.update_next_nodes(dict, idx, &elem, &values, &typos, end, if open_from.is_some_and(|from| end >= from) { OPEN_N_BEST.max(n_best) } else { n_best });
                }
            }
        }
    }

    fn push_reg(&mut self, node: usize, prev: u32, total: f32, typos: u8) -> u32 {
        let id = self.regs.len() as u32;
        self.regs.push(Reg { node: node as u32, prev, total, typos });
        id
    }

    /// N-Best を保ちつつ遷移先ノードを更新する (`updateNextNodes`)。
    ///
    /// `values` は降順 (prevs が降順で、同じ定数を足すだけなので)。ある値が入れられない (遷移先の N 個が
    /// すべてそれ以上) なら、それより小さい値も入れられないので、そこで打ち切る (結果は Swift と同じ)。
    fn update_next_nodes(&mut self, dict: &Dictionary, idx: usize, elem: &Elem, values: &[f32], typos: &[u8], next_start: usize, n_best: usize) {
        let cc_row = dict.cc_row(elem.rcid);
        for next_idx in self.ranges[next_start].clone() {
            let next = &self.nodes[next_idx];
            if next.removed {
                continue;
            }
            let cc_value = cc_row.and_then(|r| r.get(next.lcid).copied()).unwrap_or(CC_MISSING);
            // 最大の値でも入れられない (遷移先の N 個がすべてそれ以上) なら、このノードは丸ごと飛ばせる
            if values.first().is_none_or(|&v| cc_value + v <= next.full_min) {
                continue;
            }
            for (index, &value) in values.iter().enumerate() {
                if usize::from(typos[index]) > typo::MAX_PER_SENTENCE {
                    continue;
                }
                let new_value = cc_value + value;
                // 追加すべき index: total >= new_value を満たす最後の要素の次
                let lastindex = {
                    let prevs = &self.nodes[next_idx].prevs;
                    prevs.iter().rposition(|&r| self.regs[r as usize].total >= new_value).map_or(0, |p| p + 1)
                };
                if lastindex == n_best {
                    break;
                }
                let prev = self.nodes[idx].prevs[index];
                let id = self.push_reg(idx, prev, new_value, typos[index]);
                let node = &mut self.nodes[next_idx];
                if node.prevs.len() >= n_best {
                    node.prevs.pop();
                }
                node.prevs.insert(lastindex, id);
                node.full_min = if node.prevs.len() >= n_best {
                    node.prevs.last().map_or(f32::NEG_INFINITY, |&r| self.regs[r as usize].total)
                } else {
                    f32::NEG_INFINITY
                };
            }
        }
    }

    /// EOS に繋がる全経路の `CandidateData` (`LatticeNode.getCandidateData`)。
    pub fn candidate_data(&self) -> Vec<CandidateData> {
        self.eos.iter().map(|&r| self.reg_candidate_data(r)).collect()
    }

    /// `RegisteredNode.getCandidateData`
    fn reg_candidate_data(&self, reg: u32) -> CandidateData {
        // 始点までさかのぼってから前向きに処理する
        let mut chain: Vec<Reg> = Vec::with_capacity(8);
        let mut cursor = reg;
        while cursor != NONE {
            let r = self.regs[cursor as usize];
            chain.push(r);
            cursor = r.prev;
        }
        chain.reverse();

        let head = &self.nodes[chain[0].node as usize].elem;
        let mut clauses: Vec<(Clause, f32)> = vec![(Clause { mid: head.mid, text: String::new(), data_end_index: -1 }, 0.0)];
        let mut data: Vec<Rc<Elem>> = Vec::with_capacity(chain.len());
        let mut last = 0usize;

        for i in 1..chain.len() {
            let node = &self.nodes[chain[i].node as usize].elem;
            if node.word.is_empty() {
                continue;
            }
            let prev_node = &self.nodes[chain[i - 1].node as usize].elem;
            if clauses[last].0.text.is_empty() || !is_clause(prev_node.rcid, node.lcid) {
                // 文節の継続
                let clause = &mut clauses[last].0;
                clause.text.push_str(&node.word);
                if (clause.mid == MID_BOS_EOS && node.mid != MID_BOS_EOS) || include_mm_value_calculation(node) {
                    clause.mid = node.mid;
                }
                data.push(node.clone());
                clause.data_end_index = data.len() as isize - 1;
                clauses[last].1 = chain[i].total;
            } else {
                // 文節の境界
                let mut unit = Clause { mid: MID_BOS_EOS, text: node.word.clone(), data_end_index: -1 };
                if include_mm_value_calculation(node) {
                    unit.mid = node.mid;
                }
                data.push(node.clone());
                unit.data_end_index = data.len() as isize - 1;
                clauses.push((unit, chain[i].total));
                last = clauses.len() - 1;
            }
        }
        CandidateData { clauses, data }
    }
}

#[cfg(test)]
mod tests {
    use super::super::dict::to_katakana;
    use super::*;

    fn elem(word: &str, ruby: &str, lcid: usize, rcid: usize, mid: usize, v: f32) -> Rc<Elem> {
        Rc::new(Elem::new(word.into(), ruby.into(), lcid, rcid, mid, v))
    }

    /// 辞書を使わない小さなラティス。nodes: (start, end, elem)
    fn manual(n: usize, defs: Vec<(usize, usize, Rc<Elem>)>) -> Lattice {
        let mut nodes = vec![Node::new(Rc::new(Elem::bos()), 0, false)];
        let mut ranges = Vec::new();
        for start in 0..n {
            let from = nodes.len();
            for (_, e, el) in defs.iter().filter(|d| d.0 == start) {
                nodes.push(Node::new(el.clone(), *e, false));
            }
            ranges.push(from..nodes.len());
        }
        let mut l = Lattice { nodes, ranges, regs: vec![Reg { node: 0, prev: NONE, total: 0.0, typos: 0 }], eos: Vec::new(), surface_count: n };
        for idx in l.ranges[0].clone() {
            l.nodes[idx].prevs.push(0);
        }
        l
    }

    #[test]
    fn standalone_value_replaces_only_the_dropped_general_noun_before_a_particle() {
        let mut extra = ExtraWords::default();
        extra.add_readings("かこう\t加工\t-9.5\nかこう\t河口\tNaN\nかこう\t火口\t-inf\nかこう\t下降\t1\n");
        assert_eq!(extra.standalone["カコウ"].len(), 1);
        let noun = elem("加工", "カコウ", 1285, 1285, 321, -18.2);
        let dependent = elem("加工", "カコウ", 1313, 1313, 322, -5.0);
        let other = elem("河口", "カコウ", 1285, 1285, 323, -18.2);
        let mut lat = manual(4, vec![(0, 3, noun.clone()), (0, 3, dependent.clone()), (0, 3, other.clone()), (3, 4, elem("を", "ヲ", 156, 156, 501, -1.0))]);
        lat.standalone_nouns(&extra, 4);
        let nodes = lat.nodes_at(0);
        assert_eq!(nodes.len(), 3);
        assert_eq!((nodes[0].elem.value(), nodes[0].elem.mid), (-9.5, 321));
        assert!(!nodes[0].removed && !nodes[0].elem.removed && !nodes[0].elem.revived);
        assert!(Rc::ptr_eq(&nodes[1].elem, &dependent) && Rc::ptr_eq(&nodes[2].elem, &other));
        assert!(noun.removed);
        let mut alone = manual(3, vec![(0, 3, noun)]);
        alone.standalone_nouns(&extra, 3);
        assert!(alone.nodes_at(0)[0].removed);
    }

    #[test]
    fn standalone_noun_needs_a_complete_uncorrected_particle_tail() {
        let mut extra = ExtraWords::default();
        extra.add_readings("かこう\t加工\t-9.5\n");
        let noun = elem("加工", "カコウ", 1285, 1285, 321, -18.2);
        let particle = elem("も", "モ", 262, 262, 501, -1.0);
        let aux = elem("です", "デス", 460, 460, 501, -1.0);
        let punct = elem("。", "。", 5, 5, 501, -1.0);
        let content = elem("デス", "デス", 1285, 1285, 501, -2.0);
        let check = |tail| {
            let mut lat = manual(7, vec![
                (0, 3, noun.clone()), (3, 4, particle.clone()), (4, 6, content.clone()),
                (4, 6, tail), (6, 7, punct.clone()),
            ]);
            lat.standalone_nouns(&extra, 6);
            !lat.nodes_at(0)[0].removed
        };
        assert!(check(aux.clone()));
        let allowed = |last: Rc<Elem>| CandidateData {
            clauses: vec![], data: vec![noun.clone(), particle.clone(), last, punct.clone()],
        }.allows_standalone_noun(std::slice::from_ref(&noun));
        assert!(allowed(aux.clone()));
        assert!(!allowed(content.clone()));
        assert!(!check(content.clone()));
        assert!(!check(Rc::new(aux.corrected("デス".into(), 1.0))));
        assert!(!check(elem("です", "デス", 460, 460, 501, -18.2)));
        assert!(!check(elem("です", "デス", 460, 1285, 501, -1.0)));
    }

    #[test]
    fn standalone_value_keeps_the_revived_path_for_content_words() {
        let mut extra = ExtraWords::default();
        extra.add_readings("かこう\t加工\t-9.5\n");
        let noun = Rc::new(elem("加工", "カコウ", 1285, 1285, 321, -18.2).revived().unwrap());
        let particle = elem("も", "モ", 262, 262, 501, -1.0);
        let content = elem("藻", "モ", 1285, 1285, 501, -6.0);
        let mut lat = manual(4, vec![(0, 3, noun.clone()), (3, 4, particle), (3, 4, content.clone())]);
        let adjusted = lat.standalone_nouns(&extra, 4);
        assert_eq!(adjusted.len(), 1);
        assert_eq!(lat.nodes_at(0).len(), 2);
        assert_eq!(lat.nodes_at(3).len(), 2);
        assert!(Rc::ptr_eq(&noun, &lat.nodes_at(0)[0].elem));
        lat.run(&Dictionary::open_default().unwrap(), 9, None);
        let paths = lat.candidate_data();
        let kept: Vec<_> = paths.iter().filter(|d| d.allows_standalone_noun(&adjusted)).collect();
        assert_eq!(kept.len(), 3);
        assert!(kept.iter().any(|d| Rc::ptr_eq(&d.data[0], &noun) && Rc::ptr_eq(&d.data[1], &content)));
    }

    fn key(e: &Elem) -> (String, String, usize, usize, usize, u32) {
        (e.word.clone(), e.ruby.clone(), e.lcid, e.rcid, e.mid, e.base.to_bits())
    }

    fn check_against_uncached(limit: usize, rounds: usize, skip_symbols: bool) -> usize {
        let dict = Dictionary::open_default().unwrap();
        let corpus = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/kkc_corpus.txt")).unwrap();
        let readings: Vec<&str> = corpus.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("typed-seq")).collect();
        assert!(readings.len() >= 100, "corpus too small");
        let mut cache = LookupCache::with_limit(limit);
        cache.skip_symbols = skip_symbols;
        let mut checked = 0;
        for _ in 0..rounds {
            for r in readings.iter().step_by(readings.len() / 80 + 1) {
                let chars: Vec<char> = to_katakana(r).chars().collect();
                for start in 0..chars.len() {
                    let sub: String = chars[start..(start + MAX_LENGTH).min(chars.len())].iter().collect();
                    let want: Vec<_> = dict
                        .prefix_entries(&sub)
                        .unwrap()
                        .into_iter()
                        .filter(|e| !(skip_symbols && e.is_kana_symbol()))
                        .map(|e| (e.word, e.ruby, e.lcid as usize, e.rcid as usize, e.mid as usize, e.value.to_bits()))
                        .collect();
                    let got: Vec<_> = cache.lookup(&dict, &sub).iter().flat_map(|g| g.iter()).map(|f| key(&f.elem)).collect();
                    assert_eq!(want, got, "窓 {start} の辞書引きが直接引いた結果と違う (limit {limit})");
                    checked += 1;
                }
            }
        }
        checked
    }

    #[test]
    fn node_cache_lookup_matches_uncached_lookup() {
        assert!(check_against_uncached(CACHE_LIMIT, 2, false) > 500);
    }

    #[test]
    fn node_cache_lookup_matches_uncached_lookup_without_kana_symbols() {
        assert!(check_against_uncached(CACHE_LIMIT, 2, true) > 500);
        assert!(check_against_uncached(7, 2, true) > 500);
    }

    #[test]
    fn node_cache_lookup_matches_uncached_lookup_when_cleared_often() {
        assert!(check_against_uncached(7, 2, false) > 500);
    }

    fn totals(l: &Lattice, idx: usize) -> Vec<f32> {
        l.nodes[idx].prevs.iter().map(|&r| l.regs[r as usize].total).collect()
    }

    #[test]
    fn insertion_keeps_descending_order_and_caps_at_n_best() {
        let dict = Dictionary::open_default().unwrap();
        // 3 通りの先頭ノード -> 末尾ノード。CC は辞書の値を使うが、全部同じ品詞なので差は同じ。
        let defs = vec![
            (0, 1, elem("あ", "ア", 1288, 1288, 501, -5.0)),
            (0, 1, elem("亜", "ア", 1288, 1288, 501, -3.0)),
            (0, 1, elem("阿", "ア", 1288, 1288, 501, -4.0)),
            (1, 2, elem("い", "イ", 1288, 1288, 501, -1.0)),
        ];
        let mut l = manual(2, defs);
        l.run(&dict, 2, None);
        // n_best 2: 上位 2 つ (-3, -4 を含む経路) だけが残る
        let t = totals(&l, 4);
        assert_eq!(t.len(), 2);
        assert!(t[0] > t[1]);
        // EOS は上限なし: 末尾ノード 1 つに prev が 2 つ
        assert_eq!(l.eos.len(), 2);
    }

    #[test]
    fn equal_values_are_inserted_after_existing_ones() {
        let dict = Dictionary::open_default().unwrap();
        let defs = vec![
            (0, 1, elem("A", "ア", 1288, 1288, 501, -3.0)),
            (0, 1, elem("B", "ア", 1288, 1288, 501, -3.0)),
            (0, 1, elem("C", "ア", 1288, 1288, 501, -3.0)),
            (1, 2, elem("い", "イ", 1288, 1288, 501, -1.0)),
        ];
        let mut l = manual(2, defs);
        l.run(&dict, 9, None);
        // 同値は後から来たものほど後ろ (lastIndex(where: >=) + 1)
        let order: Vec<String> = l.nodes[4]
            .prevs
            .iter()
            .map(|&r| l.nodes[l.regs[r as usize].node as usize].elem.word.clone())
            .collect();
        assert_eq!(order, vec!["A", "B", "C"]);
        // 満杯 (n_best = 2) で同値が来ても入らない
        let defs = vec![
            (0, 1, elem("A", "ア", 1288, 1288, 501, -3.0)),
            (0, 1, elem("B", "ア", 1288, 1288, 501, -3.0)),
            (0, 1, elem("C", "ア", 1288, 1288, 501, -3.0)),
            (1, 2, elem("い", "イ", 1288, 1288, 501, -1.0)),
        ];
        let mut l = manual(2, defs);
        l.run(&dict, 2, None);
        let order: Vec<String> = l.nodes[4]
            .prevs
            .iter()
            .map(|&r| l.nodes[l.regs[r as usize].node as usize].elem.word.clone())
            .collect();
        assert_eq!(order, vec!["A", "B"]);
    }

    #[test]
    fn removed_nodes_are_neither_expanded_nor_reached() {
        let dict = Dictionary::open_default().unwrap();
        // 値 -20 は threshold (-17) 以下で除かれる
        let defs = vec![
            (0, 1, elem("悪", "ア", 1288, 1288, 501, -20.0)),
            (0, 1, elem("あ", "ア", 1288, 1288, 501, -5.0)),
            (1, 2, elem("い", "イ", 1288, 1288, 501, -1.0)),
        ];
        let mut l = manual(2, defs);
        l.run(&dict, 9, None);
        assert_eq!(l.eos.len(), 1);
        let words: Vec<String> = l.candidate_data()[0].data.iter().map(|e| e.word.clone()).collect();
        assert_eq!(words, vec!["あ", "い"]);
    }

    #[test]
    fn head_nodes_add_bos_connection_cost_but_others_do_not() {
        let dict = Dictionary::open_default().unwrap();
        let defs = vec![(0, 1, elem("あ", "ア", 1288, 1288, 501, -5.0))];
        let mut l = manual(1, defs);
        l.run(&dict, 9, None);
        let expect = 0.0 + -5.0 + dict.cc(0, 1288);
        assert_eq!(l.regs[l.eos[0] as usize].total.to_bits(), expect.to_bits());
    }

    #[test]
    fn start_after_replaces_only_the_connection_cost_from_the_start() {
        let dict = Dictionary::open_default().unwrap();
        let bos = |left: Option<Rcid>| {
            let mut l = manual(1, vec![(0, 1, elem("あ", "ア", 1288, 1288, 501, -5.0))]);
            if let Some(left) = left {
                l.start_after(left);
            }
            l.run(&dict, 9, None);
            (l.regs[l.eos[0] as usize].total, l.nodes[0].elem.clone())
        };
        let (plain, plain_start) = bos(None);
        let (seeded, seeded_start) = bos(Some(Rcid(1283)));
        assert_ne!(dict.cc(0, 1288).to_bits(), dict.cc(1283, 1288).to_bits(), "前提: 始点が変わると連接コストが変わる");
        assert_eq!(plain.to_bits(), (0.0 + -5.0 + dict.cc(0, 1288)).to_bits());
        assert_eq!(seeded.to_bits(), (0.0 + -5.0 + dict.cc(1283, 1288)).to_bits());
        assert_eq!(seeded_start.rcid, 1283);
        assert_eq!((seeded_start.lcid, seeded_start.mid, seeded_start.word.as_str()), (plain_start.lcid, plain_start.mid, plain_start.word.as_str()), "rcid 以外は BOS のまま");
    }

    #[test]
    fn clause_data_splits_at_content_word_boundaries_and_tracks_mid() {
        let dict = Dictionary::open_default().unwrap();
        // 内容語 (1288) + 助詞 (200: 後置) + 内容語 (1288)
        let defs = vec![
            (0, 1, elem("今日", "キョウ", 1288, 1288, 10, -5.0)),
            (1, 2, elem("は", "ハ", 200, 200, 20, -3.0)),
            (2, 3, elem("晴れ", "ハレ", 1288, 1288, 30, -4.0)),
        ];
        let mut l = manual(3, defs);
        l.run(&dict, 9, None);
        let cd = &l.candidate_data()[0];
        // 今日+は | 晴れ
        assert_eq!(cd.clauses.len(), 2);
        assert_eq!(cd.clauses[0].0.text, "今日は");
        assert_eq!(cd.clauses[1].0.text, "晴れ");
        assert_eq!(cd.clauses[0].0.data_end_index, 1);
        assert_eq!(cd.clauses[1].0.data_end_index, 2);
        // 文節の mid は最後の内容語 (includeMM を満たす語) の mid
        assert_eq!(cd.clauses[0].0.mid, 10);
        assert_eq!(cd.clauses[1].0.mid, 30);
        assert_eq!(cd.data.len(), 3);
        // 先頭文節の値は「は」の経路 (次の語への連接コストまで含む): 各語の経路の total は遷移先への cc を足したもの
        let first_total = cd.clauses[0].1;
        let at_kyou = -5.0f32 + dict.cc(0, 1288);
        let kyou_reg = dict.cc(1288, 200) + at_kyou;
        let ha_reg = dict.cc(200, 1288) + (kyou_reg + -3.0);
        assert_eq!(first_total.to_bits(), ha_reg.to_bits());
    }
}
