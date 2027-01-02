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
    Judged { likelihood: Vec::new(), totals: vec![0.0; order.len()], order }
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
    Some(Judged { likelihood: Vec::new(), order: (0..texts.len()).collect(), totals })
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
fn 審判が動くときだけ_枠に入らなかった全文候補も採点して並べる() {
    let reading = "うちまちがい";
    let convert = |judge_reserve: usize, judge: Judge| {
        let mut core = KkcCore::open_with_config(&crate::config::Config::inert()).unwrap();
        assert_eq!(core.judge_reserve, JUDGE_RESERVE, "IME の入口は予備を使う");
        core.judge_reserve = judge_reserve;
        RustEngine::with_core(Rc::new(core)).with_judge(judge).convert_entries(reading, None)
    };
    let texts = |entries: &[Entry]| -> Vec<String> { entries.iter().map(|e| e.cand.text.replace('\u{1F}', "")).collect() };
    let before = texts(&convert(0, no_judge));
    assert_eq!(texts(&convert(JUDGE_RESERVE, no_judge)), before, "審判がなければ予備は出さない");

    let shown = convert(JUDGE_RESERVE, reverse_judge);
    let after = texts(&shown);
    assert_eq!(after.len(), before.len() + JUDGE_RESERVE);
    assert!(before.iter().all(|t| after.contains(t)), "元の候補は残る");
    assert!(!before.contains(&after[0]), "最下位だった予備も、審判が推せば先頭に来る");
    assert_eq!(after.iter().collect::<HashSet<_>>().len(), after.len(), "重複なし");
    let want = dict::to_katakana(reading);
    assert!(shown.iter().all(|e| e.cand.data.iter().map(|w| w.ruby.as_str()).collect::<String>() == want), "読み全体を覆う");
}

