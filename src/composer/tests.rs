use super::*;
use crate::kkc::elem::Rcid;
use crate::translit::Form;
use crate::deps::{EnglishMemory, FakeLexicon};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Default)]
struct Log {
    converts: Rc<RefCell<Vec<(u64, String)>>>,
    cancels: Rc<RefCell<usize>>,
    /// 表の読みのほかに、辞書の見出しとして答える読み。
    headwords: Rc<RefCell<Vec<String>>>,
    /// `prefers_text` の答え。
    prefers: Rc<RefCell<bool>>,
    /// `rejects_english` の答え。
    rejects: Rc<RefCell<bool>>,
    /// この読みで始まる辞書の見出しがあるものとして答える読み。
    prefixes: Rc<RefCell<Vec<String>>>,
    /// true なら辞書を開けていない engine として答える。
    no_dictionary: Rc<RefCell<bool>>,
    /// `symbols_for` の答え (読み, 記号語)。
    symbols: Rc<RefCell<Vec<(String, Vec<String>)>>>,
    /// `prefers_text` に渡された (text, over)。
    asked: Rc<RefCell<Vec<(String, String)>>>,
    /// `digits_precede` の答え (直前に確定した文字列の末尾が数字)。
    digits_precede: Rc<RefCell<bool>>,
}

struct MockEngine {
    log: Log,
    table: Vec<(String, Vec<String>)>,
}

impl CandidateEngine for MockEngine {
    fn convert(&mut self, revision: u64, hiragana: &str) -> Vec<String> {
        self.log
            .converts
            .borrow_mut()
            .push((revision, hiragana.to_string()));
        for (k, v) in &self.table {
            if k == hiragana {
                return v.clone();
            }
        }
        vec![format!("{}K1", hiragana), format!("{}K2", hiragana)]
    }
    fn cancel(&mut self) {
        *self.log.cancels.borrow_mut() += 1;
    }
    fn symbols_for(&self, hiragana: &str) -> Vec<String> {
        self.log.symbols.borrow().iter().filter(|(k, _)| k == hiragana).flat_map(|(_, v)| v.clone()).collect()
    }
    /// 表にある読みと `Log::headwords` の読みが辞書の見出し。
    fn has_reading(&self, hiragana: &str) -> bool {
        self.table.iter().any(|(k, _)| k == hiragana) || self.log.headwords.borrow().iter().any(|h| h == hiragana)
    }
    fn rejects_english(&mut self, _raw: &str, _reading: &str) -> bool {
        *self.log.rejects.borrow()
    }
    fn has_reading_prefix(&self, hiragana: &str) -> bool {
        self.log.prefixes.borrow().iter().any(|p| p.starts_with(hiragana))
    }
    fn has_dictionary(&self) -> bool {
        !*self.log.no_dictionary.borrow()
    }
    fn prefers_text(&mut self, text: &str, over: &str) -> bool {
        self.log.asked.borrow_mut().push((text.to_string(), over.to_string()));
        *self.log.prefers.borrow()
    }
    fn digits_precede(&self) -> bool {
        *self.log.digits_precede.borrow()
    }
}

impl Composer<MockEngine, FakeLexicon> {
    fn engine_cancels(&self) -> std::cell::Ref<'_, usize> {
        self.engine.log.cancels.borrow()
    }
}

/// Session が確定するときと同じ engine の扱い (cancel)。
fn commit_text(c: &mut Composer<MockEngine, FakeLexicon>) -> String {
    let Committed { text, .. } = c.commit();
    c.engine_mut().cancel();
    text
}

fn composer() -> (Composer<MockEngine, FakeLexicon>, Log) {
    let log = Log::default();
    let engine = MockEngine {
        log: log.clone(),
        table: vec![(
            "きょう".to_string(),
            vec!["今日".to_string(), "京".to_string(), "教".to_string()],
        )],
    };
    // kyou は raw が第 2 候補に残る英単語として扱う (非英単語の raw は末尾になるため)。
    let lexicon = FakeLexicon::default().with_english_word(|w| w == "kyou");
    (Composer::new(engine, lexicon), log)
}

fn type_kyou(c: &mut Composer<MockEngine, FakeLexicon>) {
    c.push_input("k", "", "");
    c.push_input("yo", "きょ", "");
    c.push_input("u", "う", "");
}

fn texts(c: &Composer<MockEngine, FakeLexicon>) -> Vec<&str> {
    c.candidates().iter().map(|x| x.text.as_str()).collect()
}

#[test]
fn 入力なしでは空() {
    let (c, _) = composer();
    assert!(c.is_empty());
    assert_eq!(c.phase(), Phase::Empty);
    assert_eq!(c.display(), "");
}

#[test]
fn 既定は非liveで生ひらがなを表示() {
    let (mut c, log) = composer();
    type_kyou(&mut c);
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.display(), "きょう");
    assert_eq!(c.raw(), "kyou");
    assert_eq!(log.converts.borrow().len(), 2);
}

#[test]
fn liveなら第1候補を表示() {
    let (mut c, _) = composer();
    c.set_live(true);
    type_kyou(&mut c);
    assert_eq!(c.display(), "今日");
}

#[test]
fn 最初の変換で第1候補を選び_候補ウィンドウはまだ出さない() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    assert!(c.begin_conversion());
    assert_eq!(
        c.phase(),
        Phase::Converting {
            selected: 0,
            window: false
        }
    );
    assert_eq!(c.display(), "今日");
}

#[test]
fn 変換後の送りで候補を順に進めwrapし_ウィンドウを出す() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.begin_conversion();
    assert!(c.advance());
    assert_eq!(
        c.phase(),
        Phase::Converting {
            selected: 1,
            window: true
        }
    );
    assert_eq!(c.display(), "kyou");
    c.advance();
    c.advance();
    assert_eq!(c.display(), "教");
    c.advance();
    assert_eq!(c.display(), "今日");
}

#[test]
fn 戻りは候補を逆順に進め_先頭から末尾へwrapする() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.begin_conversion();
    assert!(c.retreat());
    assert_eq!(c.display(), "教");
    assert_eq!(
        c.phase(),
        Phase::Converting {
            selected: c.candidates().len() - 1,
            window: true
        }
    );
    assert!(c.advance());
    assert_eq!(c.display(), "今日");
    c.advance();
    assert!(c.retreat());
    assert_eq!(c.display(), "今日");
}

#[test]
fn 変換前は戻れない() {
    let (mut c, _) = composer();
    assert!(!c.retreat());
    type_kyou(&mut c);
    assert!(!c.retreat());
}

#[test]
fn 変換前は送れない() {
    let (mut c, _) = composer();
    assert!(!c.begin_conversion());
    assert!(!c.advance());
    type_kyou(&mut c);
    assert!(!c.advance());
}

#[test]
fn raw候補は第1候補の直後に一度だけ入る() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.begin_conversion();
    assert_eq!(texts(&c), vec!["今日", "kyou", "京", "教"]);
    c.revert();
    assert!(c.begin_conversion());
    assert_eq!(texts(&c), vec!["今日", "kyou", "京", "教"]);
}

#[test]
fn raw候補は同じ文字列の候補があれば重複しない() {
    let log = Log::default();
    let engine = MockEngine {
        log,
        table: vec![("ぎっとはぶ".to_string(), vec!["github".to_string()])],
    };
    let mut c = Composer::new(engine, FakeLexicon::default());
    c.push_input("github", "ぎっとはぶ", "");
    c.begin_conversion();
    assert_eq!(texts(&c), vec!["github"]);
    assert_eq!(c.candidates()[0].engine_rank(), Some(EngineRank(0)));
}

#[test]
fn 変換候補が空ならひらがなとカタカナが候補になりrawは先頭にならない() {
    let log = Log::default();
    let engine = MockEngine {
        log,
        table: vec![("ぎ".to_string(), vec![])],
    };
    let mut c = Composer::new(engine, FakeLexicon::default());
    c.push_input("gi", "ぎ", "");
    assert!(c.begin_conversion());
    assert_eq!(c.display(), "ぎ");
    assert_eq!(texts(&c), vec!["ぎ", "ギ", "gi"]);
    assert!(c.candidates().iter().all(|cand| cand.engine_rank().is_none()));
    assert_eq!(commit_text(&mut c), "ぎ");
    assert_eq!(*c.engine_cancels(), 1, "確定で cancel する");
}

#[test]
fn 英単語でないrawは末尾に回り消えない() {
    let engine = MockEngine {
        log: Log::default(),
        table: vec![("かず".to_string(), vec!["数".to_string(), "和".to_string()])],
    };
    let mut c = Composer::new(engine, FakeLexicon::default().with_english_word(|w| w == "kyou"));
    c.push_input("kazu", "かず", "");
    assert!(c.begin_conversion());
    assert_eq!(texts(&c), vec!["数", "和", "kazu"]);
    assert_eq!(c.candidates()[2].source, Source::Raw);
}

#[test]
fn 英単語のrawは第2候補に残る() {
    let engine = MockEngine {
        log: Log::default(),
        table: vec![("かず".to_string(), vec!["数".to_string(), "和".to_string()])],
    };
    let mut c = Composer::new(engine, FakeLexicon::default().with_english_word(|w| w == "kazu"));
    c.push_input("kazu", "かず", "");
    assert!(c.begin_conversion());
    assert_eq!(texts(&c), vec!["数", "kazu", "和"]);
}

#[test]
fn 変換候補が空でもdanglingならrawが先頭のまま() {
    let engine = MockEngine { log: Log::default(), table: vec![] };
    let mut c = Composer::new(engine, FakeLexicon::default());
    c.push_flush(Some("きょうh".into()));
    c.push_input("kyouh", "", "");
    assert_eq!(c.phase(), Phase::Dangling);
    assert!(c.begin_conversion());
    assert_eq!(c.display(), "kyouh");
}

#[test]
fn 打鍵のみで未変換のローマ字もrawに含まれる() {
    let (mut c, _) = composer();
    c.push_input("gi", "ぎ", "");
    c.push_input("b", "", "");
    assert_eq!(c.raw(), "gib");
    c.backspace_romaji();
    assert_eq!(c.raw(), "gi");
}

#[test]
fn 入力すると変換が解除され候補が更新される() {
    let (mut c, log) = composer();
    type_kyou(&mut c);
    c.begin_conversion();
    c.advance();
    c.push_input("ha", "は", "");
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.display(), "きょうは");
    assert_eq!(log.converts.borrow().last().unwrap().1, "きょうは");
}

#[test]
fn 同一テキスト候補はdedupeされ先頭のengine順位が残る() {
    let log = Log::default();
    let engine = MockEngine {
        log: log.clone(),
        table: vec![(
            "きょう".to_string(),
            vec!["今日".to_string(), "京".to_string(), "今日".to_string()],
        )],
    };
    let mut c = Composer::new(engine, FakeLexicon::default());
    type_kyou(&mut c);
    assert_eq!(c.candidates().len(), 2);
    assert_eq!(c.candidates()[0].text, "今日");
    assert_eq!(c.candidates()[0].engine_rank(), Some(EngineRank(0)));
    assert_eq!(c.candidates()[1].text, "京");
    assert_eq!(c.candidates()[1].engine_rank(), Some(EngineRank(1)));
}

#[test]
fn backspaceで候補再計算_空になったら候補もクリア() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    assert!(c.backspace());
    assert_eq!(c.display(), "きょ");
    c.backspace();
    c.backspace();
    assert!(c.is_empty());
    assert_eq!(c.phase(), Phase::Empty);
    assert_eq!(c.display(), "");
    assert!(c.candidates().is_empty());
    assert_eq!(c.raw(), "");
    assert!(!c.backspace());
}

#[test]
fn backspaceで単位ごと消えたかなの打鍵もrawから消える() {
    let (mut c, _) = composer();
    c.push_input("ka", "か", "");
    c.push_input("n", "ん", "");
    c.backspace();
    assert_eq!(c.raw(), "ka");
}

/// 語の情報を持つ engine のつもり。表にある読みはその語列を、無い読みは「変」を付けた 1 語を返す。
#[derive(Default)]
struct WordsEngine {
    last: Option<(u64, Vec<Vec<(String, String)>>)>,
    /// `words` を呼ばれた回数。
    asked: Rc<RefCell<usize>>,
    /// false なら `words` は常に None (語の情報を持たない engine)。
    has_words: bool,
    /// `convert` に渡された読み。
    converted: Rc<RefCell<Vec<String>>>,
    /// `cancel` が呼ばれた回数。
    cancels: Rc<RefCell<usize>>,
    /// `convert_after_head` に渡された読み (`converted` にも入る)。
    after_head: Rc<RefCell<Vec<String>>>,
    /// `convert_after_english_head` に渡された読み (`after_head` にも `converted` にも入る)。
    english_head: Rc<RefCell<Vec<String>>>,
    /// `counter_follows_digits` の答え (数字の後ろに助数詞を読んだものとして答える)。
    digits_with_counter: bool,
    /// `carried_kana` の答え (次の変換が頭に付ける、確定した文節の読みの音数)。
    carried: usize,
}

fn pairs(words: &[(&str, &str)]) -> Vec<(String, String)> {
    words.iter().map(|(surface, ruby)| (surface.to_string(), ruby.to_string())).collect()
}

fn words_table(hiragana: &str) -> Vec<Vec<(String, String)>> {
    match hiragana {
        "せんせい" => vec![pairs(&[("先生", "センセイ")]), pairs(&[("戦", "セン"), ("世以", "セイ")])],
        "せんせいは" => vec![pairs(&[("先生", "センセイ"), ("は", "ハ")])],
        "せん" => vec![pairs(&[("戦", "セン")])],
        "こう" => vec![pairs(&[("後", "コウ")])],
        "くぎをうつ" => vec![pairs(&[("釘", "クギ"), ("を", "ヲ"), ("打つ", "ウツ")])],
        "かいしゃのけん" => vec![pairs(&[("会社", "カイシャ"), ("の件", "ノケン")])],
        // engine の第 1 候補が読みと同じひらがな。
        "ここ" => vec![pairs(&[("ここ", "ココ")])],
        "ぷりんたー" => vec![pairs(&[("プリンター", "プリンター")])],
        // 語列が読みと合わない engine (学習・補正などで組み立てが違う)。
        "ほ" | "ほげ" => vec![pairs(&[("保", "ホホ")])],
        _ => vec![pairs(&[(&format!("変{hiragana}"), &translit::to_katakana(hiragana))])],
    }
}

impl CandidateEngine for WordsEngine {
    fn convert(&mut self, revision: u64, hiragana: &str) -> Vec<String> {
        self.converted.borrow_mut().push(hiragana.to_string());
        if hiragana.is_empty() {
            return Vec::new();
        }
        let table = words_table(hiragana);
        let texts = table.iter().map(|words| words.iter().map(|(surface, _)| surface.as_str()).collect()).collect();
        self.last = Some((revision, table));
        texts
    }
    fn convert_after_head(&mut self, revision: u64, hiragana: &str) -> Vec<String> {
        self.after_head.borrow_mut().push(hiragana.to_string());
        self.convert(revision, hiragana)
    }
    fn convert_after_english_head(&mut self, revision: u64, hiragana: &str) -> Vec<String> {
        self.english_head.borrow_mut().push(hiragana.to_string());
        self.convert_after_head(revision, hiragana)
    }
    fn cancel(&mut self) {
        *self.cancels.borrow_mut() += 1;
    }
    fn words(&self, revision: u64, index: usize) -> Option<Vec<(String, String)>> {
        *self.asked.borrow_mut() += 1;
        let (r, table) = self.last.as_ref()?;
        (self.has_words && *r == revision).then(|| table.get(index).cloned()).flatten()
    }
    fn counter_follows_digits(&self, _revision: u64) -> bool {
        self.digits_with_counter
    }
    fn carried_kana(&self) -> usize {
        self.carried
    }
    fn has_kanji_reading(&self, katakana: &str, kanji: char) -> bool {
        matches!((katakana, kanji), ("シャ", '社') | ("セイ", '生') | ("ケン", '件'))
    }
    /// 候補 `index` の表記が確定の末尾にそのまま現れるときだけ、`Rcid(100 + index)` を返す (候補ごとに ID が違う)。
    fn committed_tail(&self, revision: u64, index: usize, committed: &str) -> Option<Tail> {
        let (r, table) = self.last.as_ref().filter(|_| self.has_words)?;
        let words = table.get(index).filter(|_| *r == revision)?;
        let surface: String = words.iter().map(|(surface, _)| surface.as_str()).collect();
        committed.ends_with(&surface).then_some(Tail::after(Rcid(100 + index)))
    }
}

type WordsComposer = Composer<WordsEngine, FakeLexicon>;

fn words_composer() -> WordsComposer {
    let mut c = Composer::new(WordsEngine { has_words: true, ..WordsEngine::default() }, FakeLexicon::default());
    c.set_live(true);
    c
}

fn type_units(c: &mut WordsComposer, units: &[(&str, &str)]) {
    for (raw, kana) in units {
        c.push_input(raw, kana, "");
    }
}

fn type_sensei(c: &mut WordsComposer) {
    type_units(c, &[("se", "せ"), ("n", "ん"), ("se", "せ"), ("i", "い")]);
}

fn type_kaisha(c: &mut WordsComposer) {
    type_units(c, &[("ka", "か"), ("i", "い"), ("sha", "しゃ")]);
}

fn type_kou(c: &mut WordsComposer) {
    type_units(c, &[("ko", "こ"), ("u", "う")]);
}

/// 先生は を打って Backspace で 先生 (読みはせんせい) を固定した状態。
fn pinned_sensei() -> WordsComposer {
    let mut c = words_composer();
    type_sensei(&mut c);
    type_units(&mut c, &[("ha", "は")]);
    assert!(c.backspace());
    c
}

fn assert_wysiwyg(c: &WordsComposer) {
    assert_eq!(c.preedit(), c.commit_preview());
}

#[test]
fn 持ち回す文節があるときは_確定せずに続けて打ったのと同じ長さでliveが変換する() {
    let shown = |carried: usize, units: &[(&str, &str)]| {
        let mut c = words_composer();
        c.engine_mut().carried = carried;
        type_units(&mut c, units);
        assert_wysiwyg(&c);
        c.display().into_owned()
    };
    let niti = [("ni", "に"), ("ti", "ち")];
    // 2 かなだけでは変換しないが、頭に付ける文節の読みと合わせて 3 かなを超えれば変換する。
    assert_eq!(shown(0, &niti), "にち");
    assert_eq!(shown(1, &niti), "変にち");
    assert_eq!(shown(2, &[("ni", "に"), ("ti", "ち")]), "変にち");
    assert_eq!(shown(1, &[("ka", "か")]), "か", "足りない");
    // 打った読みが 1 かななら、持ち回す文節がどれだけ長くても変換しない (助詞や 1 文字のかなを意図している。Backspace は 1 字の語の読み全体を消す)。
    assert_eq!(shown(2, &[("ka", "か")]), "か");
    assert_eq!(shown(9, &[("ka", "か")]), "か");
    // 打った読みがかなで始まらなければ変換しない (記号だけ、記号で始まる読み)。
    assert_eq!(shown(5, &[(".", "。")]), "。");
    assert_eq!(shown(5, &[(".", "。"), ("ka", "か")]), "。か");
}

#[test]
fn 数字の直後の2音節はエンジンが数字の後ろに助数詞を読んだときだけliveで変換する() {
    let shown = |digits_with_counter: bool, units: &[(&str, &str)]| {
        let mut c = words_composer();
        c.engine_mut().digits_with_counter = digits_with_counter;
        type_units(&mut c, units);
        assert_wysiwyg(&c);
        c.display().into_owned()
    };
    let niti = [("ni", "に"), ("ti", "ち")];
    // 数字の後ろに助数詞を読んだときは変換する。名詞 (3 + あさ) や、数字が直前にないときは、ほかの 2 かなと同じにひらがなのまま。
    assert_eq!(shown(true, &niti), "変にち");
    assert_eq!(shown(false, &niti), "にち");
    // 1 音節は、数と読んでも変換しない。
    assert_eq!(shown(true, &[("ka", "か")]), "か");
    // 拗音・外来音 (しゅ) は 1 音節で、2 かなと数えない (語の途中で 3種 に変えない)。
    assert_eq!(shown(true, &[("syu", "しゅ")]), "しゅ");
    // 3 かなは今までどおり。
    assert_eq!(shown(false, &[("ni", "に"), ("ti", "ち"), ("ka", "か")]), "変にちか");
}

#[test]
fn live中のbackspaceは見えている最後の文字に当たる読みを消し残りを固定する() {
    let mut c = pinned_sensei();
    assert_eq!(c.hiragana, "せんせい");
    assert_eq!(c.raw(), "sensei");
    assert_eq!(c.display(), "先生");
    assert_eq!(c.preedit(), "先生");
    assert_wysiwyg(&c);
}

#[test]
fn 固定した先のbackspaceでさらに消すと空になる() {
    let mut c = pinned_sensei();
    while !c.is_empty() {
        assert!(c.backspace());
        assert_wysiwyg(&c);
    }
    assert_eq!(c.phase(), Phase::Empty);
    assert!(c.is_empty());
    assert_eq!(c.display(), "");
    assert!(c.pin.is_none());
}

#[test]
fn 釘を打つのbackspaceは打を残して固定する() {
    let mut c = words_composer();
    type_units(&mut c, &[("ku", "く"), ("gi", "ぎ"), ("wo", "を"), ("u", "う"), ("tu", "つ")]);
    assert_eq!(c.display(), "釘を打つ");
    assert!(c.backspace());
    assert_eq!(c.hiragana, "くぎをう");
    assert_eq!(c.display(), "釘を打");
    assert_wysiwyg(&c);
}

#[test]
fn 会社の件をbackspaceで3回消すと会だけが残る() {
    let mut c = words_composer();
    type_units(&mut c, &[("ka", "か"), ("i", "い"), ("sha", "しゃ"), ("no", "の"), ("ke", "け"), ("n", "ん")]);
    assert_eq!(c.display(), "会社の件");
    let mut shown = Vec::new();
    for _ in 0..3 {
        assert!(c.backspace());
        shown.push(c.display().into_owned());
        assert_wysiwyg(&c);
    }
    // 読みが 2 かな (かい) になったら固定せずひらがなに戻る。
    assert_eq!(shown, ["会社の", "会社", "かい"]);
    assert_eq!(c.hiragana, "かい");
}

#[test]
fn 固定したあとにかなを打つと残りの読みだけを変換して後ろに付ける() {
    let mut c = pinned_sensei();
    c.engine.converted.borrow_mut().clear();
    type_kou(&mut c);
    assert_eq!(c.hiragana, "せんせいこう");
    assert_eq!(c.engine.converted.borrow().as_slice(), ["こ", "こう"]);
    assert_eq!(c.display(), "先生後");
    assert_eq!(c.preedit(), "先生後");
    assert_wysiwyg(&c);
}

