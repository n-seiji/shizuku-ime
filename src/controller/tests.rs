use super::*;
use std::rc::Rc;
use crate::deps::{FakeLexicon, FakeMemory};
use crate::kkc::KkcCore;

use crate::simulate::{FakeClient, FakeEnv, FakePanel};

type Fixture = (Controller<FakeClient, FakePanel, FakeEnv>, FakeClient, FakePanel);

fn fixture() -> Fixture {
    let panel = FakePanel::default();
    let controller = Controller::new(1, new_session(ConversionMode::Space), panel.clone(), FakeEnv::default());
    (controller, FakeClient::default(), panel)
}

fn press(f: &Fixture, key: Key, text: &str) -> bool {
    f.0.on_key(Route::Keys(vec![(key, text.to_string())]), f.1.clone())
}

fn type_letters(f: &Fixture, letters: &str) {
    for ch in letters.chars() {
        assert!(press(f, Key::Letter { upper: false }, &ch.to_string()));
    }
}

#[test]
fn 打鍵するとクライアントの未確定文字列が更新される() {
    let f = fixture();
    type_letters(&f, "a");
    assert_eq!(f.1.marked(), "あ");
    assert_eq!(f.1.committed(), "");
}

#[test]
fn 入力中だけ活動を持ち_確定でもキャンセルでも空に戻ったら手放す() {
    let f = fixture();
    let last = |f: &Fixture| f.0.env.last_composing();
    assert_eq!(last(&f), None);
    type_letters(&f, "a");
    assert_eq!(last(&f), Some(true));
    assert!(press(&f, Key::Enter, "\r"));
    assert_eq!(last(&f), Some(false), "確定");
    type_letters(&f, "a");
    assert_eq!(last(&f), Some(true));
    f.0.on_commit_composition(Some(f.1.clone()));
    assert_eq!(last(&f), Some(false), "commitComposition (非アクティブ化)");
    type_letters(&f, "a");
    assert!(press(&f, Key::Escape, "\u{1b}"));
    assert_eq!(f.0.phase(), Phase::Empty);
    assert_eq!(last(&f), Some(false), "キャンセル");
}

#[test]
fn 変換を始めるとパネルが出て_確定するとクライアントに挿入されパネルが隠れる() {
    let f = fixture();
    type_letters(&f, "a");
    assert!(press(&f, Key::Space, " "));
    assert!(!f.2.visible(), "1 回目のスペースは窓なしで変換する");
    assert!(press(&f, Key::Space, " "));
    assert!(f.2.visible());
    assert!(f.2.calls().contains(&"show".to_string()));
    assert!(press(&f, Key::Enter, "\r"));
    assert!(!f.2.visible());
    assert_eq!(f.1.marked(), "");
    assert!(!f.1.committed().is_empty());
    assert_eq!(f.2.calls().last().map(String::as_str), Some("hide"));
}

#[test]
fn 変換を取り消した後の候補通知では読みを変えず確定もしない() {
    let f = fixture();
    type_letters(&f, "kyou");
    press(&f, Key::Space, " ");
    press(&f, Key::Space, " ");
    let candidate = f.0.candidate_texts()[0].clone();
    press(&f, Key::Escape, "");
    f.0.on_selection_changed(&candidate);
    assert_eq!(f.1.marked(), "きょう");
    f.0.on_candidate_selected(&candidate);
    assert_eq!(f.1.committed(), "");
    assert_eq!(f.1.marked(), "きょう");
}

#[test]
fn 一覧にない候補の通知を無視し次のクリックで選んだ候補を確定する() {
    let f = fixture();
    type_letters(&f, "kyou");
    press(&f, Key::Space, " ");
    press(&f, Key::Space, " ");
    let candidate = f.0.candidate_texts()[0].clone();
    f.0.on_candidate_selected("別の読みの候補");
    assert_eq!(f.1.committed(), "");
    assert!(f.2.visible());
    f.0.on_candidate_selected(&candidate);
    assert_eq!(f.1.committed(), candidate);
    assert!(!f.2.visible());
}

#[test]
fn 下キーで次の候補にハイライトが動く() {
    let f = fixture();
    type_letters(&f, "a");
    press(&f, Key::Space, " ");
    press(&f, Key::Space, " ");
    let before = f.2.line();
    assert!(press(&f, Key::Down, ""));
    assert_eq!(f.2.line(), before + 1);
    assert!(f.2.calls().contains(&"move:1".to_string()));
}

#[test]
fn 未確定文があるときだけナビゲーションキーを握りつぶす() {
    let f = fixture();
    assert!(!f.0.on_key(Route::Navigation, f.1.clone()));
    type_letters(&f, "a");
    assert!(f.0.on_key(Route::Navigation, f.1.clone()));
    assert_eq!(f.1.marked(), "あ");
}

#[test]
fn 素通しのキーはクライアントを更新せず_処理しなかったと返す() {
    let f = fixture();
    assert!(!f.0.on_key(Route::PassThrough, f.1.clone()));
    assert_eq!(f.1.marked(), "");
}

#[test]
fn 組成中のctrl_nは先に確定してから素通しする() {
    let f = fixture();
    type_letters(&f, "hogehoge");
    assert_eq!(f.1.marked(), "ほげほげ");
    let ctrl_n = KeyInput {
        key_code: 45,
        characters: "\u{e}".to_string(),
        characters_ignoring_modifiers: "n".to_string(),
        mods: input::Modifiers { control: true, ..Default::default() },
    };
    assert!(!f.0.on_key_event(&ctrl_n, f.1.clone()), "ショートカット自体はホストに渡す");
    assert_eq!(f.1.committed(), "ほげほげ", "カーソルが動く前に確定済み");
    assert_eq!(f.1.marked(), "");
    assert_eq!(f.0.phase(), Phase::Empty);
    assert!(!f.2.visible());
}

#[test]
fn 変換中のショートカットは選んでいる候補を確定する() {
    let f = fixture();
    type_letters(&f, "a");
    press(&f, Key::Space, " ");
    press(&f, Key::Space, " ");
    assert!(f.2.visible());
    let Phase::Converting { selected, .. } = f.0.phase() else { panic!("not converting") };
    let highlighted = f.0.candidate_texts()[selected].clone();
    assert!(!f.0.on_key(Route::PassThrough, f.1.clone()));
    assert_eq!(f.1.committed(), highlighted, "ハイライト中の候補がそのまま確定される");
    assert_eq!(f.1.marked(), "");
    assert!(!f.2.visible());
}

#[test]
fn 組成していなければショートカットは何も確定しない() {
    let f = fixture();
    assert!(!f.0.on_key(Route::PassThrough, f.1.clone()));
    assert_eq!(f.1.committed(), "");
    assert!(f.2.calls().is_empty(), "パネルにも触らない");
}

