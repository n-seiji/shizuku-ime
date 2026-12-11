#![allow(unsafe_code)]
//! IMK のクライアント (IMKTextInput を実装するホストアプリ側オブジェクト) の安全なラッパー。
use objc2::rc::Id;
use objc2::runtime::AnyObject;
use objc2::sel;
use objc2_foundation::{NSNotFound, NSRange, NSString};

use crate::controller::TextClient;
use crate::platform::{catch_objc, lossy_string, send};

/// retain 済みのクライアント参照。Id が生存を保証するので、メソッドは安全に呼べる。
#[derive(Clone)]
pub struct Client(Id<AnyObject>);

const NOT_FOUND: usize = NSNotFound as usize;
/// 頼んだ範囲の長さと答えの UTF-16 の長さのずれがこれ以上なら、答えを使わない。
const MAX_LENGTH_SLACK: usize = 2;

impl TextClient for Client {
    fn insert(&self, text: &str) {
        let ns = NSString::from_str(text);
        let replacement = NSRange { location: NOT_FOUND, length: 0 };
        let action = sel!(insertText:replacementRange:);
        // SAFETY: IMKTextInput の insertText:replacementRange: は (NSString, NSRange) を取り、戻り値なし。
        catch_objc(|s| unsafe {
            send!(s, &*self.0, action; (&*ns => *const NSString, replacement => NSRange) -> ())
        });
    }

    fn set_marked(&self, text: &str) {
        let ns = NSString::from_str(text);
        let selection = NSRange { location: ns.len_utf16(), length: 0 };
        let replacement = NSRange { location: NOT_FOUND, length: 0 };
        let action = sel!(setMarkedText:selectionRange:replacementRange:);
        // SAFETY: IMKTextInput の setMarkedText:selectionRange:replacementRange: は (NSString, NSRange, NSRange) を取る。
        catch_objc(|s| unsafe {
            send!(
                s,
                &*self.0,
                action;
                (&*ns => *const NSString, selection => NSRange, replacement => NSRange) -> ()
            )
        });
    }

    fn bundle_id(&self) -> Option<String> {
        let action = sel!(bundleIdentifier);
        // SAFETY: IMKTextInput の bundleIdentifier は NSString (nil 可) を返す。
        let id = catch_objc(|s| unsafe { send!(s, &*self.0, action; () -> *mut AnyObject) })?;
        // SAFETY: bundleIdentifier は NSString (nil 可) を返す。+0 の戻り値を retain して所有する。
        let id: Option<Id<NSString>> = unsafe { Id::retain(id.cast()) };
        id.map(|s| lossy_string(&s))
    }