#[test]
fn 固定中に未確定のローマ字があれば固定と残りの後ろに出る() {
    let mut c = pinned_sensei();
    c.type_romaji("k");
    assert_eq!(c.preedit(), "先生k");
    assert!(c.has_romaji());
}

#[test]
fn 固定した後の残りがあるときのbackspaceは固定を保ち残りを固定に足す() {
    let mut c = pinned_sensei();
    type_kou(&mut c);
    assert!(c.backspace());
    // 後 (こう) は 1 字なので読みごと消え、固定は 先生 のまま。
    assert_eq!(c.hiragana, "せんせい");
    assert_eq!(c.display(), "先生");
    assert_wysiwyg(&c);
}

#[test]
fn 残りの語列が合わないbackspaceは残りを1文字だけ消して固定を保つ() {
    let mut c = pinned_sensei();
    type_units(&mut c, &[("ho", "ほ"), ("ge", "げ")]);
    assert_eq!(c.display(), "先生保");
    assert!(c.backspace());
    assert_eq!(c.hiragana, "せんせいほ");
    assert_eq!(c.display(), "先生保");
    assert_eq!(c.pin.as_ref().map(Pin::surface).as_deref(), Some("先生"));
}

#[test]
fn 固定中の確定は表示のまま学習しない() {
    let mut c = pinned_sensei();
    let committed = c.commit();
    assert_eq!(committed.text, "先生");
    assert!(c.pin.is_none());
    assert!(c.is_empty());
}

#[test]
fn 固定と残りを含む確定は表示のまま学習しない() {
    let mut c = pinned_sensei();
    type_kou(&mut c);
    let preview = c.commit_preview();
    let committed = c.commit();
    assert_eq!(committed.text, "先生後");
    assert_eq!(preview, "先生後");
}

#[test]
fn 固定中のスペースは固定を外して読み全体を変換し直す() {
    let mut c = pinned_sensei();
    assert!(c.begin_conversion());
    assert!(c.pin.is_none());
    assert_eq!(c.hiragana, "せんせい");
    assert_eq!(c.display(), "先生");
    assert_eq!(c.candidates().first().map(|x| x.text.as_str()), Some("先生"));
    assert_eq!(c.engine.converted.borrow().last().map(String::as_str), Some("せんせい"));
}

#[test]
fn 固定中のescapeは読みごと捨てる() {
    let mut c = pinned_sensei();
    c.discard();
    assert!(c.is_empty());
    assert!(c.pin.is_none());
    assert_eq!(c.display(), "");
}

#[test]
fn 固定中に読みへ戻すと固定が外れて読みが残る() {
    let mut c = pinned_sensei();
    c.revert();
    assert!(c.pin.is_none());
    assert_eq!(c.phase(), Phase::Reverted);
    assert_eq!(c.display(), "せんせい");
    assert!(c.begin_conversion());
    assert_eq!(c.candidates().first().map(|x| x.text.as_str()), Some("先生"));
}

#[test]
fn 固定中の字種変換は読み全体を変換し固定を外す() {
    let mut c = pinned_sensei();
    assert!(c.transliterate(Form::Katakana));
    assert!(c.pin.is_none());
    assert_eq!(c.display(), "センセイ");
    assert_eq!(c.commit_preview(), "センセイ");
}

fn pinned_kugi() -> WordsComposer {
    let mut c = words_composer();
    type_units(&mut c, &[("ku", "く"), ("gi", "ぎ"), ("wo", "を"), ("u", "う"), ("tu", "つ")]);
    assert!(c.backspace());
    assert_eq!(c.display(), "釘を打");
    c
}

#[test]
fn 固定中に大文字を打つと固定を保ったまま後ろに付くかな混じりになる() {
    let mut c = pinned_kugi();
    c.engine.converted.borrow_mut().clear();
    c.push_literal("A");
    assert!(c.pin.is_some());
    assert_eq!(c.phase(), Phase::Mixed);
    assert_eq!(c.hiragana, "くぎをうA");
    assert_eq!(c.preedit(), "釘を打A");
    assert!(c.engine.converted.borrow().is_empty(), "固定した読みを変換し直さない");
    assert_wysiwyg(&c);
}

#[test]
fn 固定の後ろに残りがあるときの大文字は_固定と残りの表示の後ろに付く() {
    let mut c = pinned_sensei();
    type_kou(&mut c);
    c.engine.converted.borrow_mut().clear();
    c.push_literal("A");
    assert_eq!(c.preedit(), "先生後A");
    assert!(c.engine.converted.borrow().is_empty());
    c.push_literal("B");
    assert_eq!(c.preedit(), "先生後AB");
    assert!(c.backspace());
    assert_eq!(c.preedit(), "先生後A");
    assert!(c.engine.converted.borrow().is_empty());
    assert_wysiwyg(&c);
}

#[test]
fn 固定中の大文字を含む確定は表示のまま学習しない() {
    let mut c = pinned_kugi();
    c.push_literal("A");
    let committed = c.commit();
    assert_eq!(committed.text, "釘を打A");
}

#[test]
fn 固定中に打った大文字を消しきると固定した表示に戻る() {
    let mut c = pinned_kugi();
    c.push_literal("A");
    c.push_literal("B");
    assert!(c.backspace());
    assert_eq!(c.preedit(), "釘を打A");
    assert!(c.pin.is_some());
    assert_wysiwyg(&c);
    assert!(c.backspace());
    assert_eq!(c.phase(), Phase::Composing);
    assert!(c.pin.is_some());
    assert_eq!(c.preedit(), "釘を打");
    assert_wysiwyg(&c);
}

#[test]
fn 固定中の大文字のあとのスペースは固定を外して読み全体を変換し直す() {
    let mut c = pinned_kugi();
    c.push_literal("A");
    assert!(c.begin_conversion());
    assert!(c.pin.is_none());
    assert_eq!(c.display(), "変くぎをうA");
    assert_eq!(c.candidates().first().map(|x| x.text.as_str()), Some("変くぎをうA"));
}

#[test]
fn 固定中の大文字のあとにliveを切ると固定が外れてスペースモードの候補になる() {
    let mut c = pinned_kugi();
    c.push_literal("A");
    c.set_live(false);
    assert!(c.pin.is_none());
    assert_eq!(c.preedit(), "くぎをうA");
    assert_wysiwyg(&c);
    assert!(c.begin_conversion());
    assert_eq!(c.candidates().iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), ["くぎをうA", "kugiwouA"]);
}

#[test]
fn 固定中にliveを切ると固定が外れて読みが残る() {
    let mut c = pinned_sensei();
    c.set_live(false);
    assert!(c.pin.is_none());
    assert_eq!(c.display(), "せんせい");
    assert_eq!(c.preedit(), "せんせい");
    assert_wysiwyg(&c);
}

#[test]
fn 固定中は候補を出さず選択もできない() {
    let mut c = pinned_sensei();
    assert!(c.candidates().is_empty());
    assert!(!c.select_candidate(0));
    assert!(!c.select_candidate_text("先生"));
    assert!(c.pin.is_some());
    assert_eq!(c.display(), "先生");
    assert_wysiwyg(&c);
}

#[test]
fn 固定中のliveではbackspaceのたびに表示と確定が一致する() {
    let mut c = words_composer();
    type_units(&mut c, &[("ka", "か"), ("i", "い"), ("sha", "しゃ"), ("no", "の"), ("ke", "け"), ("n", "ん")]);
    while !c.is_empty() {
        assert!(c.backspace());
        assert_wysiwyg(&c);
    }
}

#[test]
fn live中のbackspaceが単位の途中で切れても残りの打鍵はrawに反映され英語判定にならない() {
    let mut c = words_composer();
    type_kaisha(&mut c);
    assert!(c.backspace());
    assert_eq!(c.hiragana, "かいし");
    assert_eq!(c.display(), "変かいし");
    assert_eq!(c.raw(), "kaiし");
    assert!(!c.is_typing_english());
    assert_eq!(c.phase(), Phase::Composing);
    assert!(c.begin_conversion());
    let raw: Vec<&str> = c.candidates().iter().filter(|cand| cand.source == Source::Raw).map(|cand| cand.text.as_str()).collect();
    assert_eq!(raw, ["kaiし"]);
}

#[test]
fn engineが語を返さなければ1文字だけ消して固定しない() {
    let mut c = Composer::new(WordsEngine::default(), FakeLexicon::default());
    c.set_live(true);
    type_kaisha(&mut c);
    assert!(c.backspace());
    assert_eq!(*c.engine.asked.borrow(), 1);
    assert_eq!(c.hiragana, "かいし");
    assert!(c.pin.is_none());
}

#[test]
fn 非liveのbackspaceはengineに聞かず1文字だけ消す() {
    let mut c = words_composer();
    c.set_live(false);
    type_kaisha(&mut c);
    assert!(c.backspace());
    assert_eq!(*c.engine.asked.borrow(), 0);
    assert_eq!(c.hiragana, "かいし");
}

#[test]
fn 読みに戻した後のbackspaceはengineに聞かず1文字だけ消す() {
    let mut c = words_composer();
    type_kaisha(&mut c);
    c.revert();
    assert!(c.backspace());
    assert_eq!(*c.engine.asked.borrow(), 0);
    assert_eq!(c.hiragana, "かいし");
}

#[test]
fn liveでも記号1つの読みは1文字だけ消してengineに聞かない() {
    let mut c = words_composer();
    c.push_input("[", "「", "");
    assert!(c.is_symbol());
    assert!(c.backspace());
    assert_eq!(*c.engine.asked.borrow(), 0);
    assert!(c.is_empty());
}

#[test]
fn live中でも読みが2かな以下ならひらがなのまま確定する() {
    let mut c = words_composer();
    type_units(&mut c, &[("se", "せ"), ("n", "ん")]);
    assert_eq!(c.display(), "せん");
    assert_eq!(c.preedit(), "せん");
    assert_wysiwyg(&c);
    let committed = c.commit();
    assert_eq!(committed.text, "せん");
}

#[test]
fn live中の記号と数字は読みの長さに数えない() {
    for tail in ["!", "?", "1"] {
        let mut c = words_composer();
        type_units(&mut c, &[("se", "せ"), ("n", "ん")]);
        c.push_input(tail, tail, "");
        c.push_input(tail, tail, "");
        assert_eq!(c.preedit(), format!("せん{tail}{tail}"));
        assert_wysiwyg(&c);
    }
}

#[test]
fn live中の未確定のローマ字は読みの長さに数えない() {
    let mut c = words_composer();
    type_units(&mut c, &[("se", "せ"), ("n", "ん")]);
    c.type_romaji("k");
    assert_eq!(c.preedit(), "せんk");
}

#[test]
fn live中でも読みが3かなになると変換して表示する() {
    let mut c = words_composer();
    type_units(&mut c, &[("se", "せ"), ("n", "ん"), ("se", "せ")]);
    assert_eq!(c.display(), "変せんせ");
    assert_wysiwyg(&c);
}

#[test]
fn live中の短い読みでもスペースで候補を出せる() {
    let mut c = words_composer();
    type_units(&mut c, &[("se", "せ"), ("n", "ん")]);
    assert!(c.begin_conversion());
    assert_eq!(c.display(), "戦");
    assert_eq!(c.candidates().first().map(|x| x.text.as_str()), Some("戦"));
}

#[test]
fn live中のbackspaceで3かなから2かなに戻ると2かなを直接打った表示と同じになる() {
    let mut c = words_composer();
    type_units(&mut c, &[("se", "せ"), ("n", "ん"), ("se", "せ")]);
    assert!(c.backspace());
    let mut direct = words_composer();
    type_units(&mut direct, &[("se", "せ"), ("n", "ん")]);
    assert_eq!(c.preedit(), "せん");
    assert_eq!(c.preedit(), direct.preedit());
    assert_eq!(c.commit_preview(), direct.commit_preview());
    assert!(c.pin.is_none());
    assert_wysiwyg(&c);
}

#[test]
fn 非liveでは読みの長さに関わらずひらがなのまま() {
    let mut c = words_composer();
    c.set_live(false);
    type_units(&mut c, &[("se", "せ"), ("n", "ん"), ("se", "せ")]);
    assert_eq!(c.display(), "せんせ");
}

#[test]
fn 変換中のbackspaceは未変換に戻る() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.begin_conversion();
    assert!(c.backspace());
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.display(), "きょ");
}

#[test]
fn revertで生ひらがな表示_次の入力で解除() {
    let (mut c, _) = composer();
    c.set_live(true);
    type_kyou(&mut c);
    c.begin_conversion();
    c.advance();
    c.revert();
    assert_eq!(c.phase(), Phase::Reverted);
    assert_eq!(c.display(), "きょう");
    // 「は」は助詞なので、mock の語彙だと kyou + は の英語分割になる。分割にならない「き」を使う。
    c.push_input("ki", "き", "");
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.display(), "きょうきK1");
}

#[test]
fn 空のときrevertしても空のまま() {
    let (mut c, _) = composer();
    c.revert();
    assert_eq!(c.phase(), Phase::Empty);
}

#[test]
fn 候補選択は範囲内のみ成功し_テキスト指定でも選べる() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.begin_conversion();
    assert!(!c.select_candidate(9));
    assert!(c.select_candidate(2));
    assert_eq!(c.display(), "京");
    assert!(c.select_candidate_text("教"));
    assert_eq!(c.display(), "教");
    assert!(!c.select_candidate_text("存在しない"));
}

#[test]
fn 未変換のままcommitすると生ひらがなを返しcancelする() {
    let (mut c, log) = composer();
    type_kyou(&mut c);
    assert_eq!(commit_text(&mut c), "きょう");
    assert_eq!(*log.cancels.borrow(), 1);
    assert!(c.is_empty());
    assert_eq!(c.raw(), "");
}

#[test]
fn 選択中の候補をcommitする() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.begin_conversion();
    assert_eq!(commit_text(&mut c), "今日");

    type_kyou(&mut c);
    c.begin_conversion();
    c.select_candidate(2);
    assert_eq!(commit_text(&mut c), "京");
}

#[test]
fn raw候補をcommitするとcancelする() {
    let (mut c, log) = composer();
    type_kyou(&mut c);
    c.begin_conversion();
    c.advance();
    assert_eq!(commit_text(&mut c), "kyou");
    assert_eq!(*log.cancels.borrow(), 1);
}

#[test]
fn liveで変換前にcommitすると第1候補を返す() {
    let (mut c, _) = composer();
    c.set_live(true);
    type_kyou(&mut c);
    assert_eq!(commit_text(&mut c), "今日");
}

#[test]
fn revert後のcommitは生ひらがなでcancelする() {
    let (mut c, log) = composer();
    c.set_live(true);
    type_kyou(&mut c);
    c.revert();
    assert_eq!(commit_text(&mut c), "きょう");
    assert_eq!(*log.cancels.borrow(), 1);
}

#[test]
fn 英単語は変換せずそのまま表示しcommitする() {
    let (mut c, log) = composer();
    c.push_literal("G");
    c.push_literal("it");
    assert_eq!(c.phase(), Phase::Literal);
    assert_eq!(c.display(), "Git");
    assert!(log.converts.borrow().is_empty());
    // かなに読めない綴りは、候補を開いても打った綴りだけ。
    assert!(c.begin_conversion());
    assert_eq!(texts(&c), ["Git"]);
    assert!(log.converts.borrow().is_empty());
    assert_eq!(commit_text(&mut c), "Git");
    assert_eq!(*log.cancels.borrow(), 1);
    assert_eq!(c.phase(), Phase::Empty);
}

#[test]
fn 英単語のbackspaceは1文字ずつ消え空で終わる() {
    let (mut c, _) = composer();
    c.push_literal("Hi");
    assert!(c.backspace());
    assert_eq!(c.display(), "H");
    assert_eq!(c.phase(), Phase::Literal);
    assert_eq!(c.raw(), "H");
    assert!(c.backspace());
    assert_eq!(c.phase(), Phase::Empty);
}

use crate::keymap::{action_for, Action, Key};
use crate::romaji_converter::RomajiConverter;

fn type_word(c: &mut Composer<MockEngine, FakeLexicon>, conv: &mut RomajiConverter, word: &str) {
    for ch in word.chars() {
        let kana: String = conv.process_input(ch).unwrap_or_default();
        c.push_input(&ch.to_string(), &kana, conv.buffer());
    }
}

fn typed_and_flushed(word: &str) -> Composer<MockEngine, FakeLexicon> {
    let (mut c, _) = composer();
    let mut conv = RomajiConverter::new();
    type_word(&mut c, &mut conv, word);
    c.push_flush(conv.flush());
    c
}

#[test]
fn 変換しきれない子音が残る語はenterでrawのまま確定する() {
    let mut c = typed_and_flushed("enter");
    assert_eq!(c.phase(), Phase::Dangling);
    assert_eq!(commit_text(&mut c), "enter");
}

#[test]
fn 変換しきれない子音が残る語はspaceでrawが第1候補になりかな候補が続く() {
    let mut c = typed_and_flushed("github");
    assert!(c.begin_conversion());
    assert_eq!(c.phase(), Phase::Converting { selected: 0, window: false });
    assert_eq!(c.display(), "github");
    assert_eq!(texts(&c)[0], "github");
    assert!(texts(&c).len() >= 2);
    assert_eq!(commit_text(&mut c), "github");
    assert_eq!(*c.engine_cancels(), 1);
}

#[test]
fn 末尾のnはかなのまま確定する() {
    let mut c = typed_and_flushed("kan");
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(commit_text(&mut c), "かん");
}

#[test]
fn 全部かなになる語はrawが2番目の候補のまま() {
    let mut c = typed_and_flushed("kyou");
    assert_eq!(c.phase(), Phase::Composing);
    assert!(c.begin_conversion());
    assert_eq!(texts(&c)[1], "kyou");
    assert_eq!(c.display(), "今日");
}

#[test]
fn ローマ字として解釈できない文字を含む語もrawが第1候補() {
    let mut c = typed_and_flushed("world");
    assert_eq!(c.phase(), Phase::Dangling);
    assert!(c.begin_conversion());
    assert_eq!(c.display(), "world");
}

#[test]
fn 変換しきれない語に続く句読点はrawを確定してからasciiで入る() {
    let mut c = typed_and_flushed("enter");
    assert_eq!(
        action_for(c.phase(), Key::Punct),
        Action::CommitThenInsert
    );
    assert_eq!(format!("{}{}", commit_text(&mut c), "."), "enter.");
}

#[test]
fn 子音が残る語のbackspace後も残りがあれば英単語のまま() {
    let (mut c, _) = composer();
    let mut conv = RomajiConverter::new();
    type_word(&mut c, &mut conv, "entery");
    conv.handle_backspace();
    c.backspace_romaji();
    c.push_flush(conv.flush());
    assert_eq!(c.phase(), Phase::Dangling);
    assert_eq!(commit_text(&mut c), "enter");
}

fn type_symbol(c: &mut Composer<MockEngine, FakeLexicon>, ascii: &str) {
    let form = crate::symbols::default_form(ascii).unwrap_or(ascii);
    c.push_input(ascii, form, "");
}

#[test]
fn 記号1つの組成は既定の和文表記を表示し_enterでそのまま確定する() {
    let (mut c, log) = composer();
    type_symbol(&mut c, "[");
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.display(), "「");
    assert!(log.converts.borrow().is_empty());
    assert_eq!(commit_text(&mut c), "「");
}

#[test]
fn 記号だけの変換は異体の表から候補を出し_rawは足さず_学習もしない() {
    let (mut c, _) = composer();
    type_symbol(&mut c, "[");
    assert!(c.is_symbol());
    assert!(c.begin_conversion());
    assert_eq!(
        texts(&c),
        vec!["「", "『", "【", "〔", "［", "〈", "《", "(", "（", "｢"]
    );
    assert!(c.advance());
    assert_eq!(c.display(), "『");
    assert_eq!(commit_text(&mut c), "『");
    assert_eq!(*c.engine_cancels(), 1);
}

#[test]
fn 記号の候補は戻りと番号選択でも選べる() {
    let (mut c, _) = composer();
    type_symbol(&mut c, ".");
    c.begin_conversion();
    assert!(c.retreat());
    assert_eq!(c.display(), ".");
    assert!(c.select_candidate(1));
    assert_eq!(commit_text(&mut c), "．");
}

#[test]
fn 記号の後にローマ字を続けると辞書変換の組成になる() {
    let (mut c, log) = composer();
    let mut conv = RomajiConverter::new();
    type_symbol(&mut c, "[");
    type_word(&mut c, &mut conv, "kagi");
    type_symbol(&mut c, "]");
    assert_eq!(c.hiragana, "「かぎ」");
    assert!(!c.is_symbol());
    assert_eq!(c.raw(), "[kagi]");
    assert_eq!(log.converts.borrow().last().map(|(_, h)| h.as_str()), Some("「かぎ」"));
    assert!(c.begin_conversion());
    assert_eq!(c.candidates()[0].text, "「かぎ」K1");
    assert_eq!(texts(&c).last().copied(), Some("[kagi]"), "英単語でない raw は末尾");
}

#[test]
fn 記号の直後の1文字だけのローマ字でも組成が続く() {
    let (mut c, _) = composer();
    let mut conv = RomajiConverter::new();
    type_symbol(&mut c, "(");
    type_word(&mut c, &mut conv, "a");
    c.push_flush(conv.flush());
    assert_eq!(c.hiragana, "（あ");
    assert_eq!(commit_text(&mut c), "（あ");
}

#[test]
fn 記号を並べた組成は辞書変換に任せる() {
    let (mut c, _) = composer();
    type_symbol(&mut c, "[");
    type_symbol(&mut c, "]");
    assert!(!c.is_symbol());
    assert_eq!(c.hiragana, "「」");
    assert!(c.begin_conversion());
    assert_eq!(texts(&c)[0], "「」K1");
}

#[test]
fn かなを消して記号だけに戻ると異体の表に戻る() {
    let (mut c, _) = composer();
    type_symbol(&mut c, "[");
    c.push_input("a", "あ", "");
    assert!(!c.is_symbol());
    assert!(c.backspace());
    assert!(c.is_symbol());
    assert!(c.backspace());
    assert_eq!(c.phase(), Phase::Empty);
}

#[test]
fn 記号は英単語入力の英字とは混ざらない() {
    let mut c = typed_and_flushed("world");
    assert_eq!(c.phase(), Phase::Dangling);
    assert!(!c.is_symbol());
    assert_eq!(commit_text(&mut c), "world");
}

#[test]
fn 字種変換は組成全体を指定の字種で表示し_確定しても学習しない() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    assert!(c.transliterate(Form::Katakana));
    assert_eq!(c.phase(), Phase::Transliterated(Form::Katakana));
    assert_eq!(c.display(), "キョウ");
    assert!(c.transliterate(Form::FullAlnum(translit::Case::Lower)));
    assert_eq!(c.display(), "ｋｙｏｕ");
    assert_eq!(commit_text(&mut c), "ｋｙｏｕ");
    assert_eq!(c.phase(), Phase::Empty);
}