#[test]
fn 組成中のクリックは確定する() {
    let f = fixture();
    type_letters(&f, "a");
    f.0.on_mouse_down(f.1.clone());
    assert_eq!(f.1.committed(), "あ");
    assert_eq!(f.1.marked(), "");
    assert_eq!(f.0.phase(), Phase::Empty);
    f.0.on_mouse_down(f.1.clone());
    assert_eq!(f.1.committed(), "あ", "組成していないクリックは何もしない");
}

#[test]
fn 矢印キーは未確定文があれば握りつぶすのでカーソルは動かない() {
    let f = fixture();
    type_letters(&f, "a");
    assert!(f.0.on_key(Route::Navigation, f.1.clone()));
    assert_eq!(f.1.marked(), "あ");
    assert_eq!(f.1.committed(), "");
}

#[test]
fn ライブ変換の切り替えは全体設定として保存される() {
    let f = fixture();
    assert!(!f.0.env.live_conversion());
    f.0.on_toggle_conversion_mode();
    assert!(f.0.env.live_conversion());
    f.0.on_toggle_conversion_mode();
    assert!(!f.0.env.live_conversion());
}

#[test]
fn 別のコントローラで切り替えても_次のキーでライブ変換に追従する() {
    let a = fixture();
    let b = Controller::new(2, new_session(ConversionMode::Space), FakePanel::default(), a.0.env.clone());
    let client = FakeClient::default();
    b.on_key(Route::Navigation, client.clone());
    a.0.on_key(Route::Navigation, a.1.clone());

    a.0.on_toggle_conversion_mode();
    assert_eq!(b.mode(), ConversionMode::Space);
    b.on_key(Route::Navigation, client);

    assert_eq!(b.mode(), ConversionMode::Live);
}

#[test]
fn 保存済みの設定がライブなら_スペース変換で作ったコントローラも最初のキーでライブになる() {
    let f = fixture();
    f.0.env.set_live_conversion(true);
    assert_eq!(f.0.mode(), ConversionMode::Space);
    f.0.on_key(Route::Navigation, f.1.clone());
    assert_eq!(f.0.mode(), ConversionMode::Live);
}

#[test]
fn 設定が未保存なら_ライブ変換はオフのまま() {
    let f = fixture();
    f.0.on_key(Route::Navigation, f.1.clone());
    assert_eq!(f.0.mode(), ConversionMode::Space);
}

#[test]
fn ライブ変換の切り替えはモードを反転する() {
    let f = fixture();
    f.0.on_key(Route::Navigation, f.1.clone());
    assert_eq!(f.0.mode(), ConversionMode::Space);
    f.0.on_toggle_conversion_mode();
    assert_eq!(f.0.mode(), ConversionMode::Live);
}

#[derive(Clone, Default)]
struct RecClient {
    before: Rc<RefCell<Option<String>>>,
    reads: Rc<Cell<usize>>,
    read_delay: Rc<Cell<std::time::Duration>>,
    bundle: Rc<RefCell<Option<String>>>,
    bundle_calls: Rc<Cell<usize>>,
    marked: Rc<RefCell<String>>,
    inserted: Rc<RefCell<Vec<String>>>,
}

impl RecClient {
    fn set_bundle(&self, id: Option<&str>) {
        *self.bundle.borrow_mut() = id.map(str::to_string);
    }
}

impl TextClient for RecClient {
    fn preceding_text(&self, _deadline: Instant) -> Option<String> {
        self.reads.set(self.reads.get() + 1);
        if !self.read_delay.get().is_zero() {
            std::thread::sleep(self.read_delay.get());
        }
        self.before.borrow().clone()
    }
    fn insert(&self, text: &str) {
        self.marked.borrow_mut().clear();
        self.inserted.borrow_mut().push(text.to_string());
    }
    fn set_marked(&self, text: &str) {
        *self.marked.borrow_mut() = text.to_string();
    }
    fn bundle_id(&self) -> Option<String> {
        self.bundle_calls.set(self.bundle_calls.get() + 1);
        self.bundle.borrow().clone()
    }
}

#[derive(Clone, Default)]
struct RecEnv {
    disable_learning: Rc<Cell<bool>>,
    secure: Rc<Cell<bool>>,
    logs: Rc<RefCell<Vec<String>>>,
    live: Rc<Cell<bool>>,
    opened: Rc<RefCell<Vec<String>>>,
}

impl Environment for RecEnv {
    fn learning_enabled(&self) -> bool {
        !self.disable_learning.get()
    }

    fn secure_input(&self) -> bool {
        self.secure.get()
    }
    fn live_conversion(&self) -> bool {
        self.live.get()
    }
    fn set_live_conversion(&self, enabled: bool) {
        self.live.set(enabled);
    }
    fn log(&self, line: &str) {
        self.logs.borrow_mut().push(line.to_string());
    }
    fn open_url(&self, url: &str) -> bool {
        self.opened.borrow_mut().push(url.to_string());
        true
    }
    fn trace(&self, _entry: &str, _fields: &str) {}
}

/// show / move_highlight の中で呼ぶフックを持つパネル (本物のパネルが同期で呼び戻すのを真似る)。
#[derive(Clone, Default)]
struct HookPanel {
    hook: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
    hooks_run: Rc<Cell<usize>>,
    hidden: Rc<Cell<usize>>,
}

impl HookPanel {
    fn fire(&self) {
        let hook = self.hook.borrow().clone();
        if let Some(hook) = hook {
            self.hooks_run.set(self.hooks_run.get() + 1);
            hook();
        }
    }
}

impl CandidatePanel for HookPanel {
    fn show(&self) -> bool {
        self.fire();
        true
    }
    fn hide(&self) {
        self.hidden.set(self.hidden.get() + 1);
    }
    fn move_highlight(&self, _delta: isize) {
        self.fire();
    }
}

type RecController = Controller<RecClient, HookPanel, RecEnv>;

fn rec_fixture() -> (Rc<RecController>, RecClient, HookPanel, RecEnv) {
    let (client, panel, env) = (RecClient::default(), HookPanel::default(), RecEnv::default());
    let controller = Rc::new(Controller::new(1, new_session(ConversionMode::Space), panel.clone(), env.clone()));
    (controller, client, panel, env)
}

fn rec_type<L: Lexicon, M: EnglishMemory>(c: &Controller<RecClient, HookPanel, RecEnv, L, M>, client: &RecClient, letters: &str) {
    for ch in letters.chars() {
        assert!(c.on_key(Route::Keys(vec![(Key::Letter { upper: false }, ch.to_string())]), client.clone()));
    }
}