    /// IMKTextInput の `selectedRange` (選択の先頭 = カーソル) と `attributedSubstringFromRange:` で、カーソルの前の文字列を読む。
    /// どちらもホストが TSMDocumentAccess に対応していないと NSNotFound / nil を返しうる (IMKInputSession.h)。
    /// 選択があるときは、打つと選択が置き換わるので、選択の先頭より前を読む。`markedRange` は呼ばない (呼び出しを増やさない。組成の始まりに呼ぶので、自分の下線はない)。
    /// 1 文字は UTF-16 で最大 2 単位なので、`max_chars` 文字ぶんを確実に覆う `2 * max_chars` 単位を頼む。
    /// 範囲がサロゲートペアを割ると、ホストは長い・短い文字列を返しうる (同ヘッダ)。割られた先頭の片割れ (U+FFFD になる) は捨てる。
    /// 位置 0 だけが空の文字列 (文書の頭)。位置が 0 より後ろなのに空・nil・例外・範囲外の答え、頼んだ長さと 2 単位以上ずれた答え (範囲を無視して選択や文書全体を返すホスト) は None (読めなかった)。
    fn text_before_cursor(&self, max_chars: usize) -> Option<String> {
        let (selected, substring, string) = (sel!(selectedRange), sel!(attributedSubstringFromRange:), sel!(string));
        // SAFETY: IMKTextInput の selectedRange は引数なしで NSRange を返す (16 バイトで、arm64 ではレジスタで返る)。
        let range = catch_objc(|s| unsafe { send!(s, &*self.0, selected; () -> NSRange) })?;
        if range.location >= NOT_FOUND {
            return None;
        }
        let end = range.location;
        if end == 0 {
            return Some(String::new());
        }
        let start = end.saturating_sub(max_chars.saturating_mul(2));
        let wanted = NSRange { location: start, length: end - start };
        // SAFETY: attributedSubstringFromRange: は NSRange を取り NSAttributedString (nil 可) を返す。
        let attributed = catch_objc(|s| unsafe { send!(s, &*self.0, substring; (wanted => NSRange) -> *mut AnyObject) })?;
        // SAFETY: 戻り値は +0 の NSAttributedString (nil 可)。retain して所有する。
        let attributed: Id<AnyObject> = unsafe { Id::retain(attributed) }?;
        // SAFETY: NSAttributedString の string は NSString を返す。NSString でないものが来て例外になったら catch_objc が止める。
        let string = catch_objc(|s| unsafe { send!(s, &*attributed, string; () -> *mut AnyObject) })?;
        // SAFETY: 戻り値は +0 の NSString (nil 可)。retain して所有する。
        let string: Id<NSString> = unsafe { Id::retain(string.cast()) }?;
        let text = lossy_string(&string);
        // 頼んだ長さと 2 単位以上ずれた答えは、範囲を無視したホスト (選択や文書全体を返す) とみなして捨てる。カーソルより後ろの文字を文脈にしない。
        // ペアを割ると 1 単位だけずれうる (同ヘッダ)。lossy 変換は単位数を変えない (片割れ 1 単位は U+FFFD 1 単位)。
        if text.encode_utf16().count().abs_diff(end - start) >= MAX_LENGTH_SLACK {
            return None;
        }
        let text = if start > 0 { text.strip_prefix('\u{FFFD}').unwrap_or(&text) } else { &text };
        (!text.is_empty()).then(|| crate::context::last_chars(text, max_chars).to_string())
    }
}

