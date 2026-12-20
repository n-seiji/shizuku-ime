use super::*;
use crate::kkc::elem::Rcid;

use crate::deps::{FakeLexicon, FakeMemory};
use crate::keymap::classify;

const ALLOW: Gates = Gates { learning: true, direct: false };

struct NullEngine;
impl CandidateEngine for NullEngine {
    fn convert(&mut self, _: u64, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn cancel(&mut self) {}
}

/// 打鍵列を流して、最後に Enter で確定した文字列を返す。
fn typed(keys: &str) -> String {
    let mut session = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    let mut out = String::new();
    for ch in keys.chars().chain(['\r']) {
        let outcome = session.handle(&ALLOW, classify(ch), &ch.to_string());
        for effect in outcome.effects {
            if let Effect::Insert { text, .. } = effect {
                out.push_str(&text);
            }
        }
    }
    out
}

fn english_session() -> Session<NullEngine, FakeLexicon, FakeMemory> {
    let lexicon = FakeLexicon::default().with_english_word(|w| matches!(w, "enter" | "rain" | "in"));
    let memory = lexicon.memory();
    Session::new(Composer::new(NullEngine, lexicon), memory, ConversionMode::Space)
}

/// 打鍵列を流し、各打鍵後の表示と、最後に Enter で確定した文字列を返す。
fn typed_english(keys: &str) -> (Vec<String>, String) {
    let mut session = english_session();
    let mut shown = Vec::new();
    let mut out = String::new();
    for ch in keys.chars().chain(['\r']) {
        for effect in session.handle(&ALLOW, classify(ch), &ch.to_string()).effects {
            if let Effect::Insert { text, .. } = effect {
                out.push_str(&text);
            }
        }
        shown.push(session.marked_text());
    }
    shown.pop();
    (shown, out)
}

fn dev_session() -> Session<NullEngine, FakeLexicon, FakeMemory> {
    let lexicon = FakeLexicon::default()
        .with_dev_word(|w| matches!(w, "git" | "dev" | "api" | "stg" | "k8s" | "rust"))
        .with_english_word(|w| matches!(w, "merge" | "commit"));
    let memory = lexicon.memory();
    Session::new(Composer::new(NullEngine, lexicon), memory, ConversionMode::Space)
}

/// 打鍵列を流し、Enter の直前に見えている文字列 (確定済み + 下線) と、Enter のあとの確定済みの文字列を返す。
fn typed_dev(keys: &str) -> (String, String) {
    let mut session = dev_session();
    let mut out = String::new();
    let mut seen = String::new();
    for ch in keys.chars().chain(['\r']) {
        if ch == '\r' {
            seen = out.clone() + &session.marked_text();
        }
        for effect in session.handle(&ALLOW, classify(ch), &ch.to_string()).effects {
            if let Effect::Insert { text, .. } = effect {
                out.push_str(&text);
            }
        }
    }
    (seen, out)
}

#[test]
fn 英単語とかなに分けたあとの_ハイフンは長音になり_下線と確定が同じ() {
    // 小文字の分割と略語の組み替えは同じ規則。
    for (keys, want) in [
        ("gitno-to", "gitのーと"),
        ("gitwo-", "gitをー"),
        ("URLmo-", "URLもー"),
    ] {
        let (shown, out) = typed_dev(keys);
        assert_eq!(shown, want, "{keys}: Enter の前に見えている文字列");
        assert_eq!(out, want, "{keys}: Enter で確定する文字列");
    }
}

#[test]
fn 英単語のあとの助詞に数字が続いても_続きはかなだけの組成と同じにかなになる() {
    // 小文字の分割、略語の組み替え、大文字で始まる語は同じ規則。下線と確定が同じ。
    for (keys, want) in [
        ("gitwo3kaiyobu", "gitを3かいよぶ"),
        ("gitde2kai", "gitで2かい"),
        ("URLmo3mai", "URLも3まい"),
        ("APIwo10kai", "APIを10かい"),
        ("Rustde3kaiyobu", "Rustで3かいよぶ"),
        ("kyouhaURLmo3mai", "きょうはURLも3まい"),
        ("gitwo3.", "gitを3。"),
        ("URLmo3,", "URLも3、"),
    ] {
        let (shown, out) = typed_dev(keys);
        assert_eq!(shown, want, "{keys}: Enter の前に見えている文字列");
        assert_eq!(out, want, "{keys}: Enter で確定する文字列");
    }
}

#[test]
fn 頭と助詞のあとの数字と数字のあいだの記号は半角のままで_数字が続かない記号は和文() {
    for (keys, want) in [
        ("gitwo3.5kai", "gitを3.5かい"),
        ("URLmo1,000mai", "URLも1,000まい"),
        ("APIwo3:00ni", "APIを3:00に"),
        ("gitwo3.", "gitを3。"),
        ("gitwo3/4", "gitを3/4"),
        ("gitwo3-4", "gitを3-4"),
    ] {
        let (shown, out) = typed_dev(keys);
        assert_eq!(shown, want, "{keys}: Enter の前に見えている文字列");
        assert_eq!(out, want, "{keys}: Enter で確定する文字列");
    }
}

#[test]
fn 助詞のあとが数字だけや大文字なら今まで通り() {
    for (keys, want) in [("gitwo3", "gitを3"), ("URLmo10", "URLも10"), ("URLmoD", "URLもD")] {
        let (shown, out) = typed_dev(keys);
        assert_eq!(shown, want, "{keys}: Enter の前に見えている文字列");
        assert_eq!(out, want, "{keys}: Enter で確定する文字列");
    }
}

#[test]
fn 分けていない英単語や読みの途中や数字の範囲の_ハイフンは今まで通り() {
    for (keys, want) in [
        ("devsa-ba-", "devsa-ばー"),
        ("apiyu-za-ni", "あぴゆーざーに"),
        ("stgku-te", "stgku-て"),
        ("pre-commit", "pre-commit"),
        ("gitno1-3", "gitの1-3"),
        ("URLno2-5", "URLの2-5"),
    ] {
        let (shown, out) = typed_dev(keys);
        assert_eq!(shown, want, "{keys}: Enter の前に見えている文字列");
        assert_eq!(out, want, "{keys}: Enter で確定する文字列");
    }
}

#[test]
fn 数字を含む開発用語は数字で組成を区切らずenterで改行にならない() {
    let lexicon = FakeLexicon::default().with_dev_word(|w| w == "md5").with_dev_word_prefix(|w| "md5".starts_with(w));
    let memory = lexicon.memory();
    let mut session = Session::new(Composer::new(NullEngine, lexicon), memory, ConversionMode::Space);
    let mut out = String::new();
    for ch in "md5\r".chars() {
        for effect in session.handle(&ALLOW, classify(ch), &ch.to_string()).effects {
            if let Effect::Insert { text, .. } = effect {
                out.push_str(&text);
            }
        }
    }
    assert_eq!(out, "md5");
}

#[test]
fn 英単語を打ち終えた時点で英字で表示しenterで英字を確定する() {
    let (shown, out) = typed_english("enter");
    assert_eq!(shown, ["え", "えん", "えんt", "えんて", "enter"]);
    assert_eq!(out, "enter");
}

#[test]
fn nで終わる英単語もenterで英字を確定する() {
    let (shown, out) = typed_english("rain");
    assert_eq!(shown.last().unwrap(), "rain");
    assert_eq!(out, "rain");
}

#[test]
fn 英単語の続きを打てばかなに戻る() {
    let (shown, out) = typed_english("rainen");
    assert_eq!(shown[3], "rain");
    assert_eq!(shown.last().unwrap(), "らいねん");
    assert_eq!(out, "らいねん");
}

#[test]
fn かなの途中に変換できない子音が挟まれば辞書に無い語も英字で表示する() {
    let (shown, out) = typed_english("merge");
    assert_eq!(shown, ["m", "め", "めr", "merg", "merge"]);
    assert_eq!(out, "merge");
    let (shown, _) = typed_english("branch");
    assert_eq!(shown[2], "bra");
}

fn remembering_session() -> Session<NullEngine, FakeLexicon, FakeMemory> {
    let lexicon = FakeLexicon::default();
    let memory = lexicon.memory();
    Session::new(Composer::new(NullEngine, lexicon), memory, ConversionMode::Space)
}

fn shown_after(session: &mut Session<NullEngine, FakeLexicon, FakeMemory>, keys: &str) -> String {
    for ch in keys.chars() {
        session.handle(&ALLOW, classify(ch), &ch.to_string());
    }
    session.marked_text()
}

#[test]
fn 英語として確定した語は次から打ちかけでも英字で表示する() {
    let mut session = remembering_session();
    assert_eq!(shown_after(&mut session, "merge"), "merge");
    session.handle(&ALLOW, Key::Enter, "\r");
    assert_eq!(session.memory.learned(), ["merge"]);
    assert_eq!(shown_after(&mut session, "merge"), "merge");
}

#[test]
fn かなで確定した語は覚えない() {
    let mut session = remembering_session();
    shown_after(&mut session, "gita");
    session.handle(&ALLOW, Key::Enter, "\r");
    assert_eq!(shown_after(&mut session, "git"), "ぎt");
}

#[test]
fn 英単語のあとの助詞はかなで表示しenterでそのまま確定する() {
    let (shown, out) = typed_english("artifactni");
    assert_eq!(shown.last().unwrap(), "artifactに");
    assert_eq!(out, "artifactに");
}

#[test]
fn 大文字だけの略語のあとの助詞は途中も確定もかなになり_英単語の続きは英字のまま() {
    let (shown, out) = typed_english("URLmo");
    assert_eq!(shown.last().unwrap(), "URLも");
    assert_eq!(out, "URLも");
    let (shown, out) = typed_english("kyouhaPRdesu");
    assert_eq!(shown.last().unwrap(), "きょうはPRです");
    assert_eq!(out, "きょうはPRです");
    let lexicon = FakeLexicon::default().with_english_word(|w| w == "mode").with_english_prefix(|w| "mode".starts_with(w));
    let memory = lexicon.memory();
    let mut session = Session::new(Composer::new(NullEngine, lexicon), memory, ConversionMode::Space);
    shown_after_english(&mut session, "PCmode");
    assert_eq!(session.marked_text(), "PCmode");
    let out: String = session
        .handle(&ALLOW, Key::Enter, "\r")
        .effects
        .into_iter()
        .filter_map(|effect| if let Effect::Insert { text, .. } = effect { Some(text) } else { None })
        .collect();
    assert_eq!(out, "PCmode");
}

#[test]
fn 大文字だけの略語のあとの助詞に句読点が続くと和文になる() {
    let (shown, out) = typed_english("URLmo,");
    assert_eq!(shown.last().unwrap(), "URLも、");
    assert_eq!(out, "URLも、");
}

#[test]
fn 英単語のあとの助詞はスペースで変換に入り候補は一度ずつ() {
    let mut session = english_session();
    shown_after_english(&mut session, "artifactni ");
    assert_eq!(session.marked_text(), "artifactに");
    let texts: Vec<&str> = session.composer.candidates().iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["artifactに", "artifactni"]);
}