fn rec_press<L: Lexicon, M: EnglishMemory>(c: &Controller<RecClient, HookPanel, RecEnv, L, M>, client: &RecClient, key: Key, text: &str) -> bool {
    c.on_key(Route::Keys(vec![(key, text.to_string())]), client.clone())
}

type FakeDepsController = Controller<RecClient, HookPanel, RecEnv, FakeLexicon, FakeMemory>;

/// 英語の記憶への書き込みを記録する session (本物の記憶ファイルには触れない)。
fn recording_controller(env: RecEnv) -> (FakeDepsController, FakeMemory) {
    let lexicon = FakeLexicon::default();
    let memory = lexicon.memory();
    let composer = Composer::new(RustEngine::new(), lexicon);
    let session = Session::new(composer, memory.clone(), ConversionMode::Space);
    (Controller::new(1, session, HookPanel::default(), env), memory)
}

/// 大文字 1 字を打ち、`secure_before_enter` にしてから Enter で確定し、記憶に書かれた語を返す。
/// (セキュア入力中は打鍵が素通しになるので、作文は先に済ませておく。)
fn learned_after_commit(env: RecEnv, bundle: Option<&str>, secure_before_enter: bool) -> Vec<String> {
    let client = RecClient::default();
    client.set_bundle(bundle);
    let (c, memory) = recording_controller(env.clone());
    rec_press(&c, &client, Key::Letter { upper: true }, "G");
    env.secure.set(secure_before_enter);
    rec_press(&c, &client, Key::Enter, "\r");
    memory.learned()
}

#[test]
fn a_commit_is_learned_when_the_bundle_id_is_unknown() {
    assert_eq!(learned_after_commit(RecEnv::default(), None, false), vec!["G".to_string()]);
}

#[test]
fn a_commit_is_learned_in_an_ordinary_app() {
    assert_eq!(learned_after_commit(RecEnv::default(), Some("com.apple.TextEdit"), false).len(), 1);
}

#[test]
fn a_commit_is_not_learned_under_secure_input() {
    assert!(learned_after_commit(RecEnv::default(), Some("com.apple.TextEdit"), true).is_empty());
}

#[test]
fn a_commit_is_not_learned_in_a_password_manager() {
    assert!(learned_after_commit(RecEnv::default(), Some("com.1password.1password"), false).is_empty());
}

/// 直接入力のとき、いくつかのキーを打って「処理した」と返ったものを集める。
fn handled_in_direct_mode(env: RecEnv, bundle: Option<&str>) -> (Vec<bool>, RecClient, FakeMemory) {
    let client = RecClient::default();
    client.set_bundle(bundle);
    let (c, memory) = recording_controller(env);
    let mut handled = Vec::new();
    for ch in "kyou".chars() {
        handled.push(rec_press(&c, &client, Key::Letter { upper: false }, &ch.to_string()));
    }
    for (key, text) in [(Key::Symbol, "!"), (Key::Mark, "["), (Key::Hyphen, "-"), (Key::Space, " "), (Key::Enter, "\r")] {
        handled.push(rec_press(&c, &client, key, text));
    }
    (handled, client, memory)
}

#[test]
fn keys_pass_through_uncomposed_under_secure_input() {
    let env = RecEnv::default();
    env.secure.set(true);
    let (handled, client, memory) = handled_in_direct_mode(env, Some("com.apple.TextEdit"));
    assert!(handled.iter().all(|h| !h), "{handled:?}");
    assert_eq!(*client.marked.borrow(), "");
    assert!(client.inserted.borrow().is_empty());
    assert!(memory.learned().is_empty());
}

#[test]
fn keys_are_composed_but_nothing_is_learned_in_a_password_manager() {
    let (handled, client, memory) = handled_in_direct_mode(RecEnv::default(), Some("com.1password.1password"));
    assert!(handled[..4].iter().all(|h| *h), "{handled:?}");
    assert!(!client.inserted.borrow().is_empty() || !client.marked.borrow().is_empty());
    assert!(memory.learned().is_empty());
    assert!(crate::context::with(|store| store.get("com.1password.1password", std::time::Instant::now()).is_empty()));
}

/// パスワード管理アプリで確定・候補クリック・数字キー選択をしても、文脈の記録はされない。
#[test]
fn a_commit_a_click_and_a_digit_pick_record_no_context_in_a_password_manager() {
    const APP: &str = "com.1password.1password";
    let context_empty = || crate::context::with(|store| store.get(APP, std::time::Instant::now()).is_empty());
    let setup = || {
        let client = RecClient::default();
        client.set_bundle(Some(APP));
        let (c, _) = observing_controller(RecEnv::default());
        open_candidate_window(&c, &client);
        (c, client)
    };
    let (c, _client) = setup();
    c.on_candidate_selected("幹事");
    assert!(context_empty(), "click");
    let (c, client) = setup();
    assert!(rec_press(&c, &client, Key::Digit(3), "3"));
    assert!(context_empty(), "digit");
    let (c, client) = setup();
    assert!(rec_press(&c, &client, Key::Enter, "\r"));
    assert!(context_empty(), "enter");
}

#[test]
fn keys_are_composed_as_usual_in_an_ordinary_app() {
    let (handled, client, _) = handled_in_direct_mode(RecEnv::default(), Some("com.apple.TextEdit"));
    assert!(handled[..4].iter().all(|h| *h), "{handled:?}");
    assert!(!client.inserted.borrow().is_empty() || !client.marked.borrow().is_empty());
}

#[test]
fn a_composition_in_progress_is_committed_unlearned_when_secure_input_turns_on() {
    let env = RecEnv::default();
    let client = RecClient::default();
    let (c, memory) = recording_controller(env.clone());
    rec_press(&c, &client, Key::Letter { upper: true }, "G");
    rec_type(&c, &client, "n");
    assert_ne!(*client.marked.borrow(), "");
    env.secure.set(true);
    assert!(!rec_press(&c, &client, Key::Letter { upper: false }, "a"), "次のキーは素通し");
    assert_eq!(*client.marked.borrow(), "");
    assert_eq!(client.inserted.borrow().len(), 1, "作文中の分が 1 回だけ確定される");
    assert!(memory.learned().is_empty());
    assert!(!rec_press(&c, &client, Key::Letter { upper: false }, "b"));
    assert_eq!(client.inserted.borrow().len(), 1);
}