#[test]
fn 短い読みでも審判に予備を渡し_漢字1字ずつに割った候補は渡さない() {
    let entries = |reading: &str| {
        let core = Rc::new(KkcCore::open_with_config(&crate::config::Config::inert()).unwrap());
        RustEngine::with_core(core).with_judge(reverse_judge).convert_entries(reading, None)
    };
    let texts = |entries: &[Entry]| -> Vec<String> { entries.iter().map(|e| e.cand.text.replace('\u{1F}', "")).collect() };
    let shown = texts(&entries("でかえ"));
    assert!(shown.iter().any(|t| t == "で買え"), "{shown:?}");
    let shown = texts(&entries("なつき"));
    assert!(shown.iter().any(|t| t == "ナツキ") && !shown.iter().any(|t| t == "夏記"), "{shown:?}");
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
    Some(Judged { likelihood: Vec::new(), order: (0..texts.len()).collect(), totals })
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

#[test]
fn kana_kanji_spelling_keeps_the_common_form_in_both_directions() {
    if !crate::judge::has_test_model() {
        return;
    }
    let core = Rc::new(KkcCore::open_with_config(&crate::config::Config::inert()).unwrap());
    let mut engine = RustEngine::with_core(core).with_judge(crate::judge::rerank_test_model);
    for (context, reading, expected) in [
        ("机を", "つくる。", "作る。"),
        ("設定が", "できる", "できる"),
        ("確認して", "ください", "ください"),
        ("", "やること", "やること"),
        ("同僚に", "あった", "会った"),
    ] {
        engine.set_context(context, None, false);
        assert_eq!(engine.convert(1, reading)[0], expected);
    }
}

#[test]
fn kana_kanji_spelling_needs_more_evidence_to_add_kanji() {
    let form = |word: &str| {
        let e = elem::Elem::new(word.into(), "カク".into(), 561, 561, 500, 0.0);
        result::Cand::new(word.into(), 0.0, vec![Rc::new(e)], result::Source::Full)
    };
    let order = |a: &str, b: &str, dict: f32| {
        let mut j = Judged { order: vec![0, 1], likelihood: vec![0.0, -1.0], totals: vec![0.0, -0.5] };
        prefer_spelling(&[form(a), form(b)], &[0, 1], &[0.0, dict], &[a.into(), b.into()], "", &mut j);
        assert_eq!(j.totals, [0.0, -0.5]);
        j.order
    };
    assert_eq!(order("かく", "書く", 0.75), [0, 1]);
    assert_eq!(order("書く", "かく", 0.75), [1, 0]);
    assert_eq!(order("かく", "書く", 0.875), [1, 0]);
    assert_eq!(order("書く", "描く", 0.875), [0, 1]);
}

#[test]
fn standalone_spelling_keeps_only_a_close_extension_with_the_same_tail() {
    let mut extra = lattice::ExtraWords::default();
    extra.add_readings("かこう\t加工\t-9.5\n");
    let form = |word: &str, tail: &str| {
        let noun = elem::Elem::new(word.into(), "カコウ".into(), 1285, 1285, 501, -8.0);
        result::Cand::new(format!("{word}{tail}"), 0.0, vec![Rc::new(noun)], result::Source::Full)
    };
    let pick = |prev: &str, tail: &str, gap: f64| {
        let mut j = Judged { order: vec![0, 1], likelihood: vec![0.0, -gap], totals: vec![1.0, 0.0] };
        keep_standalone_spelling(&extra, &[form("河口", "を見"), form("加工", tail)], &[0, 1], &[0.0, 0.0], prev, &mut j);
        assert_eq!(j.totals, [1.0, 0.0]);
        j.order[0]
    };
    assert_eq!(pick("加工を", "を見", 1.0), 1);
    assert_eq!(pick("加工を", "を見", SHORT_LIVE_GAP), 0);
    assert_eq!(pick("加工を", "を観", 1.0), 0);
    assert_eq!(pick("加工", "を見", 1.0), 0);
    assert_eq!(pick("", "を見", 1.0), 0);
}

#[test]
fn kana_kanji_spelling_preserves_only_a_matching_live_prefix() {
    if !crate::judge::has_test_model() {
        return;
    }
    let core = Rc::new(KkcCore::open_with_config(&crate::config::Config::inert()).unwrap());
    let mut engine = RustEngine::with_core(core).with_judge(crate::judge::rerank_test_model);
    engine.set_context("机を", None, false);
    assert_eq!(engine.convert_extending(1, "つくる。", "つくる")[0], "つくる。");
    assert_eq!(engine.convert_extending(2, "つくる。", "作る")[0], "作る。");
    assert_eq!(engine.convert(3, "つくる。")[0], "作る。");
}

#[test]
fn contextual_homophones() {
    if !crate::judge::has_test_model() {
        return;
    }
    let core = Rc::new(KkcCore::open_with_typo(typo::rule::ALL).unwrap());
    let mut engine = RustEngine::with_core(core).with_judge(crate::judge::rerank_test_model);
    for (prefix, context, reading, expected) in [
        ("てがみを", "手紙を", "かく", "書く"),
        ("いらすとを", "イラストを", "かく", "描く"),
        ("まんがを", "漫画を", "かく", "描く"),
        ("あめが", "雨が", "ふる", "降る"),
        ("はたを", "旗を", "ふる", "振る"),
    ] {
        engine.set_context("", None, false);
        let words = engine.convert(1, prefix);
        let tail = engine.committed_tail(1, index_of(&words, context), context).unwrap();
        engine.set_context(context, Some(tail), false);
        let words = engine.convert(2, reading);
        assert_eq!(words[0], expected, "{context}");
    }
}

#[test]
fn context_before_the_cursor_can_supply_a_particle_without_a_committed_tail() {
    if !crate::judge::has_test_model() {
        return;
    }
    let core = Rc::new(KkcCore::open_with_typo(typo::rule::ALL).unwrap());
    let mut engine = RustEngine::with_core(core).with_judge(crate::judge::rerank_test_model);
    for (context, expected) in [("直前にイラストを", "描く"), ("手紙を", "書く")] {
        engine.set_context(context, particle_tail(context), false);
        assert_eq!(engine.convert(1, "かく")[0], expected);
    }
}

#[test]
fn archaic_person_counts_stay_behind_the_verb() {
    let mut engine = ime_engine();
    let shown = engine.convert(1, "みたり");
    let position = |word: &str| shown.iter().position(|s| s == word).unwrap();
    assert!(position("見たり") < position("3人"), "{shown:?}");
}

#[test]
fn surname_candidates_on_the_first_page() {
    use crate::composer::Composer;
    let mut config = crate::config::Config::inert();
    config.surnames_path = Some("resources/surnames.tsv".into());
    let core = Rc::new(KkcCore::open_with_config(&config).unwrap());
    for (keys, reading, wanted) in [
        ("kyan", "きゃん", "喜屋武"),
        ("iyonaga", "いよなが", "彌永"),
        ("iyonagasann", "いよながさん", "彌永さん"),
        ("iyonagasann", "いよながさん", "弥永さん"),
        ("atariyamasama", "あたりやまさま", "當山様"),
        ("iibamasann", "いいばまさん", "飯濱さん"),
        ("kadosann", "かどさん", "角さん"),
        ("kinosama", "きのさま", "木野様"),
        ("kounosennsei", "こうのせんせい", "河野先生"),
        ("saitousann", "さいとうさん", "齋藤さん"),
    ] {
        let mut c = Composer::new(RustEngine::with_core(core.clone()).with_judge(no_judge), crate::deps::ProdLexicon);
        c.push_input(keys, reading, "");
        assert!(c.begin_conversion());
        let list: Vec<_> = c.candidates().iter().map(|x| x.text.as_str()).collect();
        assert!(list.iter().take(9).any(|&s| s == wanted), "{wanted}: {list:?}");
        assert_eq!(list.iter().filter(|&&s| s == wanted).count(), 1);
    }
}

#[test]
fn surname_before_teacher_beats_a_spurious_split() {
    let mut engine = ime_engine();
    for (reading, wanted) in [("こうのせんせい。", "河野先生。"), ("こうのせんせい", "河野先生"), ("なかのせんせい", "中野先生"), ("がっこうのせんせい", "学校の先生"), ("ひろい", "広い")] {
        assert_eq!(engine.convert(1, reading)[0], wanted);
    }
}

#[test]
fn ordinary_words_keep_their_positions_ahead_of_a_rare_surname() {
    use crate::composer::Composer;
    let candidates = |config: &crate::config::Config| {
        let core = Rc::new(KkcCore::open_with_config(config).unwrap());
        let mut c = Composer::new(RustEngine::with_core(core).with_judge(no_judge), crate::deps::ProdLexicon);
        c.push_input("sennseki", "せんせき", "");
        assert!(c.begin_conversion());
        c.candidates().iter().map(|x| x.text.clone()).collect::<Vec<_>>()
    };
    let mut config = crate::config::Config::inert();
    let before = candidates(&config);
    config.surnames_path = Some("resources/surnames.tsv".into());
    let after = candidates(&config);
    assert!(after.iter().any(|s| s == "仙石"));
    assert_eq!(before[..9], after[..9]);
    assert_eq!(before.last(), after.last());
}

#[test]
fn url_does_not_favor_an_english_homophone() {
    let mut e = ime_engine().with_compare(margin_of_four);
    let link = format!("https://example.org/{}", "a".repeat(120));
    for context in [&link[link.len() - crate::context::MAX_CHARS..], "https://example.org", "リンク https://example.org/a?q=b "] {
        e.set_context(context, None, true);
        assert!(!e.prefers_text("made", "まで"), "{context}");
    }
}

#[test]
fn english_comparison_uses_the_phrase_before_the_link() {
    let mut e = ime_engine().with_compare(margin_of_four);
    e.set_context("See https://example.org/a?q=x ", None, false);
    assert!(e.prefers_text("more", "漏れ"));
    assert_eq!(COMPARED.with(|c| c.borrow().last().unwrap().0.clone()), "See ");
    e.set_context("この機能は GitHub ", None, true);
    assert!(!e.prefers_text("more", "漏れ"));
}

#[test]
fn 文脈で助詞と接尾辞を選び分ける() {
    if !crate::judge::has_test_model() { return }
    let core = Rc::new(KkcCore::open_with_typo(typo::rule::ALL).unwrap());
    let mut engine = RustEngine::with_core(core).with_judge(crate::judge::rerank_test_model);
    for (reading, expected) in [
        ("どのげんごか", "どの言語か"),
        ("これはげんごか？", "これは言語か？"),
        ("ないようをぶんしょうか", "内容を文章化"),
        ("げんごかどうか", "言語かどうか"),
        ("どんなげんごか", "どんな言語か"),
        ("どんあげんごか", "どんな言語か"),
        ("どのぶんしょうか", "どの文章か"),
        ("どれがさいてきか", "どれが最適か"),
        ("もんだいか", "問題か"),
        ("かんがえをげんごか", "考えを言語化"),
        ("ぶんしょうか", "文章化"),
        ("さいてきか", "最適化"),
        ("にほんごか", "日本語化"),
    ] {
        engine.set_context("", None, false);
        let list = engine.convert(1, reading);
        assert_eq!(list[0], expected, "{reading}: {list:?}");
        if let Some(head) = reading.strip_suffix('か') {
            let noun = &expected[..expected.len() - 'か'.len_utf8()];
            let heads = engine.convert(2, head);
            let index = heads.iter().position(|t| t == noun).unwrap_or_else(|| panic!("{noun} がない: {heads:?}"));
            let tail = engine.committed_tail(2, index, noun);
            engine.set_context(noun, tail, false);
            let suffix = engine.convert(3, "か");
            assert_eq!(format!("{noun}{}", suffix[0]), expected);
        }
    }
}

#[test]
fn 辞書の値が下限の普通の語も_ime_では全文候補になる() {
    let ime = KkcCore::open_with_config(&crate::config::Config::inert()).unwrap();
    let parity = KkcCore::open().unwrap();
    ime.cache.borrow_mut().revive = true;
    let has = |core: &KkcCore, reading: &str, text: &str| core.convert_all(reading).pool.iter().any(|c| c.text == text);
    for (reading, text) in [("ずけいをえがく", "図形を描く"), ("よがあける", "夜が明ける"), ("はしのはしをあるく", "橋の端を歩く")] {
        assert!(has(&ime, reading, text), "{text}");
        assert!(!has(&parity, reading, text), "azooKey と同じ経路は変えない: {text}");
    }
}

#[test]
fn 予備枠で戻した末尾語ばかりを替えず別の文頭も採る() {
    let word = |w: &str, ruby: &str| Rc::new(elem::Elem::new(w.into(), ruby.into(), 1, 1, 1, -11.0));
    let revived = |w: &str| Rc::new(elem::Elem::new(w.into(), "ハシ".into(), 1, 1, 1, -18.2).revived().unwrap());
    let full = |text: &str, value, data| result::Cand::new(text.into(), value, data, result::Source::Full);
    let shown = [full("橋の箸", -19.0, vec![word("橋", "ハシ"), word("の", "ノ"), word("箸", "ハシ")])];
    let pool = [
        full("橋の端", -20.0, vec![word("橋", "ハシ"), word("の", "ノ"), revived("端")]),
        full("箸の端", -21.0, vec![word("箸", "ハシ"), word("の", "ノ"), revived("端")]),
        full("端の橋", -22.0, vec![revived("端"), word("の", "ノ"), word("橋", "ハシ")]),
    ];
    let partial = [full("橋の葉", -19.0, vec![word("橋", "ハシ"), word("の", "ノ"), word("葉", "ハ")])];
    assert_eq!(judge_reserve(&pool, &partial, 1)[0].text, "橋の端");
    let reserve = judge_reserve(&pool, &shown, 2);
    assert_eq!(reserve.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["箸の端", "端の橋"]);
    assert_eq!(judge_reserve(&pool, &shown, 3)[2].text, "橋の端");
}

#[test]
fn 復活語が上位に入っても通常候補の間引きは厳しくならない() {
    if !crate::judge::has_test_model() {
        eprintln!("skip: no judge model in resources/judge");
        return;
    }
    let core = Rc::new(KkcCore::open_with_config(&crate::config::Config::inert()).unwrap());
    let mut engine = RustEngine::with_core(core).with_judge(crate::judge::rerank_test_model);
    let shown = engine.convert(1, "そのせいぎで");
    assert!(shown.contains(&"其の正義で".to_string()));
}

#[test]
fn 審判なしなら通常変換だけ_採点途中の失敗なら復活語なしで再変換する() {
    thread_local! {
        static PASSES: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
    }
    fn fail(_: &str, texts: &[&str], _: &[f32]) -> Option<Judged> {
        PASSES.with_borrow_mut(|v| v.push(texts.contains(&"荷物が椴")));
        None
    }
    let core = Rc::new(KkcCore::open_with_config(&crate::config::Config::inert()).unwrap());
    let mut engine = RustEngine::with_core(core);
    engine.judge = fail;
    let plain = engine.convert(1, "にもつがとど");
    assert_eq!(PASSES.take(), [false]);
    let mut engine = engine.with_judge(fail);
    assert_eq!(engine.convert(2, "にもつがとど"), plain);
    assert_eq!(PASSES.take(), [true, false]);
}

#[test]
fn 審判が採点できないときは捨てた語を戻さない() {
    let listed = |judge: Judge| {
        let core = Rc::new(KkcCore::open_with_config(&crate::config::Config::inert()).unwrap());
        RustEngine::with_core(core).with_judge(judge).convert(1, "にもつがとど").contains(&"荷物が椴".to_string())
    };
    let engine_order: Judge = |_, texts, scores| Some(Judged { likelihood: Vec::new(), order: (0..texts.len()).collect(), totals: scores.iter().map(|&s| f64::from(s)).collect() });
    assert!(!listed(no_judge));
    assert!(listed(engine_order));
}

#[test]
fn 同音語を四位から先頭に移しても元の一位とほかの候補の順を保つ() {
    let core = KkcCore::open_with_config(&crate::config::Config::inert()).unwrap();
    let pool = core.convert_all("せきにんをついきゅうする").pool;
    let index = |text: &str| pool.iter().position(|c| c.text == text).unwrap();
    let joined = index("責任を追求する");
    let split = index("責任を追及する");
    let mut slots = vec![joined, split];
    slots.extend((0..pool.len()).filter(|&i| i != joined && i != split).take(3));
    let mut judged = Judged {
        order: vec![0, 3, 2, 1, 4],
        likelihood: vec![-5.0, -1.0, -5.0, -5.0, -5.0],
        totals: vec![0.0; 5],
    };
    prefer_homophone(&core, &pool, &slots, false, &mut judged);
    assert_eq!(judged.order, [1, 0, 3, 2, 4]);
}

#[test]
fn 同音語の意味連接で文脈に合う候補を押し下げない() {
    if !crate::judge::has_test_model() {
        eprintln!("skip: no judge model in resources/judge");
        return;
    }
    let core = Rc::new(KkcCore::open_with_config(&crate::config::Config::inert()).unwrap());
    let mut engine = RustEngine::with_core(core).with_judge(crate::judge::rerank_test_model);
    for (reading, expected) in [
        ("りえきをついきゅうする。", "利益を追求する。"),
        ("せきにんをついきゅうする。", "責任を追及する。"),
        ("かれのこうえんをきいてかんどうした。", "彼の講演を聞いて感動した。"),
        ("ぶたいのこうえんをみた。", "舞台の公演を見た。"),
    ] {
        assert_eq!(engine.convert(1, reading)[0], expected);
    }
}

#[test]
fn 確定した助詞にまたがる見出しも文脈に合わせる() {
    if !crate::judge::has_test_model() {
        eprintln!("skip: no judge model in resources/judge");
        return;
    }
    let core = Rc::new(KkcCore::open_with_config(&crate::config::Config::inert()).unwrap());
    let mut engine = RustEngine::with_core(core).with_judge(crate::judge::rerank_test_model);
    let words = engine.convert(1, "かれの");
    let tail = engine.committed_tail(1, index_of(&words, "彼の"), "彼の").unwrap();
    engine.set_context("彼の", Some(tail), false);
    let shown = engine.convert(2, "こうえんを");
    assert_eq!(shown[0], "講演を");
    assert!(shown.iter().any(|s| s == "公演を"));
}

#[test]
fn 短い読みは文脈と十分な点差がそろったときだけ表示どおりに確定する() {
    if !crate::judge::has_test_model() { return; }
    let core = Rc::new(KkcCore::open_with_config(crate::config::get()).unwrap());
    for (context, keys, want) in [
        ("この", "ewo", "絵を"),
        ("", "ewo", "えを"),
        ("そう", "iu", "いう"),
        ("今日は", "ni", "に"),
    ] {
        let mut engine = RustEngine::with_core(core.clone()).with_judge(crate::judge::rerank_test_model);
        engine.set_context(context, None, false);
        let mut c = ComposerOver::new(engine, crate::deps::FakeLexicon::default());
        c.set_live(true);
        type_keys(&mut c, keys);
        assert_eq!(c.preedit(), want, "{context} + {keys}");
        assert_eq!(c.commit().text, want, "{context} + {keys}");
    }
}

fn assert_short_live(context: &str, keys: &str, want: &str) {
    let core = Rc::new(KkcCore::open_with_config(crate::config::get()).unwrap());
    let mut engine = RustEngine::with_core(core).with_judge(crate::judge::rerank_test_model);
    engine.set_context(context, None, false);
    let mut c = ComposerOver::new(engine, crate::deps::FakeLexicon::default());
    c.set_live(true);
    for key in keys.chars() {
        if key.is_ascii_alphabetic() {
            c.type_romaji(&key.to_string());
        } else {
            c.type_text(&key.to_string());
        }
    }
    assert!(c.preedit() == want);
    assert!(c.commit().text == want);
}

#[test]
fn short_live_punctuation() {
    if !crate::judge::has_test_model() { return; }
    assert_short_live("彼が", "iru.", "いる。");
    assert_short_live("もう", "neru.", "寝る。");
}

#[test]
fn short_live_sentence_start() {
    if !crate::judge::has_test_model() { return; }
    assert_short_live("", "hasi", "はし");
    assert_short_live("", "umi", "海");
    assert_short_live("", "migi", "右");
}

#[test]
fn short_live_loanword() {
    if !crate::judge::has_test_model() { return; }
    assert_short_live("", "ma-", "まー");
    assert_short_live("", "tya-", "ちゃー");
    assert_short_live("", "kore-", "これー");
    assert_short_live("", "ko-do", "こーど");
    assert_short_live("", "kaba-", "カバー");
    assert_short_live("", "kaba-.", "カバー。");
    assert_short_live("", "ko-do.", "コード。");
}

#[test]
fn space_only_spelling_keeps_the_rest_of_the_sentence_and_the_word_data() {
    if !crate::judge::has_test_model() {
        eprintln!("skip: no judge model in resources/judge");
        return;
    }
    let core = Rc::new(KkcCore::open_with_config(crate::config::get()).unwrap());
    let mut engine = RustEngine::with_core(core).with_judge(crate::judge::rerank_test_model);
    let shown = engine.convert(1, "しょるいをみた");
    let want = "しょるいを見た";
    assert_eq!(shown[0], "書類を見た");
    assert!(!shown.iter().any(|s| s == want));
    let more = engine.swapped_candidates(1, &shown);
    let (index, text) = more.last().unwrap();
    assert_eq!(text, want);
    assert_eq!(engine.swapped_candidates(1, &shown), more);
    let words = engine.words(1, *index).unwrap();
    assert_eq!(words.iter().map(|(_, r)| r.as_str()).collect::<String>(), "ショルイヲミタ");
    assert!(engine.committed_tail(1, *index, text).is_some());

    let mut shown = engine.convert(2, "しょるいをみた");
    shown.push(want.to_owned());
    assert!(engine.swapped_candidates(2, &shown).iter().all(|(_, s)| s != want));
}

#[test]
fn space_only_spelling_excludes_number_and_symbol_readings() {
    let cand = |word: &str, ruby: &str| {
        let e = elem::Elem::new(word.to_owned(), ruby.to_owned(), 0, 0, 0, -8.0);
        result::Cand::new(word.to_owned(), -8.0, vec![Rc::new(e)], result::Source::Full)
    };
    assert!(swap::can_supplement(&cand("自分", "ジブン")));
    for (word, ruby) in [("十分", "ジュップン"), ("倉庫", "ソウコ1"), ("店", "shop"), ("例", "レイ@"), ("A社", "エーシャ")] {
        assert!(!swap::can_supplement(&cand(word, ruby)));
    }
}

#[test]
fn a_standalone_noun_is_not_assumed_after_a_pinned_head() {
    if !crate::judge::has_test_model() {
        return;
    }
    let words = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/extra_words.tsv");
    let core = Rc::new(KkcCore::open_with_config(&crate::config::Config { extra_words_path: Some(words), ..crate::config::Config::inert() }).unwrap());
    let mut e = RustEngine::with_core(core).with_judge(crate::judge::rerank_test_model);
    assert_eq!(e.convert(1, "いかを")[0], "以下を");
    assert_eq!(e.convert_after_head(2, "いかを")[0], "イカを");
    assert_eq!(e.convert(3, "いかを")[0], "以下を");
}
