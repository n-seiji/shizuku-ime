#![forbid(unsafe_code)]

//! 変換の全文候補を、端末内の小さな言語モデル (rinna/japanese-gpt2-xsmall, GPT-2 6 層) の
//! 対数尤度で並べ替える審判。重みは q8_0 のブロックのままメモリに置き、
//! 層ごとに f32 の作業領域へ戻して Accelerate の sgemm に流す (f32 の全コピーは持たない)。
//! 出力射影 (= 埋め込み) は語彙を塊に分けて、塊ごとに戻す -> sgemm -> log-sum-exp を更新する。
//! モデルは最初に使うときに 1 度だけ読む。読めなければ 1 度だけログして engine の順のまま。
//! 入力文字列はログにもトレースにも出さない。

use std::cell::{Cell, RefCell};
use std::io::{Read, Seek};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use rayon::prelude::*;
use crate::platform::Pages;
use crate::tokenizer::Tokenizer;

use crate::gguf;

mod generate;
pub use generate::generate;

const NL: usize = 6;
const NH: usize = 8;
const DM: usize = 512;
/// 審判の MLP の中間幅 (rinna/japanese-gpt2-xsmall は 4.5 倍の 2304)。
const FF: usize = 2304;
const EPS: f64 = 1e-5;
const BOS: u32 = 1;
const EOS: u32 = 2;
/// 並べ替えで残す EOS の対数尤度の割合。確定の多くは文の途中なので、そのまま足すと、そこで文が終わる形が勝ちすぎる。
/// 0 にすると、文末の「deployはした」が「deploy端」に負ける。
const RANK_EOS: f64 = 0.5;
/// 並べ替えで審判の点を `SHORT_WEIGHT` 倍にする、いちばん短い候補の字数。
/// 3 字以下は審判の手がかりが少なく、語の頻度を持つ engine の方が当たる。10 字以上は倍にしても正解が増えず、僅差の同音語 (Slackに貼る / 張る) が入れ替わるだけ。
const SHORT_CHARS: std::ops::RangeInclusive<usize> = 4..=9;
const SHORT_WEIGHT: f64 = 2.0;
/// これより長い系列 (トークン数) は審判にかけない。
const MAX_TOKENS: usize = 200;
/// 文脈 (直前に確定した文字列) として使うトークン数の上限。後ろ側を残す。
const CONTEXT_TOKENS: usize = 32;
/// CPU の並列に使うスレッド数 (IME が全コアを占有しないように)。
const THREADS: usize = 3;
/// 重みを f32 に戻す作業領域の大きさ (要素数)。層の重みはこの大きさの塊に分けて流す。
const SCRATCH_ELEMS: usize = 1 << 19;
/// 出力射影の 1 塊あたりの語彙数 (sgemm の経路)。
const VOCAB_CHUNK: usize = 1024;
/// これ以下の行数なら入力を量子化して整数の内積で流す (超えると sgemm)。
const SMALL_M: usize = 12;
/// 出力射影でも、隠れ状態の行数がこれ以下なら整数の内積。
const SMALL_R: usize = 12;
/// 重みを f32 に戻すとき、これ以上の行数ならスレッドに分ける。
const PAR_DEQUANT_ROWS: usize = 64;
/// 整数の内積の経路で、1 タスクが受け持つ重みの行数 / 語彙数。
const SMALL_CHUNK: usize = 64;
const VOCAB_SMALL_CHUNK: usize = 512;
/// 注意をスレッドに分けるのに必要な行数。
const PAR_ATTN_ROWS: usize = 24;
/// 木に残すノード数の上限 (1 ノード約 26KB)。
const MAX_NODES: usize = 448;
/// モデルファイルからテンソルのデータを読むときの 1 回の読み込みの大きさ (バイト)。
const READ_CHUNK: usize = 1 << 20;

/// エラーは固定文字列だけ (下位のエラー文はログに出さない)。
type R<T> = Result<T, &'static str>;

fn f16_to_f32(h: u16) -> f32 {
    let sign = u32::from(h >> 15) << 31;
    let exp = u32::from((h >> 10) & 0x1f);
    let man = u32::from(h & 0x3ff);
    match exp {
        0 => {
            let v = man as f32 / 16_777_216.0;
            if sign == 0 { v } else { -v }
        }
        31 => f32::from_bits(sign | 0x7f80_0000 | (man << 13)),
        _ => f32::from_bits(sign | ((exp + 112) << 23) | (man << 13)),
    }
}

#[inline(never)]
fn dq8(q: &[u8], scales: &[f32], out: &mut [f32]) {
    for ((ob, qb), &d) in out.chunks_exact_mut(32).zip(q.chunks_exact(32)).zip(scales) {
        for (o, &v) in ob.iter_mut().zip(qb) {
            *o = f32::from(v as i8) * d;
        }
    }
}

/// q8_0 のまま持つ行列 [rows, cols] (行ごとに cols が連続)。
struct QMat {
    rows: usize,
    cols: usize,
    qs: Pages,
    scales: Vec<f32>,
}

impl QMat {
    /// テンソル `name` を塊ごとに読みながら、尺度と量子化値に分けて持つ (ファイルのデータ全体は持たない)。
    fn from_gguf<S: Read + Seek>(g: &mut gguf::Gguf<S>, name: &str) -> R<Self> {
        let t = g.tensor(name)?;
        let &[rows, cols] = t.dims.as_slice() else {
            return Err("tensor is not a matrix");
        };
        if cols % 32 != 0 {
            return Err("cols not a multiple of 32");
        }
        let nb = rows.checked_mul(cols).ok_or("tensor too large")? / 32;
        if t.dtype != gguf::Dtype::Q8_0 {
            return Err("unsupported tensor dtype");
        }
        let bsz = gguf::Q8_0_BLOCK_BYTES;
        if nb.checked_mul(bsz) != Some(t.len) {
            return Err("unexpected tensor size");
        }
        let qlen = bsz - 2;
        let mut scales = Vec::with_capacity(nb);
        let mut qs = Pages::zeroed(nb * qlen).ok_or("out of memory")?;
        let mut rest = &mut qs[..];
        g.read(&t, READ_CHUNK, |data| {
            for blk in data.chunks_exact(bsz) {
                scales.push(f16_to_f32(u16::from_le_bytes([blk[0], blk[1]])));
                let (to, left) = std::mem::take(&mut rest).split_at_mut(qlen);
                to.copy_from_slice(&blk[2..]);
                rest = left;
            }
            Ok(())
        })?;
        Ok(Self { rows, cols, qs, scales })
    }