impl Client {
    pub fn new(client: &AnyObject) -> Self {
        let ptr = client as *const AnyObject as *mut AnyObject;
        // SAFETY: ptr は有効な参照から作ったので非 null で生存している。retain して所有権を得る。
        let retained = unsafe { Id::retain(ptr) }.expect("参照から作ったポインタは非 null");
        Self(retained)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::cell::RefCell;

    use objc2::rc::{Allocated, Id};
    use objc2::{declare_class, msg_send_id, mutability, ClassType, DeclaredClass};
    use objc2::declare::ClassBuilder;
    use objc2::runtime::{AnyClass, Sel};
    use objc2::sel;
    use objc2_foundation::NSObject;

    /// 受け取った呼び出し。範囲は (location, length)。
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Call {
        Insert(String, (usize, usize)),
        SetMarked(String, (usize, usize), (usize, usize)),
        /// attributedSubstringFromRange: に渡された範囲。
        Substring((usize, usize)),
    }

    struct FakeState {
        calls: RefCell<Vec<Call>>,
        bundle: Option<&'static str>,
        /// selectedRange の答え (location, length)。
        selected: (usize, usize),
        /// 文書全体 (UTF-16 の単位)。None なら attributedSubstringFromRange: は nil を返す。
        document: Option<Vec<u16>>,
        /// attributedSubstringFromRange: が範囲をどう扱うか。
        slice: Slice,
    }

    #[derive(Clone, Copy)]
    enum Slice {
        /// 範囲どおりに切る。
        Exact,
        /// 範囲を無視して文書全体を返す (選択や全体を返すホスト)。
        Whole,
        /// 先頭を n 単位広げて返す (ペアを割った範囲を、ホストが広げた形)。
        StartEarlier(usize),
    }

    impl FakeState {
        fn new() -> Self {
            Self {
                calls: RefCell::new(Vec::new()),
                bundle: None,
                selected: (NOT_FOUND, NOT_FOUND),
                document: None,
                slice: Slice::Exact,
            }
        }

        /// カーソルが文書の最後にある文書。
        fn with_document(text: &str) -> Self {
            let units: Vec<u16> = text.encode_utf16().collect();
            Self { selected: (units.len(), 0), document: Some(units), ..Self::new() }
        }
    }

    /// UTF-16 の単位から NSAttributedString を作る (ペアを割った片割れも作れるよう、unichar から NSString を作る)。
    fn attributed_of(units: &[u16]) -> Id<AnyObject> {
        // SAFETY: stringWithCharacters:length: は (const unichar *, NSUInteger) を取る。units は長さぶん有効。
        let string: Id<NSString> =
            unsafe { msg_send_id![NSString::class(), stringWithCharacters: units.as_ptr(), length: units.len()] };
        let allocated: Allocated<AnyObject> = unsafe { msg_send_id![objc2::class!(NSAttributedString), alloc] };
        // SAFETY: NSAttributedString の initWithString: は NSString を取る。
        unsafe { msg_send_id![allocated, initWithString: &*string] }
    }

    declare_class!(
        struct FakeTextInput;

        unsafe impl ClassType for FakeTextInput {
            type Super = NSObject;
            type Mutability = mutability::InteriorMutable;
            const NAME: &'static str = "ShizukuFakeTextInput";
        }

        impl DeclaredClass for FakeTextInput {
            type Ivars = FakeState;
        }

        unsafe impl FakeTextInput {
            #[method(insertText:replacementRange:)]
            fn insert_text(&self, text: &NSString, replacement: NSRange) {
                let call = Call::Insert(lossy_string(text), (replacement.location, replacement.length));
                self.ivars().calls.borrow_mut().push(call);
            }

            #[method(setMarkedText:selectionRange:replacementRange:)]
            fn set_marked_text(&self, text: &NSString, selection: NSRange, replacement: NSRange) {
                let call = Call::SetMarked(
                    lossy_string(text),
                    (selection.location, selection.length),
                    (replacement.location, replacement.length),
                );
                self.ivars().calls.borrow_mut().push(call);
            }

            #[method_id(bundleIdentifier)]
            fn bundle_identifier(&self) -> Option<Id<NSString>> {
                self.ivars().bundle.map(NSString::from_str)
            }

            #[method(selectedRange)]
            fn selected_range(&self) -> NSRange {
                let (location, length) = self.ivars().selected;
                NSRange { location, length }
            }

            #[method_id(attributedSubstringFromRange:)]
            fn attributed_substring(&self, range: NSRange) -> Option<Id<AnyObject>> {
                self.ivars().calls.borrow_mut().push(Call::Substring((range.location, range.length)));
                // NSString の substringWithRange: と同じく、ペアの途中でも単位で切る。
                self.ivars().document.as_ref().map(|document| {
                    let end = range.location.saturating_add(range.length).min(document.len());
                    let start = match self.ivars().slice {
                        Slice::Exact => range.location,
                        Slice::Whole => 0,
                        Slice::StartEarlier(n) => range.location.saturating_sub(n),
                    }
                    .min(end);
                    attributed_of(&document[start..end])
                })
            }
        }
    );

    fn make_fake(state: FakeState) -> (Id<FakeTextInput>, Client) {
        let this: Allocated<FakeTextInput> = FakeTextInput::alloc();
        let this = this.set_ivars(state);
        // SAFETY: NSObject の指定イニシャライザ init を、ivars を設定済みの割り当てに呼ぶ。
        let fake: Id<FakeTextInput> = unsafe { msg_send_id![super(this), init] };
        let client = Client::new(&fake);
        (fake, client)
    }

    #[test]
    fn insert_sends_the_text_with_no_replacement_range() {
        let (fake, client) = make_fake(FakeState::new());
        client.insert("強い");
        assert_eq!(*fake.ivars().calls.borrow(), [Call::Insert("強い".to_string(), (NOT_FOUND, 0))]);
    }

    #[test]
    fn set_marked_puts_the_caret_at_the_end_in_utf16_units() {
        let (fake, client) = make_fake(FakeState::new());
        client.set_marked("a😀");
        // "a" 1 単位 + 絵文字 2 単位
        assert_eq!(
            *fake.ivars().calls.borrow(),
            [Call::SetMarked("a😀".to_string(), (3, 0), (NOT_FOUND, 0))]
        );
    }

    #[test]
    fn set_marked_with_empty_text_clears_the_mark() {
        let (fake, client) = make_fake(FakeState::new());
        client.set_marked("");
        assert_eq!(*fake.ivars().calls.borrow(), [Call::SetMarked(String::new(), (0, 0), (NOT_FOUND, 0))]);
    }

    #[test]
    fn bundle_id_is_returned_when_the_host_has_one() {
        let (_fake, client) = make_fake(FakeState { bundle: Some("com.apple.TextEdit"), ..FakeState::new() });
        assert_eq!(client.bundle_id().as_deref(), Some("com.apple.TextEdit"));
    }

    #[test]
    fn bundle_id_is_none_when_the_host_has_none() {
        let (_fake, client) = make_fake(FakeState::new());
        assert_eq!(client.bundle_id(), None);
    }

    use std::mem;

    type InsertFn = extern "C-unwind" fn(*mut AnyObject, Sel, *const NSString, NSRange);
    type SetMarkedFn = extern "C-unwind" fn(*mut AnyObject, Sel, *const NSString, NSRange, NSRange);
    type BundleFn = extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject;
    type SelectedFn = extern "C-unwind" fn(*mut AnyObject, Sel) -> NSRange;
    type SubstringFn = extern "C-unwind" fn(*mut AnyObject, Sel, NSRange) -> *mut AnyObject;

    fn raise() -> ! {
        // SAFETY: NSException のクラスメソッド exceptionWithName:reason:userInfo: は (NSString, NSString, nil 可) を取り NSException を返す。
        let exception: Id<AnyObject> = unsafe {
            msg_send_id![
                objc2::class!(NSException),
                exceptionWithName: &*NSString::from_str("ShizukuTestException"),
                reason: &*NSString::from_str("secret user text"),
                userInfo: std::ptr::null::<AnyObject>()
            ]
        };
        let throw = crate::platform::symbol(c"objc_exception_throw").expect("objc_exception_throw が引ける");
        // SAFETY: objc_exception_throw(id) は戻らない。dlsym の番地を C-unwind の型で呼ぶので、巻き戻りが定義された動作になる
        // (objc2::exception::throw は "C" 宣言で、そこから巻き戻るのは未定義動作)。呼び出し元は C-unwind の IMP。
        unsafe {
            let throw: unsafe extern "C-unwind" fn(*mut AnyObject) -> ! = mem::transmute(throw.as_ptr());
            throw(Id::into_raw(exception).cast())
        }
    }

    extern "C-unwind" fn raise_insert(_: *mut AnyObject, _: Sel, _: *const NSString, _: NSRange) {
        raise()
    }
    extern "C-unwind" fn raise_set_marked(_: *mut AnyObject, _: Sel, _: *const NSString, _: NSRange, _: NSRange) {
        raise()
    }
    extern "C-unwind" fn raise_bundle(_: *mut AnyObject, _: Sel) -> *mut AnyObject {
        raise()
    }
    extern "C-unwind" fn raise_selected(_: *mut AnyObject, _: Sel) -> NSRange {
        raise()
    }
    extern "C-unwind" fn raise_substring(_: *mut AnyObject, _: Sel, _: NSRange) -> *mut AnyObject {
        raise()
    }
    extern "C-unwind" fn selected_at_five(_: *mut AnyObject, _: Sel) -> NSRange {
        NSRange { location: 5, length: 0 }
    }

    /// 全メソッドが NSException を投げるクライアント。Rust で宣言したメソッドは extern "C" で巻き戻せず abort するので、
    /// C-unwind の IMP を直接登録する。
    fn raising() -> Client {
        static CLASS: std::sync::OnceLock<&'static AnyClass> = std::sync::OnceLock::new();
        let class = CLASS.get_or_init(|| {
            let mut builder = ClassBuilder::new("ShizukuRaisingTextInput", NSObject::class())
                .expect("クラス名が未登録");
            // SAFETY: 各 IMP の型は IMKTextInput のメソッドの型 (引数と戻り値) に一致する。objc2 0.5 は C-unwind の IMP を
            // feature 付きでしか受けないので "C" の型へ読み替えるが、関数自体は C-unwind でコンパイルされ巻き戻せる。
            unsafe {
                builder.add_method(
                    sel!(insertText:replacementRange:),
                    mem::transmute::<InsertFn, extern "C" fn(*mut AnyObject, Sel, *const NSString, NSRange)>(raise_insert),
                );
                builder.add_method(
                    sel!(setMarkedText:selectionRange:replacementRange:),
                    mem::transmute::<SetMarkedFn, extern "C" fn(*mut AnyObject, Sel, *const NSString, NSRange, NSRange)>(
                        raise_set_marked,
                    ),
                );
                builder.add_method(
                    sel!(bundleIdentifier),
                    mem::transmute::<BundleFn, extern "C" fn(*mut AnyObject, Sel) -> *mut AnyObject>(raise_bundle),
                );
                builder.add_method(
                    sel!(selectedRange),
                    mem::transmute::<SelectedFn, extern "C" fn(*mut AnyObject, Sel) -> NSRange>(raise_selected),
                );
                builder.add_method(
                    sel!(attributedSubstringFromRange:),
                    mem::transmute::<SubstringFn, extern "C" fn(*mut AnyObject, Sel, NSRange) -> *mut AnyObject>(raise_substring),
                );
            }
            builder.register()
        });
        // SAFETY: 登録済みクラスの new は引数なしで新しいインスタンスを返す。
        let object: Id<AnyObject> = unsafe { msg_send_id![*class, new] };
        Client::new(&object)
    }

    /// selectedRange は答えるが、attributedSubstringFromRange: が NSException を投げるクライアント。
    fn raising_substring() -> Client {
        static CLASS: std::sync::OnceLock<&'static AnyClass> = std::sync::OnceLock::new();
        let class = CLASS.get_or_init(|| {
            let mut builder = ClassBuilder::new("ShizukuRaisingSubstringTextInput", NSObject::class())
                .expect("クラス名が未登録");
            // SAFETY: 型は IMKTextInput のメソッドに一致する (raising と同じ読み替え)。
            unsafe {
                builder.add_method(
                    sel!(selectedRange),
                    mem::transmute::<SelectedFn, extern "C" fn(*mut AnyObject, Sel) -> NSRange>(selected_at_five),
                );
                builder.add_method(
                    sel!(attributedSubstringFromRange:),
                    mem::transmute::<SubstringFn, extern "C" fn(*mut AnyObject, Sel, NSRange) -> *mut AnyObject>(raise_substring),
                );
            }
            builder.register()
        });
        // SAFETY: 登録済みクラスの new は引数なしで新しいインスタンスを返す。
        let object: Id<AnyObject> = unsafe { msg_send_id![*class, new] };
        Client::new(&object)
    }

    #[test]
    fn insert_survives_a_host_exception() {
        raising().insert("強い");
    }

    #[test]
    fn set_marked_survives_a_host_exception() {
        raising().set_marked("きょう");
    }

    #[test]
    fn bundle_id_is_none_when_the_host_raises() {
        assert_eq!(raising().bundle_id(), None);
    }

    fn substring_calls(fake: &FakeTextInput) -> Vec<(usize, usize)> {
        fake.ivars().calls.borrow().iter().filter_map(|c| if let Call::Substring(r) = c { Some(*r) } else { None }).collect()
    }

    #[test]
    fn text_before_cursor_returns_the_text_before_the_cursor() {
        let (fake, client) = make_fake(FakeState::with_document("今日は@akito"));
        assert_eq!(client.text_before_cursor(100).as_deref(), Some("今日は@akito"));
        assert_eq!(substring_calls(&fake), [(0, 9)], "文書の頭から、カーソルまで 1 回");
    }

    #[test]
    fn text_before_cursor_reads_only_what_max_chars_needs() {
        let (fake, client) = make_fake(FakeState::with_document(&"あ".repeat(300)));
        let text = client.text_before_cursor(100).unwrap();
        assert_eq!(text, "あ".repeat(100), "後ろの max_chars 文字");
        assert_eq!(substring_calls(&fake), [(100, 200)], "UTF-16 で 2 * max_chars 単位");
    }

    #[test]
    fn text_before_cursor_stops_at_the_selection_start() {
        let mut state = FakeState::with_document("abcdefgh");
        state.selected = (5, 3);
        let (fake, client) = make_fake(state);
        assert_eq!(client.text_before_cursor(100).as_deref(), Some("abcde"), "選択は打つと置き換わるので、その前");
        assert_eq!(substring_calls(&fake), [(0, 5)]);
    }

    #[test]
    fn text_before_cursor_at_the_start_of_the_document_is_empty_without_asking_for_text() {
        let mut state = FakeState::with_document("abc");
        state.selected = (0, 0);
        let (fake, client) = make_fake(state);
        assert_eq!(client.text_before_cursor(100).as_deref(), Some(""));
        assert!(substring_calls(&fake).is_empty());
    }

    #[test]
    fn text_before_cursor_is_none_when_the_host_has_no_selected_range() {
        let (fake, client) = make_fake(FakeState { document: Some(vec![0x61]), ..FakeState::new() });
        assert_eq!(client.text_before_cursor(100), None, "location も length も NSNotFound");
        assert!(substring_calls(&fake).is_empty());
    }

    #[test]
    fn text_before_cursor_is_none_when_the_host_answers_nil_or_nothing() {
        let (_fake, client) = make_fake(FakeState { selected: (5, 0), ..FakeState::new() });
        assert_eq!(client.text_before_cursor(100), None, "nil");
        let (_fake, client) = make_fake(FakeState { selected: (5, 0), document: Some(Vec::new()), ..FakeState::new() });
        assert_eq!(client.text_before_cursor(100), None, "カーソルが 5 なのに空の答えは、空の行ではなく読めなかった");
    }

    #[test]
    fn text_before_cursor_drops_a_surrogate_pair_cut_in_half() {
        // 絵文字 100 個 (単位 0..200)、'a'、絵文字 50 個。末尾は 301 単位で、頼む範囲の先頭 101 は 51 個目の絵文字の後半に当たる。
        let text = format!("{}a{}", "😀".repeat(100), "😀".repeat(50));
        let (fake, client) = make_fake(FakeState::with_document(&text));
        let got = client.text_before_cursor(100).unwrap();
        assert_eq!(substring_calls(&fake), [(101, 200)]);
        assert!(!got.contains('\u{FFFD}'), "割られた片割れは残さない");
        assert_eq!(got, format!("{}a{}", "😀".repeat(49), "😀".repeat(50)));
    }

    #[test]
    fn text_before_cursor_is_none_when_the_host_raises() {
        assert_eq!(raising().text_before_cursor(100), None, "selectedRange が例外");
        assert_eq!(raising_substring().text_before_cursor(100), None, "attributedSubstringFromRange: が例外");
    }

    #[test]
    fn text_before_cursor_is_none_when_the_host_ignores_the_range() {
        // 範囲 (100, 200) を頼んだのに文書全体 (300 単位) が返る。カーソルより後ろの文字を文脈にしてはいけない。
        let mut state = FakeState::with_document(&"あ".repeat(300));
        state.selected = (250, 0);
        state.slice = Slice::Whole;
        let (_fake, client) = make_fake(state);
        assert_eq!(client.text_before_cursor(100), None);
    }

    #[test]
    fn text_before_cursor_accepts_an_answer_one_unit_off() {
        // ペアを割った範囲をホストが 1 単位広げて返す (201 単位)。2 単位以上のずれだけを捨てる。
        let text = format!("{}a{}", "😀".repeat(100), "😀".repeat(50));
        let mut state = FakeState::with_document(&text);
        state.slice = Slice::StartEarlier(1);
        let (_fake, client) = make_fake(state);
        assert_eq!(client.text_before_cursor(100), Some(format!("{}a{}", "😀".repeat(49), "😀".repeat(50))));
    }
}
