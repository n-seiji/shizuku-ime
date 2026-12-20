#![forbid(unsafe_code)]

// session.rs - 1 キーぶんの判断。ローマ字バッファと composer を持ち、キーを受けて状態を進め、
// Cocoa に対して行うべきこと (Effect) の列を返す。imk.rs は Effect を実行するだけで、ここは headless で動く。

use crate::composer::{CandidateEngine, Committed, Composer, Phase};
use crate::deps::{EnglishMemory, Lexicon};
use crate::keymap::{self, Action, Key};
use crate::kkc::tail::Tail;
use crate::translit::{Case, Form};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    SetMarked(String),
    /// アプリへ入れる文字列。`tail` は、確定した engine の候補の最後の語の右の連接 ID と最後の文節の読み・表記 (それ以外の挿入は None)。文脈に覚える。
    Insert { text: String, tail: Option<Tail> },
    /// 候補ウィンドウを出し、選択中の行 (0 起点) をハイライトする。
    ShowCandidates { selected: usize },
    HideCandidates,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// アプリへ素通しせず処理したか。
    pub handled: bool,
    /// 動作表で引いた動作。ローマ字バッファ側で済んだときは None。
    pub action: Option<Action>,
    /// 動作を決めた時点の局面 (ローマ字バッファの確定後)。
    pub phase: Phase,
    pub effects: Vec<Effect>,
}

/// 変換モード。持ち主は Session だけ (実体は composer の live)。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConversionMode {
    Live,
    Space,
}

/// 1 回の入力処理で許される外向きの動き。入口で必ず渡す (既定値は持たない。本番では Controller が毎回作る)。
/// bundle id が取れないときは学習を許可する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gates {
    /// 確定を学習してよい (セキュア入力中・パスワード管理アプリ・学習無効時は false)。
    pub learning: bool,
    /// 変換せず打鍵をそのまま素通しする (セキュア入力中だけ true。パスワード管理アプリは学習と文脈だけ止める)。
    pub direct: bool,
}

pub struct Session<E: CandidateEngine, L: Lexicon, M: EnglishMemory> {
    composer: Composer<E, L>,
    memory: M,
    /// 直近の `set_context` の文脈と、英語を打つアプリか。確定してすぐ次の組成を始めるキーで、engine の文脈を確定の分だけ進めるのに使う。
    context: String,
    english_app: bool,
    /// このセッションが最後に処理したキーが、`<` の直接挿入だったか。
    last_key_was_lt: bool,
}

/// 直前が半角のときに、組成の先頭でも半角のまま入れる記号。`[ ] - / ~` は含めない。
const HALF_WIDTH_AFTER_ASCII: &str = "!?(){}.,:;";

impl<E: CandidateEngine, L: Lexicon, M: EnglishMemory> Session<E, L, M> {
    pub fn new(mut composer: Composer<E, L>, memory: M, mode: ConversionMode) -> Self {
        composer.set_live(mode == ConversionMode::Live);
        Self {
            composer,
            memory,
            context: String::new(),
            english_app: false,
            last_key_was_lt: false,
        }
    }

    /// アプリで直前に打った文字列 (空なら文脈なし)と、その最後の文節 (`tail`: 最後の語の右の連接 ID と読み・表記。無ければ文頭から変換する)。組成の先頭で渡す。
    /// `english_app` はそのアプリが英語を打つアプリか。true なら、審判は行頭 (空の行・インデントだけ) でも英語の語を聞く。
    /// 変換の文脈になり、今の行 (最後の改行より後ろ) の末尾が ASCII なら組成の先頭の記号を半角のまま入れる。
    pub fn set_context(&mut self, context: &str, tail: Option<Tail>, english_app: bool) {
        self.composer.set_language_context(context, english_app);
        self.composer.engine_mut().set_context(context, tail, english_app);
        self.context.clear();
        self.context.push_str(context);
        self.english_app = english_app;
    }