    /// 行 `r0..r1` を f32 に戻して `out` ([r1 - r0, cols]) に書く (行数が多ければスレッドに分ける)。
    fn dequant_rows(&self, r0: usize, r1: usize, out: &mut [f32]) {
        let bpr = self.cols / 32; // 1 行のブロック数
        let n_rows = r1 - r0;
        let one = |ri: usize, orow: &mut [f32]| {
            let b0 = (r0 + ri) * bpr;
            let scales = &self.scales[b0..b0 + bpr];
            dq8(&self.qs[b0 * 32..(b0 + bpr) * 32], scales, orow);
        };
        let out = &mut out[..n_rows * self.cols];
        if n_rows >= PAR_DEQUANT_ROWS {
            out.par_chunks_mut(self.cols).enumerate().for_each(|(ri, orow)| one(ri, orow));
        } else {
            out.chunks_exact_mut(self.cols).enumerate().for_each(|(ri, orow)| one(ri, orow));
        }
    }

    /// 行を `chunk` 行ずつ作業領域へ f32 に戻しながら `f(先頭行, 末尾行 + 1, 戻した行)` を順に呼ぶ。
    fn stream_rows<F: FnMut(usize, usize, &[f32])>(&self, chunk: usize, scratch: &mut [f32], mut f: F) {
        let chunk = chunk.min(scratch.len() / self.cols).max(1);
        let mut r0 = 0;
        while r0 < self.rows {
            let r1 = (r0 + chunk).min(self.rows);
            self.dequant_rows(r0, r1, scratch);
            f(r0, r1, scratch);
            r0 = r1;
        }
    }

    /// `y[m, rows] = x[m, cols] * self^T` (`ldy` は y の行の幅)。
    fn matmul_t(&self, x: &[f32], m: usize, y: &mut [f32], ldy: usize, scratch: &mut [f32]) {
        let cols = self.cols;
        self.stream_rows(usize::MAX, scratch, |r0, r1, w| {
            crate::platform::sgemm_abt(m, r1 - r0, cols, x, cols, w, cols, &mut y[r0..], ldy);
        });
    }
}

/// 小さな行列積用に q8_0 に量子化した入力。q8_0 1 回だけだと活性化の外れ値で対数確率が 0.3 ほどずれるので、
/// 量子化の残りをもう 1 度 q8_0 にして「上位 m 行 + 残り m 行」の 2m 行にする
/// (内積は 2 つの和。約 14 bit の精度で、sgemm との差は 1e-3 未満)。
struct QRows {
    qs: Vec<i8>,
    d: Vec<f32>,
}

fn quantize_rows(x: &[f32], m: usize, cols: usize) -> QRows {
    let nb = m * cols / 32;
    let mut qs = vec![0i8; 2 * m * cols];
    let mut d = vec![0f32; 2 * nb];
    let (qh, ql) = qs.split_at_mut(m * cols);
    let (dh, dl) = d.split_at_mut(nb);
    for (bi, src) in x[..m * cols].chunks_exact(32).enumerate() {
        let amax = src.iter().fold(0f32, |a, &v| a.max(v.abs()));
        dh[bi] = amax / 127.0;
        if amax == 0.0 {
            continue;
        }
        let inv = 127.0 / amax;
        let hi = &mut qh[bi * 32..(bi + 1) * 32];
        for (h, &v) in hi.iter_mut().zip(src) {
            *h = (v * inv).round() as i8;
        }
        dl[bi] = amax / 127.0 / 254.0;
        for ((l, &h), &v) in ql[bi * 32..(bi + 1) * 32].iter_mut().zip(hi.iter()).zip(src) {
            *l = ((v * inv - f32::from(h)) * 254.0).round() as i8;
        }
    }
    QRows { qs, d }
}

impl QMat {
    /// 重みの行 `r0..r1` と、量子化した入力 `m` 行の内積を `yt[(r - r0) * m + i]` に書く (q8_0 のみ)。
    fn dot_rows(&self, r0: usize, r1: usize, x: &QRows, m: usize, yt: &mut [f32]) {
        let bpr = self.cols / 32;
        crate::platform::q8_dot_rows(&self.qs[r0 * bpr * 32..r1 * bpr * 32], &self.scales[r0 * bpr..r1 * bpr], &x.qs, &x.d, bpr, m, yt);
    }

    /// `y[m, rows] = x[m, cols] * self^T` を、入力を q8_0 にして整数の内積で求める (行数が少ないとき用)。
    fn matmul_small(&self, x: &[f32], m: usize, y: &mut [f32]) {
        let xq = quantize_rows(x, m, self.cols);
        let m2 = 2 * m;
        let mut yt = vec![0f32; self.rows * m2];
        yt.par_chunks_mut(SMALL_CHUNK * m2).enumerate().for_each(|(ci, out)| {
            let r0 = ci * SMALL_CHUNK;
            self.dot_rows(r0, r0 + out.len() / m2, &xq, m2, out);
        });
        for (r, col) in yt.chunks_exact(m2).enumerate() {
            for i in 0..m {
                y[i * self.rows + r] = col[i] + col[m + i];
            }
        }
    }
}

struct Linear {
    w: QMat,
    b: Vec<f32>,
}

impl Linear {
    /// `x[m, cols]` -> `[m, rows]` (バイアス込み)。行数が少なければ整数の内積、多ければ f32 に戻して sgemm。
    fn fwd(&self, x: &[f32], m: usize, scratch: &mut [f32]) -> Vec<f32> {
        let o = self.w.rows;
        let mut y = vec![0f32; m * o];
        if m <= SMALL_M {
            self.w.matmul_small(x, m, &mut y);
        } else {
            self.w.matmul_t(x, m, &mut y, o, scratch);
        }
        for row in y.chunks_exact_mut(o) {
            for (v, &bias) in row.iter_mut().zip(&self.b) {
                *v += bias;
            }
        }
        y
    }
}

struct Ln {
    w: Vec<f32>,
    b: Vec<f32>,
}

impl Ln {
    fn fwd(&self, x: &[f32]) -> Vec<f32> {
        let mut out = vec![0f32; x.len()];
        for (src, dst) in x.chunks_exact(DM).zip(out.chunks_exact_mut(DM)) {
            let mean = src.iter().sum::<f32>() / DM as f32;
            let var = src.iter().map(|&v| (v - mean) * (v - mean)).sum::<f32>() / DM as f32;
            let inv = 1.0 / (var + EPS as f32).sqrt();
            for (((o, &v), &w), &b) in dst.iter_mut().zip(src).zip(&self.w).zip(&self.b) {
                *o = (v - mean) * inv * w + b;
            }
        }
        out
    }
}

fn gelu_new(v: f32) -> f32 {
    0.5 * v * (1.0 + (0.797_884_6 * v * (1.0 + 0.044_715 * v * v)).tanh())
}

struct Block {
    ln1: Ln,
    ln2: Ln,
    attn: Linear,
    proj: Linear,
    fc: Linear,
    out: Linear,
}

