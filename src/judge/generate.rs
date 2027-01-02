//! Space で候補一覧を開いたときだけ、左文脈とかなの読みから漢字かな混じり文を作る (zenz-v3.2-xsmall、q8_0)。
//! 入力中は動かさない。読みどおりかは呼び出し側 (`kkc::generated`) が辞書で確かめる。

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use super::{Cache, DM, Model, NL, Node, R, Work};

/// プロンプトの区切り (zenz v3): 左文脈、読み、出力の始まり。
const CONTEXT: char = '\u{EE02}';
const READING: char = '\u{EE00}';
const OUTPUT: char = '\u{EE01}';
const EOS: u32 = 3;
/// 語彙にないバイト (改行など)。
const UNKNOWN: u32 = 0;
const FF: usize = 2048;
const CONTEXT_CHARS: usize = 40;
const MAX_READING: usize = 80;
const BEAMS: usize = 4;
/// 返す文の数。辞書で読みを確かめられない文が混じるので、1 件より多く返す。
const OUTPUTS: usize = 3;
const MAX_OUTPUT: usize = 64;
/// 1 回の Space で使ってよい時間 (モデルの読み込みを含む)。過ぎたら、その回は足さずに一覧を出す。
const BUDGET: Duration = Duration::from_millis(40);
/// 期限を見る間隔 (トークン)。プロンプトは長いのでまとめて流さない。
const PROMPT_CHUNK: usize = 16;

/// GPT-2 のバイト単位の BPE。
struct Bpe {
    ids: HashMap<Vec<u8>, u32>,
    bytes: Vec<Vec<u8>>,
    ranks: HashMap<(u32, u32), (u32, u32)>,
}

/// GPT-2 の語彙ファイルが 1 バイトを 1 文字で書くときの対応 (印字できるバイトはそのまま、残りは U+0100 から順)。
fn byte_of() -> HashMap<char, u8> {
    let plain = |b: u8| matches!(b, b'!'..=b'~' | 0xA1..=0xAC | 0xAE..=0xFF);
    let mut next = 0x100;
    (0..=255u8)
        .map(|b| {
            let c = if plain(b) {
                char::from(b)
            } else {
                next += 1;
                char::from_u32(next - 1).unwrap_or('\0')
            };
            (c, b)
        })
        .collect()
}

#[derive(PartialEq, Clone, Copy)]
enum Class {
    Letter,
    Number,
    Space,
    Other,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphabetic() {
        Class::Letter
    } else if c.is_numeric() {
        Class::Number
    } else {
        Class::Other
    }
}

impl Bpe {
    fn open(dir: &Path) -> R<Self> {
        let vocab = std::fs::read(dir.join("vocab.json")).map_err(|_| "cannot read vocabulary")?;
        let merges = std::fs::read_to_string(dir.join("merges.txt")).map_err(|_| "cannot read merges")?;
        Self::parse(&vocab, &merges)
    }

    fn parse(vocab: &[u8], merges: &str) -> R<Self> {
        let vocab: HashMap<String, u32> = serde_json::from_slice(vocab).map_err(|_| "cannot parse vocabulary")?;
        let table = byte_of();
        let raw = |t: &str| t.chars().map(|c| table.get(&c).copied()).collect::<Option<Vec<u8>>>();
        let mut bytes = vec![Vec::new(); vocab.len()];
        let mut ids = HashMap::with_capacity(vocab.len());
        for (t, &id) in &vocab {
            let slot = bytes.get_mut(id as usize).ok_or("vocabulary ids are not dense")?;
            // 特別な語 (</s> など) は文字列としては作らせない。
            if id > EOS {
                *slot = raw(t).ok_or("unexpected character in vocabulary")?;
                ids.insert(slot.clone(), id);
            }
        }
        let mut ranks = HashMap::new();
        for (rank, line) in merges.lines().filter(|l| !l.starts_with("#version") && !l.is_empty()).enumerate() {
            let (a, b) = line.split_once(' ').ok_or("malformed merge")?;
            let (a, b) = (raw(a).ok_or("malformed merge")?, raw(b).ok_or("malformed merge")?);
            let joined = [a.as_slice(), b.as_slice()].concat();
            if let (Some(&a), Some(&b), Some(&to)) = (ids.get(&a), ids.get(&b), ids.get(&joined)) {
                ranks.entry((a, b)).or_insert((rank as u32, to));
            }
        }
        Ok(Self { ids, bytes, ranks })
    }

