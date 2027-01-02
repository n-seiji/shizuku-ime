//! モデルが作った文が、打った読みどおりかを辞書で確かめる。

use super::dict::{Dictionary, to_katakana};

/// `text` を先頭から、かな・同じ文字の一致か辞書の見出しでたどり、`reading` (カタカナ) とちょうど同時に終わる道があるか。
/// 品詞のつながりは見ない。辞書にない語を含む文は false。
pub(super) fn reads_as(dict: &Dictionary, reading: &str, text: &str) -> bool {
    let sound: Vec<char> = reading.chars().collect();
    let plain: Vec<char> = to_katakana(text).chars().collect();
    let text: Vec<char> = text.chars().collect();
    let width = text.len() + 1;
    let mut reached = vec![false; (sound.len() + 1) * width];
    reached[0] = true;
    for i in 0..sound.len() {
        if !reached[i * width..(i + 1) * width].contains(&true) {
            continue;
        }
        let rest: String = sound[i..].iter().collect();
        let entries = dict.prefix_entries(&rest).unwrap_or_default();
        for j in (0..text.len()).filter(|j| reached[i * width + j]).collect::<Vec<_>>() {
            if plain[j] == sound[i] {
                reached[(i + 1) * width + j + 1] = true;
            }
            for e in entries.iter().filter(|e| !e.is_kana_symbol()) {
                let n = e.word.chars().count();
                if n > 0 && e.word.chars().eq(text[j..].iter().copied().take(n)) {
                    reached[(i + e.ruby.chars().count()) * width + j + n] = true;
                }
            }
        }
    }
    !text.is_empty() && reached[sound.len() * width + text.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sentence_passes_only_when_the_dictionary_reads_it_to_the_same_end() {
        let d = Dictionary::open_default().expect("辞書を開けること");
        let ok = |r, t| reads_as(&d, r, t);
        assert!(ok("キョウハアメデス。", "今日は雨です。"));
        assert!(ok("キョウハアメデス", "きょうはアメです"));
        assert!(!ok("キョウハアメデス", "今日は雨でした"));
        assert!(!ok("キョウハアメデス", "今日は雨"));
        assert!(!ok("キョウハ", "明日は"));
        assert!(!ok("キョウハ", ""));
    }
}
