use std::rc::Rc;

use super::{elem, implausible, result, TRAILING_PUNCT};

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

/// 全体と復活語を含まない候補のそれぞれ先頭からこの件数は、短い語の差し替えに広い差 (`PRUNE_TOP_JUDGE_GAP`) を使う。先頭の 1 件は常に残す。
const PRUNE_KEEP: usize = 3;
/// 文節の差し替えは、審判の合計が差し替え前の先頭の候補よりこれ以上低いものを出さない (手で付けた 356 の一覧で、差が 30 以上の差し替えは 148 件中、自然なもの G が 6 件、残りは不自然)。
pub(super) const SWAP_JUDGE_GAP: f64 = 30.0;
/// 差し替えた文節に、先頭の候補にない短い語 (`short_words`) があるときの差。短い語の差し替えは同音の 1 字に替えただけの候補が多いので狭い。
pub(super) const SWAP_SHORT_JUDGE_GAP: f64 = 22.0;
/// 上位 (`PRUNE_KEEP` の内側) の、短い語を差し替えた候補を落とす差。上位は 12 では 3 割の自然な表記違いを失うので広くとる。
const PRUNE_TOP_JUDGE_GAP: f64 = 22.0;
/// 助詞の位置に 1 音の語を書いた候補 (`implausible::writes_function_as_content`) を落とすのは、審判の合計が先頭よりこれ以上低いときだけ。
pub(super) const SLOT_JUDGE_GAP: f64 = 12.0;
/// 漢字 1 字の語 2 つに割った候補 (`implausible::splits_word_into_kanji`) も同じ。
pub(super) const PAIR_JUDGE_GAP: f64 = 20.0;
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

/// 読みが 2 音以下で、表記が漢字・数字・英字・カタカナを含む語、または 2 拍以下 (拗音は前の字と合わせて 1 拍) で読む漢字 1 字の語 (ひらがなだけの語と記号は含まない。し・ます・を・にします のような機能語や 、 は短い語ではない)。
/// 拍で数える 1 字の語は音読み (強 供 教) を含み、3 拍の訓読み (兎 うさぎ、迎 むかえ、頭 あたま) を含まない。
fn is_short_word(e: &elem::Elem) -> bool {
    let kana_only = e.word.chars().all(elem::is_hiragana);
    let morae = e.ruby.chars().filter(|c| !matches!(c, 'ャ' | 'ュ' | 'ョ')).count();
    (e.ruby_len <= SHORT_RUBY && e.word.chars().any(char::is_alphanumeric) && !kana_only) || (e.word_len == 1 && morae <= SHORT_RUBY && e.word.chars().all(elem::is_kanji))
}

/// 続きを打つ途中の活用形か (明日は空い|て、もう着い|た)。送り仮名があり、言い切りの形 (う段で終わる 増す 書く) ではない。
fn is_unfinished_inflection(e: &elem::Elem) -> bool {
    e.word.starts_with(elem::is_kanji) && e.word.ends_with(|c| elem::is_hiragana(c) && !"うくぐすつぬぶむる".contains(c))
}

/// 短い語の (読みの先頭からの音数, 表記)。末尾の語が活用の途中なら、続きしだいで正しいので数えない。同じ位置に同じ語があるかで、最良の候補と見比べる。
pub(super) fn short_words(words: &[Rc<elem::Elem>]) -> Vec<(usize, &str)> {
    let mut at = 0;
    let mut found = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let unfinished = i + 1 == words.len() && is_unfinished_inflection(w);
        if is_short_word(w) && !unfinished {
            found.push((at, w.word.as_str()));
        }
        at += w.ruby_len;
    }
    found
}

/// `text` が、算用数字を含む `best` の数だけを漢数字に変えたものか (15時から と 十五時から)。読みが同じなので、数字以外が同じなら同じ数。
fn is_kanji_numeral_form(text: &str, best: &str) -> bool {
    let unit = |s: &str| -> String { s.chars().filter(|&c| c != '\u{1F}' && !c.is_ascii_digit() && !implausible::is_numeral(c)).collect() };
    best.contains(|c: char| c.is_ascii_digit()) && !text.contains(|c: char| c.is_ascii_digit()) && text.contains(implausible::is_numeral) && unit(text) == unit(best)
}