    pub fn english_app(&self) -> bool {
        self.english_app
    }

    pub fn phase(&self) -> Phase {
        self.composer.phase()
    }

    pub fn mode(&self) -> ConversionMode {
        if self.composer.is_live() {
            ConversionMode::Live
        } else {
            ConversionMode::Space
        }
    }

    /// 未確定のローマ字か組成中の文がある。
    pub fn has_pending(&self) -> bool {
        self.composer.has_romaji() || !self.composer.is_empty()
    }

    pub fn candidate_texts(&self) -> Vec<String> {
        self.composer.candidates().iter().map(|c| c.text.clone()).collect()
    }

    pub fn suggestion(&self, app: Option<&str>) -> Option<String> {
        if !self.composer.is_live() || !matches!(self.phase(), Phase::Composing | Phase::Dangling | Phase::Literal | Phase::Mixed) {
            return None;
        }
        let marked = self.marked_text();
        app.and_then(|id| crate::context::with(|store| store.continuation(id, &marked, std::time::Instant::now())))
            .or_else(|| self.composer.alternative(&marked))
            .or_else(|| {
                if self.composer.has_romaji() || !crate::context::ends_with_word(&marked) {
                    return None;
                }
                crate::judge::continuation(&self.context, &marked).map(|suffix| marked + &suffix)
            })
    }

    pub fn accept_suggestion(&mut self, gates: &Gates, text: String) -> Vec<Effect> {
        if self.composer.begin_conversion() && self.composer.select_candidate_text(&text) {
            let mut fx = Vec::new();
            self.commit_and_insert(gates, "", &mut fx);
            return fx;
        }
        self.composer.discard();
        vec![Effect::SetMarked(String::new()), Effect::Insert { text, tail: None }, Effect::HideCandidates]
    }

    /// 組成の先頭の記号を半角のまま入れるか。`)` は、今の行に閉じていない開き括弧があればそれと同じ幅、なければ直前が ASCII かで決める。
    fn half_width_at_start(&self, text: &str) -> bool {
        if text == ")" {
            match crate::context::unmatched_paren(&self.context) {
                Some('(') => return true,
                Some(_) => return false,
                None => {}
            }
        }
        (text == "/" && self.context.ends_with('.'))
            || (HALF_WIDTH_AFTER_ASCII.contains(text) && crate::context::ends_ascii(&self.context))
    }

    /// 組成に入る `)` を全角にするか。今の行 (文脈 + 組成中の文字列) の、閉じていない開き括弧のうちいちばん内側が `（` のとき。
    /// 英語の組成 (Dangling / Literal / Mixed) に入る `)` は、かなの組成の `)` (→ `）`) と同じ幅にそろえる。
    fn closes_full_width(&self, text: &str) -> bool {
        text == ")" && crate::context::unmatched_paren(&format!("{}{}", self.context, self.composer.commit_preview())) == Some('（')
    }

    /// 変換モードを切り替える。組成中なら表示を新しいモードに合わせ直す。
    pub fn set_live(&mut self, live: bool) -> Vec<Effect> {
        self.composer.set_live(live);
        if self.composer.is_empty() {
            return Vec::new();
        }
        vec![Effect::SetMarked(self.marked_text())]
    }

    /// 候補ウィンドウのハイライト移動 (candidateSelectionChanged:)。選べたときだけ表示を更新する。
    pub fn select_highlight(&mut self, text: &str) -> Vec<Effect> {
        if self.composer.select_candidate_text(text) {
            vec![Effect::SetMarked(self.composer.display().to_string())]
        } else {
            Vec::new()
        }
    }

    /// 下線付きで見せる文字列。
    pub fn marked_text(&self) -> String {
        self.composer.preedit()
    }

