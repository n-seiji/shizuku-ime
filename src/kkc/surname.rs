use std::{cell::OnceCell, path::PathBuf, rc::Rc};

use super::{body_before_punct, dict, elem, result, Entry, KkcCore};

// 名詞・固有名詞・人名・姓 (佐藤、河野など)。
const SURNAME: u16 = 1290;
const TITLES: [(&str, &str); 4] = [("さん", "さん"), ("さま", "様"), ("せんせい", "先生"), ("くん", "君")];

// 地名の「中野」のほうが姓の「中野」より強い場合も、表記が同じなら姓として扱える。
fn strongest(entries: &[dict::Entry]) -> Option<&dict::Entry> {
    let best = entries.iter().max_by(|a, b| a.value.total_cmp(&b.value))?;
    entries.iter().find(|e| e.lcid == SURNAME && e.word == best.word).or(Some(best))
}

#[derive(Default)]
pub(super) struct Table {
    path: Option<PathBuf>,
    index: OnceCell<(String, Vec<usize>)>,
}

impl Table {
    pub(super) fn new(path: Option<PathBuf>) -> Self {
        Self { path, ..Self::default() }
    }

    // 読み順の TSV をそのまま保持し、各行の開始位置だけを索引にする。
    fn words(&self, reading: &str) -> Option<&str> {
        let path = self.path.as_ref()?;
        let (text, offsets) = self.index.get_or_init(|| {
            let text = std::fs::read_to_string(path).unwrap_or_else(|e| {
                crate::platform::log(&format!("surnames: {}: {e}", path.display()));
                String::new()
            });
            let offsets = text.split_inclusive('\n').scan(0, |pos, line| {
                let start = *pos;
                *pos += line.len();
                Some(start)
            }).collect();
            (text, offsets)
        });
        let i = offsets.binary_search_by(|&p| text[p..].split('\t').next().unwrap().cmp(reading)).ok()?;
        Some(text[offsets[i]..].lines().next()?.split_once('\t')?.1)
    }

    pub(super) fn lookup(&self, core: &KkcCore, reading: &str) -> Vec<(String, bool)> {
        let body = body_before_punct(reading).unwrap_or(reading);
        let punct = &reading[body.len()..];
        let mut names = Vec::new();
        for (kana, suffix) in TITLES.into_iter().chain([("", "")]) {
            let Some(stem) = body.strip_suffix(kana) else { continue };
            let Some(words) = self.words(stem) else { continue };
            let entries = core.headwords(&dict::to_katakana(stem));
            // 日常語と競合する単体の姓は、候補番号を動かさず末尾に足す。
            let preferred = !suffix.is_empty() || strongest(&entries).is_none_or(|e| e.lcid == SURNAME || e.word == e.ruby);
            let mut ranked: Vec<_> = words.split('\t').map(|w| {
                let value = entries.iter().filter(|e| e.word == w).map(|e| e.value).fold(f32::NEG_INFINITY, f32::max);
                (w, value)
            }).collect();
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
            names.extend(ranked.into_iter().map(|(w, _)| (format!("{w}{suffix}{punct}"), preferred)));
        }
        names
    }
}

fn element(e: &dict::Entry) -> Rc<elem::Elem> {
    Rc::new(elem::Elem::new(e.word.clone(), e.ruby.clone(), e.lcid.into(), e.rcid.into(), e.mid.into(), e.value))
}

// 「中の先生」のように姓の末尾が助詞に分割されたときだけ、元の読みで姓を引き直す。
pub(super) fn promote(core: &KkcCore, reading: &str, entries: &mut Vec<Entry>) {
    let body = body_before_punct(reading).unwrap_or(reading);
    let punct = &reading[body.len()..];
    let Some((stem, kana, title)) = TITLES.into_iter().find_map(|(k, t)| body.strip_suffix(k).map(|s| (s, k, t))) else { return };
    let Some(first) = entries.first().filter(|_| stem.ends_with('の')) else { return };
    let surface = first.cand.text.replace('\u{1F}', "");
    let Some(prefix) = surface.strip_suffix(punct).and_then(|s| s.strip_suffix(title)).and_then(|s| s.strip_suffix('の')) else { return };
    if !prefix.chars().any(elem::is_kanji) {
        return;
    }
    let words = core.headwords(&dict::to_katakana(stem));
    let Some(name) = strongest(&words).filter(|e| e.lcid == SURNAME) else { return };
    let text = format!("{}{title}{punct}", name.word);
    if let Some(i) = entries.iter().position(|e| e.cand.text.replace('\u{1F}', "") == text) {
        entries[..=i].rotate_right(1);
        return;
    }
    // 「の先生」が一語の辞書項目の場合もあるので、敬称の連接情報を引き直す。
    let Some(honorific) = core.headwords(&dict::to_katakana(kana)).into_iter().filter(|e| e.word == title).max_by(|a, b| a.value.total_cmp(&b.value)) else { return };
    let Some(marks) = core.punct_elems(punct) else { return };
    let value = name.value + core.dict.cc(name.rcid.into(), honorific.lcid.into()) + honorific.value;
    let mut cand = result::Cand::new(format!("{}{title}", name.word), value, vec![element(name), element(&honorific)], result::Source::Full);
    super::append_punct(core, &mut cand, punct, &marks);
    entries.insert(0, Entry { cand, counter: false, judge_total: None });
}