#[test]
fn 同じ英数キーを続けると大文字小文字を巡る() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    let half = Form::HalfAlnum(translit::Case::Lower);
    assert!(c.transliterate(half));
    assert_eq!(c.display(), "kyou");
    assert!(c.transliterate(half));
    assert_eq!(c.display(), "KYOU");
    assert!(c.transliterate(half));
    assert_eq!(c.display(), "Kyou");
    assert!(c.transliterate(half));
    assert_eq!(c.display(), "kyou");
}

#[test]
fn 末尾が変換しきれない組成のかな形は子音をそのまま残し_英数形は打鍵から作る() {
    let (mut c, _) = composer();
    c.push_input("e", "え", "");
    c.push_input("n", "", "n");
    c.push_input("n", "ん", "");
    c.push_input("te", "て", "");
    c.push_input("r", "", "r");
    c.push_flush(Some("r".into()));
    assert_eq!(c.phase(), Phase::Dangling);
    c.transliterate(Form::Katakana);
    assert_eq!(c.display(), "エンテr");
    c.transliterate(Form::HalfKatakana);
    assert_eq!(c.display(), "ｴﾝﾃr");
    c.transliterate(Form::HalfAlnum(translit::Case::Lower));
    assert_eq!(c.display(), "ennter");
}

#[test]
fn 字種変換のあとスペースで元のひらがなから通常変換に入る() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.transliterate(Form::Katakana);
    assert!(c.begin_conversion());
    assert!(matches!(c.phase(), Phase::Converting { selected: 0, .. }));
    assert_eq!(c.display(), "今日");
}

#[test]
fn 字種変換のあとescでひらがなへ戻りbackspaceは1文字削る() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.transliterate(Form::Katakana);
    c.revert();
    assert_eq!(c.phase(), Phase::Reverted);
    assert_eq!(c.display(), "きょう");
    c.transliterate(Form::HalfKatakana);
    assert!(c.backspace());
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.display(), "きょ");
}

#[test]
fn discardは組成を何も確定せず捨てて学習もしない() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.begin_conversion();
    c.discard();
    assert_eq!(c.phase(), Phase::Empty);
    assert!(c.is_empty());
    assert_eq!(c.raw(), "");
    assert!(c.candidates().is_empty());
}

#[test]
fn かなの途中の大文字は英単語として加わりmixedになる() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.push_literal("T");
    assert_eq!(c.phase(), Phase::Mixed);
    c.push_literal("okyo");
    assert_eq!(c.display(), "きょうTokyo");
    assert_eq!(c.raw(), "kyouTokyo");
}

#[test]
fn 取り消しても_mixed_のままで再変換は同じ候補列になる() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.push_literal("T");
    assert!(c.begin_conversion());
    assert_eq!(texts(&c), vec!["きょうT", "kyouT"]);
    c.revert();
    assert_eq!(c.phase(), Phase::Mixed);
    assert_eq!(c.display(), "きょうT");
    assert!(c.begin_conversion());
    assert_eq!(texts(&c), vec!["きょうT", "kyouT"]);
}

#[test]
fn 取り消しても_literal_のままで確定は英字になる() {
    let (mut c, _) = composer();
    c.push_literal("Tokyo");
    c.transliterate(Form::Katakana);
    c.revert();
    assert_eq!(c.phase(), Phase::Literal);
    assert_eq!(commit_text(&mut c), "Tokyo");
}

#[test]
fn 取り消しからの再変換は直前の候補列から続く_dangling() {
    let engine = MockEngine { log: Log::default(), table: vec![("きょうh".to_string(), vec![])] };
    let mut c = Composer::new(engine, FakeLexicon::default());
    c.push_flush(Some("きょうh".into()));
    c.push_input("kyouh", "", "");
    assert!(c.begin_conversion());
    assert_eq!(texts(&c), vec!["kyouh"]);
    c.revert();
    assert!(c.begin_conversion());
    assert_eq!(texts(&c), vec!["kyouh", "きょうh", "キョウh"]);
}

#[test]
fn 字種変換から変換へ戻ると_変換中だった候補列から続く() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.begin_conversion();
    c.advance();
    assert!(c.transliterate(Form::Katakana));
    assert_eq!(texts(&c), vec!["今日", "kyou", "京", "教"]);
    assert!(c.begin_conversion());
    assert_eq!(c.phase(), Phase::Converting { selected: 0, window: false });
    assert_eq!(texts(&c), vec!["今日", "kyou", "京", "教"]);
}

#[test]
fn mixedの英単語部分をbackspaceで消しきると通常の組成に戻る() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.push_literal("To");
    assert!(c.backspace());
    assert_eq!(c.display(), "きょうT");
    assert_eq!(c.phase(), Phase::Mixed);
    assert!(c.backspace());
    assert_eq!(c.display(), "きょう");
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(texts(&c), vec!["今日", "京", "教"]);
}

fn live_split_composer() -> (Composer<MockEngine, FakeLexicon>, Log) {
    let log = Log::default();
    let engine = MockEngine { log: log.clone(), table: vec![("を".to_string(), vec!["を".to_string()])] };
    let mut c = Composer::new(engine, FakeLexicon::default().with_english_word(|w| w == "artifact"));
    c.set_live(true);
    (c, log)
}

fn type_keys(c: &mut Composer<MockEngine, FakeLexicon>, keys: &str) {
    for ch in keys.chars() {
        c.type_romaji(&ch.to_string());
    }
}

fn dev_composer(context: &str, app: bool) -> Composer<MockEngine, FakeLexicon> {
    let lexicon = FakeLexicon::default()
        .with_dev_word(|w| matches!(w, "git" | "merge" | "install"))
        .with_english_prefix(|p| ["git", "merge", "install"].iter().any(|w| w.starts_with(p)));
    let table = vec![("を".to_string(), vec!["を".to_string()])];
    let mut c = Composer::new(MockEngine { log: Log::default(), table }, lexicon);
    c.set_live(true);
    c.set_language_context(context, app);
    c
}

#[test]
fn 英語の後は単語の途中も英字で表示し日本語の後はかなを優先する() {
    for (context, app, word) in [("git ", false, "merge"), ("npm ", false, "install"), ("", true, "git")] {
        for end in 1..=word.len() {
            let mut c = dev_composer(context, app);
            let prefix = &word[..end];
            type_keys(&mut c, prefix);
            assert_eq!(c.preedit(), prefix);
            c.flush_romaji_for_commit();
            assert_eq!(c.commit().text, prefix);
        }
    }
    for (context, app) in [("今日は", true), ("", false), ("git ", false)] {
        let mut c = dev_composer(context, app);
        type_keys(&mut c, "me");
        assert_eq!(c.preedit(), if context == "git " { "me" } else { "め" });
        type_keys(&mut c, "wo");
        assert_eq!(c.preedit(), "めを");
    }
}

#[test]
fn 文脈から英字表示した打ちかけを英単語として覚えない() {
    let mut c = dev_composer("git ", false);
    type_keys(&mut c, "mer");
    c.backspace_romaji();
    assert_eq!(c.preedit(), "me");
    c.flush_romaji_for_commit();
    let committed = c.commit();
    assert_eq!(committed.text, "me");
    assert!(committed.english.is_empty());
}

#[test]
fn 開発用語に助詞を続ける途中で英字をかなに戻さない() {
    let mut c = dev_composer("", false);
    type_keys(&mut c, "gitw");
    assert_eq!(c.preedit(), "gitw");
    c.type_romaji("o");
    assert_eq!(c.preedit(), "gitを");
}

#[test]
fn live中の英語分割はかな部分を変換して英単語に続けて表示する() {
    let (mut c, _) = live_split_composer();
    type_keys(&mut c, "artifactwo");
    assert_eq!(c.preedit(), "artifactを");
    type_keys(&mut c, "ko");
    assert_eq!(c.preedit(), "artifactをこK1");
    assert_eq!(c.preedit(), c.commit_preview());
}

#[test]
fn live中の英語分割は未確定のローマ字だけが動く打鍵では変換し直さない() {
    let (mut c, log) = live_split_composer();
    type_keys(&mut c, "artifactwok");
    let converts = log.converts.borrow().len();
    assert_eq!(c.preedit(), "artifactをk");
    type_keys(&mut c, "y");
    assert_eq!(c.preedit(), "artifactをky");
    assert_eq!(log.converts.borrow().len(), converts);
}

#[test]
fn live中の英語分割はenterで表示どおりに確定し学習する() {
    let (mut c, _) = live_split_composer();
    type_keys(&mut c, "artifactwoko");
    let shown = c.preedit();
    c.flush_romaji();
    assert_eq!(c.phase(), Phase::Mixed);
    assert_eq!(commit_text(&mut c), shown);
    assert_eq!(shown, "artifactをこK1");
}

#[test]
fn live中の英語分割はbackspaceで読みを1文字ずつ戻す() {
    let (mut c, _) = live_split_composer();
    type_keys(&mut c, "artifactwoko");
    assert!(c.backspace());
    assert_eq!(c.preedit(), "artifactを");
}

#[test]
fn live中の英語分割を表示している間は候補を選んでも確定も学習もしない() {
    let (mut c, _) = live_split_composer();
    type_keys(&mut c, "artifactwoko");
    assert!(c.candidates().is_empty());
    assert!(!c.select_candidate(0));
}

#[test]
fn live中の英語分割に付いた末尾の子音は_見えている分割のまま確定する() {
    let (mut c, _) = live_split_composer();
    c.set_live(false);
    type_keys(&mut c, "artifactwok");
    let shown = c.preedit();
    assert_eq!(shown, "artifactをk");
    c.flush_romaji_for_commit();
    assert_eq!(commit_text(&mut c), shown);
}

#[test]
fn live中の英語分割に子音が残っていても_下線の変換結果にその子音を足してenterで確定する() {
    let (mut c, _) = live_split_composer();
    type_keys(&mut c, "artifactwokok");
    let shown = c.preedit();
    assert_eq!(shown, "artifactをこK1k");
    assert_eq!(c.commit_preview(), shown);
    c.flush_romaji_for_commit();
    assert_eq!(commit_text(&mut c), shown);
}

/// 開発用語の語 (maintain) の頭が別の開発用語 (main) で、残りが名詞の読み (たいん) になる綴りの composer。
fn live_dev_prefix_composer(live: bool) -> Composer<MockEngine, FakeLexicon> {
    let log = Log::default();
    *log.headwords.borrow_mut() = vec!["たいん".to_string()];
    let lexicon = FakeLexicon::default().with_dev_word(|w| matches!(w, "main" | "maintain"));
    let mut c = Composer::new(MockEngine { log, table: vec![] }, lexicon);
    c.set_live(live);
    c
}

#[test]
fn 開発用語の語の頭が別の開発用語でも_liveの下線と確定は語そのままで同じになる() {
    let keys = "maintain";
    for live in [false, true] {
        for n in 1..=keys.len() {
            let mut c = live_dev_prefix_composer(live);
            type_keys(&mut c, &keys[..n]);
            let shown = c.preedit();
            assert_eq!(c.commit_preview(), shown, "live={live} {}", &keys[..n]);
            c.flush_romaji_for_commit();
            assert_eq!(commit_text(&mut c), shown, "live={live} {}", &keys[..n]);
        }
        let mut c = live_dev_prefix_composer(live);
        type_keys(&mut c, keys);
        assert_eq!(c.preedit(), keys, "live={live}");
    }
}

fn live_kyou_composer() -> (Composer<MockEngine, FakeLexicon>, Log) {
    let (mut c, log) = composer();
    c.set_live(true);
    type_kyou(&mut c);
    (c, log)
}

#[test]
fn live中のかなに続く英字は_かな部分を変換した表示と確定になる() {
    let (mut c, _) = live_kyou_composer();
    assert_eq!(c.preedit(), "今日");
    c.push_literal("T");
    assert_eq!(c.phase(), Phase::Mixed);
    assert_eq!(c.preedit(), "今日T");
    c.push_literal("okyo");
    assert_eq!(c.preedit(), "今日Tokyo");
    assert_eq!(c.commit_preview(), "今日Tokyo");
    assert_eq!(c.raw(), "kyouTokyo");
}

#[test]
fn live中のかなに続く英字を足し引きしても_かなの変換は変換し直さない() {
    let (mut c, log) = live_kyou_composer();
    let converts = log.converts.borrow().len();
    c.push_literal("T");
    c.push_literal("o");
    assert!(c.backspace());
    assert_eq!(c.preedit(), "今日T");
    assert_eq!(log.converts.borrow().len(), converts);
    assert_eq!(*c.engine_cancels(), 0);
}

#[test]
fn live中のかなに続く英字のenterは_かな部分の変換を確定する() {
    let (mut c, _) = live_kyou_composer();
    c.push_literal("OK");
    assert_eq!(commit_text(&mut c), "今日OK");
}

#[test]
fn live中のかなが2かな以下なら_英字が続いてもひらがなのまま学習しない() {
    let (mut c, _) = composer();
    c.set_live(true);
    c.push_input("i", "い", "");
    c.push_literal("Phone");
    assert_eq!(c.preedit(), "いPhone");
    assert_eq!(c.commit_preview(), "いPhone");
    assert_eq!(commit_text(&mut c), "いPhone");
}

#[test]
fn live中のかなに続く英字をbackspaceで消しきると_通常のlive変換に戻る() {
    let (mut c, _) = live_kyou_composer();
    c.push_literal("To");
    assert!(c.backspace());
    assert_eq!(c.preedit(), "今日T");
    assert!(c.backspace());
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.preedit(), "今日");
    assert_eq!(c.commit_preview(), "今日");
}

#[test]
fn live中のかなに続く英字は_スペースの候補にも付く() {
    let (mut c, _) = live_kyou_composer();
    c.push_literal("T");
    assert!(c.begin_conversion());
    assert_eq!(texts(&c), vec!["今日T", "京T", "教T", "きょうT", "kyouT"]);
}

#[test]
fn live中のかなに続く英字からスペースモードへ切り替えると_スペースモードと同じ候補になる() {
    let (mut c, _) = live_kyou_composer();
    c.push_literal("OK");
    assert_eq!(c.preedit(), "今日OK");
    c.set_live(false);
    assert_eq!(c.preedit(), "きょうOK");
    assert!(c.begin_conversion());
    let switched = texts(&c).iter().map(|t| t.to_string()).collect::<Vec<_>>();

    let (mut space, _) = composer();
    type_kyou(&mut space);
    space.push_literal("OK");
    assert!(space.begin_conversion());
    assert_eq!(switched, texts(&space));
    assert_eq!(switched, ["きょうOK", "kyouOK"]);
}

#[test]
fn スペースモードで打ったかなに続く英字は_liveに切り替えると変換される() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.push_literal("OK");
    assert_eq!(c.preedit(), "きょうOK");
    c.set_live(true);
    assert_eq!(c.preedit(), "今日OK");
    assert_eq!(c.commit_preview(), "今日OK");
}

#[test]
fn 英語分割のかな混じりは_liveを切り替えても候補を保つ() {
    let (mut c, _) = live_split_composer();
    type_keys(&mut c, "artifactwoko");
    c.flush_romaji();
    assert_eq!(c.phase(), Phase::Mixed);
    let before = c.reading.list.clone();
    assert!(!before.is_empty());
    c.set_live(false);
    c.set_live(true);
    assert_eq!(c.reading.list, before);
}

#[test]
fn スペース変換のかなに続く英字は_かな部分を変換しない() {
    let (mut c, log) = composer();
    type_kyou(&mut c);
    let converts = log.converts.borrow().len();
    c.push_literal("T");
    assert_eq!(c.preedit(), "きょうT");
    assert_eq!(log.converts.borrow().len(), converts);
}

#[test]
fn スペース変換の英語分割は変換せずに英単語とかなを表示する() {
    let (mut c, log) = live_split_composer();
    c.set_live(false);
    type_keys(&mut c, "artifactwo");
    assert_eq!(c.preedit(), "artifactを");
    assert!(log.converts.borrow().iter().all(|(_, reading)| reading != "を"));
}

#[test]
fn mixedの変換はかな混じりが第1候補でrawがその直後に並ぶ() {
    let (mut c, _) = composer();
    c.push_input("i", "い", "");
    c.push_literal("Phone");
    assert!(c.begin_conversion());
    assert_eq!(texts(&c), vec!["いPhone", "iPhone"]);
    assert_eq!(commit_text(&mut c), "いPhone");
}

#[test]
fn 大文字を含む打鍵の英数形は打鍵のまま始まり小文字_大文字_先頭大文字と巡る() {
    let (mut c, _) = composer();
    c.push_literal("Tokyo");
    let half = Form::HalfAlnum(translit::Case::Lower);
    for want in ["Tokyo", "tokyo", "TOKYO", "Tokyo", "tokyo"] {
        assert!(c.transliterate(half));
        assert_eq!(c.display(), want);
    }
    let full = Form::FullAlnum(translit::Case::Lower);
    c.revert();
    assert!(c.transliterate(full));
    assert_eq!(c.display(), "Ｔｏｋｙｏ");
}

#[test]
fn 空の組成は字種変換しない() {
    let (mut c, _) = composer();
    assert!(!c.transliterate(Form::Katakana));
    assert_eq!(c.phase(), Phase::Empty);
}

fn loanwords(katakana: &str) -> Vec<String> {
    match katakana {
        "デスクトップ" => vec!["desktop".to_string()],
        "エンター" => vec!["enter".to_string()],
        "ライト" => vec!["light".to_string(), "right".to_string()],
        _ => Vec::new(),
    }
}

fn loan_composer(reading: &str, candidates: &[&str]) -> Composer<MockEngine, FakeLexicon> {
    let engine = MockEngine {
        log: Log::default(),
        table: vec![(
            reading.to_string(),
            candidates.iter().map(|s| s.to_string()).collect(),
        )],
    };
    Composer::new(engine, FakeLexicon::default().with_english(loanwords))
}

#[test]
fn カタカナ語は英単語が第1候補の直後に入り英単語でないrawは末尾() {
    let mut c = loan_composer("ですくとっぷ", &["デスクトップ", "デス区トップ"]);
    c.push_input("desukutoppu", "ですくとっぷ", "");
    c.begin_conversion();
    assert_eq!(
        texts(&c),
        vec!["デスクトップ", "desktop", "デス区トップ", "desukutoppu"]
    );
    assert_eq!(c.candidates()[1].engine_rank(), None);
}

#[test]
fn エンジン候補の後ろに同じ英単語があれば複製を消して決まった位置に入れ_他の候補の添字は変わらない() {
    let mut c = loan_composer("ですくとっぷ", &["デスクトップ", "デス区トップ", "desktop", "デスク取っぷ"]);
    c.push_input("desukutoppu", "ですくとっぷ", "");
    c.begin_conversion();
    let t = texts(&c);
    assert_eq!(&t[..4], ["デスクトップ", "desktop", "デス区トップ", "デスク取っぷ"]);
    assert_eq!(t.iter().filter(|x| **x == "desktop").count(), 1);
    assert_eq!(c.candidates()[1].engine_rank(), None);
    assert_eq!(c.candidates()[2].engine_rank(), Some(EngineRank(1)));
    assert_eq!(c.candidates()[3].engine_rank(), Some(EngineRank(3)));
}

#[test]
fn 英単語候補を選んで確定するとその文字列が出て学習しない() {
    let mut c = loan_composer("ですくとっぷ", &["デスクトップ"]);
    c.push_input("desukutoppu", "ですくとっぷ", "");
    c.begin_conversion();
    assert!(c.advance());
    assert_eq!(c.display(), "desktop");
    assert_eq!(commit_text(&mut c), "desktop");
}

#[test]
fn 小書きのかなを含む語もrawとカタカナ語の候補を持つ() {
    let engine = MockEngine {
        log: Log::default(),
        table: vec![("うぃんど".to_string(), vec!["ウィンド".to_string()])],
    };
    let mut c = Composer::new(engine, FakeLexicon::default().with_english(|k| {
        if k == "ウィンド" { vec!["wind".to_string()] } else { Vec::new() }
    }));
    let mut conv = RomajiConverter::new();
    type_word(&mut c, &mut conv, "uxinndo");
    c.push_flush(conv.flush());
    c.begin_conversion();
    assert_eq!(texts(&c), vec!["ウィンド", "wind", "uxinndo"]);
}

#[test]
fn 複数の英単語は表の順に並ぶ() {
    let mut c = loan_composer("らいと", &["ライト"]);
    c.push_input("raito", "らいと", "");
    c.begin_conversion();
    assert_eq!(texts(&c), vec!["ライト", "light", "right", "raito"]);
}

#[test]
fn 表に無い語は候補が増えない() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.begin_conversion();
    assert_eq!(texts(&c), vec!["今日", "kyou", "京", "教"]);
}

#[test]
fn 末尾の子音が残るDanglingでは英単語を引かない() {
    let mut c = loan_composer("ですくとっぷ", &["デスクトップ"]);
    c.push_input("desukutoppu", "ですくとっぷ", "");
    c.push_flush(Some("r".into()));
    assert_eq!(c.phase(), Phase::Dangling);
    c.begin_conversion();
    assert!(!texts(&c).contains(&"desktop"));
}

#[test]
fn 文の一部だけがカタカナ語でも引かない() {
    let mut c = loan_composer("ですくとっぷをみる", &["デスクトップを見る"]);
    c.push_input("desukutoppuwomiru", "ですくとっぷをみる", "");
    c.begin_conversion();
    assert!(!texts(&c).contains(&"desktop"));
}

#[test]
fn 英単語がrawと同じなら一度だけ入る() {
    let mut c = loan_composer("えんたー", &["エンター"]);
    c.push_input("enter", "えんたー", "");
    c.begin_conversion();
    assert_eq!(texts(&c), vec!["エンター", "enter"]);
}

fn emojis(reading: &str) -> Vec<String> {
    match reading {
        "ねこ" => ["😺", "😸", "😹", "😻", "😼", "🐱", "🐈"].map(String::from).to_vec(),
        "かんぱい" => vec!["🍻".to_string(), "X1".to_string()],
        "いぬ" => vec!["🐶".to_string()],
        _ => Vec::new(),
    }
}

fn emoji_composer(reading: &str, candidates: &[&str]) -> Composer<MockEngine, FakeLexicon> {
    let engine = MockEngine {
        log: Log::default(),
        table: vec![(
            reading.to_string(),
            candidates.iter().map(|s| s.to_string()).collect(),
        )],
    };
    Composer::new(engine, FakeLexicon::default().with_emoji(emojis))
}

