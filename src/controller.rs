#![forbid(unsafe_code)]

//! キー処理の結果 (Effect) を画面側へ反映する層。Cocoa には触れず、ホストアプリ・候補パネル・環境は trait の向こうにある。
//! 本番は imk.rs / imk_client.rs が実装し、simulate.rs と下のテストは fake を差す。
//!
//! 借用の規則: `session` の RefCell を借りたまま TextClient / CandidatePanel / Environment を呼ばない。
//! 本物のパネルは show / move_highlight の中から candidates: などを同期で呼び戻し、session を再借用する。

use std::cell::{Cell, OnceCell, RefCell};
use std::time::{Duration, Instant};

use crate::composer::{Composer, Phase};
use crate::deps::{EnglishMemory, Lexicon, ProdLexicon, ProdMemory};
use crate::input::{self, KeyInput, Route};
use crate::keymap::Key;
use crate::kkc::tail::Tail;
use crate::kkc::RustEngine;
use crate::outbound;
use crate::session::{ConversionMode, Effect, Gates, Outcome, Session};

// 120 Hz の 1 フレームを目安に、遅いホストにはカーソル移動が続いても毎回問い合わせない。
const CONTEXT_BUDGET: Duration = Duration::from_millis(8);
const CONTEXT_RETRY: Duration = Duration::from_secs(1);

/// ホストアプリのテキスト入力。
pub trait TextClient {
    fn insert(&self, text: &str);
    fn set_marked(&self, text: &str);
    fn bundle_id(&self) -> Option<String>;
    fn preceding_text(&self, _deadline: Instant) -> Option<String> { None }
}

/// 候補パネル。行番号は問い合わせず、Controller が追跡する。
pub trait CandidatePanel {
    /// 出す。非表示から読み直したなら true (ハイライトは先頭に戻る)。
    fn show(&self) -> bool;
    fn hide(&self);
    fn move_highlight(&self, delta: isize);
}

/// アプリ全体の状態・外部への出口。
pub trait Environment {
    fn learning_enabled(&self) -> bool { true }
    fn secure_input(&self) -> bool;
    /// ライブ変換が有効か。アプリ全体で 1 つの設定 (全コントローラが共有し、再起動後も残る)。
    fn live_conversion(&self) -> bool;
    fn set_live_conversion(&self, enabled: bool);
    /// 入力中 (Phase が Empty 以外) かどうか。変わりうる操作のあとに、現在の値で呼ぶ (何度呼んでもよい)。
    /// 本番は App Nap を止める活動の開始 / 終了に使う。
    fn set_composing(&self, _composing: bool) {}
    fn log(&self, line: &str);
    /// URL を既定のブラウザで開くよう頼む。開けたら true。
    fn open_url(&self, url: &str) -> bool;
    /// 名前と数値だけを渡すこと。
    fn trace(&self, entry: &str, fields: &str);
}

pub fn new_session(mode: ConversionMode) -> Session<RustEngine, ProdLexicon, ProdMemory> {
    Session::new(Composer::new(RustEngine::new(), ProdLexicon), ProdMemory, mode)
}

/// 生きている間 `flag` を true にし、panic で巻き戻っても false に戻す。
struct FlagGuard<'a>(&'a Cell<bool>);

impl<'a> FlagGuard<'a> {
    fn set(flag: &'a Cell<bool>) -> Self {
        flag.set(true);
        Self(flag)
    }
}

impl Drop for FlagGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// ホストの文章は連続入力の間だけ使い、アプリ別の履歴には入れない。
enum CursorContext {
    Unread,
    History,
    Active(String),
}

/// L / M の既定は本番の語彙と記憶。テストだけが fake に差し替える。
pub struct Controller<C, P, E, L: Lexicon = ProdLexicon, M: EnglishMemory = ProdMemory> {
    /// トレース用の通し番号 (コントローラの見分け)。
    id: u64,
    session: RefCell<Session<RustEngine, L, M>>,
    panel: P,
    env: E,
    last_client: RefCell<Option<C>>,
    /// show_candidates がパネルを更新している間 true。パネルが同期で呼び戻す選択変更を無視する。
    syncing: Cell<bool>,
    /// 候補パネルがハイライトしている行。パネルの行番号 API は使えないので、こちらで追跡する。
    panel_line: Cell<usize>,
    suggestion: RefCell<Option<String>>,
    cursor_context: RefCell<CursorContext>,
    retry_context_after: Cell<Option<Instant>>,
    /// クライアントの bundle id。コントローラは 1 つのクライアントに付くので、最初に取れたものを使い回す。
    /// 取れなかったときは入れず、次の機会に取り直す。
    bundle_id: OnceCell<String>,
}