/// 木の 1 ノード = 1 トークン (根は BOS)。位置は深さ。層ごとの K / V と、最終層の隠れ状態を持つ。
struct Node {
    parent: u32,
    tok: u32,
    depth: u32,
    /// このノードを最後に使った呼び出しの番号。
    stamp: u64,
    children: Vec<(u32, u32)>,
    /// `[層][K, V][DM]` に続けて隠れ状態 `[DM]`。空なら未計算。
    kv: Vec<f32>,
    /// 親の文脈でこのトークンが出る対数確率 (根は 0)。
    lp: f32,
    /// このノードの後に EOS が出る対数確率 (未計算は NaN)。
    eos_lp: f32,
    next: Option<u32>,
}

/// 未計算のノード (`lp` と `eos_lp` は NaN)。捨てた枠の初期化にも使う。
impl Default for Node {
    fn default() -> Self {
        Self { parent: 0, tok: 0, depth: 0, stamp: 0, children: Vec::new(), kv: Vec::new(), lp: f32::NAN, eos_lp: f32::NAN, next: None }
    }
}

const KV_LEN: usize = NL * 2 * DM + DM;

/// 過去に採点した系列の木 (共通の接頭辞の K / V と対数確率を使い回す)。
struct Cache {
    nodes: Vec<Node>,
    free: Vec<u32>,
    stamp: u64,
}

impl Cache {
    fn new() -> Self {
        Self { nodes: Vec::new(), free: Vec::new(), stamp: 0 }
    }

    fn live(&self) -> usize {
        self.nodes.len() - self.free.len()
    }

    fn alloc(&mut self, node: Node) -> u32 {
        if let Some(id) = self.free.pop() {
            self.nodes[id as usize] = node;
            id
        } else {
            self.nodes.push(node);
            (self.nodes.len() - 1) as u32
        }
    }

    /// `parent` の子 `tok` を返す。無ければ作って `pending` に積む。
    fn child(&mut self, parent: u32, tok: u32, pending: &mut Vec<u32>) -> u32 {
        let stamp = self.stamp;
        let found = self.nodes[parent as usize].children.iter().find(|c| c.0 == tok).map(|c| c.1);
        let id = match found {
            Some(id) => id,
            None => {
                let depth = self.nodes[parent as usize].depth + 1;
                let id = self.alloc(Node { parent, tok, depth, stamp, ..Node::default() });
                self.nodes[parent as usize].children.push((tok, id));
                pending.push(id);
                id
            }
        };
        self.nodes[id as usize].stamp = stamp;
        id
    }

    /// 根から `id` までの添字 (根が先頭)。
    fn path(&self, id: u32) -> Vec<u32> {
        let mut p = Vec::with_capacity(self.nodes[id as usize].depth as usize + 1);
        let mut cur = id;
        loop {
            p.push(cur);
            if cur == 0 {
                break;
            }
            cur = self.nodes[cur as usize].parent;
        }
        p.reverse();
        p
    }

    /// 今回使っていない古い葉から捨てて、ノード数を `MAX_NODES` に収める (根と今回のノードは残す)。
    fn evict(&mut self) {
        while self.live() > MAX_NODES {
            let mut leaves: Vec<(u64, u32)> = (1..self.nodes.len() as u32)
                .filter(|&i| {
                    let n = &self.nodes[i as usize];
                    !n.kv.is_empty() && n.children.is_empty() && n.stamp < self.stamp
                })
                .map(|i| (self.nodes[i as usize].stamp, i))
                .collect();
            if leaves.is_empty() {
                return;
            }
            leaves.sort_unstable();
            for (_, id) in leaves {
                if self.live() <= MAX_NODES {
                    break;
                }
                let parent = self.nodes[id as usize].parent;
                self.nodes[parent as usize].children.retain(|c| c.1 != id);
                self.nodes[id as usize] = Node::default();
                self.free.push(id);
            }
        }
    }
}

/// 呼び出しをまたいで使い回す作業領域と木。
struct Work {
    /// 重みを f32 に戻す作業領域。
    scratch: Vec<f32>,
    cache: Cache,
}

struct Model {
    wte: QMat, // [V, d]
    wpe: Vec<f32>,
    blocks: Vec<Block>,
    lnf: Ln,
    work: Mutex<Work>,
}

#[derive(Clone, Copy)]
struct Softmax {
    max: f32,
    sum: f32,
    token: Option<u32>,
}

impl Softmax {
    const EMPTY: Self = Self { max: f32::NEG_INFINITY, sum: 0.0, token: None };
    const MIN_PROBABILITY: f32 = 0.6;

    fn confident(self) -> bool {
        self.sum.recip() >= Self::MIN_PROBABILITY
    }
}