#[test]
fn 絵文字は上位3件のエンジン候補の後ろに入り最大5件で末尾のrawを押し出さない() {
    let mut c = emoji_composer("ねこ", &["猫", "ネコ", "根子", "寝こ", "値こ"]);
    c.push_input("neko", "ねこ", "");
    c.begin_conversion();
    assert_eq!(
        texts(&c),
        vec!["猫", "ネコ", "根子", "😺", "😸", "😹", "😻", "😼", "寝こ", "値こ", "neko"]
    );
    assert_eq!(c.candidates()[3].engine_rank(), None);
}

#[test]
fn 絵文字は3番目より前には入らない() {
    let mut c = emoji_composer("いぬ", &["犬"]);
    c.push_input("inu", "いぬ", "");
    c.begin_conversion();
    assert_eq!(texts(&c), vec!["犬", "🐶", "inu"]);
    let mut c = emoji_composer("いぬ", &[]);
    c.push_input("inu", "いぬ", "");
    c.begin_conversion();
    assert_eq!(texts(&c), vec!["いぬ", "イヌ", "🐶", "inu"]);
}

#[test]
fn 絵文字を選んで確定するとその文字列が出て学習しない() {
    let mut c = emoji_composer("かんぱい", &["乾杯", "完敗", "缶杯"]);
    c.push_input("kanpai", "かんぱい", "");
    c.begin_conversion();
    let index = texts(&c).iter().position(|t| *t == "🍻").unwrap();
    assert!(c.select_candidate(index));
    assert_eq!(commit_text(&mut c), "🍻");
}

#[test]
fn 読みが表に無ければ候補は変わらない() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    c.begin_conversion();
    assert_eq!(texts(&c), vec!["今日", "kyou", "京", "教"]);
}

#[test]
fn 末尾の子音が残るDanglingでは絵文字を引かない() {
    let mut c = emoji_composer("ねこ", &["猫"]);
    c.push_input("neko", "ねこ", "");
    c.push_flush(Some("r".into()));
    c.begin_conversion();
    assert!(!texts(&c).contains(&"😺"));
}

#[test]
fn かな混じりのMixedでは絵文字を引かない() {
    let mut c = emoji_composer("ねこ", &["猫"]);
    c.push_input("neko", "ねこ", "");
    c.push_literal("A");
    c.begin_conversion();
    assert!(!texts(&c).contains(&"😺"));
}

#[test]
fn 記号の組成では絵文字を引かない() {
    let engine = MockEngine { log: Log::default(), table: vec![] };
    let mut c = Composer::new(engine, FakeLexicon::default().with_emoji(|_| vec!["😺".to_string()]));
    c.push_input("!", "！", "");
    c.begin_conversion();
    assert!(!texts(&c).contains(&"😺"));
}

#[test]
fn 既にある候補と同じ絵文字は入れない() {
    let mut c = emoji_composer("かんぱい", &["乾杯", "🍻"]);
    c.push_input("kanpai", "かんぱい", "");
    c.begin_conversion();
    assert_eq!(texts(&c).iter().filter(|t| **t == "🍻").count(), 1);
    assert!(texts(&c).contains(&"X1"));
}

fn typed_romaji(keys: &str) -> Composer<MockEngine, FakeLexicon> {
    let (mut c, _) = composer();
    for ch in keys.chars() {
        c.type_romaji(&ch.to_string());
    }
    c
}

#[test]
fn 未確定のローマ字は_preedit_にも_commit_preview_にも同じに入る() {
    let c = typed_romaji("kyout");
    assert!(c.has_romaji());
    assert_eq!(c.preedit(), "きょうt");
    assert_eq!(c.commit_preview(), "きょうt");
}

#[test]
fn 未確定のローマ字は_backspace_と_clear_で消える() {
    let mut c = typed_romaji("kyout");
    c.backspace_romaji();
    assert!(!c.has_romaji());
    assert_eq!(c.preedit(), "きょう");
    let mut c = typed_romaji("kyout");
    c.clear_romaji();
    assert_eq!(c.preedit(), "きょう");
}

#[test]
fn tt_の_2_つ目の_t_は確定した単位に含めず持ち越す() {
    let mut c = typed_romaji("katta");
    assert_eq!(c.raw(), "katta");
    assert_eq!(c.preedit(), "かった");
    c.backspace();
    assert_eq!(c.raw(), "kat");
    assert_eq!(c.preedit(), "かっ");
}

#[test]
fn 英語と見なす入力中は_preedit_が打鍵のままで_commit_preview_も同じになる() {
    let c = typed_romaji("merge");
    assert!(!c.has_romaji());
    assert_eq!(c.phase(), Phase::Dangling);
    assert_eq!(c.display(), "めrげ");
    assert_eq!(c.preedit(), "merge");
    assert_eq!(c.commit_preview(), "merge");
}

#[test]
fn commit_preview_は状態を変えず_commit_と同じ文字列を返す() {
    for keys in ["kyou", "merge", "kyouh", "entery"] {
        let mut c = typed_romaji(keys);
        c.flush_romaji();
        let preview = c.commit_preview();
        assert_eq!(c.commit().text, preview, "{keys}");
    }
}

fn commit_of(keys: &str) -> (String, String) {
    let mut c = typed_romaji(keys);
    let shown = c.preedit();
    c.flush_romaji_for_commit();
    (shown.to_string(), c.commit().text)
}

#[test]
fn かなが_4_単位続いたあとに変換できない子音が来ても英語にせずかなのまま表示して確定する() {
    for (keys, shown) in [("hogehogehoeks", "ほげほげほえks"), ("kyouhaiitenkidesuneks", "きょうはいいてんきですねks"), ("kyouhaiitenkidesuneksdesu", "きょうはいいてんきですねksです")] {
        let c = typed_romaji(keys);
        assert_ne!(c.phase(), Phase::Dangling, "{keys}");
        assert!(!c.is_typing_english(), "{keys}");
        assert_eq!(commit_of(keys), (shown.to_string(), shown.to_string()), "{keys}");
    }
}

#[test]
fn かなが_4_単位に満たないうちに子音が挟まれば今までどおり英字で表示して確定する() {
    for keys in ["merge", "hogeks", "kubectl", "tmux", "lockfile"] {
        let c = typed_romaji(keys);
        assert_eq!(c.phase(), Phase::Dangling, "{keys}");
        assert_eq!(commit_of(keys), (keys.to_string(), keys.to_string()), "{keys}");
    }
}

/// 知られた語 (4 文字以上の辞書の英単語) の一覧だけを持つ組成。
fn known_words_composer() -> Composer<MockEngine, FakeLexicon> {
    let lexicon = FakeLexicon::default().with_english_word(|w| {
        matches!(
            w,
            "maintain" | "repository" | "query" | "generate" | "commit" | "data" | "source" | "read" | "only" | "complete" | "auto"
                | "command" | "parameter" | "document" | "tokenization" | "append" | "opensearch"
        )
    });
    Composer::new(MockEngine { log: Log::default(), table: Vec::new() }, lexicon)
}

/// Session と同じに、`-` は type_text、ほかの小文字は type_romaji で打つ。
fn type_with_hyphen(c: &mut Composer<MockEngine, FakeLexicon>, keys: &str) {
    for ch in keys.chars() {
        match ch {
            '-' => {
                c.flush_romaji();
                c.type_text("-");
            }
            _ => c.type_romaji(&ch.to_string()),
        }
    }
}

/// Session の Backspace と同じ分岐。
fn press_backspace(c: &mut Composer<MockEngine, FakeLexicon>) {
    if c.has_romaji() {
        c.backspace_romaji();
    } else {
        c.backspace();
    }
}

/// 下線、候補の並び、Enter で確定される文字列。
fn observe(mut c: Composer<MockEngine, FakeLexicon>) -> (String, Vec<String>, String) {
    let shown = c.preedit();
    let candidates = c.candidates().iter().map(|x| x.text.clone()).collect();
    c.flush_romaji_for_commit();
    (shown, candidates, c.commit().text)
}

fn typed_known(keys: &str) -> Composer<MockEngine, FakeLexicon> {
    let mut c = known_words_composer();
    type_with_hyphen(&mut c, keys);
    c
}

#[test]
fn 変換できない子音を_backspace_で消せばかなの組成に戻る() {
    let mut c = typed_romaji("hogehogehoeks");
    c.backspace_romaji();
    assert_eq!(c.preedit(), "ほげほげほえk");
    c.backspace_romaji();
    assert_eq!(c.preedit(), "ほげほげほえ");
    assert_eq!(commit_of("hogehogehoe").1, "ほげほげほえ");
}

#[test]
fn 変換できなかった子音を_backspace_のあとの打鍵が_かなにできる() {
    for (keys, then, want) in [
        ("hogehogehoeks", "a", "ほげほげほえか"),
        ("hogehogehoeks", "ya", "ほげほげほえきゃ"),
        ("anacondk", "aga", "あなこんだが"),
        ("tokenizatx", "ion", "tokenization"),
    ] {
        let mut c = typed_known(keys);
        press_backspace(&mut c);
        type_with_hyphen(&mut c, then);
        assert_eq!(observe(c).2, want, "{keys}<bs>{then}");
    }
}

#[test]
fn 変換できなかった子音を_backspace_で消した状態は_最後の打鍵を除いて打った状態と同じ() {
    for keys in ["hogehogehoeks", "kyouhaiitenkidesuneks", "tokenizatx", "anacondk", "hogehogehoekst", "hogeks", "mergex", "kyouhaiitenkidesunek"] {
        let mut c = typed_known(keys);
        press_backspace(&mut c);
        let fewer = &keys[..keys.len() - 1];
        assert_eq!(observe(c), observe(typed_known(fewer)), "{keys}<bs> と {fewer}");
    }
}

#[test]
fn 知られた語の活用形と複合語は_かなが_4_単位続いても英字のまま確定する() {
    for keys in ["maintainers", "datasource"] {
        let c = typed_known(keys);
        assert_eq!(c.phase(), Phase::Dangling, "{keys}");
        let (shown, _, committed) = observe(c);
        assert_eq!((shown.as_str(), committed.as_str()), (keys, keys), "{keys}");
    }
}

#[test]
fn 知られた語の活用形と複合語のあとに助詞が続けば_英語の頭に分ける() {
    for (keys, want) in [
        ("maintainersdesu", "maintainersです"),
        ("repositoriesdesu", "repositoriesです"),
        ("queriesga", "queriesが"),
        ("generatingdesu", "generatingです"),
        ("committedga", "committedが"),
        ("readonlydesu", "readonlyです"),
        ("sourcedwo", "sourcedを"),
    ] {
        assert_eq!(observe(typed_known(keys)).2, want, "{keys}");
    }
}

#[test]
fn 知られた語に未確定の子音が付いている間は英字のまま表示する() {
    for keys in ["commandg", "parametern", "documentg", "sourcec", "maintainersg"] {
        let c = typed_known(keys);
        assert!(c.has_romaji(), "{keys}");
        assert_eq!(c.phase(), Phase::Dangling, "{keys}");
        assert_eq!(c.preedit(), keys, "{keys}");
    }
    assert_ne!(typed_known("commandgx").phase(), Phase::Dangling);
}

#[test]
fn 知られた語に助詞が打ちかけの間も_打鍵のたびに英字のまま表示して_打ち終えたら分ける() {
    // 打鍵ごとの下線の表示。語の直後から tail の途中まで英字のまま、tail が揃った打鍵で語 + かなになる。
    for (word, tail, split) in [("command", "kara", "commandから"), ("append", "suru", "appendする"), ("opensearch", "wo", "opensearchを")] {
        let keys = format!("{word}{tail}");
        for len in word.len()..keys.len() {
            let typed = &keys[..len];
            assert_eq!(typed_known(typed).preedit(), typed, "{typed}");
        }
        assert_eq!(typed_known(&keys).preedit(), split, "{keys}");
        assert_eq!(observe(typed_known(&keys)).2, split, "{keys}");
    }
    // 打ちかけで Enter を押したときも、表示のまま確定する。
    for keys in ["commandka", "appendsu", "opensearchw"] {
        let (shown, _, committed) = observe(typed_known(keys));
        assert_eq!((shown.as_str(), committed.as_str()), (keys, keys), "{keys}");
    }
}

#[test]
fn 知られた語に見えない打鍵列の助詞らしい打ちかけは_日本語の打ち間違いのままかなで表示する() {
    for (keys, shown) in [("hogehogehoekska", "ほげほげほえksか"), ("kyouhaiitenkidesunekskara", "きょうはいいてんきですねksから")] {
        let c = typed_known(keys);
        assert_ne!(c.phase(), Phase::Dangling, "{keys}");
        assert_eq!(c.preedit(), shown, "{keys}");
    }
}

#[test]
fn 長音のあとも_かなの単位として数える() {
    for (keys, want) in [
        ("ra-mennwotabetaiks", "らーめんをたべたいks"),
        ("sa-ba-gaotitaks", "さーばーがおちたks"),
        ("de-tawohozonnsitaks", "でーたをほぞんしたks"),
    ] {
        let c = typed_known(keys);
        assert_ne!(c.phase(), Phase::Dangling, "{keys}");
        let (shown, _, committed) = observe(c);
        assert_eq!((shown.as_str(), committed.as_str()), (want, want), "{keys}");
    }
}

#[test]
fn 英単語か英単語の途中の打鍵は_かなが_4_単位続いても英字のまま() {
    let lexicon = FakeLexicon::default().with_english_word(|w| w == "appointment").with_english_prefix(|w| "appointment".starts_with(w));
    let log = Log::default();
    let mut c = Composer::new(MockEngine { log, table: Vec::new() }, lexicon);
    for ch in "appointment".chars() {
        c.type_romaji(&ch.to_string());
    }
    assert_eq!(c.phase(), Phase::Dangling);
    assert_eq!(c.preedit(), "appointment");
    // 語の途中で外れたら、かなに戻る。
    let log = Log::default();
    let lexicon = FakeLexicon::default().with_english_word(|w| w == "appointment").with_english_prefix(|w| "appointment".starts_with(w));
    let mut c = Composer::new(MockEngine { log, table: Vec::new() }, lexicon);
    for ch in "appointmx".chars() {
        c.type_romaji(&ch.to_string());
    }
    assert_ne!(c.phase(), Phase::Dangling);
    assert_eq!(c.preedit(), "あっぽいんtmx");
}

/// 英単語 issue / made を辞書の英単語とし、`headwords` を辞書の見出し、`prefers` を審判の答えにしたもの。
fn word_composer(headwords: &[&str], prefers: bool) -> (Composer<MockEngine, FakeLexicon>, Log) {
    let log = Log::default();
    *log.headwords.borrow_mut() = headwords.iter().map(ToString::to_string).collect();
    *log.prefers.borrow_mut() = prefers;
    let engine = MockEngine { log: log.clone(), table: vec![] };
    let lexicon = FakeLexicon::default().with_english_word(|w| matches!(w, "issue" | "made"));
    (Composer::new(engine, lexicon), log)
}

#[test]
fn かなの読みが見出しでない英単語は審判なしで英語として打つ() {
    let (mut c, log) = word_composer(&[], false);
    type_keys(&mut c, "issue");
    assert_eq!(c.phase(), Phase::Dangling);
    assert_eq!(c.preedit(), "issue");
    assert_eq!(c.commit_preview(), "issue");
    assert!(log.asked.borrow().is_empty());
    let committed = c.commit();
    assert_eq!(committed.text, "issue");
    assert_eq!(committed.english, vec!["issue".to_string()]);
}

#[test]
fn かなの読みが見出しでない英単語はliveでも英字のまま() {
    let (mut c, _) = word_composer(&[], false);
    c.set_live(true);
    type_keys(&mut c, "issue");
    assert_eq!(c.preedit(), "issue");
    assert_eq!(c.commit().text, "issue");
}

#[test]
fn 見出しでない英単語は候補を求めてもrawが先頭になる() {
    let (mut c, _) = word_composer(&[], false);
    type_keys(&mut c, "issue");
    assert!(c.begin_conversion());
    assert_eq!(c.display(), "issue");
}

#[test]
fn かなの読みが見出しの英単語は審判が英語を選べば英語になる() {
    let (mut c, log) = word_composer(&["まで"], true);
    type_keys(&mut c, "made");
    assert_eq!(c.phase(), Phase::Dangling);
    assert_eq!(c.preedit(), "made");
    assert_eq!(c.commit_preview(), "made");
    assert_eq!(*log.asked.borrow(), vec![("made".to_string(), "までK1".to_string())]);
}

#[test]
fn 審判が英語を選ばなければかなのまま() {
    let (mut c, log) = word_composer(&["まで"], false);
    c.set_live(true);
    type_keys(&mut c, "made");
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.preedit(), "まで");
    assert_eq!(log.asked.borrow().len(), 1);
}

#[test]
fn 審判が決めた英語の確定は学習しない() {
    let (mut c, _) = word_composer(&["まで"], true);
    type_keys(&mut c, "made");
    let committed = c.commit();
    assert_eq!(committed.text, "made");
    assert!(committed.english.is_empty());
}

/// 英単語 done / the / made / to (辞書の語として) と `headwords` を持ち、覚えた語を見られる Composer。
fn learn_composer(headwords: &[&str]) -> (Composer<MockEngine, FakeLexicon>, Log, crate::deps::FakeMemory) {
    let log = Log::default();
    *log.headwords.borrow_mut() = headwords.iter().map(ToString::to_string).collect();
    let engine = MockEngine { log: log.clone(), table: vec![] };
    let lexicon = FakeLexicon::default().with_english_word(|w| matches!(w, "done" | "the" | "made" | "to"));
    let memory = lexicon.memory();
    (Composer::new(engine, lexicon), log, memory)
}

/// raw を打って変換を始め、候補の text を選んだ状態にする。
fn pick(c: &mut Composer<MockEngine, FakeLexicon>, raw: &str, text: &str) {
    type_keys(c, raw);
    assert!(c.begin_conversion());
    assert!(c.select_candidate_text(text), "{text} is not a candidate");
}

#[test]
fn 候補から選んだ英字そのものは英語として選んだことになる() {
    for raw in ["done", "the"] {
        let (mut c, _, _) = learn_composer(&["どね", "てぇ"]);
        pick(&mut c, raw, raw);
        let committed = c.commit();
        assert_eq!(committed.text, raw);
        assert_eq!(committed.picked.as_deref(), Some(raw));
        assert!(committed.english.is_empty());
    }
}

#[test]
fn 候補から選んだのが英字そのものでなければ英語として選んだことにならない() {
    let (mut c, _, _) = learn_composer(&["どね"]);
    pick(&mut c, "done", "どねK1");
    assert_eq!(c.commit().picked, None);
    // 読みのまま確定 (Enter) も選んだことにならない
    let (mut c, _, _) = learn_composer(&["どね"]);
    type_keys(&mut c, "done");
    assert_eq!(c.commit().picked, None);
}

#[test]
fn 大文字の打鍵と同じ候補は一度だけ表示し後続の順位を保つ() {
    let (mut c, _) = composer();
    c.engine.table.insert(0, ("あい".into(), vec!["愛".into(), "AI".into(), "藍".into()]));
    c.push_literal("AI");
    assert!(c.begin_conversion());
    assert_eq!(texts(&c), ["AI", "愛", "藍", "あい", "アイ"]);
    assert_eq!(c.candidates()[2].engine_rank(), Some(EngineRank(2)));
}

#[test]
fn 大文字で始まる語の候補から日本語を選ぶと_綴りを英語として覚えない() {
    let type_word = |c: &mut Composer<MockEngine, FakeLexicon>| {
        c.push_literal("Kyou");
        assert!(c.begin_conversion());
        assert_eq!(c.display(), "Kyou");
    };
    let (mut c, _) = composer();
    type_word(&mut c);
    assert_eq!(c.commit().english, vec!["Kyou".to_string()]);
    type_word(&mut c);
    c.advance();
    let committed = c.commit();
    assert_eq!(committed.text, "今日");
    assert!(committed.english.is_empty());
}

#[test]
fn 英単語でない読みの打ちかけは英語として選んでも覚えない() {
    // donewo や kazu は辞書の英単語ではないので、その raw 候補を選んでも覚えない。to は辞書の語でも 3 文字未満なので対象外。
    let (mut c, _, _) = learn_composer(&[]);
    pick(&mut c, "donewo", "donewo");
    assert_eq!(c.commit().picked, None);
    let (mut c, _, _) = learn_composer(&[]);
    pick(&mut c, "to", "to");
    assert_eq!(c.commit().picked, None);
    let (mut c, _, _) = learn_composer(&[]);
    pick(&mut c, "kazu", "kazu");
    assert_eq!(c.commit().picked, None);
}

#[test]
fn 審判が英語と決めた語は候補から選び直しても覚えない() {
    let (mut c, _, _) = learn_composer(&["まで"]);
    *c.engine.log.prefers.borrow_mut() = true;
    type_keys(&mut c, "made");
    assert_eq!(c.phase(), Phase::Dangling);
    assert!(c.begin_conversion());
    assert!(c.select_candidate_text("made"));
    assert_eq!(c.commit().picked, None);
}

#[test]
fn 英単語と助詞に分けたかな混じりは英語として選んだことにならない() {
    // かな混じりの確定文字列は raw と一致しないので、text == raw の条件だけで学習の対象から外れる。
    let (mut c, _, _) = learn_composer(&[]);
    type_keys(&mut c, "doneni");
    assert!(c.begin_conversion());
    assert_eq!(c.commit().picked, None);
}

#[test]
fn 英語として選んだ語は見出しの読みがあっても以後英語で打つ() {
    let (mut c, log, mut memory) = learn_composer(&["どね"]);
    memory.learn("done");
    type_keys(&mut c, "done");
    assert_eq!(c.phase(), Phase::Dangling);
    assert_eq!(c.preedit(), "done");
    assert_eq!(c.commit_preview(), "done");
    assert!(log.asked.borrow().is_empty());
}

#[test]
fn 英語として選んだ語でも審判が却下すれば読みのまま() {
    let (mut c, log, mut memory) = learn_composer(&["どね"]);
    memory.learn("done");
    *log.rejects.borrow_mut() = true;
    type_keys(&mut c, "done");
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.preedit(), "どね");
}

#[test]
fn 英語として選んだことのない見出しの語はゲートと審判のまま() {
    let (mut c, _, _) = learn_composer(&["どね"]);
    type_keys(&mut c, "done");
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.preedit(), "どね");
}

#[test]
fn 英語として選んだ語の続きに読みを打つと分割しない() {
    // 見出しのある語は、覚えていても donewo を done + を に切らない。
    let (mut c, _, mut memory) = learn_composer(&["どね"]);
    memory.learn("done");
    type_keys(&mut c, "donewo");
    assert_eq!(c.english_split(true), None);
}

#[test]
fn 見出しでない英単語に審判は使わない() {
    let (mut c, log) = word_composer(&["まで"], true);
    type_keys(&mut c, "issue");
    assert_eq!(c.phase(), Phase::Dangling);
    assert!(log.asked.borrow().is_empty());
}