#[test]
fn pending_romaji_is_committed_when_secure_input_turns_on() {
    let env = RecEnv::default();
    let client = RecClient::default();
    let (c, _) = recording_controller(env.clone());
    rec_type(&c, &client, "n");
    env.secure.set(true);
    assert!(!rec_press(&c, &client, Key::Letter { upper: false }, "a"));
    assert_eq!(client.inserted.borrow().len(), 1);
    assert_eq!(*client.marked.borrow(), "");
}

#[test]
fn commit_composition_respects_the_learning_gate() {
    let env = RecEnv::default();
    let client = RecClient::default();
    let (c, memory) = recording_controller(env.clone());
    rec_press(&c, &client, Key::Letter { upper: true }, "G");
    env.secure.set(true);
    c.on_commit_composition(Some(client.clone()));
    assert!(memory.learned().is_empty(), "commit-all under secure input");

    env.secure.set(false);
    rec_press(&c, &client, Key::Letter { upper: true }, "G");
    c.on_commit_composition(Some(client.clone()));
    assert_eq!(memory.learned().len(), 1, "commit-all learns when allowed");
}

/// 英語の記憶を観測できる controller (本物のファイルには触れない)。
fn observing_controller(env: RecEnv) -> (FakeDepsController, FakeMemory) {
    let core = Rc::new(KkcCore::open().unwrap());
    let lexicon = FakeLexicon::default();
    let memory = lexicon.memory();
    let composer = Composer::new(RustEngine::with_core(core), lexicon);
    let session = Session::new(composer, memory.clone(), ConversionMode::Space);
    (Controller::new(1, session, HookPanel::default(), env), memory)
}

/// "kanji" を打ち、候補ウィンドウを開く。
fn open_candidate_window(c: &FakeDepsController, client: &RecClient) {
    rec_type(c, client, "kanji");
    rec_press(c, client, Key::Space, " ");
    rec_press(c, client, Key::Space, " ");
    assert!(matches!(c.phase(), Phase::Converting { window: true, .. }));
}

#[test]
fn digits_do_nothing_once_the_cursor_has_left_the_first_nine() {
    let env = RecEnv::default();
    let client = RecClient::default();
    let (c, _) = observing_controller(env);
    open_candidate_window(&c, &client);
    for _ in 0..13 {
        rec_press(&c, &client, Key::Space, " ");
    }
    let Phase::Converting { selected, .. } = c.phase() else { panic!("not converting") };
    assert!(selected >= 9, "{selected}");
    assert!(rec_press(&c, &client, Key::Digit(3), "3"), "数字キーは握りつぶす");
    assert!(matches!(c.phase(), Phase::Converting { selected: s, window: true } if s == selected), "確定も移動もしない");
    // 上へ戻って先頭 9 件の中に来ても、パネルの見え方が分からないので数字は効かない。
    for _ in 0..selected - 2 {
        rec_press(&c, &client, Key::Up, "");
    }
    assert!(matches!(c.phase(), Phase::Converting { selected: 2, .. }));
    assert!(rec_press(&c, &client, Key::Digit(3), "3"));
    assert!(matches!(c.phase(), Phase::Converting { selected: 2, window: true }));
    // #1 まで戻れば、パネルは最上段なので数字が効く。
    rec_press(&c, &client, Key::Up, "");
    rec_press(&c, &client, Key::Up, "");
    assert!(matches!(c.phase(), Phase::Converting { selected: 0, .. }));
    assert!(rec_press(&c, &client, Key::Digit(3), "3"));
    assert_eq!(c.phase(), Phase::Empty);
}

fn english_commit_is_remembered(secure: bool) -> bool {
    let env = RecEnv::default();
    let client = RecClient::default();
    let (c, memory) = observing_controller(env.clone());
    // かなにしきれない打鍵 (rg) があるので、語として知られていなくても英語として打っている。
    rec_type(&c, &client, "merge");
    env.secure.set(secure);
    rec_press(&c, &client, Key::Enter, "\r");
    memory.learned().iter().any(|w| w == "merge")
}

#[test]
fn an_english_commit_is_remembered_when_allowed() {
    assert!(english_commit_is_remembered(false));
}

#[test]
fn an_english_commit_is_not_remembered_under_secure_input() {
    assert!(!english_commit_is_remembered(true));
}

#[test]
fn reset_after_panic_clears_the_screen_and_keeps_the_conversion_mode() {
    let (c, client, panel, _env) = rec_fixture();
    rec_type(&c, &client, "kyou");
    rec_press(&c, &client, Key::Space, " ");
    rec_press(&c, &client, Key::Space, " ");
    c.on_toggle_conversion_mode();
    c.syncing.set(true);
    c.panel_line.set(3);
    let hidden = panel.hidden.get();

    c.reset_after_panic();

    assert_eq!(*client.marked.borrow(), "");
    assert_eq!(panel.hidden.get(), hidden + 1);
    assert_eq!(c.mode(), ConversionMode::Live);
    assert_eq!(c.phase(), Phase::Empty);
    assert!(!c.syncing.get());
    assert_eq!(c.panel_line.get(), 0);
}

#[test]
fn reset_after_panic_logs_and_keeps_the_session_when_it_is_borrowed() {
    let (c, client, _panel, env) = rec_fixture();
    rec_type(&c, &client, "a");
    let _held = c.session.borrow_mut();
    c.reset_after_panic();
    assert_eq!(env.logs.borrow().len(), 1);
}

#[test]
fn bundle_id_is_retried_until_found_and_then_cached() {
    let (c, client, _panel, _env) = rec_fixture();
    rec_type(&c, &client, "a");
    let missed = client.bundle_calls.get();
    assert!(missed > 0);
    rec_type(&c, &client, "a");
    assert!(client.bundle_calls.get() > missed, "None is not cached");

    client.set_bundle(Some("com.apple.TextEdit"));
    rec_type(&c, &client, "a");
    let found = client.bundle_calls.get();
    client.set_bundle(Some("com.apple.Terminal"));
    rec_type(&c, &client, "a");
    assert_eq!(client.bundle_calls.get(), found, "a found id is not fetched again");
}

#[test]
fn panel_callbacks_during_show_do_not_double_borrow_and_selection_changes_are_ignored() {
    let (c, client, panel, _env) = rec_fixture();
    rec_type(&c, &client, "kyou");
    rec_press(&c, &client, Key::Space, " ");
    let texts = c.candidate_texts();
    assert!(texts.len() >= 2);
    let weak = Rc::downgrade(&c);
    let other = texts[1].clone();
    *panel.hook.borrow_mut() = Some(Rc::new(move || {
        let c = weak.upgrade().expect("controller alive");
        assert!(c.is_syncing());
        assert!(!c.candidate_texts().is_empty());
        c.on_selection_changed(&other);
    }));

    rec_press(&c, &client, Key::Space, " ");

    assert!(panel.hooks_run.get() >= 2, "show and move_highlight both called back");
    assert!(!c.is_syncing());
    assert_eq!(c.phase(), Phase::Converting { selected: 1, window: true });
}