impl Model {
    /// `ff` は MLP の中間幅。
    fn load(path: &Path, ff: usize) -> R<Self> {
        let file = RefCell::new(gguf::Gguf::open(path)?);
        let get_v = |k: &str| -> R<Vec<f32>> {
            let mut g = file.borrow_mut();
            let t = g.tensor(k)?;
            if t.dtype != gguf::Dtype::F32 {
                return Err("unreadable vector tensor");
            }
            let mut v = Vec::with_capacity(t.len / 4);
            g.read(&t, READ_CHUNK, |data| {
                v.extend(data.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
                Ok(())
            })?;
            Ok(v)
        };
        let ln = |p: &str, n: &str| -> R<Ln> {
            Ok(Ln { w: get_v(&format!("{p}.{n}.weight"))?, b: get_v(&format!("{p}.{n}.bias"))? })
        };
        let lin = |p: &str, n: &str| -> R<Linear> {
            let w = QMat::from_gguf(&mut file.borrow_mut(), &format!("{p}.{n}.weight"))?;
            Ok(Linear { w, b: get_v(&format!("{p}.{n}.bias"))? })
        };
        let mut blocks = Vec::with_capacity(NL);
        for i in 0..NL {
            let p = format!("transformer.h.{i}");
            blocks.push(Block {
                ln1: ln(&p, "ln_1")?,
                ln2: ln(&p, "ln_2")?,
                attn: lin(&p, "attn.c_attn")?,
                proj: lin(&p, "attn.c_proj")?,
                fc: lin(&p, "mlp.c_fc")?,
                out: lin(&p, "mlp.c_proj")?,
            });
        }
        let wte = QMat::from_gguf(&mut file.borrow_mut(), "transformer.wte.weight")?;
        let wpe = get_v("transformer.wpe.weight")?;
        let work = Work { scratch: vec![0f32; SCRATCH_ELEMS], cache: Cache::new() };
        let model = Self { wte, wpe, blocks, lnf: ln("transformer", "ln_f")?, work: Mutex::new(work) };
        model.check_shapes(ff)?;
        Ok(model)
    }

    /// 全テンソルの形が GPT-2 xsmall と一致するか。ここで通れば、以降の添字・長さの前提 (zip の打ち切りや
    /// スライスの範囲外) が崩れない。外れていれば読み込みの失敗として扱い、engine の順に戻す。
    fn check_shapes(&self, ff: usize) -> R<()> {
        let mat = |m: &QMat, rows: usize, cols: usize| -> R<()> {
            let ok = m.rows == rows
                && m.cols == cols
                && m.scales.len() == rows * cols / 32
                && m.qs.len() == rows * cols;
            if ok { Ok(()) } else { Err("unexpected weight shape") }
        };
        let lin = |l: &Linear, rows: usize, cols: usize| -> R<()> {
            mat(&l.w, rows, cols)?;
            if l.b.len() == rows { Ok(()) } else { Err("unexpected bias length") }
        };
        let ln = |l: &Ln| -> R<()> {
            if l.w.len() == DM && l.b.len() == DM { Ok(()) } else { Err("unexpected layer norm length") }
        };
        if self.blocks.len() != NL {
            return Err("unexpected layer count");
        }
        for blk in &self.blocks {
            ln(&blk.ln1)?;
            ln(&blk.ln2)?;
            lin(&blk.attn, 3 * DM, DM)?;
            lin(&blk.proj, DM, DM)?;
            lin(&blk.fc, ff, DM)?;
            lin(&blk.out, DM, ff)?;
        }
        ln(&self.lnf)?;
        // 語彙は BOS / EOS を含み、少なくとも 1 塊の出力射影ができること。
        if self.wte.cols != DM || self.wte.rows <= (EOS as usize).max(BOS as usize) {
            return Err("unexpected embedding shape");
        }
        mat(&self.wte, self.wte.rows, DM)?;
        if !self.wpe.len().is_multiple_of(DM) || self.wpe.len() / DM <= MAX_TOKENS + 1 {
            return Err("unexpected position table");
        }
        Ok(())
    }

    /// 読み込み後ずっと生きる大きな領域 (q8 の重みと尺度、f32 のテンソル、f32 に戻す作業領域) を物理メモリに留める。
    /// IME は入力の合間に App Nap で眠り、その間に OS が重みを圧縮すると次の打鍵で展開待ちになるため。
    /// K / V の木はノードごとに伸び縮みするので対象外。戻り値は (留めようとしたバイト数, 全部成功したか)。
    fn lock_resident(&self) -> (usize, bool) {
        let work = self.lock_work();
        let mut f32s: Vec<&[f32]> = vec![&self.wpe, &self.lnf.w, &self.lnf.b, &work.scratch, &self.wte.scales];
        let mut u8s: Vec<&[u8]> = vec![&self.wte.qs];
        for blk in &self.blocks {
            f32s.extend([&blk.ln1.w[..], &blk.ln1.b, &blk.ln2.w, &blk.ln2.b]);
            for lin in [&blk.attn, &blk.proj, &blk.fc, &blk.out] {
                f32s.extend([&lin.w.scales[..], &lin.b]);
                u8s.push(&lin.w.qs);
            }
        }
        // 作業領域は長さが固定 (作り直さない) なので、ここで留めた番地が使われ続ける。
        let bytes = f32s.iter().map(|v| std::mem::size_of_val(*v)).chain(u8s.iter().map(|v| v.len())).sum();
        let mut ok = true;
        for v in &f32s {
            ok &= crate::platform::lock_memory(v);
        }
        for v in &u8s {
            ok &= crate::platform::lock_memory(v);
        }
        (bytes, ok)
    }

    /// 木に溜めた分を捨てる。
    fn clear_cache(&self) {
        self.lock_work().cache = Cache::new();
    }

    /// 作業領域のロック。毒された (= 以前の呼び出しが途中で panic した) なら、木は信用できないので作り直す。
    fn lock_work(&self) -> std::sync::MutexGuard<'_, Work> {
        self.work.lock().unwrap_or_else(|poisoned| {
            let mut guard = poisoned.into_inner();
            guard.cache = Cache::new();
            guard
        })
    }

    /// 各系列の対数尤度 (BOS の後から EOS まで) の合計と、今回新しく計算したトークン数。
    fn score(&self, seqs: &[Vec<u32>]) -> R<(Vec<f64>, usize)> {
        let (scores, rows) = self.score_parts(seqs)?;
        Ok((scores.into_iter().map(Score::whole).collect(), rows))
    }

