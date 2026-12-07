use std::rc::Rc;

use super::{elem, result, TRAILING_PUNCT};

/// 表示順の engine 候補 1 件。`judge_total` は審判にかけた全文候補の合計 (engine のスコア + 審判の対数尤度。打ち間違いを補正した語は `JUDGE_EXTRA` 分だけ低い)。
#[derive(Debug, Clone)]
pub(super) struct Entry {
    pub(super) cand: result::Cand,
    pub(super) judge_total: Option<f64>,
    /// 数字経路の、数字 + 助数詞 1 語だけの候補か (`counter_texts`)。
    pub(super) counter: bool,
}

/// 候補が読みそのまま (ひらがな、カタカナ) か。
pub(super) fn is_reading_text(text: &str, hiragana: &str, katakana: &str) -> bool {
    let text = text.replace('\u{1F}', "");
    text == hiragana || text == katakana
}

/// 表示順の先頭からこの件数は落とさない (審判が最上位に置いたものと、その次点)
const PRUNE_KEEP: usize = 3;
/// 審判の合計が最良の全文候補よりこれ以上低い、短い漢字語を含む合成候補は落とす (対数尤度の差 12 は、確からしさが 16 万分の 1)
const PRUNE_JUDGE_GAP: f64 = 12.0;
/// 短い漢字語を含まない合成候補 (内容語がどれも 3 音以上) は、稀な語でも実在することが多い (較正します、鍼灸連絡して) ので、もっと離れるまで残す
const PRUNE_JUDGE_GAP_LONG: f64 = 35.0;
/// 審判が動かなかったとき、または審判にかけていない合成候補は、engine の value が最良の全文候補よりこれ以上低いものを落とす
const PRUNE_VALUE_GAP: f64 = 15.0;
/// 読みがこの音数以下の漢字・数字の語は「短い語」。同音の語を差し替えただけの候補 (賈詡にします、偈っしょ、八畝第) はこれを含む
const SHORT_RUBY: usize = 2;

/// 末尾の `。、？！」』` (`append_punct` が足した語) を除いた語。
pub(super) fn words_before_punct(data: &[Rc<elem::Elem>]) -> &[Rc<elem::Elem>] {
    let n = data.iter().rposition(|e| !e.ruby.chars().all(|c| TRAILING_PUNCT.contains(c))).map_or(0, |p| p + 1);
    &data[..n]
}

/// 読みが 2 音以下で、表記が漢字・数字・英字・カタカナを含む語 (ひらがなだけの語と記号は含まない。し・ます・を・にします のような機能語や 、 は短い語ではない)。
fn is_short_word(e: &elem::Elem) -> bool {
    e.ruby_len <= SHORT_RUBY && e.word.chars().any(char::is_alphanumeric) && !e.word.chars().all(|c| matches!(c, '\u{3041}'..='\u{309F}'))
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
/// 審判の合計が使える候補は最良の全文候補と比べる。差の上限は、最良の候補にない短い語 (同じ位置に同じ語がない。`ほんをこうせいします` の 本 は最良にもあるので数えない) を含めば `PRUNE_JUDGE_GAP`、含まなければ `PRUNE_JUDGE_GAP_LONG`。
/// 審判が動いたのに合計を持たない合成候補 (tail の語句候補、先頭の FirstClause) は、そういう短い語を含まず engine の value が `PRUNE_VALUE_GAP` 以内のものだけ残す。
/// 審判が動かなかったとき (読み込み中・失敗) は、すべて engine の value を `PRUNE_VALUE_GAP` で比べる。
pub(super) fn prune_implausible(entries: Vec<Entry>, hiragana: &str, katakana: &str) -> Vec<Entry> {
    let full = || entries.iter().filter(|e| e.cand.source == result::Source::Full);
    let best_total = full().filter_map(|e| e.judge_total).fold(f64::NEG_INFINITY, f64::max);
    let judged = best_total.is_finite();
    let best_value = full().map(|e| f64::from(e.cand.value)).fold(f64::NEG_INFINITY, f64::max);
    let best = full().filter(|e| e.judge_total.is_some()).max_by(|a, b| a.judge_total.partial_cmp(&b.judge_total).unwrap_or(std::cmp::Ordering::Equal)).or_else(|| full().next());
    let best_short = best.map(|e| short_words(words_before_punct(&e.cand.data))).unwrap_or_default();
    let keep: Vec<bool> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let words = words_before_punct(&e.cand.data);
            if i < PRUNE_KEEP || words.len() <= 1 || e.cand.source == result::Source::Additional || is_reading_text(&e.cand.text, hiragana, katakana) {
                return true;
            }
            let swapped = short_words(words).iter().any(|w| !best_short.contains(w));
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

#[cfg(test)]
mod tests {
    use super::*;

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
        let shown = prune_implausible(list, "よみ", "ヨミ");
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
    }

    #[test]
    fn 最良の候補にもある短い語は差し替えとは見なさない() {
        use result::Source::Full;
        let list = with_head(vec![entry(&[("本", "ホン"), ("を", "ヲ"), ("較正", "コウセイ")], -28.0, Full, Some(-59.0))]);
        let best = |w: &str| entry(&[(w, "ホン"), ("を", "ヲ"), ("構成", "コウセイ")], -10.0, Full, Some(-30.0));
        let mut same = list.clone();
        same[0] = best("本");
        assert_eq!(prune_implausible(same, "よみ", "ヨミ").len(), 4, "本 は最良にもある");
        let mut other = list;
        other[0] = best("品");
        assert_eq!(prune_implausible(other, "よみ", "ヨミ").len(), 3, "本 は最良になく、29 離れている");
    }

    #[test]
    fn 先頭の三件は遠くても落とさない() {
        use result::Source::Full;
        let list = vec![
            entry(&[("審判", "シンパン"), ("の", "ノ")], -10.0, Full, Some(-30.0)),
            entry(&[("遠", "エン"), ("い", "イ")], -40.0, Full, Some(-190.0)),
            entry(&[("遠", "エ"), ("い", "イ")], -41.0, Full, Some(-191.0)),
            entry(&[("遠", "エ"), ("い", "イ")], -42.0, Full, Some(-192.0)),
        ];
        assert_eq!(prune_implausible(list, "よみ", "ヨミ").len(), 3);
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
        assert_eq!(texts(&prune_implausible(list, "かく。", "カク。"))[3..], ["各。", "斯く。", "郭！？"]);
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
        let shown = prune_implausible(list, "よみ", "ヨミ");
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
        assert_eq!(texts(&prune_implausible(list, "よみ", "ヨミ"))[3..], ["近い"]);
    }

    #[test]
    fn 読みそのままのひらがなとカタカナは出どころと遠さによらず残す() {
        use result::Source::{FirstClause, Full};
        let list = with_head(vec![
            entry(&[("よ", "ヨ"), ("み", "ミ")], -60.0, Full, Some(-95.0)),
            entry(&[("ヨ", "ヨ"), ("ミ", "ミ")], -60.0, FirstClause, None),
            entry(&[("読", "ヨ"), ("み", "ミ")], -60.0, Full, Some(-95.0)),
        ]);
        assert_eq!(texts(&prune_implausible(list, "よみ", "ヨミ"))[3..], ["よみ", "ヨミ"]);
    }
}