fn shown_after_english(session: &mut Session<NullEngine, FakeLexicon, FakeMemory>, keys: &str) {
    for ch in keys.chars() {
        session.handle(&ALLOW, classify(ch), &ch.to_string());
    }
}

#[test]
fn 三文字以下の英単語はかなのまま() {
    let (shown, out) = typed_english("inu");
    assert_eq!(shown[1], "いん");
    assert_eq!(out, "いぬ");
}

#[test]
fn 英語の途中のスペースは英字を確定して空白を入れる() {
    assert_eq!(typed_english("rain merge").1, "rain merge");
}

#[test]
fn 英語の途中のシフトスペースは英字を第1候補にして変換する() {
    let mut session = english_session();
    for ch in "rain".chars() {
        session.handle(&ALLOW, classify(ch), &ch.to_string());
    }
    session.handle(&ALLOW, Key::ShiftSpace, " ");
    assert_eq!(session.marked_text(), "rain");
    assert!(matches!(session.phase(), Phase::Converting { .. }));
}

#[test]
fn 辞書がなくても_kyouha_スペース_エンターはきょうはを確定する() {
    assert_eq!(typed("kyouha "), "きょうは");
}

#[test]
fn アポストロフィでnを確定して次の母音を切り離せる() {
    assert_eq!(typed("kin'en"), "きんえん");
    assert_eq!(typed("n'a"), "んあ");
}