    /// 各系列 (BOS に続くトークン列。EOS は含めない) の対数尤度の内訳と、今回新しく計算したトークン数。
    /// 共通の接頭辞と前回までに計算した分は木から使い回し、足りない分だけを 1 まとめにして流す。
    fn score_parts(&self, seqs: &[Vec<u32>]) -> R<(Vec<Score>, usize)> {
        let mut guard = self.lock_work();
        let work: &mut Work = &mut guard;
        // forward の途中で panic すると、K / V が 0・対数確率が NaN のノードが木に残り、後の呼び出しがそれを信用してしまう。
        // panic も失敗も、木を捨てて Err にする (呼び出し側はその文字では engine の順に戻す)。
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.score_in(seqs, work)))
            .unwrap_or(Err("panic while scoring"));
        if r.is_err() {
            work.cache = Cache::new();
        }
        r
    }

    fn score_in(&self, seqs: &[Vec<u32>], work: &mut Work) -> R<(Vec<Score>, usize)> {
        let Work { scratch, cache } = work;
        if seqs.iter().flatten().any(|&t| t as usize >= self.wte.rows || t == BOS || t == EOS) {
            return Err("token id out of range");
        }
        cache.stamp += 1;
        let mut pending: Vec<u32> = Vec::new();
        if cache.nodes.is_empty() {
            cache.nodes.push(Node { tok: BOS, lp: 0.0, ..Node::default() });
            pending.push(0);
        }
        let stamp = cache.stamp;
        cache.nodes[0].stamp = stamp;
        let mut ends = Vec::with_capacity(seqs.len());
        for s in seqs {
            let mut cur = 0u32;
            for &t in s {
                cur = cache.child(cur, t, &mut pending);
            }
            ends.push(cur);
        }
        let new_rows = pending.len();
        if !pending.is_empty() {
            self.forward(cache, &pending, scratch);
        }
        self.fill_logprobs(cache, &pending, &ends, scratch);
        let out = ends
            .iter()
            .map(|&end| {
                let lps: f32 = cache.path(end).iter().map(|&i| cache.nodes[i as usize].lp).sum();
                Score { text: f64::from(lps), eos: f64::from(cache.nodes[end as usize].eos_lp) }
            })
            .collect();
        cache.evict();
        Ok((out, new_rows))
    }

    /// `pending` のノード (親が先) を 1 まとめにして全層に流し、K / V と隠れ状態を書く。
    fn forward(&self, cache: &mut Cache, pending: &[u32], scratch: &mut [f32]) {
        let m = pending.len();
        let paths: Vec<Vec<u32>> = pending.iter().map(|&p| cache.path(p)).collect();
        let mut x = vec![0f32; m * DM];
        #[cfg(test)]
        if tests::INJECT_PANIC.with(Cell::get) {
            cache.nodes[pending[0] as usize].kv = vec![0f32; KV_LEN];
            panic!("injected failure in forward");
        }
        for (row, &p) in x.chunks_exact_mut(DM).zip(pending) {
            let (tok, depth) = (cache.nodes[p as usize].tok as usize, cache.nodes[p as usize].depth as usize);
            self.wte.dequant_rows(tok, tok + 1, row);
            for (v, &pe) in row.iter_mut().zip(&self.wpe[depth * DM..(depth + 1) * DM]) {
                *v += pe;
            }
            cache.nodes[p as usize].kv = vec![0f32; KV_LEN];
        }
        for (l, blk) in self.blocks.iter().enumerate() {
            let qkv = blk.attn.fwd(&blk.ln1.fwd(&x), m, scratch);
            for (&p, row) in pending.iter().zip(qkv.chunks_exact(3 * DM)) {
                let kv = &mut cache.nodes[p as usize].kv;
                kv[l * 2 * DM..(l * 2 + 2) * DM].copy_from_slice(&row[DM..]);
            }
            let nodes = &cache.nodes;
            let mut att = vec![0f32; m * DM];
            let one = |i: usize, out: &mut [f32]| attend(nodes, &paths[i], &qkv[i * 3 * DM..i * 3 * DM + DM], l, out);
            if m >= PAR_ATTN_ROWS {
                att.par_chunks_mut(DM).enumerate().for_each(|(i, out)| one(i, out));
            } else {
                att.chunks_exact_mut(DM).enumerate().for_each(|(i, out)| one(i, out));
            }
            for (v, a) in x.iter_mut().zip(blk.proj.fwd(&att, m, scratch)) {
                *v += a;
            }
            let mut h = blk.fc.fwd(&blk.ln2.fwd(&x), m, scratch);
            h.iter_mut().for_each(|v| *v = gelu_new(*v));
            for (v, a) in x.iter_mut().zip(blk.out.fwd(&h, m, scratch)) {
                *v += a;
            }
        }
        let hid = self.lnf.fwd(&x);
        for (&p, row) in pending.iter().zip(hid.chunks_exact(DM)) {
            cache.nodes[p as usize].kv[NL * 2 * DM..].copy_from_slice(row);
        }
    }

    /// 新しいノードの `lp` と、系列の末尾ノードの `eos_lp` (未計算のもの) を出力射影で求める。
    /// 同じ親の隠れ状態は 1 行にまとめる。
    fn fill_logprobs(&self, cache: &mut Cache, pending: &[u32], ends: &[u32], scratch: &mut [f32]) {
        let mut rows: Vec<u32> = Vec::new();
        let row_of = |rows: &mut Vec<u32>, src: u32| -> usize {
            rows.iter().position(|&r| r == src).unwrap_or_else(|| {
                rows.push(src);
                rows.len() - 1
            })
        };
        // (行, 正解トークン, 書き込み先ノード, EOS か)
        let mut wants: Vec<(usize, u32, u32, bool)> = Vec::new();
        for &p in pending.iter().filter(|&&p| p != 0) {
            let n = &cache.nodes[p as usize];
            let (parent, tok) = (n.parent, n.tok);
            wants.push((row_of(&mut rows, parent), tok, p, false));
        }
        let mut seen: Vec<u32> = Vec::new();
        for &end in ends {
            if cache.nodes[end as usize].eos_lp.is_nan() && !seen.contains(&end) {
                seen.push(end);
                wants.push((row_of(&mut rows, end), EOS, end, true));
            }
        }
        if wants.is_empty() {
            return;
        }
        let mut xs = Vec::with_capacity(rows.len() * DM);
        for &r in &rows {
            xs.extend_from_slice(&cache.nodes[r as usize].kv[NL * 2 * DM..]);
        }
        let targets: Vec<(usize, u32)> = wants.iter().map(|w| (w.0, w.1)).collect();
        let lps = self.target_logprobs(&xs, rows.len(), &targets, scratch);
        for (w, (lp, next)) in wants.iter().zip(lps) {
            let n = &mut cache.nodes[w.2 as usize];
            if w.3 {
                n.eos_lp = lp;
                n.next = next;
            } else {
                n.lp = lp;
            }
        }
    }

    /// `xs` ([r, DM] の隠れ状態) の各行での語彙全体の softmax のもと、`wants` の (行, トークン) の対数確率。
    /// 行数が少なければ q8_0 のまま整数の内積、多ければ語彙を塊に分けて f32 に戻して sgemm。
    fn target_logprobs(&self, xs: &[f32], r: usize, wants: &[(usize, u32)], scratch: &mut [f32]) -> Vec<(f32, Option<u32>)> {
        // 行ごとの (最大値, exp の和)、と要求ごとの正解の logit
        let (state, tl) = if r <= SMALL_R {
            self.logits_small(xs, r, wants)
        } else {
            self.logits_sgemm(xs, r, wants, scratch)
        };
        wants.iter().zip(tl).map(|(w, t)| {
            let row = state[w.0];
            (t - (row.max + row.sum.ln()), row.token.filter(|_| row.confident()))
        }).collect()
    }

    fn logits_small(&self, xs: &[f32], r: usize, wants: &[(usize, u32)]) -> (Vec<Softmax>, Vec<f32>) {
        let xq = quantize_rows(xs, r, DM);
        let nchunk = self.wte.rows.div_ceil(VOCAB_SMALL_CHUNK);
        let parts: Vec<_> = (0..nchunk)
            .into_par_iter()
            .map(|ci| {
                let (v0, v1) = (ci * VOCAB_SMALL_CHUNK, ((ci + 1) * VOCAB_SMALL_CHUNK).min(self.wte.rows));
                let mut yt = vec![0f32; (v1 - v0) * 2 * r];
                self.wte.dot_rows(v0, v1, &xq, 2 * r, &mut yt);
                // 上位と残りを足して [語彙, r] の logits にする
                let yt: Vec<f32> = yt.chunks_exact(2 * r).flat_map(|c| (0..r).map(|i| c[i] + c[r + i])).collect();
                let st: Vec<Softmax> = (0..r)
                    .map(|i| {
                        let mut col = yt.iter().skip(i).step_by(r);
                        let mx = col.clone().copied().fold(f32::NEG_INFINITY, f32::max);
                        let sum: f32 = col.clone().map(|&v| (v - mx).exp()).sum();
                        let mut chunk = Softmax { max: mx, sum, token: None };
                        if chunk.confident() {
                            chunk.token = col.position(|&v| v == mx).map(|i| (v0 + i) as u32);
                        }
                        chunk
                    })
                    .collect();
                let hits: Vec<_> = wants
                    .iter()
                    .enumerate()
                    .filter(|(_, w)| (v0..v1).contains(&(w.1 as usize)))
                    .map(|(wi, w)| (wi, yt[(w.1 as usize - v0) * r + w.0]))
                    .collect();
                (st, hits)
            })
            .collect();
        let mut state = vec![Softmax::EMPTY; r];
        let mut tl = vec![0f32; wants.len()];
        for (st, hits) in parts {
            for (acc, chunk) in state.iter_mut().zip(st) {
                let m = acc.max.max(chunk.max);
                acc.sum = acc.sum * (acc.max - m).exp() + chunk.sum * (chunk.max - m).exp();
                if chunk.max > acc.max {
                    acc.token = chunk.token;
                }
                acc.max = m;
            }
            for (wi, v) in hits {
                tl[wi] = v;
            }
        }
        (state, tl)
    }

    /// 語彙を塊に分け、塊ごとに f32 へ戻して sgemm し、log-sum-exp を流しながら更新する
    /// ([行 x 語彙] の logits は作らない)。
    fn logits_sgemm(&self, xs: &[f32], n: usize, wants: &[(usize, u32)], scratch: &mut [f32]) -> (Vec<Softmax>, Vec<f32>) {
        let mut logits = vec![0f32; n * VOCAB_CHUNK];
        let mut state = vec![Softmax::EMPTY; n];
        let mut tl = vec![0f32; wants.len()];
        self.wte.stream_rows(VOCAB_CHUNK, scratch, |v0, v1, w| {
            let cs = v1 - v0;
            crate::platform::sgemm_abt(n, cs, DM, xs, DM, w, DM, &mut logits, cs);
            state.par_iter_mut().zip(logits.par_chunks(cs)).for_each(|(st, row)| {
                let row = &row[..cs];
                let cmax = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                let m = st.max.max(cmax);
                let sum: f32 = row.iter().map(|&v| (v - m).exp()).sum();
                st.sum = st.sum * (st.max - m).exp() + sum;
                if cmax > st.max && st.confident() {
                    st.token = row.iter().position(|&v| v == m).map(|i| (v0 + i) as u32);
                }
                st.max = m;
            });
            for (t, w) in tl.iter_mut().zip(wants) {
                if (v0..v1).contains(&(w.1 as usize)) {
                    *t = logits[w.0 * cs + w.1 as usize - v0];
                }
            }
        });
        (state, tl)
    }
}