#[test]
fn a_selection_change_outside_the_panel_update_moves_the_selection() {
    let (c, client, _panel, _env) = rec_fixture();
    rec_type(&c, &client, "kyou");
    rec_press(&c, &client, Key::Space, " ");
    rec_press(&c, &client, Key::Space, " ");
    let texts = c.candidate_texts();
    c.on_selection_changed(&texts[2]);
    assert!(matches!(c.phase(), Phase::Converting { selected: 2, .. }), "{:?}", c.phase());
    assert_eq!(c.panel_line.get(), 2);
}

#[test]
fn flag_guard_clears_the_flag_on_drop_and_on_panic() {
    let flag = Cell::new(false);
    {
        let _guard = FlagGuard::set(&flag);
        assert!(flag.get());
    }
    assert!(!flag.get());
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = FlagGuard::set(&flag);
        panic!("boom");
    }));
    assert!(unwound.is_err());
    assert!(!flag.get());
}

/// bundle id を持つクライアントで確定した文字列が、そのアプリの文脈に入る。
fn context_of(app: &str) -> String {
    crate::context::with(|store| store.get(app, std::time::Instant::now()).to_string())
}

fn type_hello_and_commit(f: &Fixture) {
    assert!(press(f, Key::Letter { upper: true }, "H"));
    type_letters(f, "ello");
    assert!(press(f, Key::Enter, "\r"));
    assert_eq!(f.1.committed(), "Hello");
}

#[test]
fn 確定した文字列はそのアプリの文脈にだけ入る() {
    let f = fixture();
    f.1.set_bundle("app.one");
    type_hello_and_commit(&f);
    assert_eq!(context_of("app.one"), "Hello");
    assert_eq!(context_of("app.two"), "");
}

#[test]
fn 学習が許されないアプリと_bundle_id_が取れないクライアントでは覚えない() {
    let f = fixture();
    f.1.set_bundle("com.1password.1password");
    // パスワード管理アプリでは日本語を打てるが、確定しても何も覚えない。
    assert!(press(&f, Key::Letter { upper: true }, "H"));
    type_letters(&f, "ello");
    assert!(press(&f, Key::Enter, "\r"));
    assert_eq!(context_of("com.1password.1password"), "");
    // bundle id が取れないクライアントでは、確定しても誰の文脈にも入らない。
    let g = fixture();
    type_hello_and_commit(&g);
    assert!(crate::context::with(|store| store.is_empty()), "何も記録されない");
}

#[test]
fn 直接入力では文脈を覚えず_使わない() {
    let (c, client, _panel, env) = rec_fixture();
    client.set_bundle(Some("app.one"));
    assert!(rec_press(&c, &client, Key::Symbol, "@"));
    assert_eq!(context_of("app.one"), "@");
    env.secure.set(true);
    assert!(!rec_press(&c, &client, Key::Letter { upper: false }, "a"));
    assert!(!rec_press(&c, &client, Key::Backspace, "\u{7f}"));
    assert_eq!(context_of("app.one"), "@", "セキュア入力中は記録も削除もしない");
    assert_eq!(c.context_state(Some(&client)).0, "", "セキュア入力中は文脈を使わない");
    assert!(!c.on_key(Route::PassThrough, client.clone()));
    assert_eq!(context_of("app.one"), "@", "セキュア入力中は捨てもしない");
}

#[test]
fn 直接入れた文字は覚え_バックスペースで消え_改行は切れ目として残る() {
    let f = fixture();
    f.1.set_bundle("app.one");
    assert!(press(&f, Key::Symbol, "@"));
    assert!(press(&f, Key::Symbol, "&"));
    assert_eq!(context_of("app.one"), "@&");
    assert!(!press(&f, Key::Backspace, "\u{7f}"));
    assert_eq!(context_of("app.one"), "@");
    assert!(!press(&f, Key::Enter, "\r"));
    assert_eq!(context_of("app.one"), "@\n");
    assert!(press(&f, Key::Symbol, "@"));
    assert_eq!(context_of("app.one"), "@\n@");
    assert!(!f.0.on_key(Route::Navigation, f.1.clone()));
    assert_eq!(context_of("app.one"), "@\n@", "ナビゲーションでは捨てない");
}

#[test]
fn 連続した改行をバックスペースで戻しても_新しい行の頭は全角のまま() {
    let f = fixture();
    f.1.set_bundle("app.one");
    type_hello_and_commit(&f);
    assert!(!press(&f, Key::Enter, "\r"));
    assert!(!press(&f, Key::Enter, "\r"));
    assert_eq!(context_of("app.one"), "Hello\n\n");
    assert!(!press(&f, Key::Backspace, "\u{7f}"));
    assert_eq!(context_of("app.one"), "Hello\n");
    assert!(press(&f, Key::Punct, "!"));
    assert_eq!(f.1.marked(), "！");
}

#[test]
fn 修飾キー付きの素通しと_tab_と矢印は文脈を捨てない() {
    let f = fixture();
    f.1.set_bundle("app.one");
    assert!(press(&f, Key::Symbol, "@"));
    // Cmd+V / Cmd+Z / Cmd+Backspace / Cmd+A など (Cmd / Ctrl / Option が付くと Route::PassThrough)。
    assert!(!f.0.on_key(Route::PassThrough, f.1.clone()));
    assert_eq!(context_of("app.one"), "@");
    assert!(!press(&f, Key::Control, ""));
    assert!(!press(&f, Key::Up, ""));
    assert!(!press(&f, Key::Down, ""));
    assert_eq!(context_of("app.one"), "@");
}

#[test]
fn ショートカットやクリックで確定した文字列は文脈に入り_後続のショートカットでも残る() {
    for (click, app) in [(false, "app.shortcut"), (true, "app.click")] {
        let f = fixture();
        f.1.set_bundle(app);
        type_letters(&f, "a");
        if click {
            f.0.on_mouse_down(f.1.clone());
        } else {
            assert!(!f.0.on_key(Route::PassThrough, f.1.clone()));
        }
        assert_eq!(f.1.committed(), "あ");
        assert_eq!(context_of(app), "あ", "click={click}");
        assert!(!f.0.on_key(Route::PassThrough, f.1.clone()));
        f.0.on_mouse_down(f.1.clone());
        assert_eq!(context_of(app), "あ", "組成していないショートカットとクリックは文脈を捨てない");
    }
}

fn tail_of(app: &str) -> Option<Tail> {
    crate::context::with(|store| store.tail(app, std::time::Instant::now()))
}