/// 明らかに違う候補を表示から外す。外すのは句読点を除いて 2 語以上でできた合成候補だけで、次は残す。
/// 先頭の `PRUNE_KEEP` 件、最良の候補の算用数字を漢数字に変えただけの候補 (`is_kanji_numeral_form`)、1 語で読み全体を覆う候補 (同音語の一覧は読みが 1 語のときの正解そのもの。`kaku.` の 各。 も同じ)、`Additional`、読みそのままのひらがな・カタカナ (出どころが全文でも `Additional` でも。`append_tail` は同じ表示の複製を捨てるので、ひらがなが全文候補として残っていることがある)。
/// 先頭の候補と形を比べて落とすもの (結合文字の濁点、助詞の位置に書いた 1 音の内容語、漢字 1 字の語を並べて割った語) は `implausible`。`PRUNE_KEEP` の内側は、短い語を差し替えて審判の合計が `PRUNE_TOP_JUDGE_GAP` 離れたものだけ落とす。
/// 審判の合計が使える候補は最良の全文候補と比べる。差の上限は、最良の候補にない短い語 (同じ位置に同じ語がない。`ほんをこうせいします` の 本 は最良にもあるので数えない) を含めば `PRUNE_JUDGE_GAP`、含まなければ `PRUNE_JUDGE_GAP_LONG`。
/// 審判が動いたのに合計を持たない合成候補 (tail の語句候補、先頭の FirstClause) は、そういう短い語を含まず engine の value が `PRUNE_VALUE_GAP` 以内のものだけ残す。
/// 審判が動かなかったとき (読み込み中・失敗) は、すべて engine の value を `PRUNE_VALUE_GAP` で比べる。
pub(super) fn prune_implausible(entries: Vec<Entry>, hiragana: &str, katakana: &str, after_english_head: bool) -> Vec<Entry> {
    let full = || entries.iter().filter(|e| e.cand.source == result::Source::Full);
    let best_total = full().filter_map(|e| e.judge_total).fold(f64::NEG_INFINITY, f64::max);
    let judged = best_total.is_finite();
    let best_value = full().map(|e| f64::from(e.cand.value)).fold(f64::NEG_INFINITY, f64::max);
    let best = full().filter(|e| e.judge_total.is_some()).max_by(|a, b| a.judge_total.partial_cmp(&b.judge_total).unwrap_or(std::cmp::Ordering::Equal)).or_else(|| full().next());
    let best_short = best.map(|e| short_words(words_before_punct(&e.cand.data))).unwrap_or_default();
    let first = entries.first().filter(|e| e.cand.source == result::Source::Full).map(|e| e.cand.data.as_slice());
    let mut ordinary = 0;
    let keep: Vec<bool> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let revived = e.cand.is_revived();
            let protected = i < PRUNE_KEEP || (!revived && ordinary < PRUNE_KEEP);
            ordinary += usize::from(!revived);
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
            if words.len() <= 1 || plain || best.is_some_and(|b| is_kanji_numeral_form(&e.cand.text, &b.cand.text)) {
                return true;
            }
            let swapped = short_words(words).iter().any(|w| !best_short.contains(w));
            if protected {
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
    fn 活用の途中で終わる末尾の語は短い語と数えない() {
        let found = |words: &[(&str, &str)]| {
            let data: Vec<_> = words.iter().map(|w| word(w.0, w.1)).collect();
            short_words(&data).into_iter().map(|(at, w)| (at, w.to_string())).collect::<Vec<_>>()
        };
        assert!(found(&[("明日", "アシタ"), ("は", "ハ"), ("空い", "アイ")]).is_empty());
        assert!(found(&[("で", "デ"), ("買え", "カエ")]).is_empty());
        assert_eq!(found(&[("確認", "カクニン"), ("し", "シ"), ("増す", "マス")]), [(5, "増す".to_string())], "言い切りの形");
        assert_eq!(found(&[("着い", "ツイ"), ("は", "ハ")]), [(0, "着い".to_string())], "後ろに語が続く");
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
    fn 算用数字を漢数字に変えただけの候補は遠くても残す() {
        use result::Source::Full;
        let list = |best: &[(&str, &str)], others: &[&[(&str, &str)]]| {
            let mut list = vec![entry(best, -10.0, Full, Some(-30.0))];
            list.extend(others.iter().map(|words| entry(words, -20.0, Full, Some(-70.0))));
            texts(&prune_implausible(list, "よみ", "ヨミ", false)).join(" ")
        };
        let from = ("から", "カラ");
        assert_eq!(list(&[("15時", "ジュウゴジ"), from], &[&[("十", "ジュウ"), ("五", "ゴ"), ("時から", "ジカラ")], &[("十五", "ジュウゴ"), ("次", "ジ"), from], &[("十", "ジュウ"), ("5時", "ゴジ"), from]]), "15時から 十五時から", "助数詞が違うものと、書き方が混ざったものは落とす");
        assert_eq!(list(&[("ご", "ゴ"), ("連絡", "レンラク")], &[&[("五", "ゴ"), ("連絡", "レンラク")]]), "ご連絡", "先頭が数でなければ差し替え");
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