    /// キー処理の入口。キーを動作表で解決して実行する。
    pub fn handle(&mut self, gates: &Gates, key: Key, text: &str) -> Outcome {
        let after_lt = self.last_key_was_lt && self.context.ends_with('<');
        self.last_key_was_lt = false;
        let outcome = self.handle_key(gates, key, text, after_lt);
        self.last_key_was_lt = outcome.action == Some(Action::InsertDirect) && text == "<";
        outcome
    }

    /// セッションを通らないキー (カーソル移動・ショートカット) があった。`<-` の判定をそこで切る。
    pub fn forget_last_key(&mut self) {
        self.last_key_was_lt = false;
    }

    fn handle_key(&mut self, gates: &Gates, key: Key, text: &str, after_lt: bool) -> Outcome {
        let mut fx = Vec::new();
        let phase = self.phase();
        if gates.direct {
            // 直接入力: 作文中だった分 (未確定ローマ字を含む) は表示どおり確定し、キーは素通しにする。
            self.composer.flush_romaji_for_commit();
            if !self.composer.is_empty() {
                self.commit_and_insert(&Gates { learning: false, ..*gates }, "", &mut fx);
            }
            return Outcome { handled: false, action: Some(Action::PassThrough), phase, effects: fx };
        }
        // `n'` のように、ローマ字表が記号を含む打鍵列は記号キーでも表を優先する。
        let key = match text.chars().collect::<Vec<_>>()[..] {
            [ch] if !ch.is_ascii_alphabetic() && self.composer.accepts_romaji(ch) => {
                Key::Letter { upper: false }
            }
            _ => key,
        };
        let loanword = key == Key::Hyphen && self.composer.continues_dev_loanword();
        if !loanword && let Some(handled) = self.prepare(key, &mut fx) {
            return Outcome { handled, action: None, phase, effects: fx };
        }
        let phase = self.phase();
        if phase == Phase::Empty && ((after_lt && key == Key::Hyphen)
            || (matches!(key, Key::Punct | Key::Mark) && text.len() == 1 && self.half_width_at_start(text)))
        {
            fx.push(Effect::Insert { text: text.to_string(), tail: None });
            return Outcome { handled: true, action: Some(Action::InsertDirect), phase, effects: fx };
        }
        // 数字を含む開発用語 (md5) は、数字で組成を区切らない (区切ると Enter が素通しの改行になる)。
        let continues_word = matches!(key, Key::Digit(_)) && self.composer.digit_continues_dev_word(text);
        // 頭 (英単語・略語) + かなのあとの数字も句読点と同じに、かなだけの組成と同じ数字として足す。英字の区切りにすると、続くローマ字がかなにならず打鍵のまま残る (`APIwo3kaiyobu`)。
        let continues_kana = (key == Key::Hyphen && self.composer.hyphen_continues_kana()) || (key == Key::Punct && self.composer.punct_continues_kana())
            || (matches!(key, Key::Digit(_)) && self.composer.digit_continues_kana())
            // 数字のあとかなに戻した組成は、記号 (: /) もかなだけの組成と同じ。小文字の頭は、記号の flush で英語分割が Mixed に組み直されるので、ここで読みへ続ける。
            || (key == Key::Mark && self.composer.kana_after_digit() && self.composer.digit_continues_kana());
        let action = if loanword || continues_kana || continues_word {
            Action::TypeText
        } else {
            match keymap::action_for(phase, key) {
                Action::Convert if phase == Phase::Composing && key == Key::Space => {
                    if self.composer.is_leading_hyphen() {
                        Action::CommitThenSpace
                    } else if crate::context::at_line_start(&self.context) && self.composer.is_english_starter() {
                        self.composer.transliterate(Form::HalfAlnum(Case::Typed));
                        Action::CommitThenSpace
                    } else {
                        Action::Convert
                    }
                }
                Action::TypeRomaji | Action::TypeLiteral | Action::TypeText
                    if self.composer.closed_by_punct_after_english_head() && !(matches!(key, Key::Digit(_)) && self.composer.symbol_after_digit()) =>
                {
                    Action::CommitThenRestart
                }
                action => action,
            }
        };
        if action == Action::CommitThenRestart {
            let (committed, tail) = self.commit_and_insert(gates, "", &mut fx);
            // 続きのキーは確定した文字列の右で打たれる。Controller が文脈を渡し直すのは次のキーからなので、ここで進める (文脈を覚えてよいときだけ)。
            if gates.learning {
                let context = format!("{}{committed}", self.context);
                self.set_context(&context, tail, self.english_app);
            }
            let restarted = self.handle(gates, key, text);
            fx.extend(restarted.effects);
            return Outcome { handled: restarted.handled, action: Some(action), phase, effects: fx };
        }
        let handled = self.perform(gates, action, text, &mut fx);
        Outcome { handled, action: Some(action), phase, effects: fx }
    }