#[test]
fn 表に続かないアポストロフィは記号として入る() {
    assert_eq!(typed("a'"), "あ'");
    assert_eq!(typed("t'i"), "てぃ");
}

/// 打鍵列を流し、(アプリへ確定済みの文字列, 下線付きの未確定文字列) を返す。Enter は付けない。
fn after(keys: &str) -> (String, String) {
    let mut session = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    let (mut committed, mut marked) = (String::new(), String::new());
    for ch in keys.chars() {
        let outcome = session.handle(&ALLOW, classify(ch), &ch.to_string());
        for effect in outcome.effects {
            match effect {
                Effect::SetMarked(text) => marked = text,
                Effect::Insert { text, .. } => committed.push_str(&text),
                _ => {}
            }
        }
    }
    (committed, marked)
}

#[test]
fn 変換後の打鍵は表示中の候補を確定して新しい組成を始める() {
    // NullEngine は候補を返さないので、変換の第 1 候補はひらがな (raw ではない) になる。
    assert_eq!(after("kyou a"), ("きょう".to_string(), "あ".to_string()));
    assert_eq!(after("kyou 1"), ("きょう1".to_string(), String::new()));
    assert_eq!(after("kyou ."), ("きょう".to_string(), "。".to_string()));
    assert_eq!(after("kyou K"), ("きょう".to_string(), "K".to_string()));
}

#[test]
fn 変換中のbackspaceは読み全体に戻り_組成中は1文字消す() {
    assert_eq!(after("kyou \u{8}"), (String::new(), "きょう".to_string()));
    assert_eq!(after("kyou\u{8}"), (String::new(), "きょ".to_string()));
}

#[test]
fn escは変換中なら読みに戻し_組成中なら捨てる() {
    assert_eq!(after("kyou \u{1b}"), (String::new(), "きょう".to_string()));
    assert_eq!(after("kyou \u{1b}\u{1b}"), (String::new(), String::new()));
    assert_eq!(after("kyou\u{1b}"), (String::new(), String::new()));
    assert_eq!(after("Tokyo\u{1b}"), (String::new(), String::new()));
    assert_eq!(after("kyouk\u{1b}"), (String::new(), String::new()));
}

#[test]
fn 組成の途中の大文字と続く英字はそのまま入る() {
    assert_eq!(after("kyouTokyo"), (String::new(), "きょうTokyo".to_string()));
    assert_eq!(typed("kyouTokyo"), "きょうTokyo");
    assert_eq!(typed("Tokyo"), "Tokyo");
    assert_eq!(after("kyouT\u{8}"), (String::new(), "きょう".to_string()));
}

struct TwoEngine;
impl CandidateEngine for TwoEngine {
    fn convert(&mut self, _: u64, hiragana: &str) -> Vec<String> {
        vec![hiragana.to_string(), "x".to_string()]
    }
    fn cancel(&mut self) {}
}

fn effects_of(session: &mut Session<TwoEngine, FakeLexicon, FakeMemory>, keys: &str) -> Vec<Effect> {
    effects_with(&ALLOW, session, keys)
}

fn effects_with(gates: &Gates, session: &mut Session<TwoEngine, FakeLexicon, FakeMemory>, keys: &str) -> Vec<Effect> {
    keys.chars()
        .flat_map(|ch| session.handle(gates, classify(ch), &ch.to_string()).effects)
        .collect()
}

/// 候補の表記が確定の末尾に現れるとき `Rcid(7 + 添字)` を返す engine。`cancel` で候補を捨てるので、確定の ID は取り消しの前に読む必要がある。
#[derive(Default)]
struct TailEngine {
    last: Vec<String>,
    seen_tail: Option<Tail>,
}
impl CandidateEngine for TailEngine {
    fn convert(&mut self, _: u64, hiragana: &str) -> Vec<String> {
        self.last = vec![hiragana.to_string(), "字".to_string()];
        self.last.clone()
    }
    fn cancel(&mut self) {
        self.last.clear();
    }
    fn set_context(&mut self, _context: &str, tail: Option<Tail>, _english_app: bool) {
        self.seen_tail = tail;
    }
    fn committed_tail(&self, _revision: u64, index: usize, committed: &str) -> Option<Tail> {
        self.last.get(index).filter(|text| committed.ends_with(text.as_str())).map(|_| Tail::after(Rcid(7 + index)))
    }
}