#[test]
fn 英単語のあとに打鍵が続いて語でなくなればかなに戻る() {
    for (headwords, prefers) in [(&[][..], false), (&["いっすえ"][..], true)] {
        let (mut c, _) = word_composer(headwords, prefers);
        type_keys(&mut c, "issue");
        assert_eq!(c.phase(), Phase::Dangling);
        c.type_romaji("n");
        assert_eq!(c.phase(), Phase::Composing);
        assert_eq!(c.preedit(), "いっすえん");
        c.backspace_romaji();
        assert_eq!(c.phase(), Phase::Dangling, "{headwords:?}");
        assert_eq!(c.preedit(), "issue");
    }
}

#[test]
fn 英語のまま読みを1文字消すと同じ打鍵を直接打ったときと同じ表示になる() {
    for (headwords, prefers, live) in [(&[][..], false, false), (&["いっすえ"][..], true, false), (&[][..], false, true)] {
        let (mut c, _) = word_composer(headwords, prefers);
        c.set_live(live);
        type_keys(&mut c, "issue");
        assert_eq!(c.phase(), Phase::Dangling);
        c.backspace();
        let (mut direct, _) = word_composer(headwords, prefers);
        direct.set_live(live);
        type_keys(&mut direct, "issu");
        assert_eq!(c.raw(), "issu");
        assert_eq!(c.phase(), direct.phase(), "{headwords:?} {live}");
        assert_eq!(c.preedit(), direct.preedit(), "{headwords:?} {live}");
        assert_eq!(c.commit_preview(), direct.commit_preview(), "{headwords:?} {live}");
    }
}

#[test]
fn 審判が読みをはっきり選べば見出しでない英単語もかなのまま() {
    let (mut c, log) = word_composer(&[], false);
    *log.rejects.borrow_mut() = true;
    type_keys(&mut c, "issue");
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.preedit(), "いっすえ");
    assert!(log.asked.borrow().is_empty());
}

#[test]
fn 辞書を開けていない間は見出しでない英単語も英語にしない() {
    let (mut c, log) = word_composer(&[], false);
    *log.no_dictionary.borrow_mut() = true;
    type_keys(&mut c, "issue");
    assert_eq!(c.phase(), Phase::Composing);
}

#[test]
fn 固定中に消して英単語に戻ると直接打ったときと同じ英語になる() {
    let (mut c, _) = word_composer(&[], false);
    c.set_live(true);
    type_keys(&mut c, "issuea");
    c.backspace();
    let (mut direct, _) = word_composer(&[], false);
    direct.set_live(true);
    type_keys(&mut direct, "issue");
    assert_eq!(c.phase(), direct.phase());
    assert_eq!(c.preedit(), direct.preedit());
    assert_eq!(c.commit_preview(), "issue");
}

// 未確定のローマ字が n だけのとき、表示と Enter の確定では ん として扱う。

/// 直近の変換 (engine が覚えている 1 つ) が、いま見えている読みと世代の両方に合っている。
fn assert_engine_in_step(c: &Composer<MockEngine, FakeLexicon>, log: &Log, why: &str) {
    let (revision, reading) = log.converts.borrow().last().cloned().expect("converted");
    assert_eq!(revision, c.reading.generation, "{why}: 世代");
    assert_eq!(reading, c.rest(), "{why}: 変換した読み");
    assert_eq!(c.candidates().first().map(|x| x.text.clone()), Some(format!("{reading}K1")), "{why}: 候補");
}

#[test]
fn かなの入力中に未確定のローマ字が_n_だけなら_ん_として見せる() {
    for (keys, shown) in [("kyon", "きょん"), ("min", "みん"), ("shinbun", "しんぶん"), ("kanpan", "かんぱん")] {
        let c = typed_romaji(keys);
        assert!(c.has_romaji(), "{keys}");
        assert_eq!(c.phase(), Phase::Composing, "{keys}");
        assert_eq!(c.display(), shown, "{keys}");
        assert_eq!(c.preedit(), shown, "{keys}: 打鍵の n を重ねて出さない");
        assert_eq!(c.commit_preview(), shown, "{keys}");
        assert_eq!(c.raw(), keys, "{keys}");
    }
}

#[test]
fn n_のあとの打鍵で_ん_は差し替わる() {
    for (keys, shown) in [
        ("mina", "みな"),
        ("minn", "みん"),
        ("min'", "みん"),
        ("mink", "みんk"),
        ("miny", "みny"),
        ("minya", "みにゃ"),
        ("minu", "みぬ"),
    ] {
        let c = typed_romaji(keys);
        assert_eq!(c.preedit(), shown, "{keys}");
        assert_eq!(c.commit_preview(), shown, "{keys}");
    }
}

#[test]
fn n_以外の未確定のローマ字と単独の_n_は打鍵のまま見せて確定する() {
    let c = typed_romaji("kyout");
    assert_eq!(c.preedit(), "きょうt");
    assert_eq!(c.commit_preview(), "きょうt");
    let c = typed_romaji("n");
    assert_eq!(c.phase(), Phase::Empty);
    assert_eq!(c.preedit(), "n");
    assert_eq!(c.commit_preview(), "n", "かなが 1 つも無い n は ん にしない");
    let c = typed_romaji("kyonk");
    assert_eq!(c.preedit(), "きょんk");
    assert_eq!(c.commit_preview(), "きょんk");
}

#[test]
fn 表示は未確定の子音を足したかなで_確定も同じ文字列() {
    for (keys, shown) in [("kyout", "きょうt"), ("nek", "ねk"), ("watashih", "わたしh"), ("kyouh", "きょうh"), ("kyonk", "きょんk")] {
        let c = typed_romaji(keys);
        assert_eq!(c.preedit(), shown, "{keys}");
        assert_eq!(c.commit_preview(), shown, "{keys}");
    }
}

#[test]
fn かなが無く子音だけの打鍵は_打鍵のまま見せて確定する() {
    for keys in ["k", "nk", "kk", "zz", "tt"] {
        let c = typed_romaji(keys);
        assert_eq!(c.preedit(), keys, "{keys}: かなにする意図が無いので raw");
        assert_eq!(c.commit_preview(), keys, "{keys}");
    }
    let c = typed_romaji("nka");
    assert_eq!(c.preedit(), "んか", "母音が来ればかなになる");
    let c = typed_romaji("kka");
    assert_eq!(c.preedit(), "っか");
}

#[test]
fn 開発用語は短くても英字で見せて確定する_日本語の打ちかけは戻る() {
    let lexicon = || FakeLexicon::default().with_dev_word(|w| w == "git");
    let mut c = Composer::new(MockEngine { log: Log::default(), table: vec![] }, lexicon());
    type_keys(&mut c, "git");
    assert_eq!(c.phase(), Phase::Dangling);
    assert_eq!(c.preedit(), "git");
    assert_eq!(c.commit_preview(), "git");
    type_keys(&mut c, "a");
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.preedit(), "ぎた");
    // 表の語 (4 文字以上のみ使う) と違い、一覧の語は 3 文字でも使う。一覧に無い短い語は使わない。
    let mut c = Composer::new(MockEngine { log: Log::default(), table: vec![] }, FakeLexicon::default().with_english_word(|w| w == "in"));
    type_keys(&mut c, "in");
    assert_eq!(c.preedit(), "いん");
    let mut c = Composer::new(MockEngine { log: Log::default(), table: vec![] }, lexicon());
    type_keys(&mut c, "ok");
    assert_eq!(c.preedit(), "おk");
    assert_eq!(c.commit_preview(), "おk");
}

#[test]
fn スラッシュで始まる英単語は_スラッシュごと英字で見せて確定する() {
    let mut c = english_composer(|w| matches!(w, "post" | "posts"));
    c.type_text("/");
    type_keys(&mut c, "posts");
    assert_eq!(c.preedit(), "/posts");
    assert_eq!(c.commit_preview(), "/posts");
    let mut c = english_composer(|w| matches!(w, "post" | "posts"));
    c.type_text("/");
    type_keys(&mut c, "kyou");
    assert_eq!(c.preedit(), "・きょう");
    assert_eq!(c.commit_preview(), "・きょう");
}

#[test]
fn 読みに戻した後の入力中は_n_を今までどおり打鍵のまま見せる() {
    let (mut c, _) = composer();
    type_kyou(&mut c);
    assert!(c.begin_conversion());
    c.revert();
    assert_eq!(c.phase(), Phase::Reverted);
    c.type_romaji("n");
    assert_eq!(c.preedit(), "きょうn");
    assert_eq!(c.commit_preview(), "きょうn");
}

#[test]
fn ん_を足した読みで候補を作り_backspace_で直前の読みと候補に戻る() {
    let (mut c, log) = composer();
    type_keys(&mut c, "mi");
    assert_eq!(texts(&c), ["みK1", "みK2"]);
    assert_engine_in_step(&c, &log, "mi");
    type_keys(&mut c, "n");
    assert_eq!(texts(&c), ["みんK1", "みんK2"]);
    assert_engine_in_step(&c, &log, "min");
    c.backspace_romaji();
    assert!(!c.has_romaji());
    assert_eq!(c.preedit(), "み");
    assert_eq!(texts(&c), ["みK1", "みK2"]);
    assert_engine_in_step(&c, &log, "min<bs>");
    type_keys(&mut c, "na");
    assert_eq!(c.preedit(), "みな");
    assert_engine_in_step(&c, &log, "mina");
}

#[test]
fn liveの変換は_ん_を含めた読みで行う() {
    let (mut c, log) = composer();
    c.set_live(true);
    type_keys(&mut c, "shinbun");
    assert_eq!(c.preedit(), "しんぶんK1");
    assert_eq!(c.commit_preview(), "しんぶんK1");
    assert_eq!(log.converts.borrow().last().map(|(_, reading)| reading.as_str()), Some("しんぶん"));
    c.backspace_romaji();
    assert_eq!(c.preedit(), "しんぶK1");
    assert_eq!(log.converts.borrow().last().map(|(_, reading)| reading.as_str()), Some("しんぶ"));
    type_keys(&mut c, "na");
    assert_eq!(c.preedit(), "しんぶなK1");
}

#[test]
fn liveでも読みが2かなに収まる間は_ん_を足してもひらがなのまま() {
    let (mut c, _) = composer();
    c.set_live(true);
    type_keys(&mut c, "min");
    assert_eq!(c.preedit(), "みん");
    type_keys(&mut c, "a");
    assert_eq!(c.preedit(), "みな");
}

#[test]
fn n_の有無が変わる打鍵でだけ変換し直す() {
    let (mut c, log) = composer();
    type_keys(&mut c, "shinbu");
    let converts = || log.converts.borrow().len();
    let base = converts();
    type_keys(&mut c, "n");
    assert_eq!(converts(), base + 1, "n で ん を足した読みを 1 回変換する");
    for _ in 0..3 {
        let _ = (c.preedit(), c.display().into_owned(), c.commit_preview(), c.candidates().len(), c.phase(), c.raw());
    }
    assert_eq!(converts(), base + 1, "読み取りでは変換しない");
    c.backspace_romaji();
    assert_eq!(converts(), base + 2, "n を消して読みを戻すときに 1 回");
    type_keys(&mut c, "k");
    type_keys(&mut c, "y");
    assert_eq!(converts(), base + 2, "n 以外の未確定のローマ字では変換しない");
    c.backspace_romaji();
    c.backspace_romaji();
    type_keys(&mut c, "n");
    type_keys(&mut c, "y");
    assert_eq!(converts(), base + 4, "n が ny になって ん が消えるときに 1 回");
}

#[test]
fn 固定中の_ん_は残りの読みに足して変換し_固定は保たれる() {
    let mut c = pinned_sensei();
    assert_eq!(c.rest(), "");
    c.type_romaji("n");
    assert_eq!(c.hiragana, "せんせいん");
    assert!(c.pin.is_some());
    assert!(c.pin_matches_reading());
    assert_eq!(c.rest(), "ん");
    assert_eq!(c.engine.converted.borrow().last().map(String::as_str), Some("ん"), "固定した分は変換しない");
    assert_eq!(c.preedit(), "先生変ん");
    assert_wysiwyg(&c);
    c.backspace_romaji();
    assert_eq!(c.hiragana, "せんせい");
    assert!(c.pin.is_some());
    assert_eq!(c.preedit(), "先生");
    assert_wysiwyg(&c);
    c.type_romaji("n");
    c.flush_romaji();
    let committed = c.commit();
    assert_eq!(committed.text, "先生変ん");
}

/// 辞書の英単語を `is_word` で決める composer。
fn english_composer(is_word: fn(&str) -> bool) -> Composer<MockEngine, FakeLexicon> {
    Composer::new(MockEngine { log: Log::default(), table: vec![] }, FakeLexicon::default().with_english_word(is_word))
}

#[test]
fn 英語を打っている間の_n_は今までどおり英字で見せる() {
    let mut c = english_composer(|w| w == "open");
    type_keys(&mut c, "open");
    assert_eq!(c.phase(), Phase::Dangling);
    assert_eq!(c.preedit(), "open");
    assert_eq!(c.commit_preview(), "open");
    let (mut c, _, mut memory) = learn_composer(&[]);
    memory.learn("man");
    type_keys(&mut c, "man");
    assert_eq!(c.phase(), Phase::Dangling);
    assert_eq!(c.preedit(), "man");
}

#[test]
fn 英単語から読みに戻った_n_は_ん_として見せ_英語に戻れば英字に戻る() {
    let (mut c, _) = word_composer(&[], false);
    type_keys(&mut c, "issue");
    c.type_romaji("n");
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.preedit(), "いっすえん");
    assert_eq!(c.commit_preview(), "いっすえん");
    c.backspace_romaji();
    assert_eq!(c.phase(), Phase::Dangling);
    assert_eq!(c.preedit(), "issue");
    assert_eq!(c.hiragana, "いっすえ");
}

#[test]
fn 英語分割が見えている間の_n_は_ん_で見せて_enter_と一致する() {
    let mut c = english_composer(|w| w == "login");
    type_keys(&mut c, "loginjinihirakun");
    assert_eq!(c.phase(), Phase::Composing);
    assert!(c.english_split(false).is_some());
    assert_eq!(c.preedit(), "loginじにひらくん");
    assert_eq!(c.commit_preview(), c.preedit());
    assert_eq!(c.hiragana, "ぉぎんじにひらく");
}

#[test]
fn 記号のある組成は_ascii_のかなが残っても_enter_は下線と同じかなで確定し_n_も_ん_で見せる() {
    // 記号があって英語の判定は働かない (英語になりうる文字だけの打鍵列でない) ので、ASCII のまま残ったかな (y, m) があっても、Enter は下線と同じ文字列を確定する。
    let (mut c, _) = composer();
    c.type_text(".");
    type_keys(&mut c, "ymn");
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.preedit(), "。ymん");
    assert_eq!(c.commit_preview(), "。ymん");
    c.flush_romaji_for_commit();
    assert_eq!(c.phase(), Phase::Composing);
    // Enter 以外のキー (数字、記号、Space) の flush は、記号を含む組成を今までどおり英語として扱う (min(x の次の `)`)。
    let (mut c, _) = composer();
    c.type_text(".");
    type_keys(&mut c, "ym");
    c.flush_romaji();
    assert_eq!(c.phase(), Phase::Dangling);
}

/// 審判が英語を却下する engine (headwords の読みは辞書の見出し)。一覧の語は api、表の語は made。
fn vetoing_composer(headwords: &[&str]) -> Composer<MockEngine, FakeLexicon> {
    let log = Log::default();
    *log.headwords.borrow_mut() = headwords.iter().map(ToString::to_string).collect();
    *log.rejects.borrow_mut() = true;
    *log.prefixes.borrow_mut() = vec!["あぴーる".to_string()];
    let lexicon = FakeLexicon::default().with_dev_word(|w| w == "api").with_english_word(|w| w == "made");
    Composer::new(MockEngine { log, table: vec![] }, lexicon)
}

#[test]
fn 一覧の語は審判が英語を却下しても英語のまま() {
    let mut c = vetoing_composer(&["あぴ", "まで"]);
    type_keys(&mut c, "api");
    assert_eq!(c.phase(), Phase::Dangling);
    assert_eq!(c.preedit(), "api");
    assert_eq!(c.commit_preview(), "api");
}

#[test]
fn 表の語は審判が英語を却下すれば読みのまま() {
    let mut c = vetoing_composer(&["あぴ", "まで"]);
    type_keys(&mut c, "made");
    assert_eq!(c.phase(), Phase::Composing);
    assert_eq!(c.preedit(), "まで");
}

#[test]
fn 英単語の直後のハイフンは読みに長音を足した見出しがあるときだけ長音にする() {
    let mut c = vetoing_composer(&["あぴ"]);
    type_keys(&mut c, "api");
    assert!(c.hyphen_continues_kana());
    // 見出しの無い語 (made → まで に ー を足した見出しは無い) は英語のまま確定する。
    let mut c = vetoing_composer(&["まで"]);
    type_keys(&mut c, "made");
    assert!(!c.hyphen_continues_kana());
}

#[test]
fn engineが後ろに同じrawを出していてもdanglingではrawが先頭に入り複製は消える() {
    let engine = MockEngine { log: Log::default(), table: vec![("きょうh".to_string(), vec!["A".to_string(), "B".to_string(), "kyouh".to_string(), "C".to_string()])] };
    let mut c = Composer::new(engine, FakeLexicon::default());
    c.push_flush(Some("きょうh".into()));
    c.push_input("kyouh", "", "");
    assert_eq!(c.phase(), Phase::Dangling);
    assert!(c.begin_conversion());
    assert_eq!(texts(&c), vec!["kyouh", "A", "B", "C"]);
    assert_eq!(c.candidates()[0].source, Source::Raw);
    let ranks: Vec<Option<EngineRank>> = c.candidates().iter().map(|x| x.engine_rank()).collect();
    assert_eq!(ranks, vec![None, Some(EngineRank(0)), Some(EngineRank(1)), Some(EngineRank(3))]);
}

#[test]
fn engineが後ろに同じ英単語rawを出していても2番目に入り複製は消える() {
    let engine = MockEngine {
        log: Log::default(),
        table: vec![("かず".to_string(), vec!["数".to_string(), "和".to_string(), "他".to_string(), "kazu".to_string()])],
    };
    let mut c = Composer::new(engine, FakeLexicon::default().with_english_word(|w| w == "kazu"));
    c.push_input("kazu", "かず", "");
    assert!(c.begin_conversion());
    assert_eq!(texts(&c), vec!["数", "kazu", "和", "他"]);
    assert_eq!(c.candidates()[1].source, Source::Raw);
    let ranks: Vec<Option<EngineRank>> = c.candidates().iter().map(|x| x.engine_rank()).collect();
    assert_eq!(ranks, vec![Some(EngineRank(0)), None, Some(EngineRank(1)), Some(EngineRank(2))]);
}

// 確定の連接 ID (`Committed::tail`): 確定が engine の候補の語で終わるときだけ Some。

fn space_mode_composer() -> WordsComposer {
    Composer::new(WordsEngine { has_words: true, ..WordsEngine::default() }, FakeLexicon::default())
}

#[test]
fn 候補を選んで確定すると_選んだ候補の最後の語の連接idを返す() {
    let mut c = space_mode_composer();
    type_sensei(&mut c);
    assert!(c.begin_conversion());
    assert_eq!(c.commit().tail, Some(Tail::after(Rcid(100))));
    type_sensei(&mut c);
    c.begin_conversion();
    assert!(c.advance());
    assert_eq!(c.display(), "戦世以");
    assert_eq!(c.commit().tail, Some(Tail::after(Rcid(101))), "選んだ候補の添字で引く");
}

#[test]
fn live変換中のenterは見えている第1候補の連接idを返す() {
    let mut c = words_composer();
    type_sensei(&mut c);
    assert_eq!(c.commit_preview(), "先生");
    assert_eq!(c.commit().tail, Some(Tail::after(Rcid(100))));
}

#[test]
fn live変換で固定した先頭の後ろの変換で終わる確定は_その最後の語の連接idを返し_固定だけの確定は返さない() {
    let mut c = pinned_sensei();
    assert_eq!(c.commit_preview(), "先生");
    assert_eq!(c.commit().tail, None, "固定した語の ID は持たない");
    let mut c = pinned_sensei();
    type_kou(&mut c);
    assert_eq!(c.commit_preview(), "先生後");
    assert_eq!(c.commit().tail, Some(Tail::after(Rcid(100))));
}

#[test]
fn engineの候補で終わらない確定には連接idを付けない() {
    let mut c = space_mode_composer();
    type_sensei(&mut c);
    assert_eq!(c.commit().tail, None, "変換せずかなのまま確定");
    type_sensei(&mut c);
    c.begin_conversion();
    while c.display() != "sensei" {
        assert!(c.advance());
    }
    let committed = c.commit();
    assert_eq!((committed.text.as_str(), committed.tail), ("sensei", None), "raw");
    type_sensei(&mut c);
    assert!(c.transliterate(Form::Katakana));
    assert_eq!(c.commit().tail, None, "字種変換");
}

#[test]
fn 変換せずかなのまま確定した文字列が_engineの候補と同じ表記でも連接idを付けない() {
    let mut c = space_mode_composer();
    type_units(&mut c, &[("ko", "こ"), ("ko", "こ")]);
    assert_eq!(texts_of(&c), ["ここ"], "前提: engine の第 1 候補が読みと同じ");
    assert_eq!(c.commit().tail, None, "Space モードで変換せずに確定");
    let mut c = space_mode_composer();
    type_units(&mut c, &[("ko", "こ"), ("ko", "こ")]);
    c.begin_conversion();
    assert_eq!(c.commit().tail, Some(Tail::after(Rcid(100))), "選んで確定すれば付く");
}

#[test]
fn 絵文字と英単語の候補は連接idを返さず_同じ読みのengine候補は返す() {
    let lexicon = FakeLexicon::default().with_english(loanwords).with_emoji(|reading| if reading == "ライト" { vec!["💡".to_string()] } else { Vec::new() });
    let mut c = Composer::new(WordsEngine { has_words: true, ..WordsEngine::default() }, lexicon);
    let pick = |c: &mut WordsComposer, text: &str| {
        c.push_input("raito", "ライト", "");
        c.begin_conversion();
        let index = texts_of(c).iter().position(|t| t == text).unwrap_or_else(|| panic!("{text} が候補にない"));
        assert!(c.select_candidate(index));
        c.commit()
    };
    assert_eq!(pick(&mut c, "light").tail, None, "英単語");
    assert_eq!(pick(&mut c, "💡").tail, None, "絵文字");
    assert_eq!(pick(&mut c, "変ライト").tail, Some(Tail::after(Rcid(100))));
}

fn texts_of(c: &WordsComposer) -> Vec<String> {
    c.candidates().iter().map(|x| x.text.clone()).collect()
}