    /// 候補ウィンドウでの選択を確定する (candidateSelected:)。
    pub fn commit_selected(&mut self, gates: &Gates, text: &str) -> Vec<Effect> {
        let mut fx = Vec::new();
        if self.composer.select_candidate_text(text) {
            self.commit_and_insert(gates, "", &mut fx);
        }
        fx
    }

    /// 入力ソースの切り替えなどによる確定 (commitComposition:)。
    pub fn commit_composition(&mut self, gates: &Gates) -> Vec<Effect> {
        self.last_key_was_lt = false;
        let mut fx = Vec::new();
        self.composer.flush_romaji_for_commit();
        if !self.composer.is_empty() {
            // フォーカス喪失などによる確定は、英語を「選んだ」のではないので、選択による学習はしない。
            let (text, tail) = self.commit(gates, false);
            fx.push(Effect::Insert { text, tail });
        }
        fx.push(Effect::HideCandidates);
        fx
    }

    /// 確定して、学習してよければ英語の語を覚える。学習の可否を判定するのはここだけ。engine の保留は常に取り消す。
    /// chosen は、利用者が確定を選んだ (commitComposition ではない) とき true。候補から選んだ英字はそのときだけ学習する。
    /// 戻り値は確定した文字列と、その最後の文節 (`Tail`)。
    fn commit(&mut self, gates: &Gates, chosen: bool) -> (String, Option<Tail>) {
        let Committed { text, english, picked, tail } = self.composer.commit();
        self.composer.engine_mut().cancel();
        if gates.learning {
            for word in english.iter().chain(picked.iter().filter(|_| chosen)) {
                self.memory.learn(word);
            }
        }
        (text, tail)
    }

    fn refresh_marked(&self, fx: &mut Vec<Effect>) {
        fx.push(Effect::SetMarked(self.marked_text()));
    }

    /// 現在の表示内容を確定して挿入する。suffix は確定直後に続けて入れる文字列 (続けると文字列は engine の候補で終わらないので、連接 ID は覚えない)。
    /// 戻り値は挿入した文字列と、覚えた `Tail`。
    fn commit_and_insert(&mut self, gates: &Gates, suffix: &str, fx: &mut Vec<Effect>) -> (String, Option<Tail>) {
        let (text, tail) = self.commit(gates, true);
        let text = format!("{text}{suffix}");
        let tail = tail.filter(|_| suffix.is_empty());
        fx.push(Effect::SetMarked(String::new()));
        fx.push(Effect::Insert { text: text.clone(), tail: tail.clone() });
        fx.push(Effect::HideCandidates);
        (text, tail)
    }

    /// 入力途中の表示を更新して候補ウィンドウを閉じる。
    fn show_typing(&self, fx: &mut Vec<Effect>) -> bool {
        self.refresh_marked(fx);
        fx.push(Effect::HideCandidates);
        true
    }

    /// 選択中の候補を表示し、候補ウィンドウを出してハイライトを合わせる。
    fn show_selection(&self, fx: &mut Vec<Effect>) -> bool {
        self.refresh_marked(fx);
        if let Phase::Converting { selected, .. } = self.phase() {
            fx.push(Effect::ShowCandidates { selected });
        }
        true
    }