    fn encode(&self, text: &str) -> Vec<u32> {
        let mut out = Vec::new();
        let chars: Vec<char> = text.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let k = class(chars[i]);
            let mut j = i + 1;
            while j < chars.len() && class(chars[j]) == k {
                j += 1;
            }
            // 空白の続きのあとに語が来るときは、最後の空白 1 つを分ける (GPT-2 の `\s+(?!\S)`)。
            if k == Class::Space && j < chars.len() && j - i > 1 {
                j -= 1;
            }
            let piece: String = chars[i..j].iter().collect();
            let mut ids = piece.bytes().map(|b| self.ids.get([b].as_slice()).copied().unwrap_or(UNKNOWN)).collect::<Vec<u32>>();
            while let Some((_, to, at)) = ids.windows(2).enumerate()
                .filter_map(|(at, w)| self.ranks.get(&(w[0], w[1])).map(|&(rank, to)| (rank, to, at)))
                .min_by_key(|&(rank, _, at)| (rank, at))
            {
                ids[at] = to;
                ids.remove(at + 1);
            }
            out.extend(ids);
            i = j;
        }
        out
    }

    fn decode(&self, ids: &[u32]) -> Option<String> {
        let mut out = Vec::new();
        for &id in ids {
            out.extend_from_slice(self.bytes.get(id as usize).filter(|b| !b.is_empty())?);
        }
        String::from_utf8(out).ok()
    }
}

struct Generator {
    model: Model,
    bpe: Bpe,
}

impl Generator {
    fn open(dir: &Path) -> R<Self> {
        let model = Model::load(&dir.join("model_q8_0.gguf"), FF)?;
        let bpe = Bpe::open(dir)?;
        if model.wte.rows != bpe.bytes.len() {
            return Err("vocabulary does not match the generator");
        }
        Ok(Self { model, bpe })
    }

    fn generate(&self, context: &str, katakana: &str, until: Instant) -> Vec<String> {
        let n = katakana.chars().count();
        let from = context.char_indices().rev().nth(CONTEXT_CHARS - 1).map_or(0, |(i, _)| i);
        let prompt: String = format!("{CONTEXT}{}{READING}{katakana}{OUTPUT}", &context[from..])
            .chars()
            .map(|c| if c == ' ' { '\u{3000}' } else { c })
            .collect();
        let found = self.beam(&self.bpe.encode(&prompt), (n * 3 + 6).min(MAX_OUTPUT), until);
        found.iter().filter_map(|ids| self.bpe.decode(ids)).collect()
    }

    /// 幅 `BEAMS` のビーム探索。EOS まで終わった文を、対数確率の高い順に `OUTPUTS` 件まで。`until` を過ぎたら空。
    fn beam(&self, prompt: &[u32], limit: usize, until: Instant) -> Vec<Vec<u32>> {
        let Some((&root, rest)) = prompt.split_first() else { return Vec::new() };
        if (prompt.len() + limit) * DM > self.model.wpe.len() {
            return Vec::new();
        }
        let mut work = self.model.lock_work();
        let Work { scratch, .. } = &mut *work;
        let mut cache = Cache::new();
        cache.nodes.push(Node { tok: root, ..Node::default() });
        let mut pending = vec![0];
        let last = rest.iter().fold(0, |cur, &t| cache.child(cur, t, &mut pending));
        let split = pending.len().saturating_sub(1) / PROMPT_CHUNK * PROMPT_CHUNK;
        for chunk in pending[..split].chunks(PROMPT_CHUNK) {
            if Instant::now() >= until {
                return Vec::new();
            }
            self.model.forward(&mut cache, chunk, scratch);
        }
        pending.drain(..split);
        let mut beams = vec![(0f32, last, Vec::new())];
        let mut done: Vec<(f32, Vec<u32>)> = Vec::new();
        for _ in 0..limit {
            if Instant::now() >= until {
                return Vec::new();
            }
            self.model.forward(&mut cache, &pending, scratch);
            pending.clear();
            let hidden: Vec<f32> = beams.iter().flat_map(|b| cache.nodes[b.1 as usize].kv[NL * 2 * DM..].iter().copied()).collect();
            let vocab = self.model.wte.rows;
            let mut logits = vec![0f32; beams.len() * vocab];
            self.model.wte.matmul_small(&hidden, beams.len(), &mut logits);
            let mut next: Vec<(f32, usize, u32)> = Vec::new();
            for (i, row) in logits.chunks_exact(vocab).enumerate() {
                let max = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                let norm = max + row.iter().map(|v| (v - max).exp()).sum::<f32>().ln();
                let mut top: Vec<(f32, u32)> = Vec::with_capacity(BEAMS + 1);
                for (t, &v) in row.iter().enumerate() {
                    if top.len() < BEAMS || v > top[BEAMS - 1].0 {
                        top.insert(top.partition_point(|x| x.0 >= v), (v, t as u32));
                        top.truncate(BEAMS);
                    }
                }
                next.extend(top.into_iter().map(|(v, t)| (beams[i].0 + v - norm, i, t)));
            }
            next.sort_by(|a, b| b.0.total_cmp(&a.0));
            next.truncate(BEAMS - done.len());
            let mut grown = Vec::with_capacity(next.len());
            for (lp, i, t) in next {
                let mut out: Vec<u32> = beams[i].2.clone();
                if t == EOS {
                    done.push((lp, out));
                } else {
                    out.push(t);
                    grown.push((lp, cache.child(beams[i].1, t, &mut pending), out));
                }
            }
            if grown.is_empty() {
                break;
            }
            beams = grown;
        }
        done.sort_by(|a, b| b.0.total_cmp(&a.0));
        done.truncate(OUTPUTS);
        done.into_iter().map(|(_, ids)| ids).collect()
    }
}