impl<C: TextClient + Clone, P: CandidatePanel, E: Environment, L: Lexicon, M: EnglishMemory> Controller<C, P, E, L, M> {
    pub fn new(id: u64, session: Session<RustEngine, L, M>, panel: P, env: E) -> Self {
        Self {
            id,
            session: RefCell::new(session),
            panel,
            env,
            last_client: RefCell::new(None),
            syncing: Cell::new(false),
            panel_line: Cell::new(0),
            suggestion: RefCell::new(None),
            cursor_context: RefCell::new(CursorContext::Unread),
            retry_context_after: Cell::new(None),
            bundle_id: OnceCell::new(),
        }
    }

    pub fn phase(&self) -> Phase {
        self.session.borrow().phase()
    }

    pub fn mode(&self) -> ConversionMode {
        self.session.borrow().mode()
    }

    /// パネル更新中か。呼び戻された選択変更は無視するので、呼び出し側は Cocoa の値を読む前に見てよい。
    pub fn is_syncing(&self) -> bool {
        self.syncing.get()
    }

    pub fn candidate_texts(&self) -> Vec<String> {
        if let Some(text) = self.suggestion.borrow().as_ref() {
            return vec![text.clone()];
        }
        self.session.borrow().candidate_texts()
    }

    pub fn marked_text(&self) -> String {
        self.session.borrow().marked_text()
    }

    fn client(&self) -> Option<C> {
        self.last_client.borrow().clone()
    }

    pub fn on_key_event(&self, event: &KeyInput, client: C) -> bool {
        self.on_key(input::route_while(event, self.is_composing()), client)
    }

    /// キー 1 打。処理したら true (false ならホストアプリへ素通しする)。
    fn on_key(&self, route: Route, client: C) -> bool {
        let handled = self.on_key_inner(route, client);
        if !handled {
            self.cursor_context.replace(CursorContext::Unread);
        }
        self.sync_activity();
        handled
    }

    /// 入力中かどうかを環境へ伝える (Empty に戻ったら終わらせる)。
    fn sync_activity(&self) {
        // panic の後始末 (reset_after_panic) からも呼ぶので、借用中なら (状態が分からないので) 触らない。
        if let Ok(session) = self.session.try_borrow() {
            self.env.set_composing(session.phase() != Phase::Empty);
        }
    }

    fn on_key_inner(&self, route: Route, client: C) -> bool {
        if route != Route::PassThrough {
            *self.last_client.borrow_mut() = Some(client.clone());
            self.sync_conversion_mode();
        }
        if matches!(route, Route::PassThrough | Route::Navigation) {
            if let Ok(mut session) = self.session.try_borrow_mut() {
                session.forget_last_key();
            }
        }
        match route {
            // Cmd / Ctrl / Option のショートカット (貼り付け・取り消し・全選択・Ctrl+P など) は、文脈を捨てない。
            // ホストがカーソルを動かすとマーク文字列も付いて動くので、組成中なら先に確定してから素通しする。
            Route::PassThrough => {
                self.env.trace("handleEvent", "key=Shortcut action=PassThrough");
                self.commit_if_composing(&client);
                false
            }
            Route::Translit(form) => self.dispatch(Key::Translit(form), "", &client),
            Route::Keys(keys) => {
                let handled = keys.iter().fold(false, |handled, (key, text)| self.dispatch(*key, text, &client) || handled);
                if !handled {
                    keys.iter().for_each(|(key, text)| self.remember_pass_through(*key, text, &client));
                }
                handled
            }
            Route::Navigation => {
                let has_pending = self.session.borrow().has_pending();
                self.env.trace(
                    "handleEvent",
                    &format!("id={} mode={:?} key=Navigation phase={:?} handled={has_pending}", self.id, self.mode(), self.phase()),
                );
                has_pending
            }
        }
    }