    /// 動作表に引く前の、ローマ字バッファ側の後始末。ここで処理が済んだら Some。
    fn prepare(&mut self, key: Key, fx: &mut Vec<Effect>) -> Option<bool> {
        let flushes = matches!(
            key,
            Key::Space
                | Key::ShiftSpace
                | Key::Digit(_)
                | Key::Punct
                | Key::Mark
                | Key::Hyphen
                | Key::Symbol
                | Key::Enter
                | Key::Control
                | Key::Letter { upper: true }
                | Key::Translit(_)
        );
        if key == Key::Enter {
            self.composer.flush_romaji_for_commit();
        } else if flushes {
            self.composer.flush_romaji();
        }
        let has_romaji = self.composer.has_romaji();
        match key {
            Key::Backspace if has_romaji => {
                self.composer.backspace_romaji();
                self.refresh_marked(fx);
                Some(true)
            }
            Key::Escape => {
                self.composer.clear_romaji();
                if has_romaji && self.composer.is_empty() {
                    fx.push(Effect::SetMarked(String::new()));
                    return Some(true);
                }
                None
            }
            _ => None,
        }
    }

    fn perform(&mut self, gates: &Gates, action: Action, text: &str, fx: &mut Vec<Effect>) -> bool {
        match action {
            Action::PassThrough => false,
            Action::InsertSpace => {
                fx.push(Effect::Insert { text: " ".to_string(), tail: None });
                true
            }
            Action::InsertDirect => {
                fx.push(Effect::Insert { text: text.to_string(), tail: None });
                true
            }
            Action::TypeRomaji => {
                self.composer.type_romaji(text);
                self.show_typing(fx)
            }
            Action::StartLiteral | Action::TypeLiteral => {
                let text = if self.closes_full_width(text) { "）" } else { text };
                self.composer.push_literal(text);
                self.show_typing(fx)
            }
            Action::TypeText => {
                if text == "-" && self.composer.is_empty() && (crate::context::at_line_start(&self.context) || (self.context.ends_with(' ') && crate::context::ends_ascii(&self.context))) {
                    self.composer.start_hyphen();
                } else {
                    self.composer.type_text(text);
                }
                self.show_typing(fx)
            }
            Action::Convert => {
                self.composer.begin_conversion();
                self.refresh_marked(fx);
                true
            }
            Action::NextCandidate => {
                self.composer.advance();
                self.show_selection(fx)
            }
            Action::PrevCandidate => {
                self.composer.retreat();
                self.show_selection(fx)
            }
            Action::CommitThenPassThrough => {
                self.commit_and_insert(gates, "", fx);
                false
            }
            Action::PickCandidate(number) => {
                // 候補が 9 件を超えてパネルがスクロールした後は、行番号と数字の対応が分からないので何もしない。
                if self.composer.digits_pick() && self.composer.select_candidate(usize::from(number) - 1) {
                    self.commit_and_insert(gates, "", fx);
                }
                true
            }
            Action::Commit => {
                self.commit_and_insert(gates, "", fx);
                true
            }
            Action::CommitThenSpace => {
                self.commit_and_insert(gates, " ", fx);
                true
            }
            Action::CommitThenInsert => {
                let text = if self.closes_full_width(text) { "）" } else { text };
                self.commit_and_insert(gates, text, fx);
                true
            }
            // handle が先に処理するのでここには来ない。
            Action::CommitThenRestart => false,
            Action::Clear => {
                self.composer.discard();
                self.show_typing(fx)
            }
            Action::Revert => {
                self.composer.revert();
                self.show_typing(fx)
            }
            Action::Transliterate(form) => {
                self.composer.transliterate(form) && self.show_typing(fx)
            }
            Action::DeleteBack => self.composer.backspace() && self.show_typing(fx),
        }
    }
}

#[cfg(test)]
mod tests;