/// 使い終わってからモデルを手放すまでの時間。続けて Space を押す間は読み直さない。
const IDLE: Duration = Duration::from_secs(20);

struct Slot {
    generator: Option<Generator>,
    /// 最後に使った時刻。手放す係のスレッドが動いている間だけ Some。
    used: Option<Instant>,
    failed: bool,
}

static SLOT: Mutex<Slot> = Mutex::new(Slot { generator: None, used: None, failed: false });

/// 左文脈 `context` の続きとして、カタカナの読みの文を確からしい順に返す。モデルが無い・時間内に作れない・手放している最中なら空。
pub fn generate(context: &str, katakana: &str) -> Vec<String> {
    let until = Instant::now() + BUDGET;
    if !(1..=MAX_READING).contains(&katakana.chars().count()) {
        return Vec::new();
    }
    let Some(dir) = crate::config::get().generator_dir.as_deref().filter(|d| d.is_dir()) else { return Vec::new() };
    let mut slot = match SLOT.try_lock() {
        Ok(slot) => slot,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => return Vec::new(),
    };
    if slot.failed {
        return Vec::new();
    }
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if slot.generator.is_none() {
            slot.generator = Some(Generator::open(dir)?);
        }
        Ok::<_, &'static str>(slot.generator.as_ref().map(|g| g.generate(context, katakana, until)).unwrap_or_default())
    }));
    let Ok(Ok(texts)) = made else {
        slot.failed = true;
        slot.generator = None;
        crate::platform::log("generator: model unavailable; the candidate list has no generated entry");
        return Vec::new();
    };
    let waiting = slot.used.replace(Instant::now()).is_some();
    if !waiting && std::thread::Builder::new().name("generator-idle".to_string()).spawn(release_when_idle).is_err() {
        slot.used = None;
        slot.generator = None;
    }
    texts
}

fn release_when_idle() {
    loop {
        let mut slot = SLOT.lock().unwrap_or_else(PoisonError::into_inner);
        let left = slot.used.map_or(Duration::ZERO, |t| IDLE.saturating_sub(t.elapsed()));
        if left.is_zero() {
            slot.used = None;
            let generator = slot.generator.take();
            // 重みを返す間、Space を待たせない。
            drop(slot);
            drop(generator);
            return;
        }
        drop(slot);
        std::thread::sleep(left);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 バイト 1 語の語彙に、あ (E3 81 82) の結合だけを足したもの。
    fn bpe() -> Bpe {
        let mut vocab = serde_json::Map::new();
        for (i, t) in ["[UNK]", "[PAD]", "<s>", "</s>"].iter().enumerate() {
            vocab.insert((*t).to_string(), i.into());
        }
        let chars: HashMap<u8, char> = byte_of().into_iter().map(|(c, b)| (b, c)).collect();
        for b in 0..=255u8 {
            vocab.insert(chars[&b].to_string(), (4 + usize::from(b)).into());
        }
        let (x, y, z) = (chars[&0xE3], chars[&0x81], chars[&0x82]);
        vocab.insert(format!("{x}{y}"), 260.into());
        vocab.insert(format!("{x}{y}{z}"), 261.into());
        Bpe::parse(&serde_json::to_vec(&vocab).unwrap(), &format!("#version: 0.2\n{x} {y}\n{x}{y} {z}\n")).unwrap()
    }

    #[test]
    fn bytes_are_merged_in_rank_order_and_decoded_back() {
        let b = bpe();
        assert_eq!(b.encode("ああ"), vec![261, 261]);
        assert_eq!(b.decode(&[261, 4 + 0x41]).as_deref(), Some("あA"));
        for text in ["いあ。", "\u{EE02}あ\u{3000}\u{3000}あ1\u{EE00}ア\u{EE01}"] {
            assert_eq!(b.decode(&b.encode(text)).as_deref(), Some(text));
        }
    }

    #[test]
    fn special_tokens_and_broken_bytes_are_not_text() {
        let b = bpe();
        assert_eq!(b.decode(&[EOS]), None);
        assert_eq!(b.decode(&[260]), None);
        assert_eq!(b.encode("</s>").len(), 4);
    }
}