#[test]
fn 英字が続く確定と未確定のローマ字が続く確定には連接idを付けない() {
    let mut c = words_composer();
    type_sensei(&mut c);
    c.push_literal("X");
    assert_eq!(c.commit_preview(), "先生X");
    assert_eq!(c.commit().tail, None, "かな変換のあとに英字");
    let mut c = words_composer();
    type_sensei(&mut c);
    c.type_romaji("k");
    assert_eq!(c.commit_preview(), "先生k");
    assert_eq!(c.commit().tail, None, "未確定のローマ字");
    let mut c = words_composer();
    c.push_literal("X");
    type_sensei(&mut c);
    assert_eq!(c.commit().tail, None, "英字の区切りがある組成");
    let mut c = space_mode_composer();
    c.push_literal("X");
    type_sensei(&mut c);
    assert!(c.begin_conversion());
    assert_eq!(c.display(), "X先生");
    assert_eq!(c.commit().tail, None, "英字の区切りがある組成の変換候補");
}

#[test]
fn 矢印を含む読みの候補は表記が確定の文字列と食い違うので連接idを付けない() {
    let mut c = space_mode_composer();
    type_units(&mut c, &[("se", "せ"), ("->", "->")]);
    assert!(c.begin_conversion());
    assert_eq!(c.display(), "変せ->", "前提: engine には > で渡し、候補の > を -> に戻す");
    assert_eq!(c.commit().tail, None);
}

#[test]
fn engineが語を持たないと連接idは返さない() {
    let mut c = Composer::new(WordsEngine::default(), FakeLexicon::default());
    type_sensei(&mut c);
    c.begin_conversion();
    assert_eq!(c.commit().tail, None);
}

#[test]
fn 句読点や括弧で終わる確定には連接idを付けず_語で終わる確定には付ける() {
    let word_ends: [&[(&str, &str)]; 3] = [
        &[("se", "せ"), ("n", "ん"), ("se", "せ"), ("i", "い")],
        &[("se", "せ"), ("n", "ん"), ("se", "せ"), ("i", "い"), ("ha", "は")],
        &[("pu", "ぷ"), ("ri", "り"), ("n", "ん"), ("ta", "た"), ("-", "ー")],
    ];
    let mark_ends = ["。", "、", "？", "！", "」", "』", "・", ")", "1"];
    for live in [false, true] {
        let committed = |units: &[(&str, &str)]| {
            let mut c = if live { words_composer() } else { space_mode_composer() };
            type_units(&mut c, units);
            if !live {
                assert!(c.begin_conversion());
            }
            c.commit()
        };
        for units in word_ends {
            let done = committed(units);
            assert!(done.tail.is_some(), "live={live} {}: 漢字・かな・カタカナ (長音を含む) で終わる確定", done.text);
        }
        for mark in mark_ends {
            let units: Vec<(&str, &str)> = word_ends[0].iter().copied().chain([(".", mark)]).collect();
            let done = committed(&units);
            assert!(done.text.ends_with(mark), "前提: 確定は {mark} で終わる ({})", done.text);
            assert_eq!(done.tail, None, "live={live} {}: 語で終わらない確定は文頭から変換させる", done.text);
        }
    }
}

fn after_head_of(c: &WordsComposer) -> Vec<String> {
    c.engine.after_head.borrow().clone()
}

fn converted_of(c: &WordsComposer) -> Vec<String> {
    c.engine.converted.borrow().clone()
}

#[test]
fn 組成の先頭の読みは_convertで変換する() {
    let mut c = words_composer();
    type_sensei(&mut c);
    assert_eq!(after_head_of(&c), Vec::<String>::new());
    c.push_literal("T");
    assert_eq!(c.display(), "先生T");
    assert_eq!(after_head_of(&c), Vec::<String>::new(), "かなのあとの英字は、かな部分が先頭のまま");
    let mut c = space_mode_composer();
    type_sensei(&mut c);
    assert!(c.begin_conversion());
    assert_eq!(after_head_of(&c), Vec::<String>::new());
}

#[test]
fn 英単語のあとの読みは_live表示でも確定でも_convert_after_headで変換する() {
    let split_composer = |live: bool| {
        let lexicon = FakeLexicon::default().with_english_word(|w| w == "artifact");
        let mut c = Composer::new(WordsEngine { has_words: true, ..WordsEngine::default() }, lexicon);
        c.set_live(live);
        for ch in "artifactnitou".chars() {
            c.type_romaji(&ch.to_string());
        }
        c
    };
    let via_head = |c: &WordsComposer| {
        let all = |log: Vec<String>| log.iter().filter(|r| *r == "にとう").count();
        (all(after_head_of(c)), all(converted_of(c)))
    };
    let c = split_composer(true);
    assert_eq!(c.preedit(), "artifact変にとう", "前提: 英語分割が見えている");
    let (after_head, all) = via_head(&c);
    assert!(after_head > 0 && after_head == all, "live: {:?} {:?}", after_head_of(&c), converted_of(&c));
    let mut c = split_composer(false);
    c.flush_romaji();
    assert_eq!(c.phase(), Phase::Mixed);
    let (after_head, all) = via_head(&c);
    assert!(after_head > 0 && after_head == all, "確定: {:?} {:?}", after_head_of(&c), converted_of(&c));
}

fn english_head_of(c: &WordsComposer) -> Vec<String> {
    c.engine.english_head.borrow().clone()
}

#[test]
fn 英単語の直後から始まる読みは_convert_after_english_headで変換する() {
    let split_composer = |live: bool| {
        let lexicon = FakeLexicon::default().with_english_word(|w| w == "artifact");
        let mut c = Composer::new(WordsEngine { has_words: true, ..WordsEngine::default() }, lexicon);
        c.set_live(live);
        for ch in "artifactnitou".chars() {
            c.type_romaji(&ch.to_string());
        }
        c
    };
    let c = split_composer(true);
    assert_eq!(english_head_of(&c).last().map(String::as_str), Some("にとう"), "live: {:?}", english_head_of(&c));
    assert_eq!(english_head_of(&c), after_head_of(&c), "英単語のあとの変換は全部 convert_after_english_head");
    let mut c = split_composer(false);
    c.flush_romaji();
    assert_eq!(c.phase(), Phase::Mixed);
    assert_eq!(english_head_of(&c).last().map(String::as_str), Some("にとう"), "確定: {:?}", english_head_of(&c));
    let mut c = space_mode_composer();
    c.push_literal("X");
    type_sensei(&mut c);
    assert!(c.begin_conversion());
    assert_eq!(english_head_of(&c).last().map(String::as_str), Some("せんせい"), "先頭の英字のあと");
}

#[test]
fn 英単語のあとでない読みは_convert_after_english_headを使わない() {
    let mut c = words_composer();
    type_sensei(&mut c);
    assert_eq!(english_head_of(&c), Vec::<String>::new(), "組成の先頭");
    let mut c = pinned_sensei();
    type_kou(&mut c);
    assert!(!after_head_of(&c).is_empty(), "前提: 固定のあとは after_head");
    assert_eq!(english_head_of(&c), Vec::<String>::new(), "固定した語のあと");
    let mut c = space_mode_composer();
    c.push_literal("X");
    c.push_literal("Y");
    type_sensei(&mut c);
    assert!(c.begin_conversion());
    assert_eq!(english_head_of(&c), Vec::<String>::new(), "読みが英字で始まる (直後がかなではない)");
}

#[test]
fn 大文字で始めた英字のあとの読みは_convert_after_headで変換する() {
    let mut c = space_mode_composer();
    c.push_literal("X");
    type_sensei(&mut c);
    assert!(c.begin_conversion());
    assert_eq!(c.display(), "X先生");
    assert_eq!(after_head_of(&c).last().map(String::as_str), Some("せんせい"));
    assert_eq!(after_head_of(&c), converted_of(&c), "先頭の英字のあとの変換は全部 after_head");
}

#[test]
fn 固定した語のあとの残りの読みは_convert_after_headで変換し_固定を外した読み全体は_convertで変換する() {
    let mut c = pinned_sensei();
    c.engine.converted.borrow_mut().clear();
    c.engine.after_head.borrow_mut().clear();
    type_kou(&mut c);
    assert_eq!(after_head_of(&c), ["こ", "こう"]);
    assert_eq!(converted_of(&c), ["こ", "こう"], "残りの変換は全部 after_head");
    c.engine.converted.borrow_mut().clear();
    c.engine.after_head.borrow_mut().clear();
    assert!(c.begin_conversion());
    assert_eq!(converted_of(&c), ["せんせいこう"], "固定を外すと読み全体が組成の先頭");
    assert_eq!(after_head_of(&c), Vec::<String>::new());
}

// 大文字だけの略語 (2 文字以上) のあとに助詞などで始まる小文字が続き、最後までかなにしきれるときは、略語を英語の頭、続きを日本語として扱う。

type AcronymComposer = Composer<MockEngine, FakeLexicon>;

fn acronym_composer(live: bool) -> (AcronymComposer, Log) {
    let lexicon = FakeLexicon::default()
        .with_english_word(|w| matches!(w, "mode" | "node" | "today" | "token" | "tool" | "demo" | "made" | "site" | "kara" | "tomo" | "toka" | "rust" | "github" | "note" | "model" | "more"));
    acronym_composer_with(live, lexicon)
}

/// `acronym_composer` に、数字を含む語 (Vue3) の英字の部分が知られた語になる語彙 (開発用語 vue ipv6 oauth k8s、英単語 python windows rails tokyo web win) を足したもの。
fn versioned_composer(live: bool) -> (AcronymComposer, Log) {
    let lexicon = FakeLexicon::default()
        .with_english_word(|w| matches!(w, "mode" | "node" | "today" | "token" | "tool" | "demo" | "made" | "site" | "kara" | "tomo" | "toka" | "rust" | "github" | "note" | "model" | "more" | "python" | "windows" | "rails" | "tokyo" | "web" | "win" | "phase" | "area"))
        .with_dev_word(|w| matches!(w, "vue" | "ipv6" | "oauth" | "k8s"));
    acronym_composer_with(live, lexicon)
}

fn acronym_composer_with(live: bool, lexicon: FakeLexicon) -> (AcronymComposer, Log) {
    let log = Log::default();
    let table = [
        ("きょうは", "今日は"),
        ("です", "です"),
        ("も", "も"),
        ("を", "を"),
        ("をたたく", "を叩く"),
        ("をもっていって", "を持っていって"),
        ("を3かいよぶ", "を3回呼ぶ"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), vec![v.to_string()]))
    .collect();
    let engine = MockEngine { log: log.clone(), table };
    let mut c = Composer::new(engine, lexicon);
    c.set_live(live);
    (c, log)
}

/// Session と同じ振り分けで打つ: 大文字は flush してから英字、Literal / Mixed の間の小文字は英字の続き、それ以外の小文字はローマ字。
fn type_cased(c: &mut AcronymComposer, keys: &str) {
    for ch in keys.chars() {
        let text = ch.to_string();
        if ch.is_ascii_uppercase() {
            c.flush_romaji();
            c.push_literal(&text);
        } else if matches!(c.phase(), Phase::Literal | Phase::Mixed) {
            c.push_literal(&text);
        } else {
            c.type_romaji(&text);
        }
    }
}

fn assert_acronym_wysiwyg(c: &AcronymComposer) {
    assert_eq!(c.preedit(), c.commit_preview(), "raw={}", c.raw());
}

#[test]
fn 略語のあとの助詞はかなになり_文頭でもかなのあとでも同じ() {
    for (keys, shown) in [
        ("URLmo", "URLも"),
        ("PCwo", "PCを"),
        ("PRno", "PRの"),
        ("APIwotataku", "APIをたたく"),
        ("kyouhaPRdesu", "きょうはPRです"),
    ] {
        let (mut c, _) = acronym_composer(false);
        type_cased(&mut c, keys);
        assert_eq!(c.phase(), Phase::Mixed, "{keys}");
        assert_eq!(c.preedit(), shown, "{keys}");
        assert_acronym_wysiwyg(&c);
        assert_eq!(commit_text(&mut c), shown, "{keys}");
    }
}

#[test]
fn 略語のあとの打鍵は途中のどこでも表示と確定が一致する() {
    for keys in ["URLmo", "PCwomotteitte", "kyouhaPRdesu", "APIwotataku", "URLmok", "URLmon", "PCmode", "USAtoday", "XMLnode"] {
        for live in [false, true] {
            let (mut c, _) = acronym_composer(live);
            let mut typed = String::new();
            for ch in keys.chars() {
                typed.push(ch);
                type_cased(&mut c, &ch.to_string());
                assert_acronym_wysiwyg(&c);
                assert_eq!(c.raw(), typed);
            }
        }
    }
}

#[test]
fn 略語のあとが英単語や助詞で始まらない続きなら最後まで英字のまま() {
    for keys in [
        "PCmode", "USAtoday", "APItoken", "APItool", "DBname", "URLs", "APIs", "IDs", "HTTPserver", "JSONdata", "UIkit", "OSname",
        "PDFdocument", "CSVfile", "XMLnode", "IOerror", "GPUmemory",
    ] {
        for live in [false, true] {
            let (mut c, _) = acronym_composer(live);
            type_cased(&mut c, keys);
            assert_eq!(c.preedit(), keys, "{keys} live={live}");
            assert_acronym_wysiwyg(&c);
            assert_eq!(commit_text(&mut c), keys, "{keys} live={live}");
        }
    }
}

#[test]
fn 続きが英単語の途中の間は略語のあとでもかな表示で_打ち終えると英字になる() {
    for (keys, shown) in [("USAtod", "USAとd"), ("USAtoda", "USAとだ"), ("PCmod", "PCもd"), ("XMLnod", "XMLのd"), ("PCmode", "PCmode")] {
        let (mut c, _) = acronym_composer(false);
        type_cased(&mut c, keys);
        assert_eq!(c.preedit(), shown);
        assert_acronym_wysiwyg(&c);
    }
}

#[test]
fn 英単語でもある助詞の組み合わせは略語のあとでかなになる() {
    for (keys, shown) in [
        ("PCdemo", "PCでも"),
        ("PCmade", "PCまで"),
        ("PCsite", "PCして"),
        ("URLkara", "URLから"),
        ("PCtomo", "PCとも"),
        ("PCtoka", "PCとか"),
        ("URLmon", "URLもん"),
    ] {
        for live in [false, true] {
            let (mut c, _) = acronym_composer(live);
            type_cased(&mut c, keys);
            // 続きが 2 かな以下なので live でもひらがなのまま。
            assert_eq!(c.preedit(), shown, "{keys} live={live}");
            assert_acronym_wysiwyg(&c);
        }
    }
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "PCdemo");
    assert!(c.begin_conversion(), "Space で変換に入る");
}

/// 略語のあとの名詞のテスト用: 見出しは `headwords`、encode は辞書にないが encoder の途中。
fn acronym_noun_composer(live: bool) -> AcronymComposer {
    let (mut c, log) = acronym_composer(live);
    log.headwords.borrow_mut().extend(["さくせい", "せつぞく", "かんきょう", "えんこ", "めもり"].map(String::from));
    c.lexicon = FakeLexicon::default().with_english_word(|w| matches!(w, "mode" | "token" | "memory")).with_english_prefix(|w| "encoder".starts_with(w));
    c
}

#[test]
fn 略語のあとが辞書の名詞なら助詞がなくても略語と日本語に分ける() {
    for (keys, shown) in [("PRsakusei", "PRさくせい"), ("DBsetuzoku", "DBせつぞく"), ("CIkankyou", "CIかんきょう"), ("kyouhaPRsakusei", "きょうはPRさくせい"), ("PRsakuseiwo", "PRさくせいを")] {
        for live in [false, true] {
            let mut c = acronym_noun_composer(live);
            let mut typed = String::new();
            for ch in keys.chars() {
                typed.push(ch);
                type_cased(&mut c, &ch.to_string());
                assert_acronym_wysiwyg(&c);
                assert_eq!(c.raw(), typed);
            }
            if !live {
                assert_eq!(c.preedit(), shown, "{keys}");
            }
            assert_eq!(c.phase(), Phase::Mixed, "{keys} live={live}");
        }
    }
}

#[test]
fn 略語のあとの名詞は見出しになるまでは英字のまま_消すと打鍵のとおり判定し直す() {
    for live in [false, true] {
        let mut c = acronym_noun_composer(live);
        for (n, prefix) in ["CIkank", "CIkanky", "CIkankyo"].iter().enumerate() {
            let mut fresh = acronym_noun_composer(live);
            type_cased(&mut fresh, prefix);
            assert_eq!(fresh.preedit(), *prefix, "{n}");
            assert_acronym_wysiwyg(&fresh);
        }
        type_cased(&mut c, "CIkankyou");
        assert_eq!(c.phase(), Phase::Mixed);
        assert!(c.backspace());
        assert_eq!(c.preedit(), "CIkankyo", "見出しでなくなれば英字に戻る");
        assert_acronym_wysiwyg(&c);
        type_cased(&mut c, "u");
        assert_eq!(c.phase(), Phase::Mixed);
        assert_acronym_wysiwyg(&c);
    }
}

#[test]
fn 略語のあとが英単語や英単語の綴りなら名詞と助詞に読めても英字のまま() {
    for keys in ["URLencode", "URLencoded", "GPUmemory", "PCmode", "APItoken"] {
        for live in [false, true] {
            let mut c = acronym_noun_composer(live);
            type_cased(&mut c, keys);
            assert_eq!(c.preedit(), keys, "{keys} live={live}");
            assert_acronym_wysiwyg(&c);
            assert_eq!(commit_text(&mut c), keys, "{keys} live={live}");
        }
    }
}

#[test]
fn 数字を含む略語のあとの助詞はかなになり_途中でも表示と確定が一致する() {
    for (keys, shown) in [("G7no", "G7の"), ("MP3de", "MP3で"), ("EC2wo", "EC2を"), ("H2Owo", "H2Oを"), ("kyouhaG7no", "きょうはG7の")] {
        for live in [false, true] {
            let (mut c, _) = acronym_composer(live);
            let mut typed = String::new();
            for ch in keys.chars() {
                typed.push(ch);
                type_cased_digits(&mut c, &ch.to_string());
                assert_acronym_wysiwyg(&c);
                assert_eq!(c.raw(), typed);
            }
            assert_eq!(c.phase(), Phase::Mixed, "{keys} live={live}");
            if !live {
                assert_eq!(c.preedit(), shown, "{keys}");
                assert_eq!(commit_text(&mut c), shown, "{keys}");
            }
        }
    }
}

/// `type_cased` に数字を足したもの: Literal / Mixed の間の数字は英字の続き、それ以外ではローマ字側 (かな) の数字。
/// ただし頭 + かな (Mixed でかなで終わる) の続きの数字は、Session と同じにかなの続き (`digit_continues_kana`)。
fn type_cased_digits(c: &mut AcronymComposer, keys: &str) {
    for ch in keys.chars() {
        if ch.is_ascii_digit() && matches!(c.phase(), Phase::Literal | Phase::Mixed) && !c.digit_continues_kana() {
            c.push_literal(&ch.to_string());
        } else if ch.is_ascii_digit() {
            c.flush_romaji();
            c.type_text(&ch.to_string());
        } else {
            type_cased(c, &ch.to_string());
        }
    }
}

#[test]
fn 数字を含む略語でも数字で始まる頭や小文字まじりと英単語の続きは英字のまま() {
    for keys in ["S3bucket", "UTF8mb4", "B2", "R2D2", "MP3mode", "Vue3note", "Phase2starts", "Area51", "Mac2024model", "IPv6only", "Windows11Pro", "Python3.12", "Ec2instance", "Foo2wo", "Xyzzy3ni"] {
        for live in [false, true] {
            let (mut c, _) = versioned_composer(live);
            type_cased_digits(&mut c, keys);
            assert_eq!(c.preedit(), keys, "{keys} live={live}");
            assert_acronym_wysiwyg(&c);
        }
    }
}

// 大文字で始まり数字を含む語 (Vue3, IPv6, Windows11) のあとの助詞は、略語 (G7) と同じにかなになる。語の綴りが既知かは見ない: 数字が頭の終わりを示す。
#[test]
fn 数字を含む大文字始まりの語のあとの助詞はかなになり_途中でも表示と確定が一致する() {
    for (keys, shown) in [
        ("Vue3wo", "Vue3を"),
        ("IPv6ni", "IPv6に"),
        ("Python3de", "Python3で"),
        ("Windows11no", "Windows11の"),
        ("Rails7ga", "Rails7が"),
        ("OAuth2desu", "OAuth2です"),
        ("K8sni", "K8sに"),
        ("Vue3wotukau", "Vue3をつかう"),
        ("kyouhaVue3wo", "きょうはVue3を"),
        ("Tokyo2020no", "Tokyo2020の"),
    ] {
        for live in [false, true] {
            let (mut c, _) = versioned_composer(live);
            let mut typed = String::new();
            for ch in keys.chars() {
                typed.push(ch);
                type_cased_digits(&mut c, &ch.to_string());
                assert_acronym_wysiwyg(&c);
                assert_eq!(c.raw(), typed);
            }
            assert_eq!(c.phase(), Phase::Mixed, "{keys} live={live}");
            if !live {
                assert_eq!(c.preedit(), shown, "{keys}");
                assert_eq!(commit_text(&mut c), shown, "{keys}");
            }
        }
    }
}

#[test]
fn 数字を含む大文字始まりの語のあとを消すと_打ち直したときと同じになる() {
    for (keys, deleted, straight) in [("Vue3wotukau", 3, "Vue3wotu"), ("Vue3wo", 1, "Vue3w"), ("Vue3wo", 2, "Vue3"), ("K8sni", 1, "K8sn"), ("K8sni", 2, "K8s"), ("kyouhaIPv6ni", 2, "kyouhaIPv6")] {
        let (mut c, _) = versioned_composer(false);
        type_cased_digits(&mut c, keys);
        for _ in 0..deleted {
            assert!(c.backspace());
        }
        let (mut d, _) = versioned_composer(false);
        type_cased_digits(&mut d, straight);
        assert_eq!(c.preedit(), d.preedit(), "{keys} -{deleted}");
        assert_eq!(c.raw(), straight, "{keys} -{deleted}");
        assert_acronym_wysiwyg(&c);
    }
}

/// 数字を確定した直後 (engine の文脈の末尾が数字) の組成に、Session と同じ振り分けで打つ。
fn typed_cased_after_digits(keys: &str, live: bool) -> AcronymComposer {
    let (mut c, log) = acronym_composer(live);
    *log.digits_precede.borrow_mut() = true;
    type_cased_digits(&mut c, keys);
    c
}