/// kyou を変換して Enter で確定する (engine の候補を確定する)。
fn commit_converted(f: &Fixture) {
    type_letters(f, "kyou");
    assert!(press(f, Key::Space, " "));
    assert!(press(f, Key::Enter, "\r"));
}

#[test]
fn 変換候補を確定すると連接idが文脈に入り_次のキーで変換の左端になる() {
    let f = fixture();
    f.1.set_bundle("app.one");
    commit_converted(&f);
    let tail = tail_of("app.one");
    assert!(tail.is_some(), "engine の候補で終わる確定");
    assert_eq!(f.0.context_state(Some(&f.1)), (context_of("app.one"), tail, false));
    assert_eq!(tail_of("app.two"), None);
}

#[test]
fn 連接idは素通しの文字と改行とバックスペースとかなのままの確定で消える() {
    let f = fixture();
    f.1.set_bundle("app.one");
    commit_converted(&f);
    assert!(press(&f, Key::Symbol, "@"));
    assert_eq!(tail_of("app.one"), None, "直接入れた文字");
    commit_converted(&f);
    assert!(!press(&f, Key::Enter, "\r"));
    assert_eq!(tail_of("app.one"), None, "素通しの改行");
    commit_converted(&f);
    assert!(!press(&f, Key::Backspace, "\u{7f}"));
    assert_eq!(tail_of("app.one"), None, "素通しの Backspace");
    commit_converted(&f);
    assert!(tail_of("app.one").is_some());
    type_letters(&f, "a");
    assert!(press(&f, Key::Enter, "\r"));
    assert_eq!(tail_of("app.one"), None, "変換せずにかなのまま確定");
    commit_converted(&f);
    assert!(!f.0.on_key(Route::PassThrough, f.1.clone()));
    assert!(!press(&f, Key::Up, ""));
    assert!(tail_of("app.one").is_some(), "ショートカットとカーソル移動では捨てない");
}

#[test]
fn 学習が許されないアプリでは連接idも覚えず使わない() {
    let f = fixture();
    f.1.set_bundle("com.1password.1password");
    commit_converted(&f);
    assert_eq!(tail_of("com.1password.1password"), None);
    assert_eq!(f.0.context_state(Some(&f.1)), (String::new(), None, false));
    let g = fixture();
    commit_converted(&g);
    assert!(crate::context::with(|store| store.is_empty()), "bundle id が取れなければ誰の文脈にも入らない");
    let (c, client, _panel, env) = rec_fixture();
    client.set_bundle(Some("app.secure"));
    for ch in "kyou".chars() {
        rec_press(&c, &client, Key::Letter { upper: false }, &ch.to_string());
    }
    rec_press(&c, &client, Key::Space, " ");
    rec_press(&c, &client, Key::Enter, "\r");
    assert!(tail_of("app.secure").is_some());
    env.secure.set(true);
    assert_eq!(c.context_state(Some(&client)), (String::new(), None, false), "セキュア入力中は連接 ID も使わない");
}

#[test]
fn commit_composition_のあとも文脈は残る() {
    let f = fixture();
    f.1.set_bundle("app.one");
    type_hello_and_commit(&f);
    type_letters(&f, "a");
    f.0.on_commit_composition(Some(f.1.clone()));
    assert_eq!(f.1.committed(), "Helloあ");
    assert_eq!(context_of("app.one"), "Helloあ");
}

#[test]
fn 英語を確定したあとの_感嘆符は半角のまま入る() {
    let f = fixture();
    f.1.set_bundle("app.one");
    type_hello_and_commit(&f);
    assert!(press(&f, Key::Punct, "!"));
    assert_eq!(f.1.committed(), "Hello!");
    assert_eq!(f.1.marked(), "");
    assert_eq!(f.0.phase(), Phase::Empty);
}

#[test]
fn 日本語を確定したあとと文脈が無いときの_感嘆符は全角の組成になる() {
    let f = fixture();
    f.1.set_bundle("app.one");
    assert!(press(&f, Key::Punct, "!"));
    assert_eq!(f.1.marked(), "！", "文脈なし");
    assert!(press(&f, Key::Escape, "\u{1b}"));
    type_letters(&f, "a");
    assert!(press(&f, Key::Enter, "\r"));
    assert!(press(&f, Key::Punct, "!"));
    assert_eq!(f.1.marked(), "！", "日本語のあと");
    assert_eq!(f.1.committed(), "あ");
}

#[test]
fn 英語を確定したあとでも_かぎ括弧は日本語のまま() {
    let f = fixture();
    f.1.set_bundle("app.one");
    type_hello_and_commit(&f);
    assert!(press(&f, Key::Punct, "["));
    assert_eq!(f.1.marked(), "「");
}

#[test]
fn 改行のあとの_感嘆符は前の行が英語でも全角の組成になる() {
    let f = fixture();
    f.1.set_bundle("app.one");
    type_hello_and_commit(&f);
    assert!(!press(&f, Key::Enter, "\r"));
    assert_eq!(context_of("app.one"), "Hello\n");
    assert!(press(&f, Key::Punct, "!"));
    assert_eq!(f.1.marked(), "！");
}

fn commit_hello(f: &Fixture) {
    assert!(press(f, Key::Letter { upper: true }, "H"));
    type_letters(f, "ello");
    assert!(press(f, Key::Enter, "\r"));
}

fn english_app_of(app: &str) -> bool {
    crate::context::with(|store| store.is_english_app(app, std::time::Instant::now()))
}

#[test]
fn 英語を確定し続けたアプリは英語のアプリになり_日本語が混ざると外れる() {
    let f = fixture();
    f.1.set_bundle("app.eng");
    for _ in 0..12 {
        commit_hello(&f);
    }
    assert!(english_app_of("app.eng"));
    assert!(f.0.context_state(Some(&f.1)).2);
    assert!(!english_app_of("app.other"));
    for _ in 0..12 {
        type_letters(&f, "a");
        assert!(press(&f, Key::Enter, "\r"));
    }
    assert!(!english_app_of("app.eng"), "日本語が 25% を超えた");
}

#[test]
fn 英語の票はセキュア入力とパスワード管理アプリでは数えない() {
    let (c, client, _panel, env) = rec_fixture();
    client.set_bundle(Some("app.vote"));
    env.secure.set(true);
    for _ in 0..12 {
        assert!(!rec_press(&c, &client, Key::Letter { upper: false }, "a"));
    }
    env.secure.set(false);
    assert!(!english_app_of("app.vote"));
    assert!(!c.context_state(Some(&client)).2);
    client.set_bundle(Some("com.1password.1password"));
    for _ in 0..12 {
        rec_press(&c, &client, Key::Letter { upper: false }, "a");
    }
    assert!(!english_app_of("com.1password.1password"));
}