    /// パネルのハイライトが動いた。
    pub fn on_selection_changed(&self, text: &str) {
        if self.syncing.get() {
            return;
        }
        let Some(client) = self.client() else { return };
        self.env.trace("candidateSelectionChanged", &format!("phase={:?}", self.phase()));
        let effects = self.session.borrow_mut().select_highlight(text);
        if let Phase::Converting { selected, .. } = self.phase() {
            self.panel_line.set(selected);
        }
        self.run(effects, Some(&client));
        self.sync_activity();
    }

    /// パネルで候補が選ばれた。
    pub fn on_candidate_selected(&self, text: &str) {
        if self.syncing.get() {
            return;
        }
        let Some(client) = self.client() else { return };
        self.env.trace("candidateSelected", &format!("phase={:?}", self.phase()));
        let gates = self.gates(Some(&client));
        let effects = if gates.learning && self.suggestion.borrow().as_deref() == Some(text) {
            self.session.borrow_mut().accept_suggestion(&gates, text.to_string())
        } else {
            self.session.borrow_mut().commit_selected(&gates, text)
        };
        self.run(effects, Some(&client));
        self.sync_activity();
    }

    /// 未確定のローマ字か組成中の文字がある。
    pub fn is_composing(&self) -> bool {
        self.session.borrow().has_pending()
    }

    /// 組成中ならカーソルが動く前に commitComposition と同じに確定する。何も組成していなければ何もしない。
    fn commit_if_composing(&self, client: &C) {
        if self.is_composing() {
            self.on_commit_composition(Some(client.clone()));
        }
    }

    /// クリックなど、ホストがカーソルを動かす操作の前触れ。組成中なら確定する (処理済みとは返さず、ホストにクリックを渡す)。
    pub fn on_mouse_down(&self, client: C) {
        self.cursor_context.replace(CursorContext::Unread);
        self.commit_if_composing(&client);
    }

    pub fn on_commit_composition(&self, client: Option<C>) {
        self.cursor_context.replace(CursorContext::Unread);
        let gates = self.gates(client.as_ref());
        let effects = self.session.borrow_mut().commit_composition(&gates);
        self.run(effects, client.as_ref());
        self.sync_activity();
    }

    /// 全体の設定を反転して保存し、このコントローラにも反映する。ほかのコントローラは次のキーかメニューで追従する。
    pub fn on_toggle_conversion_mode(&self) {
        self.env.set_live_conversion(!self.env.live_conversion());
        self.sync_conversion_mode();
        self.env.trace("toggleConversionMode", &format!("id={} mode={:?}", self.id, self.mode()));
    }

    /// 最新版の配布ページを開く。組成には触れない (取得はブラウザが行う)。
    pub fn on_open_download(&self) {
        let ok = self.env.open_url(crate::menu::DOWNLOAD_URL);
        self.env.trace("openDownload", &format!("id={} ok={}", self.id, u8::from(ok)));
    }

    /// 全体の設定とこのコントローラのモードが食い違っていれば、設定に合わせる。
    pub fn sync_conversion_mode(&self) {
        let live = self.env.live_conversion();
        if (self.mode() == ConversionMode::Live) == live {
            return;
        }
        let effects = self.session.borrow_mut().set_live(live);
        if let Some(client) = self.client() {
            self.run(effects, Some(&client));
        }
        self.sync_activity();
    }

    /// 今この場面で許される外向きの動き。呼び出しごとに作り、状態として持ち越さない。
    fn gates(&self, client: Option<&C>) -> Gates {
        let bundle_id = self.bundle_id(client);
        let secure = self.env.secure_input();
        Gates {
            learning: self.env.learning_enabled() && outbound::learning_allowed(secure, bundle_id),
            direct: outbound::direct_input(secure),
        }
    }

    /// クライアントの bundle id (学習判定に使う)。最初に取れたものを使い回す。
    fn bundle_id(&self, client: Option<&C>) -> Option<&str> {
        if self.bundle_id.get().is_none() {
            let fetched = match client {
                Some(client) => client.bundle_id(),
                None => self.client().and_then(|c| c.bundle_id()),
            };
            if let Some(id) = fetched {
                let _ = self.bundle_id.set(id);
            }
        }
        self.bundle_id.get().map(String::as_str)
    }