// 数字のあとの単位 (大文字 1 文字、GB, Hz) は頭になり、助詞が続けばかなになる。確定済みの数字のあとも、組成の中の数字のあとも同じ。
#[test]
fn 数字のあとの大文字の単位のあとの助詞はかなになる() {
    for (keys, shown) in [
        ("GBno", "GBの"),
        ("Hzno", "Hzの"),
        ("Gbni", "Gbに"),
        ("Wno", "Wの"),
        ("Kwo", "Kを"),
        ("Gga", "Gが"),
        ("Dno", "Dの"),
        ("Vdesu", "Vです"),
    ] {
        for live in [false, true] {
            let mut c = typed_cased_after_digits(keys, live);
            assert_acronym_wysiwyg(&c);
            assert_eq!(c.phase(), Phase::Mixed, "{keys} live={live}");
            if !live {
                assert_eq!(c.preedit(), shown, "{keys}");
                assert_eq!(commit_text(&mut c), shown, "{keys}");
            }
        }
    }
    for (keys, shown) in [("kyouha16GBno", "きょうは16GBの"), ("kyouha16Hzno", "きょうは16Hzの"), ("kyouha4Kwo", "きょうは4Kを"), ("kyouha16Wni", "きょうは16Wに")] {
        let (mut c, _) = acronym_composer(false);
        let mut typed = String::new();
        for ch in keys.chars() {
            typed.push(ch);
            type_cased_digits(&mut c, &ch.to_string());
            assert_acronym_wysiwyg(&c);
        }
        assert_eq!(c.preedit(), shown, "{keys}");
        assert_eq!(commit_text(&mut c), shown, "{keys}");
    }
}

// 数字のあとでも、語として知られた頭の大文字で始まる語 (3Rustde) は、大文字で始まる語の規則のまま。単位 (K, W) の読みは、その規則が切らないときだけ。
#[test]
fn 数字のあとの大文字で始まる語は_知られた頭ならその規則が先() {
    for (keys, shown) in [("Rustde", "Rustで"), ("GitHubwo", "GitHubを"), ("Rustden", "Rustでん"), ("Rustde3kaiyobu", "Rustで3かいよぶ")] {
        for live in [false, true] {
            let mut c = typed_cased_after_digits(keys, live);
            assert_acronym_wysiwyg(&c);
            if !live {
                assert_eq!(c.preedit(), shown, "{keys}");
                assert_eq!(commit_text(&mut c), shown, "{keys}");
            }
        }
    }
    // 打ち直しも同じ: Backspace はかなを 1 文字ずつ消す。
    let mut c = typed_cased_after_digits("Rustde", false);
    assert!(c.backspace());
    assert_eq!(c.preedit(), "Rust");
}

// 数字のない大文字 1 文字 (K, W) は大文字で始まる語の 1 文字目のままで、数字のあとでも、単位でない頭 (1OS) や数字で終わる略語 (7G7) は手前のかなを理由に頭にしない。
// 続きが英単語 (model, more) なら、単位のあとでも切らない。
#[test]
fn 数字のない大文字や単位でない頭と英単語の続きは今までどおり() {
    for (keys, shown) in [
        ("Kwo", "Kwo"),
        ("Wno", "Wno"),
        ("kyouhaKwo", "きょうはKwo"),
        ("kyouha1OSde", "きょうは1OSde"),
        ("kyou7G7no", "きょう7G7no"),
        ("kyouha16Dmodel", "きょうは16Dmodel"),
        ("kyouha16Gmore", "きょうは16Gmore"),
    ] {
        let (mut c, _) = acronym_composer(false);
        type_cased_digits(&mut c, keys);
        assert_eq!(c.preedit(), shown, "{keys}");
        assert_acronym_wysiwyg(&c);
    }
}

#[test]
fn 数字のあとの単位のあとを消すと_打ち直したときと同じになる() {
    for (keys, deleted, straight) in [("Hzno", 1, "Hzn"), ("Hzno", 2, "Hz"), ("Wno", 1, "Wn"), ("GBno", 2, "GB")] {
        let mut c = typed_cased_after_digits(keys, false);
        for _ in 0..deleted {
            assert!(c.backspace());
        }
        let d = typed_cased_after_digits(straight, false);
        assert_eq!(c.preedit(), d.preedit(), "{keys} -{deleted}");
        assert_eq!(c.raw(), straight, "{keys} -{deleted}");
        assert_acronym_wysiwyg(&c);
    }
}

// 頭 (英単語・略語・大文字で始まる語) + 助詞のあとの数字は、かなだけの組成と同じにかなの続き。数字のあとの小文字もローマ字としてかなになる。

#[test]
fn 頭と助詞のあとの数字とその続きは_かなだけの組成と同じにかなになる() {
    for (keys, shown) in [
        ("APIwo3kaiyobu", "APIを3かいよぶ"),
        ("URLmo3mai", "URLも3まい"),
        ("Rustde3kaiyobu", "Rustで3かいよぶ"),
        ("kyouhaPRdesu2kai", "きょうはPRです2かい"),
        ("APIwo10kai", "APIを10かい"),
        ("APIwo2026nen", "APIを2026ねん"),
    ] {
        let mut typed = String::new();
        for ch in keys.chars() {
            typed.push(ch);
            let (mut c, _) = acronym_composer(false);
            type_cased_digits(&mut c, &typed);
            assert_acronym_wysiwyg(&c);
        }
        let (mut c, _) = acronym_composer(false);
        type_cased_digits(&mut c, keys);
        assert_eq!(c.preedit(), shown, "{keys}");
        assert_eq!(commit_text(&mut c), shown, "{keys}");
    }
}

#[test]
fn live変換中は頭と助詞のあとの数字の続きも_かなだけの組成と同じに変換する() {
    let (mut c, _) = acronym_composer(true);
    type_cased_digits(&mut c, "APIwo3kaiyobu");
    assert_eq!(c.preedit(), "APIを3回呼ぶ");
    assert_acronym_wysiwyg(&c);
    assert_eq!(commit_text(&mut c), "APIを3回呼ぶ");
}

#[test]
fn 頭と助詞のあとの数字とその続きを1単位ずつ消すと_まっすぐ打った結果と同じになり_続きを打ち直せる() {
    for live in [false, true] {
        for (keys, back, kept) in [
            ("APIwo3", 1, "APIwo"),
            ("APIwo3kaiyobu", 1, "APIwo3kaiyo"),
            ("APIwo3kaiyobu", 2, "APIwo3kai"),
            ("APIwo3kaiyobu", 4, "APIwo3"),
            ("APIwo3kaiyobu", 5, "APIwo"),
            ("Rustde3kaiyobu", 2, "Rustde3kai"),
            ("Rustde3ka", 2, "Rustde"),
            ("APIwo10", 1, "APIwo1"),
            ("APIwo10kai", 2, "APIwo10"),
            ("APIwo10kai", 3, "APIwo1"),
            ("kyouhaAPIwo3kaiyobu", 3, "kyouhaAPIwo3ka"),
        ] {
            let (mut c, _) = acronym_composer(live);
            type_cased_digits(&mut c, keys);
            for _ in 0..back {
                assert!(c.backspace());
            }
            let (mut d, _) = acronym_composer(live);
            type_cased_digits(&mut d, kept);
            assert_eq!(c.preedit(), d.preedit(), "{keys} -{back} live={live}");
            assert_eq!(c.phase(), d.phase(), "{keys} -{back} live={live}");
            assert_eq!(c.commit_preview(), d.commit_preview(), "{keys} -{back} live={live}");
            // 消した続きを打ち直すと、まっすぐ打った結果と同じ。
            type_cased_digits(&mut c, &keys[kept.len()..]);
            let (mut e, _) = acronym_composer(live);
            type_cased_digits(&mut e, keys);
            assert_eq!(c.preedit(), e.preedit(), "{keys} -{back} retyped live={live}");
            assert_eq!(c.commit_preview(), e.commit_preview(), "{keys} -{back} retyped live={live}");
            assert_acronym_wysiwyg(&c);
        }
    }
}

/// `type_cased_digits` に、かなの続きの記号 (`.` `,` `:` `/` `-`) を足したもの。
fn type_cased_symbols(c: &mut AcronymComposer, keys: &str) {
    for ch in keys.chars() {
        if matches!(ch, '.' | ',' | ':' | '/' | '-') {
            c.flush_romaji();
            c.type_text(&ch.to_string());
        } else {
            type_cased_digits(c, &ch.to_string());
        }
    }
}

#[test]
fn 数字と数字のあいだの記号は_打ったままの半角に戻り_かなだけの組成でも頭のあとでも同じ() {
    for (keys, shown) in [
        ("kyouha3.5", "きょうは3.5"),
        ("APIwo3.5", "APIを3.5"),
        ("kyouha1,000", "きょうは1,000"),
        ("APIwo1,000", "APIを1,000"),
        ("kyouha3:00", "きょうは3:00"),
        ("APIwo3:00", "APIを3:00"),
        ("kyouha3.5.2", "きょうは3.5.2"),
        // 数字が続かない記号は和文のまま。
        ("kyouha3.", "きょうは3。"),
        ("APIwo3.", "APIを3。"),
        ("kyouha3.sore", "きょうは3。それ"),
        ("kyouha3/4", "きょうは3/4"),
        ("APIwo3-4", "APIを3-4"),
        ("kyouha1-3", "きょうは1-3"),
        ("kyouha3-ban", "きょうは3ーばん"),
        ("kyouha.5", "きょうは。5"),
    ] {
        for live in [false, true] {
            let (mut c, _) = acronym_composer(live);
            type_cased_symbols(&mut c, keys);
            if !live {
                assert_eq!(c.preedit(), shown, "{keys}");
            }
            assert_acronym_wysiwyg(&c);
        }
    }
}

#[test]
fn 半角に戻した記号の数字を消すと_打ち直したときと同じ和文に戻る() {
    for (keys, back, kept) in [("kyouha3.5", 1, "kyouha3."), ("APIwo3.5", 1, "APIwo3."), ("APIwo3:00", 2, "APIwo3:"), ("APIwo1,000", 3, "APIwo1,"), ("APIwo1-3", 1, "APIwo1-"), ("kyouha3/4", 1, "kyouha3/")] {
        let (mut c, _) = acronym_composer(false);
        type_cased_symbols(&mut c, keys);
        for _ in 0..back {
            assert!(c.backspace());
        }
        let (mut d, _) = acronym_composer(false);
        type_cased_symbols(&mut d, kept);
        assert_eq!(c.preedit(), d.preedit(), "{keys} -{back}");
        type_cased_symbols(&mut c, &keys[kept.len()..]);
        let (mut e, _) = acronym_composer(false);
        type_cased_symbols(&mut e, keys);
        assert_eq!(c.preedit(), e.preedit(), "{keys} retyped");
    }
}

#[test]
fn 助詞の続きは途中のどの打鍵でも英字に戻らない() {
    for live in [false, true] {
        let (mut c, _) = acronym_composer(live);
        type_cased(&mut c, "PCwo");
        for ch in "motteitte".chars() {
            type_cased(&mut c, &ch.to_string());
            assert!(c.preedit().starts_with("PCを"), "{}", c.preedit());
        }
    }
}

#[test]
fn 英字のあとの大文字と大文字1文字のあとは英字のまま() {
    for keys in ["kyouTokyo", "IPhonewo", "Xwo", "TokyoURLmo"] {
        let (mut c, _) = acronym_composer(false);
        type_cased(&mut c, keys);
        assert!(!c.preedit().chars().any(|ch| matches!(ch, 'を' | 'に' | 'も')), "{keys}: {}", c.preedit());
    }
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "kyouTokyo");
    assert_eq!(c.preedit(), "きょうTokyo");
}

#[test]
fn 大文字で始まる語は語として知られた頭を小文字の英語分割が切るときだけ助詞をかなにする() {
    for (keys, shown) in [("Rustde", "Rustで"), ("GitHubwo", "GitHubを"), ("Rustden", "Rustでん"), ("Made", "Made"), ("Rustdesk", "Rustdesk"), ("Tokyode", "Tokyode")] {
        for live in [false, true] {
            let (mut c, _) = acronym_composer(live);
            type_cased(&mut c, keys);
            assert_eq!(c.preedit(), shown, "{keys} live={live}");
            assert_acronym_wysiwyg(&c);
        }
    }
}

#[test]
fn 大文字で始まる語のかなは小文字の英語分割と同じに_1_文字ずつ消える() {
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "Rustwo");
    assert_eq!(c.preedit(), "Rustを");
    assert!(c.backspace());
    assert_eq!(c.preedit(), "Rust");
    assert_acronym_wysiwyg(&c);
    type_cased(&mut c, "de");
    assert_eq!(c.preedit(), "Rustで");
}

#[test]
fn 大文字で始まる語の手前のかなは略語と同じに扱う() {
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "kyouhaRustwo");
    assert_eq!(c.preedit(), "きょうはRustを");
    assert_acronym_wysiwyg(&c);
    for (keys, shown) in [("iRustde", "いRustで"), ("kaRustde", "かRustで")] {
        let (mut c, _) = acronym_composer(false);
        type_cased(&mut c, keys);
        assert_eq!(c.preedit(), shown, "{keys}");
    }
}

#[test]
fn 略語のあとの小文字を消すと打鍵のとおり判定し直す() {
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "URLmo");
    assert!(c.backspace());
    assert_eq!(c.preedit(), "URLm");
    assert_eq!(c.phase(), Phase::Literal);
    assert_acronym_wysiwyg(&c);
    type_cased(&mut c, "o");
    assert_eq!(c.preedit(), "URLも");
    type_cased(&mut c, "te");
    assert_eq!(c.preedit(), "URLもて");
    assert!(c.backspace());
    assert!(c.backspace());
    assert_eq!(c.preedit(), "URLも");
    assert!(c.backspace());
    assert!(c.backspace());
    assert_eq!(c.preedit(), "URL");
    assert!(c.backspace());
    assert!(c.backspace());
    assert!(c.backspace());
    assert!(c.is_empty());
}

#[test]
fn 略語のあとのかなに続けて大文字や数字や記号を打つと組み替えたかなの後ろに付く() {
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "URLmoD");
    assert_eq!(c.preedit(), "URLもD");
    assert_acronym_wysiwyg(&c);
    for key in ["1", "-"] {
        let (mut c, _) = acronym_composer(false);
        type_cased(&mut c, "URLmo");
        c.push_literal(key);
        assert_eq!(c.preedit(), format!("URLも{key}"));
        assert_acronym_wysiwyg(&c);
    }
}

#[test]
fn 組み替えたあとの2つ目の略語と助詞も組み替える() {
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "PCwoAPIdetataku");
    assert_eq!(c.preedit(), "PCをAPIでたたく");
    assert_acronym_wysiwyg(&c);
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "URLmoURLmo");
    assert_eq!(c.preedit(), "URLもURLも");
    assert_acronym_wysiwyg(&c);
}

fn pinned_kugi_acronym() -> Composer<WordsEngine, FakeLexicon> {
    let mut c = pinned_kugi();
    for (i, ch) in "PCwo".chars().enumerate() {
        let text = ch.to_string();
        if i < 2 {
            c.flush_romaji();
        }
        c.push_literal(&text);
    }
    c
}

#[test]
fn 固定のあとに略語と助詞を打っても固定を保つ() {
    let c = pinned_kugi_acronym();
    assert!(c.pin.is_some());
    // 続きが 2 かな以下なので live でもひらがなのまま。
    assert_eq!(c.preedit(), "釘を打PCを");
    assert_eq!(c.commit_preview(), "釘を打PCを");
}

#[test]
fn 固定のあとの略語と助詞を消すと固定を保ったまま打鍵のとおりに戻る() {
    let mut c = pinned_kugi_acronym();
    assert!(c.backspace());
    assert!(c.pin.is_some());
    assert_eq!(c.preedit(), "釘を打PCw");
    assert_eq!(c.commit_preview(), "釘を打PCw");
}

#[test]
fn 略語のあとの助詞のあとの日本語はそのまま続く() {
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "PCwomotteitte");
    assert_eq!(c.preedit(), "PCをもっていって");
    assert_acronym_wysiwyg(&c);
}

#[test]
fn 略語のあとの未確定のローマ字は小文字の英語分割と同じに残し_nだけはんになる() {
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "URLmok");
    assert_eq!(c.preedit(), "URLもk");
    assert_acronym_wysiwyg(&c);
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "URLmon");
    assert_eq!(c.preedit(), "URLもん");
    assert_acronym_wysiwyg(&c);
    type_cased(&mut c, "a");
    assert_eq!(c.preedit(), "URLもな");
}

#[test]
fn 略語のあとの助詞はスペースの候補になる() {
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "APIwotataku");
    assert!(c.begin_conversion());
    assert_eq!(c.display(), "APIを叩く");
    assert_eq!(texts(&c).first().copied(), Some("APIを叩く"));
    assert!(texts(&c).contains(&"APIwotataku"));
}

#[test]
fn live変換中は略語のあとのかな部分と手前のかなを変換して表示する() {
    let (mut c, _) = acronym_composer(true);
    type_cased(&mut c, "kyouhaPRdesu");
    assert_eq!(c.preedit(), "今日はPRです");
    assert_acronym_wysiwyg(&c);
    let (mut c, _) = acronym_composer(true);
    type_cased(&mut c, "PCwomotteitte");
    assert_eq!(c.preedit(), "PCを持っていって");
    assert_eq!(commit_text(&mut c), "PCを持っていって");
}

#[test]
fn 略語のあとの助詞に句読点が続くと和文になり_次のキーは確定してから始まる() {
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "URLmo");
    assert!(c.punct_continues_kana());
    c.type_text(",");
    assert_eq!(c.preedit(), "URLも、");
    assert!(c.closed_by_punct_after_english_head());
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "kyouhaPRdesu");
    c.type_text(".");
    assert_eq!(c.preedit(), "きょうはPRです。");
    assert!(c.closed_by_punct_after_english_head());
}

#[test]
fn live切り替えは略語のあとの候補を作り直す() {
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "kyouhaPRdesu");
    assert_eq!(c.preedit(), "きょうはPRです");
    c.set_live(true);
    assert_eq!(c.preedit(), "今日はPRです");
    c.set_live(false);
    assert_eq!(c.preedit(), "きょうはPRです");
    assert_acronym_wysiwyg(&c);
}

#[test]
fn 略語のあとの助詞の確定は略語だけを英字として返す() {
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "APIwotataku");
    let committed = c.commit();
    assert_eq!(committed.text, "APIをたたく");
    assert_eq!(committed.english, ["API"]);
    assert_eq!(committed.tail, None);
}

// 2 回目のレビューの指摘: 句読点のあとの Backspace、組み替えたあとの大文字・数字、複数形、かなにしきれなかった英字の直後、2 かな以下の続き、変換の回数。

/// type_cased に、`.` (和文の句読点)、`^` (Backspace)、`~` (live の切り替え) を足した打鍵。
fn type_ops(c: &mut AcronymComposer, ops: &str) {
    for ch in ops.chars() {
        match ch {
            '.' => {
                c.flush_romaji();
                assert!(c.punct_continues_kana(), "{}", c.preedit());
                c.type_text(".");
            }
            '^' => assert!(c.backspace()),
            '~' => {
                let live = c.is_live();
                c.set_live(!live);
            }
            _ => type_cased(c, &ch.to_string()),
        }
    }
}

/// ops を打った結果が、打鍵だけを直接打った結果 (live の設定は ops の終わりと同じ) と同じか。
fn assert_same_as_direct(ops: &str, direct: &str) {
    for start_live in [false, true] {
        let (mut c, _) = acronym_composer(start_live);
        type_ops(&mut c, ops);
        let (mut d, _) = acronym_composer(c.is_live());
        type_cased(&mut d, direct);
        assert_eq!(c.raw(), d.raw(), "{ops} live={start_live}");
        assert_eq!(c.preedit(), d.preedit(), "{ops} live={start_live}");
        assert_eq!(c.phase(), d.phase(), "{ops} live={start_live}");
        assert_acronym_wysiwyg(&c);
        assert_eq!(c.commit_preview(), d.commit_preview(), "{ops} live={start_live}");
    }
}

#[test]
fn 句読点のあとのbackspaceは同じ打鍵列を直接打ったときと同じになる() {
    assert_same_as_direct("URLmo.^", "URLmo");
    assert_same_as_direct("URLmo.^de^", "URLmod");
    assert_same_as_direct("URLmo.^de", "URLmode");
    assert_same_as_direct("URLmo.^^", "URLm");
    assert_same_as_direct("URLmo.^^o", "URLmo");
    assert_same_as_direct("kyouhaPRdesu.^^u", "kyouhaPRdesu");
    assert_same_as_direct("kyouhaPRdesu.^^", "kyouhaPRdes");
    assert_same_as_direct("URLmo.^de~", "URLmode");
    assert_same_as_direct("URLmo.^k~a", "URLmoka");
    assert_same_as_direct("kyouhaPRdesu.^k~a", "kyouhaPRdesuka");
}

#[test]
fn 固定のあとの略語に句読点を足して消しても固定を保つ() {
    let mut c = pinned_kugi_acronym();
    assert!(c.punct_continues_kana());
    c.type_text(".");
    assert!(c.backspace());
    assert!(c.pin.is_some());
    assert_eq!(c.preedit(), "釘を打PCを");
    assert!(c.backspace());
    assert!(c.pin.is_some());
    assert_eq!(c.preedit(), "釘を打PCw");
    assert_eq!(c.commit_preview(), "釘を打PCw");
}

#[test]
fn 組み替えたあとに大文字や数字を足しても手前の変換と固定を保つ() {
    let (mut c, _) = acronym_composer(true);
    type_cased(&mut c, "kyouhaPRdesu");
    assert_eq!(c.preedit(), "今日はPRです");
    type_cased(&mut c, "A");
    assert_eq!(c.preedit(), "今日はPRですA");
    assert_acronym_wysiwyg(&c);
    assert!(c.backspace());
    assert_eq!(c.preedit(), "今日はPRです");
    let (mut c, _) = acronym_composer(true);
    type_cased(&mut c, "kyouhaOKdesuPRmo");
    assert_eq!(c.preedit(), "今日はOKですPRも");
    assert_acronym_wysiwyg(&c);
    let mut c = pinned_kugi_acronym();
    c.push_literal("1");
    assert_eq!(c.preedit(), "釘を打PCを1");
    assert!(c.pin.is_some());
    assert_wysiwyg(&c);
    assert!(c.backspace());
    assert_eq!(c.preedit(), "釘を打PCを");
    assert!(c.pin.is_some());
}

#[test]
fn 組み替えたあとの小文字は手前の変換を保ったまま後ろに付く() {
    let (mut c, _) = acronym_composer(true);
    type_cased(&mut c, "kyouhaPRdesuA");
    type_cased(&mut c, "b");
    assert_eq!(c.preedit(), "今日はPRですAb");
    assert_acronym_wysiwyg(&c);
}