fn tail_session() -> Session<TailEngine, FakeLexicon, FakeMemory> {
    Session::new(Composer::new(TailEngine::default(), FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space)
}

fn inserts(fx: &[Effect]) -> Vec<(&str, Option<Tail>)> {
    fx.iter().filter_map(|e| if let Effect::Insert { text, tail } = e { Some((text.as_str(), tail.clone())) } else { None }).collect()
}

fn keys_of(session: &mut Session<TailEngine, FakeLexicon, FakeMemory>, keys: &str) -> Vec<Effect> {
    keys.chars().flat_map(|ch| session.handle(&ALLOW, classify(ch), &ch.to_string()).effects).collect()
}

#[test]
fn engineの候補を確定した挿入は最後の語の連接idを持ち_素通しの挿入は持たない() {
    let mut session = tail_session();
    assert_eq!(inserts(&keys_of(&mut session, "kyou \r")), [("きょう", Some(Tail::after(Rcid(7))))]);
    assert_eq!(inserts(&keys_of(&mut session, "kyou  \r")), [("字", Some(Tail::after(Rcid(8))))], "選んだ候補の添字で引く");
    assert_eq!(inserts(&keys_of(&mut session, " ")), [(" ", None)], "空白の素通し");
    assert_eq!(inserts(&keys_of(&mut session, "@")), [("@", None)], "記号の直接入力");
    assert_eq!(inserts(&keys_of(&mut session, "kyou\r")), [("きょう", None)], "変換せずに確定");
}

#[test]
fn 確定の直後に文字を続けて入れるときと_commit_compositionでの連接idの扱い() {
    let mut session = tail_session();
    keys_of(&mut session, "kyou ");
    let mut fx = Vec::new();
    session.commit_and_insert(&ALLOW, "。", &mut fx);
    assert_eq!(inserts(&fx), [("きょう。", None)], "続く文字があると文字列は候補で終わらない");
    keys_of(&mut session, "kyou ");
    let mut fx = Vec::new();
    session.commit_and_insert(&ALLOW, "", &mut fx);
    assert_eq!(inserts(&fx), [("きょう", Some(Tail::after(Rcid(7))))]);
    keys_of(&mut session, "kyou ");
    assert_eq!(inserts(&session.commit_composition(&ALLOW)), [("きょう", Some(Tail::after(Rcid(7))))]);
}

#[test]
fn set_contextは連接idをengineに渡す() {
    let mut session = tail_session();
    session.set_context("受付", Some(Tail::after(Rcid(1283))), false);
    assert_eq!(session.composer.engine_mut().seen_tail, Some(Tail::after(Rcid(1283))));
    session.set_context("", None, false);
    assert_eq!(session.composer.engine_mut().seen_tail, None);
}

#[test]
fn 作った時のモードを返し_set_liveで組成中の表示が作り直される() {
    let mut session = Session::new(Composer::new(TwoEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Live);
    assert_eq!(session.mode(), ConversionMode::Live);
    assert!(session.set_live(false).is_empty(), "組成が空なら表示は触らない");
    assert_eq!(session.mode(), ConversionMode::Space);
    effects_of(&mut session, "kyou");
    let fx = session.set_live(true);
    assert_eq!(session.mode(), ConversionMode::Live);
    assert_eq!(fx, vec![Effect::SetMarked(session.marked_text())]);
}

#[test]
fn has_pendingとcandidate_textsは組成の状態を映す() {
    let mut session = Session::new(Composer::new(TwoEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    assert!(!session.has_pending());
    effects_of(&mut session, "ky");
    assert!(session.has_pending(), "未変換のローマ字だけでも保留中");
    effects_of(&mut session, "ou ");
    assert_eq!(session.candidate_texts().last().map(String::as_str), Some("kyou"), "英単語でない raw は末尾");
}

#[test]
fn select_highlightは候補にあるときだけ表示を更新する() {
    let mut session = Session::new(Composer::new(TwoEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    effects_of(&mut session, "kyou ");
    assert!(session.select_highlight("無い").is_empty());
    assert_eq!(session.select_highlight("x"), vec![Effect::SetMarked("x".to_string())]);
}

/// `<space>` `<bs>` `<esc>` `<enter>` `<F7>` を含む打鍵列を流し、(最後の表示, 確定した文字列) を返す。
fn drive(session: &mut Session<NullEngine, FakeLexicon, FakeMemory>, keys: &str) -> (String, String) {
    let mut committed = String::new();
    let mut rest = keys;
    while !rest.is_empty() {
        let (key, text, len) = match rest.strip_prefix('<') {
            Some(tail) => {
                let name = &tail[..tail.find('>').unwrap()];
                let key = match name {
                    "space" => (Key::Space, " "),
                    "bs" => (Key::Backspace, "\u{7f}"),
                    "esc" => (Key::Escape, "\u{1b}"),
                    "enter" => (Key::Enter, "\r"),
                    "F7" => (Key::Translit(crate::translit::Form::Katakana), ""),
                    other => panic!("unknown key {other}"),
                };
                (key.0, key.1.to_string(), name.len() + 2)
            }
            None => {
                let ch = rest.chars().next().unwrap();
                (classify(ch), ch.to_string(), ch.len_utf8())
            }
        };
        rest = &rest[len..];
        for effect in session.handle(&ALLOW, key, &text).effects {
            if let Effect::Insert { text, .. } = effect {
                committed.push_str(&text);
            }
        }
    }
    (session.marked_text(), committed)
}

// 取り消しは英字入力 (Literal / Mixed) の局面を保つ。表示と確定は一致する。

#[test]
fn 変換を取り消したあとも英字が確定に残る() {
    let mut s = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    assert_eq!(drive(&mut s, "kyouTo<space><bs><bs>"), ("きょうT".to_string(), String::new()));
    assert_eq!(drive(&mut s, "<enter>").1, "きょうT");
}

#[test]
fn 字種変換を取り消したあとも英字が確定に残る() {
    let mut s = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    assert_eq!(drive(&mut s, "kyouTo<F7><esc><bs>"), ("きょうT".to_string(), String::new()));
    assert_eq!(drive(&mut s, "<enter>").1, "きょうT");
}

#[test]
fn 取り消し後に打った文字も変換なしと同じ確定になる() {
    let mut s = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    assert_eq!(drive(&mut s, "iPhone<space><esc>s").0, "いPhones");
    assert_eq!(drive(&mut s, "<enter>").1, "いPhones");
}

#[test]
fn 取り消し後のbsと打鍵は英字のまま続く() {
    let mut s = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    assert_eq!(drive(&mut s, "Tokyo<F7><esc><bs>a").0, "Tokya");
}

#[test]
fn 取り消し後のspaceは変換せず英字を確定して空白を入れる() {
    let mut s = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    let (shown, committed) = drive(&mut s, "Tokyo<F7><esc><space>");
    assert_eq!((shown.as_str(), committed.as_str()), ("", "Tokyo "));
    assert_eq!(s.phase(), Phase::Empty);
}

// 英語分割 (artifactni) は変換に入るときに英単語とかなへ分ける。取り消しは分ける前の打鍵中に戻る。

#[test]
fn 英語分割の変換を取り消して続きを打つと取り消さずに打った結果と同じ() {
    let mut s = english_session();
    let reverted = drive(&mut s, "artifactni<space><esc>tsuite<enter>");
    let mut d = english_session();
    let direct = drive(&mut d, "artifactnitsuite<enter>");
    assert_eq!(reverted, direct);
    assert_eq!(reverted.1, "artifactについて");
}

#[test]
fn 英語分割の変換を取り消してbsしても取り消さずに打った結果と同じ() {
    let mut s = english_session();
    let reverted = drive(&mut s, "artifactni<space><esc><bs><space>");
    let mut d = english_session();
    let direct = drive(&mut d, "artifactni<bs><space>");
    assert_eq!(reverted, direct);
    assert_eq!(s.phase(), d.phase());
}

#[derive(Debug, PartialEq)]
struct AfterEnter {
    committed: String,
    enter_handled: bool,
}

fn after_enter(committed: &str, enter_handled: bool) -> AfterEnter {
    AfterEnter { committed: committed.to_string(), enter_handled }
}

fn committed_by_enter(mode: ConversionMode, keys: &str) -> AfterEnter {
    let mut s = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), mode);
    let (_, mut committed) = drive(&mut s, keys);
    let enter = s.handle(&ALLOW, Key::Enter, "\r");
    for effect in enter.effects {
        if let Effect::Insert { text, .. } = effect {
            committed.push_str(&text);
        }
    }
    AfterEnter { committed, enter_handled: enter.handled }
}

const MODES: [ConversionMode; 2] = [ConversionMode::Space, ConversionMode::Live];

#[test]
fn 英語分割の組成の句読点は和文で組成に残りenterは素通しの改行にならない() {
    for mode in MODES {
        for (key, kana) in [(".", "。"), (",", "、"), ("!", "！"), ("?", "？"), ("[", "「"), ("]", "」")] {
            assert_eq!(committed_by_enter(mode, &format!("artifactni{key}")), after_enter(&format!("artifactに{kana}"), true), "{mode:?} {key}");
        }
    }
}

#[test]
fn 英語分割の組成に足した句読点は変換を取り消しても消えない() {
    let mut s = english_session();
    assert_eq!(drive(&mut s, "artifactni.<space><esc>").0, "artifactに。");
    assert_eq!(drive(&mut s, "<enter>").1, "artifactに。");
}

#[test]
fn 英語分割の組成に足した句読点のあとも英単語はエンジンに渡さない() {
    let lexicon = FakeLexicon::default();
    let memory = lexicon.memory();
    let mut s = Session::new(Composer::new(RecordingEngine::default(), lexicon), memory, ConversionMode::Space);
    for ch in "artifactni.".chars() {
        s.handle(&ALLOW, classify(ch), &ch.to_string());
    }
    assert_eq!(s.candidate_texts(), ["artifactに。", "artifactx"]);
}

#[test]
fn 句読点で終わる英語分割の組成は文字を足す打鍵の前に確定して新しい組成を始める() {
    for mode in MODES {
        for (keys, committed, handled) in [
            ("artifactni.testmo", "artifactに。testも", true),
            ("artifactni.Test", "artifactに。Test", true),
            ("artifactni.tugiha", "artifactに。つぎは", true),
            ("artifactni.<space><esc>testmo", "artifactに。testも", true),
            ("artifactni.1", "artifactに。1", false),
            ("artifactni.(", "artifactに。（", true),
            ("artifactni.-", "artifactに。ー", true),
            ("artifactni..", "artifactに。。", true),
        ] {
            assert_eq!(committed_by_enter(mode, keys), after_enter(committed, handled), "{mode:?} {keys}");
        }
    }
}

#[test]
fn 句読点を消せば英語分割の組成の続きを打てる() {
    for mode in MODES {
        assert_eq!(committed_by_enter(mode, "artifactni.<bs>ka"), after_enter("artifactにか", true), "{mode:?}");
        assert_eq!(committed_by_enter(mode, "artifactni.<bs>"), after_enter("artifactに", true), "{mode:?}");
    }
}

#[test]
fn 句読点のあとの打鍵で確定した英単語もenterと同じく英語として覚える() {
    let lexicon = FakeLexicon::default();
    let memory = lexicon.memory();
    let mut s = Session::new(Composer::new(NullEngine, lexicon), memory.clone(), ConversionMode::Space);
    drive(&mut s, "artifactni.t");
    assert_eq!(memory.learned(), ["artifact"]);
}

#[test]
fn 英単語の語尾にasciiのかなが残る組成の句読点はasciiで確定する() {
    for mode in MODES {
        assert_eq!(committed_by_enter(mode, "artifactwok."), after_enter("artifactをk.", false), "{mode:?}");
    }
}

#[test]
fn かなを消しきった後のbsと打鍵は英字のまま続く() {
    let mut s = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    assert_eq!(drive(&mut s, "Tokyo<bs>a").0, "Tokya");
    assert_eq!(s.phase(), Phase::Literal);
}

#[test]
fn 英語らしい表示になったあと大文字を続けても表示どおりに確定する() {
    let mut s = english_session();
    assert_eq!(drive(&mut s, "enter").0, "enter");
    assert_eq!(drive(&mut s, "X").0, "enterX");
    assert_eq!(drive(&mut s, "<enter>").1, "enterX");
    assert_eq!(drive(&mut english_session(), "mergeX<enter>").1, "mergeX");
}

#[derive(Clone, Default)]
struct RecordingEngine {
    cancels: std::rc::Rc<std::cell::Cell<usize>>,
}
impl CandidateEngine for RecordingEngine {
    fn convert(&mut self, _: u64, hiragana: &str) -> Vec<String> {
        vec![hiragana.to_string(), "x".to_string()]
    }
    fn cancel(&mut self) {
        self.cancels.set(self.cancels.get() + 1);
    }
}

/// keys を打ち、Enter で確定する。engine と英語の記憶の両方を返す。
fn commit_with(gates: &Gates, keys: &str) -> (RecordingEngine, FakeMemory) {
    let engine = RecordingEngine::default();
    let lexicon = FakeLexicon::default();
    let memory = lexicon.memory();
    let mut session = Session::new(Composer::new(engine.clone(), lexicon), memory.clone(), ConversionMode::Space);
    for ch in keys.chars() {
        session.handle(gates, classify(ch), &ch.to_string());
    }
    session.handle(gates, Key::Enter, "\r");
    (engine, memory)
}

#[test]
fn 学習が許されても確定でengineの保留を取り消す() {
    let (engine, _) = commit_with(&ALLOW, "kyou ");
    assert_eq!(engine.cancels.get(), 1);
}

#[test]
fn 学習が許されなければ英語の語を覚えない() {
    let denied = Gates { learning: false, direct: false };
    let (engine, memory) = commit_with(&denied, "kyou ");
    assert_eq!(engine.cancels.get(), 1);
    assert!(memory.learned().is_empty());
}

#[test]
fn raw候補の確定でもengineを取り消す() {
    let (engine, _) = commit_with(&ALLOW, "kyou   ");
    assert_eq!(engine.cancels.get(), 1);
}

#[test]
fn 英字で確定した語は学習が許されるときだけ覚える() {
    assert_eq!(commit_with(&ALLOW, "G").1.learned(), ["G"]);
    let denied = Gates { learning: false, direct: false };
    assert!(commit_with(&denied, "G").1.learned().is_empty());
}

/// どの読みも辞書の見出しとして答える RecordingEngine (done が どね の見出しと衝突して、Space で候補が出る)。
struct HeadwordEngine(RecordingEngine);
impl CandidateEngine for HeadwordEngine {
    fn convert(&mut self, revision: u64, hiragana: &str) -> Vec<String> {
        self.0.convert(revision, hiragana)
    }
    fn cancel(&mut self) {
        self.0.cancel();
    }
    fn has_reading(&self, _: &str) -> bool {
        true
    }
}

/// done を辞書の英単語とし、done を打って Space で候補を出し、done を選ぶ。finish が確定のしかた。
fn pick_done(gates: &Gates, finish: impl FnOnce(&mut Session<HeadwordEngine, FakeLexicon, FakeMemory>, &Gates)) -> FakeMemory {
    let lexicon = FakeLexicon::default().with_english_word(|w| w == "done");
    let memory = lexicon.memory();
    let mut session = Session::new(Composer::new(HeadwordEngine(RecordingEngine::default()), lexicon), memory.clone(), ConversionMode::Space);
    for ch in "done ".chars() {
        session.handle(gates, classify(ch), &ch.to_string());
    }
    assert!(session.composer.select_candidate_text("done"));
    finish(&mut session, gates);
    memory
}

#[test]
fn 候補から選んだ英字は学習が許されるときだけ英語として覚える() {
    let enter = |s: &mut Session<_, _, _>, g: &Gates| {
        s.handle(g, Key::Enter, "\r");
    };
    assert_eq!(pick_done(&ALLOW, enter).learned(), ["done"]);
    assert_eq!(pick_done(&ALLOW, |s, g| drop(s.commit_selected(g, "done"))).learned(), ["done"]);
    let denied = Gates { learning: false, direct: false };
    assert!(pick_done(&denied, enter).learned().is_empty());
}

/// done の raw 候補の 1 始まりの番号。
fn done_number(session: &Session<HeadwordEngine, FakeLexicon, FakeMemory>) -> char {
    let index = session.composer.candidates().iter().position(|c| c.text == "done").expect("done is a candidate");
    char::from_digit(index as u32 + 1, 10).expect("done is within the digit picks")
}

/// done を打って Space で候補を出し、done に移ってから keys を打つ (選択の確定は keys に任せる)。
fn pick_done_with_keys(gates: &Gates, pick: impl FnOnce(&mut Session<HeadwordEngine, FakeLexicon, FakeMemory>, &Gates), keys: &str) -> FakeMemory {
    pick_done(gates, |s, g| {
        pick(s, g);
        for ch in keys.chars() {
            s.handle(g, classify(ch), &ch.to_string());
        }
    })
}

#[test]
fn 数字キーで選んだ英字も学習が許されるときだけ英語として覚える() {
    // 候補ウィンドウが開いている (pick_done が done を選んだ) 状態から、先頭へ戻して done の番号キーで選び直す。
    let by_digit = |s: &mut Session<_, _, _>, g: &Gates| {
        assert!(s.composer.select_candidate(0));
        let number = done_number(s);
        s.handle(g, classify(number), &number.to_string());
    };
    assert_eq!(pick_done(&ALLOW, by_digit).learned(), ["done"]);
    let denied = Gates { learning: false, direct: false };
    assert!(pick_done(&denied, by_digit).learned().is_empty());
}

#[test]
fn 英字を選んだまま文字や記号を打って確定しても英語として覚える() {
    for keys in ["a", "."] {
        assert_eq!(pick_done_with_keys(&ALLOW, |_, _| {}, keys).learned(), ["done"], "{keys}");
    }
}

#[test]
fn 直接入力では英字を選んでいても覚えない() {
    let direct = Gates { learning: true, direct: true };
    let memory = pick_done(&ALLOW, |s, _| {
        s.handle(&direct, classify('a'), "a");
    });
    assert!(memory.learned().is_empty());
}

#[test]
fn 入力ソース切り替えなどの確定では英字を選んだことにしない() {
    let memory = pick_done(&ALLOW, |s, g| drop(s.commit_composition(g)));
    assert!(memory.learned().is_empty());
}

fn inserted(outcome: &Outcome) -> Vec<&str> {
    outcome.effects.iter().filter_map(|e| if let Effect::Insert { text: t, .. } = e { Some(t.as_str()) } else { None }).collect()
}

#[test]
fn 直前が_ascii_なら組成の先頭の記号を半角のまま入れる() {
    for ch in "!?(){}.,:;".chars() {
        let mut session = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
        session.set_context("hello", None, false);
        let outcome = session.handle(&ALLOW, classify(ch), &ch.to_string());
        assert!(outcome.handled, "{ch}");
        assert_eq!(inserted(&outcome), [ch.to_string()], "{ch}");
        assert_eq!(session.phase(), Phase::Empty, "{ch}");
    }
}

#[test]
fn 文脈が無いか日本語で終わるときは記号を今までどおり全角にする() {
    for context in ["", "   ", "今日は", "hello。"] {
        let mut session = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
        session.set_context(context, None, false);
        let outcome = session.handle(&ALLOW, classify('!'), "!");
        assert!(inserted(&outcome).is_empty(), "{context:?}");
        assert_eq!(session.marked_text(), "！", "{context:?}");
    }
}

#[test]
fn 直前が_ascii_でも_括弧とハイフンなどは日本語のまま() {
    for (ch, want) in [('[', "「"), (']', "」"), ('-', "ー"), ('/', "・"), ('~', "〜")] {
        let mut session = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
        session.set_context("hello", None, false);
        session.handle(&ALLOW, classify(ch), &ch.to_string());
        assert_eq!(session.marked_text(), want, "{ch}");
    }
}

#[test]
fn 組成の途中の記号は文脈に関わらず今までどおり() {
    let mut session = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    session.set_context("hello", None, false);
    session.handle(&ALLOW, classify('a'), "a");
    session.handle(&ALLOW, classify('!'), "!");
    assert_eq!(session.marked_text(), "あ！");
}

#[test]
fn 対応する開き括弧が今の行にあれば閉じ括弧の幅はそれに合わせる() {
    for (context, want_direct) in [
        ("（dev", false),
        ("今日は（dev", false),
        ("foo(日本語", true),
        ("foo(bar", true),
        ("（a）foo(bar", true),
        ("foo(bar)（baz", false),
        ("(a)", true),
        ("（a）dev", true),
        ("前の行（\nfoo", true),
    ] {
        let mut session = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
        session.set_context(context, None, false);
        let outcome = session.handle(&ALLOW, classify(')'), ")");
        if want_direct {
            assert_eq!(inserted(&outcome), [")"], "{context:?}");
            assert_eq!(session.phase(), Phase::Empty, "{context:?}");
        } else {
            assert!(inserted(&outcome).is_empty(), "{context:?}");
            assert_eq!(session.marked_text(), "）", "{context:?}");
        }
    }
}

#[test]
fn 空行の先頭だけハイフンを半角で表示する() {
    for (context, want) in [("", "-"), ("前の行\n  ", "-"), ("コーヒ", "ー")] {
        let mut session = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Live);
        session.set_context(context, None, false);
        session.handle(&ALLOW, classify('-'), "-");
        assert_eq!(session.marked_text(), want, "{context:?}");
        assert_eq!(session.composer.commit_preview(), want);
    }
}

#[test]
fn 行頭のハイフンの直後の_gt_は矢印にする() {
    let mut session = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    session.handle(&ALLOW, classify('-'), "-");
    assert_eq!(session.marked_text(), "-");
    session.handle(&ALLOW, classify('>'), ">");
    assert_eq!(session.marked_text(), "->");
    assert_eq!(session.composer.commit_preview(), "->");
}

#[test]
fn lt_の直後のハイフンは長音にしない() {
    let mut session = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    session.handle(&ALLOW, classify('<'), "<");
    session.set_context("<", None, false);
    let outcome = session.handle(&ALLOW, classify('-'), "-");
    assert_eq!(inserted(&outcome), ["-"]);
    assert_eq!(session.marked_text(), "");
}

#[test]
fn lt_のあとにカーソルが動いたら_ハイフンは長音のまま() {
    let mut session = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
    session.handle(&ALLOW, classify('<'), "<");
    session.forget_last_key();
    session.set_context("<", None, false);
    let outcome = session.handle(&ALLOW, classify('-'), "-");
    assert!(inserted(&outcome).is_empty());
    assert_eq!(session.marked_text(), "ー");
}

#[test]
fn 未確定の_n_は_ん_として表示しenterでそのまま確定する() {
    for keys in ["kyon", "min", "shinbun", "kanpan", "rainen"] {
        let (committed, shown) = after(keys);
        assert_eq!(committed, "", "{keys}");
        assert!(shown.ends_with('ん'), "{keys}: {shown}");
        assert_eq!(typed(keys), shown, "{keys}: Enter は表示されているものを確定する");
    }
}

#[test]
fn n_のあとの打鍵は_ん_を差し替え_消し_確定する() {
    let case = |keys: &str, marked: &str, committed: &str| {
        assert_eq!(after(keys), (String::new(), marked.to_string()), "{keys}");
        assert_eq!(typed(keys), committed, "{keys}<enter>");
    };
    case("mina", "みな", "みな");
    case("min\u{8}", "み", "み");
    case("minn", "みん", "みん");
    case("min'", "みん", "みん");
    case("mink", "みんk", "みんk");
    case("miny", "みny", "みny");
    case("kyonk", "きょんk", "きょんk");
}

#[test]
fn 単独の_n_と_n_以外の未確定のローマ字は今までどおり() {
    assert_eq!(after("n"), (String::new(), "n".to_string()));
    assert_eq!(typed("n"), "n", "かなが 1 つも無い n は ん にしない");
    assert_eq!(after("nk"), (String::new(), "nk".to_string()));
    assert_eq!(typed("nk"), "nk");
    assert_eq!(after("kyout"), (String::new(), "きょうt".to_string()));
    assert_eq!(typed("kyout"), "きょうt", "表示のまま確定する");
}

#[test]
fn ん_を見せている間の_esc_は組成を捨てる() {
    assert_eq!(after("kyon\u{1b}"), (String::new(), String::new()));
    assert_eq!(after("min\u{1b}"), (String::new(), String::new()));
}

#[test]
fn 英字入力のあとの_n_は_ん_にしない() {
    assert_eq!(after("kyouTokyon"), (String::new(), "きょうTokyon".to_string()));
    assert_eq!(typed("kyouTokyon"), "きょうTokyon");
    assert_eq!(typed("Tokyon"), "Tokyon");
}

/// 読みを【】で囲んだ 1 候補だけを返す (live の変換結果が読みと違って見える)。
struct BracketEngine;
impl CandidateEngine for BracketEngine {
    fn convert(&mut self, _: u64, hiragana: &str) -> Vec<String> {
        vec![format!("【{hiragana}】")]
    }
    fn cancel(&mut self) {}
}

/// live で打鍵列を流し、(Enter 前の下線付きの文字列, Enter で確定された文字列) を返す。
fn live_shown_and_committed(keys: &str) -> (String, String) {
    let mut session = Session::new(Composer::new(BracketEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Live);
    for ch in keys.chars() {
        session.handle(&ALLOW, classify(ch), &ch.to_string());
    }
    let shown = session.marked_text();
    let outcome = session.handle(&ALLOW, Key::Enter, "\r");
    (shown, inserted(&outcome).concat())
}

#[test]
fn liveは_n_を_ん_にした読みで変換し表示のまま確定する() {
    for (keys, shown) in [
        ("shinbun", "【しんぶん】"),
        ("shinbunn", "【しんぶん】"),
        ("shinbun'", "【しんぶん】"),
        ("shinbun\u{8}", "【しんぶ】"),
        ("shinbuna", "【しんぶな】"),
        ("min", "みん"),
        ("mina", "みな"),
    ] {
        assert_eq!(live_shown_and_committed(keys), (shown.to_string(), shown.to_string()), "{keys}");
    }
}

#[test]
fn 矢印のgtを_bs_で消すと直前の表記に戻る() {
    for (context, want) in [("", "-"), ("コーヒ", "ー")] {
        let mut session = Session::new(Composer::new(NullEngine, FakeLexicon::default()), FakeMemory::default(), ConversionMode::Space);
        session.set_context(context, None, false);
        session.handle(&ALLOW, classify('-'), "-");
        session.handle(&ALLOW, classify('>'), ">");
        session.handle(&ALLOW, Key::Backspace, "\u{7f}");
        assert_eq!(session.marked_text(), want, "{context:?}");
    }
}

#[test]
fn 行頭の英語と判定した短い語を学習せず日本語の文中では変換する() {
    let mut session = remembering_session();
    session.set_live(true);
    session.set_context("前の行\n  ", None, false);
    assert_eq!(drive(&mut session, "can<space>").1, "can ");
    assert!(session.memory.learned().is_empty());
    session.set_context("この", None, false);
    assert!(drive(&mut session, "can<space>").1.is_empty());
    assert!(matches!(session.phase(), Phase::Converting { .. }));
}