    /// 文脈を覚えて使ってよいアプリの bundle id。取れない・学習が許されない (セキュア入力・パスワード管理アプリ) ときは None。
    /// セキュア入力は学習も止めるので、素通し (`direct`) は別に見なくてよい。
    fn context_app(&self, client: Option<&C>) -> Option<String> {
        let gates = self.gates(client);
        self.bundle_id(client).filter(|_| gates.learning).map(str::to_string)
    }

    /// このアプリで直前に打った文字列 (覚えていなければ空)と、その最後の文節 (`Tail`)、英語を打つアプリか。同じ `context_app` の門を 1 回だけ通る。
    fn context_state(&self, client: Option<&C>) -> (String, Option<Tail>, bool) {
        self.context_app(client).map_or_else(Default::default, |app| {
            let now = std::time::Instant::now();
            crate::context::with(|store| (store.get(&app, now).to_string(), store.tail(&app, now), store.is_english_app(&app, now)))
        })
    }

    /// アプリに入った文字列を文脈に足す。`tail` (最後の文節) は engine の候補で終わる確定のときだけ Some。
    fn remember(&self, text: &str, tail: Option<Tail>, client: Option<&C>) {
        if let Some(app) = self.context_app(client) {
            if let CursorContext::Active(before) = &mut *self.cursor_context.borrow_mut() {
                // 長いリンクの手前まで読んだ場合も、次の確定で元の文章を押し出さない。
                if before.encode_utf16().count() > crate::context::MAX_CHARS {
                    let end = crate::context::language_context(before).len();
                    before.truncate(end);
                }
                crate::context::append_bounded(before, text);
            }
            crate::context::with(|store| store.record(&app, text, tail, std::time::Instant::now()));
        }
    }

    /// 処理しなかったキーがアプリへ素通しになった。入る文字は文脈に足す (Enter は改行)。カーソルが動くキーでも文脈は捨てない。
    fn remember_pass_through(&self, key: Key, text: &str, client: &C) {
        let Some(app) = self.context_app(Some(client)) else { return };
        match key {
            Key::Enter => self.remember("\n", None, Some(client)),
            Key::Backspace => crate::context::with(|store| store.pop(&app)),
            Key::Up | Key::Down | Key::Control | Key::Translit(_) | Key::Escape => {}
            _ => self.remember(text, None, Some(client)),
        }
    }

    fn read_context(&self, client: &C) -> Option<String> {
        let start = Instant::now();
        if self.retry_context_after.get().is_some_and(|retry| start < retry) {
            return None;
        }
        let deadline = start + CONTEXT_BUDGET;
        let before = client.preceding_text(deadline);
        let end = Instant::now();
        if end >= deadline {
            self.retry_context_after.set(Some(end + CONTEXT_RETRY));
            self.env.trace("contextTimeout", &format!("ms={:.1}", (end - start).as_secs_f64() * 1e3));
            return None;
        }
        before
    }

    fn start_context(&self, client: &C, key: Key, gates: &Gates) {
        if !gates.learning {
            self.cursor_context.replace(CursorContext::Unread);
            self.session.borrow_mut().set_context("", None, false);
            return;
        }
        let (mut context, mut tail, english_app) = self.context_state(Some(client));
        let unread = match &*self.cursor_context.borrow() {
            CursorContext::Unread => true,
            CursorContext::History => false,
            CursorContext::Active(before) => {
                context.clone_from(before);
                false
            }
        };
        if unread && self.bundle_id.get().is_some()
            && matches!(key, Key::Letter { .. } | Key::Punct | Key::Mark | Key::Hyphen)
        {
            self.cursor_context.replace(CursorContext::History);
            if let Some(before) = self.read_context(client) {
                self.cursor_context.replace(CursorContext::Active(before.clone()));
                let suffix = tail.as_ref().and_then(Tail::surface).unwrap_or(&context);
                if tail.is_none() || suffix.is_empty() || !before.ends_with(suffix) {
                    tail = crate::kkc::particle_tail(&before);
                }
                context = before;
            }
        }
        self.session.borrow_mut().set_context(&context, tail, english_app);
    }