#[test]
fn 続きから末尾のsを除いたものが英単語でも切らない() {
    for keys in ["PCmodes", "XMLnodes", "APItokens", "APItools"] {
        for live in [false, true] {
            let (mut c, _) = acronym_composer(live);
            type_cased(&mut c, keys);
            assert_eq!(c.preedit(), keys, "{keys} live={live}");
            assert_acronym_wysiwyg(&c);
            assert_eq!(commit_text(&mut c), keys);
        }
    }
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "PCmodesu");
    assert_eq!(c.preedit(), "PCもです");
}

#[test]
fn かなにしきれなかった英字や数字の直後の大文字は略語にしない() {
    for (keys, shown) in [("macOSde", "まcOSde"), ("kOSde", "kOSde")] {
        let (mut c, _) = acronym_composer(false);
        type_cased(&mut c, keys);
        assert_eq!(c.preedit(), shown, "{keys}");
        assert_acronym_wysiwyg(&c);
    }
    let (mut c, _) = acronym_composer(false);
    c.type_text("1");
    type_cased(&mut c, "OSde");
    assert_eq!(c.preedit(), "1OSde");
    assert_acronym_wysiwyg(&c);
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "iOSde");
    assert_eq!(c.preedit(), "いOSで");
}

#[test]
fn live変換は略語のあとの続きが2かな以下ならひらがなのまま_スペースで変換できる() {
    let (mut c, _) = acronym_composer(true);
    type_cased(&mut c, "PCmade");
    assert_eq!(c.preedit(), "PCまで");
    assert_acronym_wysiwyg(&c);
    assert!(c.begin_conversion());
    assert!(c.candidates().iter().any(|x| x.text == "PCまでK1"), "{:?}", texts(&c));
    let (mut c, _) = acronym_composer(true);
    type_cased(&mut c, "URLmon");
    assert_eq!(c.preedit(), "URLもん");
    let (mut c, _) = acronym_composer(true);
    type_cased(&mut c, "PCwotataku");
    assert_eq!(c.preedit(), "PCを叩く");
}

#[test]
fn 略語の手前の変換は手前の読みが変わらない間は使い回す() {
    let (mut c, log) = acronym_composer(true);
    type_cased(&mut c, "kyouhaPC");
    let count = |log: &Log| log.converts.borrow().iter().filter(|(_, reading)| reading == "きょうは").count();
    let before = count(&log);
    type_cased(&mut c, "womotteitte");
    assert_eq!(count(&log), before + 1, "略語のあとの打鍵ごとに手前を変換し直さない");
}

// 3 回目のレビュー: 2 つ目の略語の組み替えが外れても、前の部分の変換と固定を保つ。組成をまたいで控えを持ち越さない。複数形の歯止めは助詞の途中では使わない。

/// WordsComposer に、Session と同じ振り分けで英字を打つ (大文字は flush してから)。
fn type_words_cased(c: &mut WordsComposer, keys: &str) {
    for ch in keys.chars() {
        if ch.is_ascii_uppercase() {
            c.flush_romaji();
        }
        c.push_literal(&ch.to_string());
    }
}

#[test]
fn 固定のあとの2つ目の略語の組み替えが外れても固定と前の部分を保つ() {
    let mut c = Composer::new(WordsEngine { has_words: true, ..WordsEngine::default() }, FakeLexicon::default().with_english_word(|w| w == "mode"));
    c.set_live(true);
    type_units(&mut c, &[("ku", "く"), ("gi", "ぎ"), ("wo", "を"), ("u", "う"), ("tu", "つ")]);
    assert!(c.backspace());
    type_words_cased(&mut c, "PCwo");
    for ch in "URLmode".chars() {
        type_words_cased(&mut c, &ch.to_string());
        assert!(c.pin.is_some(), "{}", c.raw());
        assert!(c.preedit().starts_with("釘を打PCを"), "{}", c.preedit());
        assert_wysiwyg(&c);
    }
    assert_eq!(c.preedit(), "釘を打PCをURLmode");
}

#[test]
fn 固定のあとの2つ目の略語を消して助詞でなくなっても固定と前の部分を保つ() {
    let mut c = pinned_kugi_acronym();
    type_words_cased(&mut c, "URLmo");
    assert_eq!(c.preedit(), "釘を打PCをURLも");
    assert!(c.backspace());
    assert!(c.pin.is_some());
    assert_eq!(c.preedit(), "釘を打PCをURLm");
    assert_wysiwyg(&c);
}

#[test]
fn 手前に組み替え済みの略語があるとき_2つ目の略語の組み替えが外れても手前の変換を保つ() {
    let (mut c, _) = acronym_composer(true);
    for ch in "kyouhaPRdesuURLmode".chars() {
        type_cased(&mut c, &ch.to_string());
        if c.raw().len() > "kyouhaPRdesu".len() {
            assert!(c.preedit().starts_with("今日はPRです"), "{}", c.preedit());
        }
        assert_acronym_wysiwyg(&c);
    }
    assert_eq!(c.preedit(), "今日はPRですURLmode");
    let (mut c, _) = acronym_composer(true);
    type_cased(&mut c, "kyouhaPRdesuURLmo");
    assert_eq!(c.preedit(), "今日はPRですURLも");
    for shown in ["今日はPRですURLm", "今日はPRですURL", "今日はPRですUR"] {
        assert!(c.backspace());
        assert_eq!(c.preedit(), shown);
        assert_acronym_wysiwyg(&c);
    }
}

#[test]
fn 控えた略語の手前の変換は次の組成に持ち越さない() {
    let (mut c, log) = acronym_composer(true);
    type_cased(&mut c, "kyouhaPCmo");
    assert_eq!(commit_text(&mut c), "今日はPCも");
    let count = |log: &Log| log.converts.borrow().iter().filter(|(_, reading)| reading == "きょうは").count();
    let before = count(&log);
    type_cased(&mut c, "kyouhaPCmo");
    assert!(count(&log) > before + 1, "2 つ目の組成は手前を変換し直す");
}

#[test]
fn 複数形の歯止めは語幹のかなが助詞になるときは使わない() {
    for (keys, shown) in [("PCdemos", "PCでもs"), ("PCmades", "PCまでs"), ("PCmodes", "PCmodes")] {
        let (mut c, _) = acronym_composer(false);
        type_cased(&mut c, keys);
        assert_eq!(c.preedit(), shown, "{keys}");
        assert_acronym_wysiwyg(&c);
    }
    let (mut c, _) = acronym_composer(false);
    type_cased(&mut c, "PCmadesu");
    assert_eq!(c.preedit(), "PCまです");
}

#[test]
fn 開発用語の一覧の語は3文字でも助詞の前で英語の頭にし_日本語の打ちかけは分けない() {
    let lexicon = || FakeLexicon::default().with_dev_word(|w| matches!(w, "git" | "todo" | "token"));
    for (keys, shown) in [("gitwo", "gitを"), ("todoga", "todoが"), ("tokende", "tokenで"), ("tokennisuru", "tokenにする")] {
        let mut c = Composer::new(MockEngine { log: Log::default(), table: vec![] }, lexicon());
        type_with_hyphen(&mut c, keys);
        assert_eq!(c.preedit(), shown, "{keys}");
        assert_eq!(c.commit_preview(), shown, "{keys}");
    }
    for (keys, shown) in [("todoke", "とどけ"), ("gitai", "ぎたい"), ("tokei", "とけい")] {
        let mut c = Composer::new(MockEngine { log: Log::default(), table: vec![] }, lexicon());
        type_with_hyphen(&mut c, keys);
        assert_eq!(c.preedit(), shown, "{keys}");
    }
}

#[test]
fn dictionary_symbols_come_after_the_engine_candidates_and_the_emoji_block_before_raw() {
    let log = Log::default();
    *log.symbols.borrow_mut() = vec![("かっこ".to_string(), ["()", "（）", "[]", "()"].iter().map(ToString::to_string).collect())];
    let engine = MockEngine { log, table: vec![("かっこ".to_string(), ["括弧", "格好", "確固", "各個"].iter().map(ToString::to_string).collect())] };
    let lexicon = FakeLexicon::default().with_emoji(|r| if r == "かっこ" { vec!["（）".to_string(), "「」".to_string()] } else { Vec::new() });
    let mut c = Composer::new(engine, lexicon);
    c.push_input("kakko", "かっこ", "");
    assert!(c.begin_conversion());
    let list = c.candidates();
    let texts: Vec<&str> = list.iter().map(|x| x.text.as_str()).collect();
    assert_eq!(texts, ["括弧", "格好", "確固", "（）", "「」", "各個", "()", "[]", "kakko"]);
    assert!(list[6..8].iter().all(|x| x.source == Source::Emoji && x.engine_rank().is_none()));
}

#[test]
fn dictionary_symbols_are_capped() {
    let log = Log::default();
    let many: Vec<String> = (0..SYMBOL_WORD_MAX + 20).map(|i| format!("s{i}")).collect();
    *log.symbols.borrow_mut() = vec![("かっこ".to_string(), many)];
    let engine = MockEngine { log, table: vec![("かっこ".to_string(), vec!["括弧".to_string()])] };
    let mut c = Composer::new(engine, FakeLexicon::default());
    c.push_input("kakko", "かっこ", "");
    assert!(c.begin_conversion());
    let texts: Vec<&str> = c.candidates().iter().map(|x| x.text.as_str()).collect();
    assert_eq!(texts.len(), 1 + SYMBOL_WORD_MAX + 1, "{texts:?}");
    assert_eq!(texts[1], "s0");
    assert_eq!(texts[SYMBOL_WORD_MAX], format!("s{}", SYMBOL_WORD_MAX - 1));
    assert_eq!(texts.last(), Some(&"kakko"));
}

/// 数字は Session と同じに、未確定のローマ字を取り込んでから打つ。
fn typed_keys(keys: &str) -> Composer<MockEngine, FakeLexicon> {
    let (mut c, _) = composer();
    for ch in keys.chars() {
        if ch.is_ascii_digit() {
            c.flush_romaji();
            c.type_text(&ch.to_string());
        } else {
            c.type_romaji(&ch.to_string());
        }
    }
    c
}

#[test]
fn 数字のあとの単位のような英字が変換できなくても_日本語の組成のまま表示と確定が一致する() {
    for (keys, shown) in [
        ("kyouha5km", "きょうは5km"),
        ("kyouha5kmhasiru", "きょうは5kmはしる"),
        ("taijuu90kg", "たいじゅう90kg"),
        ("kyou5km", "きょう5km"),
        ("kyouha100ms", "きょうは100ms"),
    ] {
        let c = typed_keys(keys);
        assert_eq!(c.preedit(), shown, "{keys}");
        assert_eq!(c.commit_preview(), shown, "{keys}: Enter は下線と同じ文字列を確定する");
    }
}

/// 数字を確定した直後の組成 (Session は数字を確定してから組成を始める) に、記号と数字を打つ。記号はローマ字の続きではなく和文の記号として入る。
fn typed_symbols_after_digits(keys: &str) -> Composer<MockEngine, FakeLexicon> {
    let (mut c, log) = composer();
    *log.digits_precede.borrow_mut() = true;
    for ch in keys.chars() {
        c.flush_romaji();
        if ch.is_ascii_digit() || matches!(ch, '.' | ',' | ':' | '/' | '-') {
            c.type_text(&ch.to_string());
        } else {
            c.type_romaji(&ch.to_string());
        }
    }
    c
}

#[test]
fn 確定した数字のあとの記号に数字が続くと_記号は打ったままの半角に戻る() {
    for (keys, shown) in [("/1", "/1"), ("-1", "-1"), ("-1-2", "-1-2"), ("/1/2", "/1/2"), ("-", "ー"), ("/", "・")] {
        let c = typed_symbols_after_digits(keys);
        assert_eq!(c.preedit(), shown, "{keys}");
        assert_eq!(c.commit_preview(), shown, "{keys}");
    }
}

#[test]
fn 確定した数字のあとの記号の数字を消すと_打ち直したときと同じ和文に戻る() {
    let mut c = typed_symbols_after_digits("-1");
    assert!(c.backspace());
    assert_eq!(c.preedit(), "ー");
}

#[test]
fn 数字のあとの英字が変換できなくても_打鍵の途中のどこでも表示と確定が一致する() {
    for keys in ["kyouha5kmmm", "5kmhasiru", "kyouha5xy", "kyouha12345kmde", "kyouha5kmm"] {
        for end in (1..=keys.len()).filter(|i| keys.is_char_boundary(*i)) {
            let c = typed_keys(&keys[..end]);
            assert_eq!(c.preedit(), c.commit_preview(), "{}", &keys[..end]);
        }
    }
}

/// 数字を確定した直後 (engine の文脈の末尾が数字) の組成に、小文字を打つ。数字は組成に入らない (Session は数字を確定してから組成を始める)。
fn typed_after_digits(keys: &str) -> Composer<MockEngine, FakeLexicon> {
    let (mut c, log) = composer();
    *log.digits_precede.borrow_mut() = true;
    for ch in keys.chars() {
        c.type_romaji(&ch.to_string());
    }
    c
}

#[test]
fn 数字の直後でも_単位のあとがきれいなかなでない打鍵と_表にない子音は英語のまま() {
    // かなにならずに残った英字 (kbyte の y) と、外来語の切れ端になる続き (file の ふぃぇ、line の ぃ) は英字のまま。表示と確定は同じ。
    // 表にない先頭の子音 (5g + 回線) は、かなが続いても単位にしない。
    for keys in ["kbyte", "mbfile", "pxline", "gkaisenn"] {
        let c = typed_after_digits(keys);
        assert_eq!(c.preedit(), keys, "{keys}");
        assert_eq!(c.commit_preview(), keys, "{keys}");
    }
    // 打ちかけの子音は待つ (cmきt): 子音を打つたびに下線が英字へ戻らない。その代わり msec は msえc。
    for (keys, shown) in [("cmkit", "cmきt"), ("cmkitt", "cmきっt"), ("msec", "msえc")] {
        let c = typed_after_digits(keys);
        assert_eq!(c.preedit(), shown, "{keys}");
        assert_eq!(c.commit_preview(), shown, "{keys}");
    }
}

#[test]
fn 数字の直後の単位はそこでローマ字を終え_続く英字を新しいローマ字として読む() {
    for unit in romaji_converter::UNITS {
        // oru: 英語分割が単位の途中で切る (rp + もる) ものも含む。
        for (tail, kana) in [("aru", "ある"), ("oru", "おる"), ("ni", "に"), ("kitta", "きった")] {
            let keys = format!("{unit}{tail}");
            let c = typed_after_digits(&keys);
            assert_eq!(c.preedit(), format!("{unit}{kana}"), "{keys}");
            assert_eq!(c.commit_preview(), c.preedit(), "{keys}");
        }
    }
    // 数字がなければ、ただの英字のまま。
    let (mut c, _) = composer();
    for ch in "cmaru".chars() {
        c.type_romaji(&ch.to_string());
    }
    assert_eq!(c.commit_preview(), "cmaru");
}

#[test]
fn 数字の直後の数え方や月はそのままかなに読み_単位の表と取り違えない() {
    for (keys, kana) in [("mai", "まい"), ("gatu", "がつ"), ("kai", "かい"), ("mann", "まん"), ("kiro", "きろ")] {
        let c = typed_after_digits(keys);
        assert_eq!(c.commit_preview(), kana, "{keys}");
    }
}

#[test]
fn 数字の直後の単位は長い単位の途中でも打ち進められ_backspaceで1文字ずつ戻る() {
    // kb のあとに ps を打って kbps になれる (続きがかなにならない間は単位で切らない)。
    let c = typed_after_digits("kbps");
    assert_eq!(c.commit_preview(), "kbps");
    let mut c = typed_after_digits("cmaru");
    assert_eq!(c.preedit(), "cmある");
    // Session と同じに、未確定のローマ字があればそれを先に消す。
    for expected in ["cmあ", "cm", "c"] {
        if c.has_romaji() {
            c.backspace_romaji();
        } else {
            assert!(c.backspace());
        }
        assert_eq!(c.preedit(), expected);
        assert_eq!(c.commit_preview(), expected);
    }
    // 戻した単位の続きは、単位の末尾の子音と組にならない (cm + aru は c + まる にならない)。
    let mut c = typed_after_digits("cmaru");
    c.backspace();
    c.backspace();
    for ch in "aru".chars() {
        c.type_romaji(&ch.to_string());
    }
    assert_eq!(c.preedit(), "cmある");
}

#[test]
fn 数字を含まない英字だけの組成は今までどおり英語として確定する() {
    for keys in ["kyouhakm", "git", "kyouhaxy"] {
        let c = typed_keys(keys);
        assert_eq!(c.preedit(), c.commit_preview(), "{keys}");
    }
    assert_eq!(typed_keys("kyouhakm").commit_preview(), "kyouhakm");
}

// 略語のあとの `-` を長音として読む組み替え (略語の規則が作ったもの) は、続きの打鍵・Backspace でも打鍵から判定し直す。
// 助詞や名詞の組み替えのあとに `-` をかな入力した組成 (`-` なしの規則が作ったもの) は、判定し直さずにかなを 1 文字ずつ消す。

/// Session と同じ振り分けで打つ。`-` はかなの続きなら長音のかな入力、そうでなければ英字の続き。
fn type_cased_hyphen(c: &mut AcronymComposer, keys: &str) {
    for ch in keys.chars() {
        if ch == '-' && (c.hyphen_continues_kana() || matches!(c.phase(), Phase::Composing | Phase::Reverted)) {
            c.flush_romaji();
            c.type_text("-");
        } else {
            type_cased(c, &ch.to_string());
        }
    }
}

fn hyphen_noun_composer(live: bool) -> AcronymComposer {
    let (c, log) = acronym_composer(live);
    log.headwords.borrow_mut().extend(["かんきょう", "ゆーざー", "ぱー", "ぱーちー", "おおい", "さーばー"].map(String::from));
    c
}

/// かなのあとに、母音か `-` を含む英字の打鍵が残っていないか (かな + 打鍵のまま、という組成)。未確定の子音 1 字 (kyout の t) は除く。
fn kana_then_raw_keys(shown: &str) -> bool {
    let chars: Vec<char> = shown.chars().collect();
    (0..chars.len()).filter(|&i| !chars[i].is_ascii()).any(|i| {
        let run: String = chars[i + 1..].iter().take_while(|c| c.is_ascii_lowercase() || **c == '-').collect();
        run.chars().any(|c| "aiueo-".contains(c))
    })
}

#[test]
fn 略語の規則が作った長音の組み替えは_続きの打鍵でも打鍵から判定し直す() {
    for (keys, shown) in [
        ("DBkankyouyu-za-wotukuru", "DBかんきょうゆーざーをつくる"),
        ("PCkankyoupa-ti-ga", "PCかんきょうぱーちーが"),
        ("kyouhaAIooisa-ba-", "きょうはAIおおいさーばー"),
    ] {
        for live in [false, true] {
            let mut c = hyphen_noun_composer(live);
            for ch in keys.chars() {
                type_cased_hyphen(&mut c, &ch.to_string());
                assert_acronym_wysiwyg(&c);
                assert!(!kana_then_raw_keys(&c.preedit()), "{keys} live={live}: {}", c.preedit());
            }
            if !live {
                assert_eq!(c.preedit(), shown, "{keys}");
            }
        }
    }
}

#[test]
fn 略語の規則が作った長音の組み替えは_backspaceのあとの打鍵でも判定し直す() {
    let mut c = hyphen_noun_composer(false);
    type_cased_hyphen(&mut c, "DByu-za-wota");
    assert_eq!(c.preedit(), "DBゆーざーをた");
    assert!(c.backspace());
    assert_eq!(c.preedit(), "DBゆーざーをt");
    type_cased_hyphen(&mut c, "e");
    assert_eq!(c.preedit(), "DBゆーざーをて");
    assert_acronym_wysiwyg(&c);
}

#[test]
fn 助詞の組み替えのあとに長音をかな入力した組成は_backspaceでかなを1文字ずつ消す() {
    let mut c = hyphen_noun_composer(false);
    type_cased_hyphen(&mut c, "APInosa-ba-gakitte");
    assert_eq!(c.preedit(), "APIのさーばーがきって");
    assert!(c.backspace());
    assert_eq!(c.preedit(), "APIのさーばーがきっ");
    assert!(c.backspace());
    assert_eq!(c.preedit(), "APIのさーばーがき", "っ は消えず、打鍵に戻らない");
    assert_acronym_wysiwyg(&c);
}

#[test]
fn 長音の組み替えのあと複数かなの末尾を_backspaceで消して打ち直しても_かなと英字を混ぜない() {
    for live in [false, true] {
        let mut c = hyphen_noun_composer(live);
        type_cased_hyphen(&mut c, "APIyu-za-gakyo");
        assert!(c.backspace());
        type_cased_hyphen(&mut c, "ou");
        assert_acronym_wysiwyg(&c);
        assert!(!kana_then_raw_keys(&c.preedit()), "live={live}: {}", c.preedit());
        if !live {
            assert_eq!(c.preedit(), "APIゆーざーがきょう");
        }
    }
}

#[test]
fn url_does_not_force_an_english_prefix() {
    let link = format!("https://example.org/{}?page=2&sort=date ", "path/".repeat(24));
    let clipped = &link[link.len() - crate::context::MAX_CHARS..];
    for context in [clipped, "https://example.org/path?q=x ", "HTTP://example.org ", "参照：https://example.org ", "www.example.org "] {
        let mut c = dev_composer(context, true);
        type_keys(&mut c, "me");
        assert_eq!(c.preedit(), "め", "{context}");
        c.flush_romaji_for_commit();
        assert_eq!(c.commit().text, "め");
    }
    let sentence = format!("{}git ", "word ".repeat(20));
    for context in ["https://example.org git ", &sentence[sentence.len() - crate::context::MAX_CHARS..]] {
        let mut c = dev_composer(context, false);
        type_keys(&mut c, "me");
        assert_eq!(c.preedit(), "me");
    }
}

#[test]
fn language_follows_the_phrase_around_links_and_product_names() {
    for (context, expected) in [
        ("See https://example.org ", "me"),
        ("Please check https://example.org/a https://example.org/b ", "me"),
        ("Please check GitHub ", "me"),
        ("この機能は GitHub ", "め"),
        ("この機能は GitHub Actions ", "め"),
        ("詳しくは https://example.org GitHub ", "め"),
        ("この機能は GitHub https://example.org ", "め"),
        ("今日は。Please check GitHub ", "me"),
        ("日本語から we use GitHub ", "me"),
        ("Please check GitHub\n説明は API ", "め"),
        ("See https://example.org\n", "め"),
    ] {
        let mut c = dev_composer(context, false);
        type_keys(&mut c, "me");
        assert_eq!(c.preedit(), expected, "{context}");
        c.flush_romaji_for_commit();
        assert_eq!(c.commit().text, expected, "{context}");
    }
}