/// 位置 `path` の末尾 (= 今回のトークン) の query `q` の、層 `l` での注意の出力を `out` に書く。
fn attend(nodes: &[Node], path: &[u32], q: &[f32], l: usize, out: &mut [f32]) {
    let hd = DM / NH;
    let scale = 1.0 / (hd as f32).sqrt();
    let mut sc = vec![0f32; path.len()];
    for h in 0..NH {
        let qh = &q[h * hd..(h + 1) * hd];
        for (s, &nid) in sc.iter_mut().zip(path) {
            let k = &nodes[nid as usize].kv[l * 2 * DM + h * hd..][..hd];
            *s = qh.iter().zip(k).map(|(a, b)| a * b).sum::<f32>() * scale;
        }
        let mx = sc.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let mut total = 0f32;
        for s in sc.iter_mut() {
            *s = (*s - mx).exp();
            total += *s;
        }
        let oh = &mut out[h * hd..(h + 1) * hd];
        oh.fill(0.0);
        for (&p, &nid) in sc.iter().zip(path) {
            let v = &nodes[nid as usize].kv[(l * 2 + 1) * DM + h * hd..][..hd];
            for (o, &x) in oh.iter_mut().zip(v) {
                *o += p * x;
            }
        }
        let inv = 1.0 / total;
        oh.iter_mut().for_each(|o| *o *= inv);
    }
}

/// 1 系列の対数尤度。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Score {
    /// BOS の後から系列の末尾まで
    text: f64,
    /// 系列の直後の EOS
    eos: f64,
}

impl Score {
    fn whole(self) -> f64 {
        self.text + self.eos
    }
}

struct Judge {
    model: Model,
    tok: Tokenizer,
}

impl Judge {
    fn continuation(&self, context: &str, marked: &str) -> Option<String> {
        let (seqs, unknown) = build_sequences(&self.tok, context, &[marked]).ok()?;
        if unknown[0] || seqs[0].is_empty() {
            return None;
        }
        let work = self.model.work.try_lock().ok()?;
        let nodes = &work.cache.nodes;
        let mut node = nodes.first()?;
        for &tok in &seqs[0] {
            let (_, child) = node.children.iter().find(|&&(id, _)| id == tok)?;
            node = &nodes[*child as usize];
        }
        let next = node.next?;
        if self.tok.is_added(next) || next == self.tok.unk_id() {
            return None;
        }
        let piece = self.tok.piece(next)?;
        (piece.chars().count() >= 2 && piece.chars().all(|c| matches!(c, 'ぁ'..='ゖ' | 'ァ'..='ヺ' | 'ー' | '々' | '㐀'..='鿿')))
            .then(|| piece.to_string())
    }

    fn open(dir: &Path) -> R<Self> {
        // 行列積のスレッド数を絞る (既に別の用途で作られていれば無視される)。
        // worker は起動元の QoS を引き継ぐので、明示的に interactive にする。
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(THREADS)
            .start_handler(|_| crate::platform::set_qos_user_interactive())
            .build_global();
        let model = Model::load(&dir.join("model_q8_0.gguf"), FF)?;
        let tok = Tokenizer::from_file(&dir.join("tokenizer.json"))?;
        let judge = Self { model, tok };
        // 遅延初期化 (Accelerate・スレッドプール) を読み込みの時間に含める。
        judge.model.score(&[vec![100], vec![100, 101]])?;
        judge.model.clear_cache();
        Ok(judge)
    }

    /// 各文の対数尤度 (BOS から EOS まで)、候補部分に未知トークンを含むか、今回新しく計算したトークン数。
    fn score(&self, context: &str, texts: &[&str]) -> R<(Vec<f64>, Vec<bool>, usize)> {
        let (scores, unknown, rows) = self.score_parts(context, texts)?;
        Ok((scores.into_iter().map(Score::whole).collect(), unknown, rows))
    }

    /// 各文の対数尤度の内訳、候補部分に未知トークンを含むか、今回新しく計算したトークン数。
    /// `context` は全候補の前に置く共通の接頭辞なので、候補の並びは P(候補 | 文脈) の順と同じになる。
    fn score_parts(&self, context: &str, texts: &[&str]) -> R<(Vec<Score>, Vec<bool>, usize)> {
        let (seqs, unknown) = build_sequences(&self.tok, context, texts)?;
        let (scores, rows) = self.model.score_parts(&seqs)?;
        Ok((scores, unknown, rows))
    }
}