#[test]
fn 直接入れた英字は一回ごとに一票() {
    let f = fixture();
    f.1.set_bundle("app.pass");
    for _ in 0..11 {
        assert!(press(&f, Key::Symbol, "x"));
    }
    assert!(!english_app_of("app.pass"), "11 回では足りない");
    assert!(press(&f, Key::Symbol, "x"));
    assert!(english_app_of("app.pass"), "12 回で英語のアプリ");
}

/// Space モードで `the` を打ち、候補を送って英字 (`the`) のところで確定する。記憶は fake なので本物の学習データに触れない。
fn pick_raw_the(c: &FakeDepsController, client: &RecClient) {
    rec_type(c, client, "the");
    for _ in 0..16 {
        rec_press(c, client, Key::Space, " ");
        if *client.marked.borrow() == "the" {
            break;
        }
    }
    assert_eq!(*client.marked.borrow(), "the");
    assert!(rec_press(c, client, Key::Enter, "\r"));
    assert_eq!(c.phase(), Phase::Empty);
}

#[test]
fn space_モードで英字の候補を選ぶと一回につき一票() {
    let env = RecEnv::default();
    let client = RecClient::default();
    client.set_bundle(Some("app.pick"));
    let lexicon = FakeLexicon::default().with_english_word(|w| w == "the");
    let core = Rc::new(KkcCore::open().unwrap());
    let composer = Composer::new(RustEngine::with_core(core), lexicon.clone());
    // 記憶は lexicon と繋がない: 繋ぐと 1 回目の選択で the を覚え、2 回目以降は候補を経ず英字のまま確定する (票の数え方を見るテストなので外す)。
    let session = Session::new(composer, crate::deps::FakeMemory::default(), ConversionMode::Space);
    let c = Controller::new(1, session, HookPanel::default(), env);
    for _ in 0..11 {
        pick_raw_the(&c, &client);
    }
    assert!(!english_app_of("app.pick"), "11 回では足りない");
    pick_raw_the(&c, &client);
    assert!(english_app_of("app.pick"));
}

#[test]
fn ライブ変換の確定は一回につき一票() {
    let f = fixture();
    f.1.set_bundle("app.live");
    f.0.env.set_live_conversion(true);
    for _ in 0..11 {
        type_letters(&f, "a");
        assert!(press(&f, Key::Enter, "\r"));
    }
    assert_eq!(f.0.mode(), ConversionMode::Live);
    // 日本語の票が 11 回で、英語の票はまだ無い。
    assert!(!english_app_of("app.live"));
    for _ in 0..40 {
        commit_hello(&f);
    }
    assert!(english_app_of("app.live"));
    for _ in 0..8 {
        type_letters(&f, "a");
        assert!(press(&f, Key::Enter, "\r"));
    }
    // 窓 32 票のうち日本語 8 票 (25%) までは英語のアプリ。
    assert!(english_app_of("app.live"), "ライブの確定が 1 回 1 票なら 24 英 + 8 日本");
    type_letters(&f, "a");
    assert!(press(&f, Key::Enter, "\r"));
    assert!(!english_app_of("app.live"), "9 票目の日本語で外れる");
}

#[test]
fn 最新版のダウンロードは組成中でも組成に触れずにurlを開く() {
    let (c, client, _panel, env) = rec_fixture();
    rec_type(&c, &client, "ka");
    let marked = client.marked.borrow().clone();
    c.on_open_download();
    assert_eq!(*env.opened.borrow(), ["https://github.com/n-seiji/shizuku-ime/releases/latest"]);
    assert_eq!(*client.marked.borrow(), marked);
    assert!(client.inserted.borrow().is_empty());
}

#[test]
fn カーソル前の文脈は組成開始時だけ読み履歴には入れない() {
    let (c, client, _, _) = rec_fixture();
    client.set_bundle(Some("app.cursor"));
    client.before.replace(Some("（".into()));
    rec_type(&c, &client, "git");
    rec_press(&c, &client, Key::Mark, ")");
    assert_eq!(client.inserted.borrow().concat(), "git）");
    assert_eq!(client.reads.get(), 1);
    assert_eq!(context_of("app.cursor"), "git）");
}

#[test]
fn 学習禁止時やアプリ不明時にはカーソル前を読まない() {
    for (app, secure) in [(None, false), (Some("com.1password.1password"), false), (Some("app.title"), true)] {
        let (c, client, _, env) = rec_fixture();
        client.set_bundle(app);
        env.secure.set(secure);
        rec_press(&c, &client, Key::Letter { upper: false }, "a");
        assert_eq!(client.reads.get(), 0);
    }
}

#[test]
fn ライブの次の語は同じアプリだけに提案しクリックで採用する() {
    let f = fixture();
    f.1.set_bundle("app.jp");
    f.0.env.set_live_conversion(true);
    type_letters(&f, "shashinwo");
    let head = f.1.marked();
    press(&f, Key::Enter, "\r");
    type_letters(&f, "toru");
    press(&f, Key::Enter, "\r");
    let phrase = f.1.committed();
    type_letters(&f, "shashinwo");
    assert_eq!(f.1.marked(), head);
    assert!(!f.2.visible());
    assert!(press(&f, Key::Down, ""));
    assert!(f.2.visible());
    assert_eq!(f.0.candidate_texts(), [phrase.as_str()]);
    let other = fixture();
    other.1.set_bundle("app.other");
    other.0.env.set_live_conversion(true);
    type_letters(&other, "shashinwo");
    assert!(!other.0.candidate_texts().contains(&phrase));
    f.0.on_candidate_selected(&phrase);
    assert_eq!(f.1.committed(), phrase.repeat(2));
    assert!(!f.2.visible());
}

#[test]
fn 文脈を無効にしたときはホストを読まず組成も保存しない() {
    let (c, client, _, env) = rec_fixture();
    client.set_bundle(Some("app.private"));
    env.disable_learning.set(true);
    rec_type(&c, &client, "ka");
    rec_press(&c, &client, Key::Enter, "\r");
    assert_eq!(client.reads.get(), 0);
    assert_eq!(context_of("app.private"), "");
    assert_eq!(client.inserted.borrow().concat(), "か");
}