    /// session に判断させ、返ってきた Effect を実行する。処理したら true。
    fn dispatch(&self, key: Key, text: &str, client: &C) -> bool {
        let gates = self.gates(Some(client));
        if key == Key::Down && gates.learning {
            if let Some(suggestion) = self.suggestion.take() {
                let effects = self.session.borrow_mut().accept_suggestion(&gates, suggestion);
                self.run(effects, Some(client));
                return true;
            }
            let suggestion = self.session.borrow().suggestion(self.bundle_id.get().map(String::as_str));
            if suggestion.is_some() {
                self.suggestion.replace(suggestion);
                self.show_candidates(0);
                return true;
            }
        }
        if !self.is_composing() || !gates.learning {
            self.start_context(client, key, &gates);
        }
        let (outcome, english_app) = {
            let mut session = self.session.borrow_mut();
            (session.handle(&gates, key, text), session.english_app())
        };
        let Outcome { handled, action, phase, effects } = outcome;
        self.run(effects, Some(client));
        match action {
            None => self.env.trace(
                "handleEvent",
                &format!("id={} mode={:?} key={} phase={phase:?} action=Romaji handled={handled} english_app={}",
                    self.id,
                    self.mode(),
                    key.name(),
                    u8::from(english_app)
                ),
            ),
            Some(action) => self.env.trace(
                "handleEvent",
                &format!(
                    "id={} mode={:?} key={} phase={phase:?} action={} handled={handled} now={:?} english_app={}",
                    self.id,
                    self.mode(),
                    key.name(),
                    action.name(),
                    self.phase(),
                    u8::from(english_app)
                ),
            ),
        }
        handled
    }

    fn run(&self, effects: Vec<Effect>, client: Option<&C>) {
        if !effects.is_empty() && self.suggestion.take().is_some() && !effects.contains(&Effect::HideCandidates) {
            self.panel.hide();
        }
        for effect in effects {
            match effect {
                Effect::SetMarked(text) => {
                    if let Some(client) = client {
                        client.set_marked(&text);
                    }
                }
                Effect::Insert { text, tail } => {
                    if let Some(client) = client {
                        client.insert(&text);
                    }
                    self.remember(&text, tail, client);
                }
                Effect::ShowCandidates { selected } => self.show_candidates(selected),
                Effect::HideCandidates => self.panel.hide(),
            }
        }
    }

    /// 候補ウィンドウを出してハイライトを合わせる。
    fn show_candidates(&self, selected: usize) {
        // パネルは candidates: / candidateSelectionChanged: を同期で呼び戻し、session を再借用する。
        // ここでは借用を持っていない。
        let syncing = FlagGuard::set(&self.syncing);
        if self.panel.show() {
            self.panel_line.set(0);
        } else if self.suggestion.take().is_some() {
            return;
        }
        let delta = selected as isize - self.panel_line.get() as isize;
        self.panel.move_highlight(delta);
        self.panel_line.set(selected);
        drop(syncing);
        self.env.trace("select", &format!("line={selected} moved={delta}"));
    }

}

// session の作り直しは本番の語彙と記憶に決まっている。
impl<C: TextClient + Clone, P: CandidatePanel, E: Environment> Controller<C, P, E> {
    /// panic で session が中途半端かもしれないので、現在のモードで作り直して画面側も揃える。
    /// 呼び出し側 (imk.rs) が、これ自体の panic を止める。
    pub fn reset_after_panic(&self) {
        match self.session.try_borrow_mut() {
            Ok(mut session) => {
                // 作り直した session にも、メニューの表示と同じ現在のモードを引き継ぐ。
                *session = new_session(session.mode());
            }
            Err(_) => self.env.log("reset_after_panic: session is borrowed, not recreated"),
        }
        self.cursor_context.replace(CursorContext::Unread);
        self.suggestion.take();
        self.panel.hide();
        self.syncing.set(false);
        self.panel_line.set(0);
        if let Some(client) = self.client() {
            client.set_marked("");
        }
        self.sync_activity();
    }
}

#[cfg(test)]
mod tests;