/// 審判に流す系列と、候補部分に未知トークンを含むか。
/// 文脈が空なら、各候補を従来どおり単独で符号化する。文脈があれば `文脈 + 候補` を 1 本にする:
/// 文脈の後ろが空白でなければ候補の先頭に `▁` を足さず (文脈に続けて書いたときの分割に合わせる)、
/// 文脈は後ろから `CONTEXT_TOKENS` まで、かつ最長の候補と合わせて `MAX_TOKENS` に収まる分だけ使う。
fn build_sequences(tok: &Tokenizer, context: &str, texts: &[&str]) -> R<(Vec<Vec<u32>>, Vec<bool>)> {
    let context = context.to_lowercase();
    // 本文中の `<s>` / `</s>` などは追加トークンの id になり、採点が系列を拒むので、文脈からは落とす。
    let mut ctx = tok.encode(&context);
    ctx.retain(|&id| !tok.is_added(id));
    let glue = !ctx.is_empty() && !context.ends_with(char::is_whitespace);
    let cands: Vec<Vec<u32>> = texts
        .iter()
        .map(|t| {
            let t = t.to_lowercase();
            if glue { tok.encode_continuation(&t) } else { tok.encode(&t) }
        })
        .collect();
    let longest = cands.iter().map(Vec::len).max().unwrap_or(0);
    if longest + 2 > MAX_TOKENS {
        return Err("too long");
    }
    let keep = CONTEXT_TOKENS.min(MAX_TOKENS - 2 - longest);
    ctx.drain(..ctx.len().saturating_sub(keep));
    let unknown = cands.iter().map(|s| s.contains(&tok.unk_id())).collect();
    let seqs = cands.into_iter().map(|c| [ctx.as_slice(), c.as_slice()].concat()).collect();
    Ok((seqs, unknown))
}

static JUDGE: OnceLock<Option<Judge>> = OnceLock::new();

pub fn continuation(context: &str, marked: &str) -> Option<String> {
    JUDGE.get()?.as_ref()?.continuation(context, marked)
}

/// 読み込みの失敗と採点の失敗は別々に 1 度ずつログする (片方が出ても、もう片方を隠さない)。
static LOAD_LOGGED: AtomicBool = AtomicBool::new(false);
static SCORE_LOGGED: AtomicBool = AtomicBool::new(false);
static LOCK_LOGGED: AtomicBool = AtomicBool::new(false);
/// 読み込み後に物理メモリへ留めた (バイト数, 全部成功したか)。
static LOCKED: OnceLock<(usize, bool)> = OnceLock::new();
/// `preload` で背景読み込みを始めた。立っている間、読み込み中の `rerank` は待たずに審判なしで返す。
static PRELOADED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static LAST_MS: Cell<Option<f64>> = const { Cell::new(None) };
}

/// `flag` ごとに 1 度だけログする。`message` は固定文字列 (入力文字列や外部ライブラリのエラー文を入れない)。
fn log_once(flag: &AtomicBool, message: &str) {
    if !flag.swap(true, Ordering::Relaxed) {
        crate::platform::log(message);
    }
}

fn judge() -> Option<&'static Judge> {
    JUDGE
        .get_or_init(|| {
            let Some(dir) = crate::config::get().judge_dir.clone() else {
                log_once(&LOAD_LOGGED, "judge: not configured; conversion keeps the engine order");
                return None;
            };
            let t0 = Instant::now();
            // 読み込みの panic は、結果を `None` として確定させる (そうしないと preload の背景スレッドが落ちて
            // 初期化されないまま、`rerank` が黙って `None` を返し続ける)。
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Judge::open(&dir))) {
                Ok(Ok(j)) => {
                    crate::trace::record("judge-load", &format!("ms={:.0}", t0.elapsed().as_secs_f64() * 1e3));
                    let (bytes, ok) = j.model.lock_resident();
                    if !ok {
                        log_once(&LOCK_LOGGED, "judge: could not lock model memory; the judge runs without the lock");
                    }
                    let _ = LOCKED.set((bytes, ok));
                    crate::trace::record("judge-locked", &format!("mb={} ok={}", bytes >> 20, u8::from(ok)));
                    Some(j)
                }
                Ok(Err(err)) => {
                    log_once(&LOAD_LOGGED, &format!("judge: model unavailable; conversion keeps the engine order ({err})"));
                    None
                }
                Err(_) => {
                    log_once(&LOAD_LOGGED, "judge: model load panicked; conversion keeps the engine order");
                    None
                }
            }
        })
        .as_ref()
}

/// モデルを背景スレッドで読み始める (起動時に 1 度)。呼んだスレッドは待たない。
/// 読み終わる前の `rerank` は審判なし (engine の順) で返す。
pub fn preload() {
    if PRELOADED.swap(true, Ordering::Relaxed) {
        return;
    }
    if std::thread::Builder::new()
        .name("judge-preload".to_string())
        .spawn(|| {
            crate::platform::set_qos_user_interactive();
            let _ = judge();
        })
        .is_err()
    {
        PRELOADED.store(false, Ordering::Relaxed);
        log_once(&LOAD_LOGGED, "judge: preload thread failed to start");
    }
}

/// 読み込み後に物理メモリへ留めた (バイト数, 全部成功したか)。読み込み前や審判なしなら `None`。
pub fn locked() -> Option<(usize, bool)> {
    LOCKED.get().copied()
}

/// 前に取り出してから `rerank` にかかった時間 (ms) の合計。取り出すと消える (1 回のキーで審判を 2 回呼んでも、片方で上書きしない)。
pub fn take_last_ms() -> Option<f64> {
    LAST_MS.with(Cell::take)
}

/// 未知トークンを含む文の審判スコアを、含まない文の最小値に下げる (審判は未知トークンに高い確率を付けるので、
/// 語彙にない文字を含む稀な漢字の候補が押し上げられるのを防ぐ。engine のスコアはそのまま効く)。
/// 全文が未知なら比べる相手がないので `None`。
fn floor_unknown(scores: &[f64], unknown: &[bool]) -> Option<Vec<f64>> {
    let floor = scores.iter().zip(unknown).filter(|&(_, &u)| !u).map(|(&s, _)| s).reduce(f64::min)?;
    Some(scores.iter().zip(unknown).map(|(&s, &u)| if u { floor } else { s }).collect())
}

/// engine のスコアと審判の点の合計 (大きいほど良い)。どれかが有限でなければ `None`
/// (NaN が混じると並べ替えが全順序にならず、順番が不定になるため)。
fn combine(engine_scores: &[f32], judge_scores: &[f64]) -> Option<Vec<f64>> {
    let combined: Vec<f64> = engine_scores.iter().zip(judge_scores).map(|(&b, &j)| f64::from(b) + j).collect();
    (combined.len() == engine_scores.len() && combined.iter().all(|v| v.is_finite())).then_some(combined)
}