#[test]
fn ターミナルが空の文脈を返しても確定した文節に続けて変換する() {
    let client = RecClient::default();
    client.set_bundle(Some("com.superlogical.rex"));
    client.before.replace(Some(String::new()));
    let env = RecEnv::default();
    env.set_live_conversion(true);
    let lexicon = FakeLexicon::default().with_dev_word(|word| word == "yahoo");
    let memory = lexicon.memory();
    let session = Session::new(Composer::new(RustEngine::new(), lexicon), memory, ConversionMode::Live);
    let c = Controller::new(1, session, HookPanel::default(), env);
    rec_type(&c, &client, "yahoonimohyoujisareruyouni");
    rec_press(&c, &client, Key::Enter, "\r");
    assert_eq!(client.inserted.borrow().concat(), "yahooにも表示されるように");
    rec_type(&c, &client, "shitai");
    assert_eq!(&*client.marked.borrow(), "したい");
    assert_eq!(client.reads.get(), 1);
}

#[test]
fn カーソル前と確定履歴の末尾の文節だけが一致しても引き継ぐ() {
    let (c, client, _, env) = rec_fixture();
    client.set_bundle(Some("app.short-context"));
    env.set_live_conversion(true);
    rec_type(&c, &client, "kyouha");
    rec_press(&c, &client, Key::Enter, "\r");
    rec_type(&c, &client, "hyoujisareruyouni");
    rec_press(&c, &client, Key::Enter, "\r");
    c.on_mouse_down(client.clone());
    client.before.replace(Some("yahooにも表示されるように".into()));
    rec_type(&c, &client, "shitai");
    assert_eq!(&*client.marked.borrow(), "したい");
}

#[test]
fn クリックして空の欄に移ったら前の文節を引き継がない() {
    let (c, client, _, env) = rec_fixture();
    client.set_bundle(Some("com.apple.TextEdit"));
    env.set_live_conversion(true);
    rec_type(&c, &client, "hyoujisareruyouni");
    rec_press(&c, &client, Key::Enter, "\r");
    c.on_mouse_down(client.clone());
    client.before.replace(Some(String::new()));
    rec_type(&c, &client, "shitai");
    assert_eq!(&*client.marked.borrow(), "死体");
}

#[test]
fn 英単語を空白で続ける間は読み直さず移動や貼り付けの後は読み直す() {
    let (c, client, _, _) = rec_fixture();
    client.set_bundle(Some("app.navigation"));
    for _ in 0..3 {
        rec_press(&c, &client, Key::Letter { upper: true }, "I");
        rec_press(&c, &client, Key::Space, " ");
    }
    assert_eq!(client.reads.get(), 1);
    for (index, route) in [Route::Navigation, Route::PassThrough].into_iter().enumerate() {
        c.on_key(route, client.clone());
        rec_type(&c, &client, "ka");
        rec_press(&c, &client, Key::Enter, "\r");
        assert_eq!(client.reads.get(), index + 2);
    }
}

#[test]
fn 取得できないか遅れたときは記憶した文節を使い遅い問い合わせを連発しない() {
    let (c, client, _, env) = rec_fixture();
    client.set_bundle(Some("app.slow"));
    env.set_live_conversion(true);
    for i in 0..3 {
        rec_type(&c, &client, "hyoujisareruyouni");
        rec_press(&c, &client, Key::Enter, "\r");
        c.on_mouse_down(client.clone());
        if i == 1 {
            client.before.replace(Some(String::new()));
            client.read_delay.set(std::time::Duration::from_millis(20));
        }
        rec_type(&c, &client, "shitai");
        assert_eq!(&*client.marked.borrow(), "したい");
        rec_press(&c, &client, Key::Enter, "\r");
    }
    assert_eq!(client.reads.get(), 3);
}

#[test]
fn 英単語を確定しても同じ入力欄の日本語を判定に使う() {
    let client = RecClient::default();
    client.set_bundle(Some("app.mixed"));
    client.before.replace(Some(format!("例 https://example.org/{} ", "a".repeat(160))));
    let env = RecEnv::default();
    env.set_live_conversion(true);
    let lexicon = FakeLexicon::default()
        .with_dev_word(|w| w == "git")
        .with_english_prefix(|p| ["git", "merge"].iter().any(|w| w.starts_with(p)));
    let memory = lexicon.memory();
    let session = Session::new(Composer::new(RustEngine::new(), lexicon), memory, ConversionMode::Live);
    let c = Controller::new(1, session, HookPanel::default(), env);
    rec_type(&c, &client, "git");
    rec_press(&c, &client, Key::Space, " ");
    rec_type(&c, &client, "me");
    assert_eq!(context_of("app.mixed"), "git ");
    assert_eq!(client.reads.get(), 1);
    assert_eq!(&*client.marked.borrow(), "め");
    c.on_mouse_down(client.clone());
    client.before.replace(Some("Please ".into()));
    rec_type(&c, &client, "me");
    assert_eq!(&*client.marked.borrow(), "me");
    assert_eq!(client.reads.get(), 2);
}

#[test]
fn 確定した語と一語になる一かなだけをライブ変換する() {
    for (head, surface, key, expected) in [
        ("saiteki", "最適", "ka", "化"),
        ("kousoku", "高速", "ka", "化"),
        ("seikatsu", "生活", "hi", "費"),
        ("denwa", "電話", "ki", "機"),
        ("hontou", "本当", "ka", "か"),
        ("kyouha", "今日は", "ni", "に"),
        ("kyouha", "今日は", "ke", "け"),
        ("kaigi", "会議", "ni", "に"),
        ("nihonn", "日本", "ga", "が"),
        ("denki", "電気", "ka", "か"),
        ("toukyou", "東京", "to", "と"),
    ] {
        let f = fixture();
        f.1.set_bundle(&format!("app.{head}.{key}"));
        f.0.env.set_live_conversion(true);
        type_letters(&f, head);
        press(&f, Key::Space, " ");
        press(&f, Key::Space, " ");
        f.0.on_candidate_selected(surface);
        assert_eq!(f.1.committed(), surface);
        let before = f.1.committed();
        type_letters(&f, key);
        assert_eq!(f.1.marked(), expected, "{before}+{key}");
        press(&f, Key::Enter, "\r");
        assert_eq!(f.1.committed(), format!("{before}{expected}"));
    }
}

#[test]
fn 英字の後の一かなは接尾辞を提案し通常の候補にも残す() {
    for (key, expected) in [("ka", "化"), ("hi", "費")] {
        let (c, client, _, env) = rec_fixture();
        client.set_bundle(Some("app.suffix"));
        client.before.replace(Some("API".into()));
        env.set_live_conversion(true);
        rec_type(&c, &client, key);
        rec_press(&c, &client, Key::Down, "");
        assert_eq!(c.candidate_texts(), [expected]);
        rec_press(&c, &client, Key::Space, " ");
        assert!(c.candidate_texts().iter().take(2).any(|s| s == expected));
    }
}