/// 合計が大きい順の添字 (同点は元の順)。
fn order_by_total(combined: &[f64]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..combined.len()).collect();
    order.sort_by(|&a, &b| combined[b].total_cmp(&combined[a]));
    order
}

/// `rerank` の結果。
#[derive(Debug, Clone, PartialEq)]
pub struct Judged {
    /// 良い順の入力の添字
    pub order: Vec<usize>,
    /// 並べ替えに使った審判の点。短い候補の重みと RANK_EOS を含み、辞書点は含まない。
    pub likelihood: Vec<f64>,
    /// 入力ごとの合計 (engine のスコア + EOS までの対数尤度)。候補を間引く閾値はこの尺度で決めてある。
    /// `order` の点は EOS の重みが違う (`RANK_EOS`)。
    pub totals: Vec<f64>,
}

/// 全文候補 `texts` を `engine_scores` (大きいほど良い) と審判の対数尤度で並べ替えた添字 (良い順) と、間引き用の合計。
/// `context` は候補の直前にある確定済みの文字列 (空なら文脈なし)。
/// 審判が使えない・失敗したときは `None` (呼び出し側は engine の順のままにする)。
pub fn rerank(context: &str, texts: &[&str], engine_scores: &[f32]) -> Option<Judged> {
    if texts.len() < 2 || texts.len() != engine_scores.len() {
        return None;
    }
    let (scores, unknown) = score_texts(context, texts, Judge::score_parts)?;
    rank_texts(texts, engine_scores, &scores, &unknown)
}

/// `rank` の並びを、短い候補 (`SHORT_CHARS`) では審判の重みを上げたものにする。
fn rank_texts(texts: &[&str], engine_scores: &[f32], scores: &[Score], unknown: &[bool]) -> Option<Judged> {
    let shortest = texts.iter().map(|t| t.chars().count()).min()?;
    let weight = if SHORT_CHARS.contains(&shortest) { SHORT_WEIGHT } else { 1.0 };
    rank(engine_scores, scores, unknown, weight)
}

fn rank(engine_scores: &[f32], scores: &[Score], unknown: &[bool], weight: f64) -> Option<Judged> {
    let part: Vec<f64> = scores.iter().map(|s| weight * (s.text + RANK_EOS * s.eos)).collect();
    let likelihood = floor_unknown(&part, unknown)?;
    let order = order_by_total(&combine(engine_scores, &likelihood)?);
    let whole: Vec<f64> = scores.iter().copied().map(Score::whole).collect();
    let totals = combine(engine_scores, &floor_unknown(&whole, unknown)?)?;
    Some(Judged { order, likelihood, totals })
}

#[cfg(test)]
thread_local! {
    static TEST_JUDGE: Option<Judge> = {
        let dir = std::env::var_os("SHIZUKU_JUDGE_DIR").map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/judge"), Into::into);
        (dir.join("model_q8_0.gguf").exists() && dir.join("tokenizer.json").exists()).then(|| Judge::open(&dir).expect("judge model exists but cannot be loaded"))
    };
}

/// 試験用の `rerank`。大域の設定に頼らず、`SHIZUKU_JUDGE_DIR` か `resources/judge` の本物のモデルで採点する (スレッドごとに読む)。
/// モデルが無い環境では `None` (呼び出す側は `has_test_model` で先に飛ばす)。
#[cfg(test)]
pub fn rerank_test_model(context: &str, texts: &[&str], engine_scores: &[f32]) -> Option<Judged> {
    if texts.len() < 2 || texts.len() != engine_scores.len() {
        return None;
    }
    TEST_JUDGE.with(|j| {
        let (scores, unknown, _) = j.as_ref()?.score_parts(context, texts).ok()?;
        rank_texts(texts, engine_scores, &scores, &unknown)
    })
}

/// 試験用のモデルがあるか。
#[cfg(test)]
pub fn has_test_model() -> bool {
    TEST_JUDGE.with(Option::is_some)
}

/// 復活語を含めてよいかを、読み込みの開始も完了待ちもせずに調べる。
/// preload しないシミュレーターでは、初めての採点時にモデルを読む。
pub fn can_rerank() -> bool {
    match JUDGE.get() {
        Some(model) => model.is_some(),
        None => !PRELOADED.load(Ordering::Relaxed) && crate::config::get().judge_dir.is_some(),
    }
}

/// 読み込み済みの審判。背景で読み込み中・使えないときは `None` (待たない)。
fn ready() -> Option<&'static Judge> {
    if PRELOADED.load(Ordering::Relaxed) {
        // 背景で読み込み中なら待たない。
        match JUDGE.get() {
            None => {
                crate::trace::record("judge-skip", "loading=1");
                None
            }
            Some(None) => {
                // 読み込みは終わったが使えない。理由は読み込み側がログ済み (まだなら固定文を 1 度)。
                log_once(&LOAD_LOGGED, "judge: unavailable; conversion keeps the engine order");
                None
            }
            Some(Some(j)) => Some(j),
        }
    } else {
        judge()
    }
}

/// `score` (`Judge::score` か `Judge::score_parts`) で採点した、`texts` それぞれの対数尤度と、未知トークンを含むか。審判が使えない・失敗したときは `None`。
fn score_texts<T>(context: &str, texts: &[&str], score: impl Fn(&Judge, &str, &[&str]) -> R<(Vec<T>, Vec<bool>, usize)>) -> Option<(Vec<T>, Vec<bool>)> {
    let judge = ready()?;
    let t0 = Instant::now();
    let (scores, unknown, rows) = match score(judge, context, texts) {
        Ok(s) => s,
        Err(err) => {
            log_once(&SCORE_LOGGED, &format!("judge: scoring failed; this key keeps the engine order ({err})"));
            return None;
        }
    };
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    LAST_MS.with(|c| c.set(Some(c.get().unwrap_or(0.0) + ms)));
    let unk = unknown.iter().filter(|&&u| u).count();
    crate::trace::record("judge", &format!("ms={ms:.1} n={} rows={rows} unk={unk}", texts.len()));
    Some((scores, unknown))
}

/// `text` の対数尤度 − `over` の対数尤度 (文脈つき)。大きいほど `text` の方が文として自然。
/// 審判が使えない・失敗した・どちらかが未知トークンを含む (比べられない)・有限でないときは `None`。
pub fn margin(context: &str, text: &str, over: &str) -> Option<f64> {
    let (scores, unknown) = score_texts(context, &[text, over], Judge::score)?;
    margin_of(&scores, &unknown)
}

/// `margin` の、[text, over] の採点結果から差を出す部分。
fn margin_of(scores: &[f64], unknown: &[bool]) -> Option<f64> {
    if unknown.iter().any(|&u| u) {
        return None;
    }
    let diff = scores.first()? - scores.get(1)?;
    diff.is_finite().then_some(diff)
}

mod bench;
pub use bench::bench_cli;

#[cfg(test)]
mod tests;
