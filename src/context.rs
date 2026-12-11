#![forbid(unsafe_code)]
//! アプリごとの「Shizuku を通して直前に打った文字列」。変換の文脈と記号の幅の判断に使う。
//! 覚えるのは Shizuku を通した文字列が基本で、組成の始まりにホストから読んだ行 (`sync_host`) で食い違いを直す。
//! メモリ上だけに置き、ファイルにもログにも書かない。時刻は呼び出し側から渡すので、純粋に試せる。
//! 文字列のほかに、その最後の文節 (`Tail`: 最後の語の右の連接 ID と、読み・表記) も持つ。Shizuku が確定した engine の候補の語で終わっているときだけ Some で、変換の左端になる。

use std::cell::RefCell;
use std::time::{Duration, Instant};

use crate::kkc::tail::Tail;

/// 覚えるアプリの数。使った順に新しい 10 個。
const MAX_APPS: usize = 10;
/// 1 アプリで覚える文字数 (後ろから残す)。文字で持つのはこの量で、審判が使うのは後ろの `judge::CONTEXT_TOKENS` (32 トークン) だけ。
pub const MAX_CHARS: usize = 100;
/// 最後の入力からこれだけ経つと、別の作業と見て文脈を捨てる。`Instant` なので、スリープの間は数えない (起動中の 12 時間)。
const STALE_AFTER: Duration = Duration::from_secs(12 * 60 * 60);

/// 英語のアプリかを決める投票の窓 (直近の確定の数)。
const WINDOW: u32 = 32;
/// 窓にこれだけ溜まるまでは英語のアプリと見ない。
const MIN_VOTES: u32 = 12;

struct Entry {
    app: String,
    text: String,
    /// `text` が Shizuku の確定した engine の候補で終わるときの、その最後の文節 (最後の語の右の連接 ID と、読み・表記)。素通しの文字や Backspace が来たら None。
    tail: Option<Tail>,
    last: Instant,
    /// 直近の投票。最新が bit 0 で、1 が英語。数えるのは下位 `len` ビットだけ。文字は持たない。
    votes: u32,
    /// 溜まった投票の数 (`WINDOW` まで)。
    len: u8,
}

/// 仮名・漢字・カタカナ (半角を含む) か。
fn is_japanese(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF66}'..='\u{FF9F}')
}

/// 語の続きとして次の変換につながる文字列か。仮名・漢字・カタカナ (半角、長音 ー、踊り字 々 を含む) で終われば true。
/// 句読点・括弧・中黒 ・ ・その他の記号・英数字・空で終われば false (次の文や文節は文頭から変換する)。
pub fn ends_with_word(text: &str) -> bool {
    text.chars().next_back().is_some_and(|c| c == '\u{3005}' || (is_japanese(c) && c != '\u{30FB}'))
}

/// 1 回の入力が英語の票 (Some(true))・日本語の票 (Some(false))・票なし (None) のどれか。
/// 仮名・漢字を 1 つでも含めば日本語 (`lineに` のような混在も)、なければ ASCII の英字を含めば英語。数字・記号・空白・改行だけなら票なし。
fn vote_of(text: &str) -> Option<bool> {
    if text.chars().any(is_japanese) {
        Some(false)
    } else if text.chars().any(|c| c.is_ascii_alphabetic()) {
        Some(true)
    } else {
        None
    }
}

impl Entry {
    fn push_vote(&mut self, english: bool) {
        self.votes = (self.votes << 1) | u32::from(english);
        self.len = (u32::from(self.len) + 1).min(WINDOW) as u8;
    }

    fn is_english(&self) -> bool {
        let len = u32::from(self.len);
        let mask = if len >= WINDOW { u32::MAX } else { (1u32 << len) - 1 };
        len >= MIN_VOTES && (self.votes & mask).count_ones() * 4 >= len * 3
    }
}

/// 覚えている今の行とホストの今の行の関係。トレースの `rel=` の数 (実機で、ホストの遅れと本当の食い違いを見分けるため)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostRel {
    /// 覚えている行がホストの行の後ろと同じ、またはどちらも空。残す。
    Same,
    /// ホストの行が空 (覚えている行は空でない)。残す。
    EmptyHost,
    /// ホストの行が、覚えている行の前の方だけ (真の前置き)。ホストが最後の insert に遅れたときの形。置き換える。
    HostPrefix,
    /// それ以外の食い違い (覚えていない場合も)。置き換える。
    Other,
}

impl HostRel {
    pub fn code(self) -> u8 {
        self as u8
    }
}

/// `sync_host` の結果。数だけで、文字は持たない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostSync {
    /// 読んだ行の文字数 (`MAX_CHARS` まで)。
    pub chars: usize,
    /// 覚えていた文字列をホストの行で置き換えたか。
    pub replaced: bool,
    pub rel: HostRel,
}

/// ホストの文字列の今の行 (最後の行区切りより後ろ)。区切りは `\n` `\r` U+2028 U+2029。
/// 覚えている文脈の改行は Enter の `\n` だけなので、`current_line` は変えない。
fn host_line(text: &str) -> &str {
    text.rsplit(|c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')).next().unwrap_or("")
}

/// 後ろから `n` 文字。
pub fn last_chars(text: &str, n: usize) -> &str {
    let extra = text.chars().count().saturating_sub(n);
    let cut = text.char_indices().nth(extra).map_or(text.len(), |(i, _)| i);
    &text[cut..]
}

/// アプリの bundle id ごとの文脈。先頭が最も古く、末尾が最近使ったもの。
#[derive(Default)]
pub struct ContextStore {
    entries: Vec<Entry>,
}

impl ContextStore {
    /// `text` を `app` の文脈の末尾に足す。改行は文の切れ目として残す (素通しの Backspace と数が合うよう、続く改行も全部残す)。
    /// `tail` は足した文字列が engine の候補で終わるときだけ Some。足すたびに置き換わるので、素通しの文字 (None) は前の `tail` を消す。
    pub fn record(&mut self, app: &str, text: &str, tail: Option<Tail>, now: Instant) {
        if text.is_empty() {
            return;
        }
        let mut entry = self.take_entry(app, now);
        if let Some(english) = vote_of(text) {
            entry.push_vote(english);
        }
        entry.text.push_str(text);
        entry.tail = tail;
        let extra = entry.text.chars().count().saturating_sub(MAX_CHARS);
        if extra > 0 {
            let cut = entry.text.char_indices().nth(extra).map_or(entry.text.len(), |(i, _)| i);
            entry.text.drain(..cut);
        }
        self.put_entry(entry, now);
    }

    /// `app` の記録を取り出す (無ければ空を作る)。12 時間 (起動中) 以上入力が無ければ、文字列・`tail`・投票を捨てた空にする。`record` と `sync_host` が共有する。
    fn take_entry(&mut self, app: &str, now: Instant) -> Entry {
        let mut entry = match self.entries.iter().position(|e| e.app == app) {
            Some(i) => self.entries.remove(i),
            None => Entry { app: app.to_string(), text: String::new(), tail: None, last: now, votes: 0, len: 0 },
        };
        if now.saturating_duration_since(entry.last) >= STALE_AFTER {
            entry.text.clear();
            entry.tail = None;
            entry.votes = 0;
            entry.len = 0;
        }
        entry
    }

    /// `take_entry` で取り出した記録を最近使ったものとして戻す。いっぱいなら最も古いアプリを捨てる。
    fn put_entry(&mut self, mut entry: Entry, now: Instant) {
        entry.last = now;
        if self.entries.len() == MAX_APPS {
            self.entries.remove(0);
        }
        self.entries.push(entry);
    }

    /// 組成の始まりにホストから読んだカーソル前の文字列 `host_text` と、覚えている文脈を突き合わせる。
    /// 使うのは今の行 (最後の行区切りより後ろ) の後ろ `MAX_CHARS` 文字だけ。
    /// ホストの行が空なら何もしない。隠しテキストエリアで動くホスト (Google Docs・xterm.js・CodeMirror) は、いつも空か位置 0 を答えるため。
    /// 覚えている行がホストの行の後ろと同じなら、覚えているものを残す (`tail` も残る)。
    /// ホストの行が覚えている行の前の方だけのときも残す。直前の確定をまだ反映していないホストと見分けられず、置き換えると正しい文脈を捨てる。行の途中へ戻った場合は古い文脈が残るが、ホストを読まなかったときと同じ。
    /// ホストの行が空でなく、それ以外の形で食い違えば (覚えている行が空の場合も)、覚えている文字列をホストの行で置き換えて`tail` (最後の文節) を捨てる。
    /// 英語のアプリの投票は動かさない (ホストの文字は Shizuku が打った確定ではない)。
    pub fn sync_host(&mut self, app: &str, host_text: &str, now: Instant) -> HostSync {
        let line = last_chars(host_line(host_text), MAX_CHARS);
        let chars = line.chars().count();
        let stored = self.fresh(app, now).map_or("", |e| current_line(&e.text));
        let rel = if line.is_empty() {
            if stored.is_empty() { HostRel::Same } else { HostRel::EmptyHost }
        } else if !stored.is_empty() && line.ends_with(stored) {
            HostRel::Same
        } else if !stored.is_empty() && stored.starts_with(line) {
            HostRel::HostPrefix
        } else {
            HostRel::Other
        };
        if matches!(rel, HostRel::Same | HostRel::EmptyHost | HostRel::HostPrefix) {
            return HostSync { chars, replaced: false, rel };
        }
        let mut entry = self.take_entry(app, now);
        entry.text = line.to_string();
        entry.tail = None;
        self.put_entry(entry, now);
        HostSync { chars, replaced: true, rel }
    }

    /// `app` の使える記録。12 時間 (起動中) 以上入力が無ければ無い。文字列・`tail`・英語のアプリかの読み出しはすべてここを通る。
    fn fresh(&self, app: &str, now: Instant) -> Option<&Entry> {
        self.entries.iter().find(|e| e.app == app && now.saturating_duration_since(e.last) < STALE_AFTER)
    }

    /// `app` の文脈。12 時間 (起動中) 以上入力が無ければ空。
    pub fn get(&self, app: &str, now: Instant) -> &str {
        self.fresh(app, now).map_or("", |e| e.text.as_str())
    }

    /// `app` の文脈の最後の文節 (`Tail`)。`get` と同じく、12 時間 (起動中) 以上入力が無ければ None。
    pub fn tail(&self, app: &str, now: Instant) -> Option<Tail> {
        self.fresh(app, now).and_then(|e| e.tail.clone())
    }

    /// `app` が英語を打つアプリか (直近 32 回の確定の 75% 以上が英語で、12 回以上溜まっているとき)。知らない・12 時間たったアプリは false。
    pub fn is_english_app(&self, app: &str, now: Instant) -> bool {
        self.fresh(app, now).is_some_and(Entry::is_english)
    }

    /// 後ろの 1 文字を取り除く (素通しの Backspace)。文字列の末尾が変わるので `tail` も捨てる。
    pub fn pop(&mut self, app: &str) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.app == app) {
            e.text.pop();
            e.tail = None;
        }
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear_all(&mut self) {
        self.entries.clear();
    }
}

thread_local! {
    /// プロセス全体の文脈。コントローラはすべてメインスレッドで動くので、ロックは要らない。
    static STORE: RefCell<ContextStore> = RefCell::new(ContextStore::default());
}

/// 共有の文脈を使う。
pub fn with<T>(f: impl FnOnce(&mut ContextStore) -> T) -> T {
    STORE.with(|s| f(&mut s.borrow_mut()))
}

/// 文脈の最後の行 (最後の改行より後ろ)。新しい行の頭では空になる。
fn current_line(context: &str) -> &str {
    context.rsplit('\n').next().unwrap_or("")
}

/// 今の行の末尾 (空白を除く) が ASCII の英数字か記号か。行が空のときは false (前の行が英語でも見ない)。
/// true なら、半角で書いている最中と見て `! ? ( ) { } . , : ;` を半角のまま入れる。
pub fn ends_ascii(context: &str) -> bool {
    current_line(context).trim_end().chars().next_back().is_some_and(|c| c.is_ascii() && !c.is_ascii_control())
}

/// 今の行で閉じられていない開き括弧 (`(` か `（`) のうち、いちばん内側のもの。閉じ括弧は幅によらず直前の開き括弧と対にする。
pub fn unmatched_paren(context: &str) -> Option<char> {
    let mut open: Vec<char> = Vec::new();
    for c in current_line(context).chars() {
        match c {
            '(' | '（' => open.push(c),
            ')' | '）' => {
                open.pop();
            }
            _ => {}
        }
    }
    open.last().copied()
}

/// 今の行の末尾に続く ASCII 数字の並び (空白は飛ばさない: `"11 "` は空)。
pub fn trailing_digits(context: &str) -> &str {
    let line = current_line(context);
    let head = line.trim_end_matches(|c: char| c.is_ascii_digit());
    &line[head.len()..]
}

/// 文脈の今の行が空白だけか (行の頭、またはインデントだけ)。
pub fn at_line_start(context: &str) -> bool {
    current_line(context).trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kkc::elem::Rcid;

    #[test]
    fn 閉じていない開き括弧のうち内側のものを返す() {
        assert_eq!(unmatched_paren("foo(bar"), Some('('));
        assert_eq!(unmatched_paren("（a"), Some('（'));
        assert_eq!(unmatched_paren("(a（b"), Some('（'));
        assert_eq!(unmatched_paren("(a（b）"), Some('('));
        assert_eq!(unmatched_paren("(a)"), None);
        assert_eq!(unmatched_paren("前（\nfoo"), None);
        assert_eq!(unmatched_paren("a)"), None);
    }

    #[test]
    fn 今の行の末尾の数字だけを返す() {
        assert_eq!(trailing_digits("11"), "11");
        assert_eq!(trailing_digits("/goal 11"), "11");
        assert_eq!(trailing_digits("テスト11"), "11");
        assert_eq!(trailing_digits("11 "), "");
        assert_eq!(trailing_digits("11\n"), "");
        assert_eq!(trailing_digits("1\n22"), "22");
        assert_eq!(trailing_digits(""), "");
        assert_eq!(trailing_digits("abc"), "");
    }

    #[test]
    fn 追記した文字列を返し_知らないアプリは空() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("a", "机の", None, t);
        s.record("a", "上", None, t);
        assert_eq!(s.get("a", t), "机の上");
        assert_eq!(s.get("b", t), "");
    }

    #[test]
    fn 百文字を超えたら後ろから残す() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("a", &"あ".repeat(90), None, t);
        s.record("a", &"い".repeat(30), None, t);
        let got = s.get("a", t);
        assert_eq!(got.chars().count(), MAX_CHARS);
        assert!(got.starts_with('あ') && got.ends_with('い'));
        assert_eq!(got.chars().filter(|&c| c == 'い').count(), 30);
    }

    #[test]
    fn 改行は切れ目として全部残り_バックスペースと数が合う() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("a", "前の行\n次の", None, t);
        assert_eq!(s.get("a", t), "前の行\n次の");
        s.record("a", "\n\n", None, t);
        assert_eq!(s.get("a", t), "前の行\n次の\n\n");
        s.pop("a");
        assert_eq!(s.get("a", t), "前の行\n次の\n");
    }

    #[test]
    fn 十個を超えると最も使っていないアプリを忘れる() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        for i in 0..10 {
            s.record(&format!("app{i}"), "x", None, t);
        }
        s.record("app0", "y", None, t);
        s.record("app10", "z", None, t);
        assert_eq!(s.get("app0", t), "xy", "最近使ったアプリは残る");
        assert_eq!(s.get("app1", t), "", "最も使っていないアプリが追い出される");
        assert_eq!(s.get("app10", t), "z");
    }

    #[test]
    fn 数時間たっても文脈は残り_十二時間たつと使わず_次の確定は新しく始まる() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("a", "古い", None, t);
        let later = t + STALE_AFTER;
        assert_eq!(s.get("a", t + Duration::from_secs(6 * 60 * 60)), "古い");
        assert_eq!(s.get("a", t + STALE_AFTER - Duration::from_secs(1)), "古い");
        assert_eq!(s.get("a", later), "");
        s.record("a", "新しい", None, later);
        assert_eq!(s.get("a", later), "新しい");
    }

    #[test]
    fn 後ろの一文字を消し_全部を捨てられる() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("a", "ab", None, t);
        s.record("b", "cd", None, t);
        s.pop("a");
        assert_eq!(s.get("a", t), "a");
        assert_eq!(s.get("b", t), "cd");
        s.clear_all();
        assert_eq!(s.get("b", t), "");
    }

    fn uketsuke() -> Tail {
        Tail::with_clause(Rcid(1283), "受付".to_string(), "ウケツケ".to_string())
    }
    fn ken() -> Tail {
        Tail::after(Rcid(1284))
    }

    #[test]
    fn 連接_id_は足すたびに置き換わり_素通しの文字と改行で消える() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        assert_eq!(s.tail("a", t), None, "知らないアプリ");
        s.record("a", "受付", Some(uketsuke()), t);
        assert_eq!((s.get("a", t), s.tail("a", t)), ("受付", Some(uketsuke())));
        s.record("a", "件", Some(ken()), t);
        assert_eq!((s.get("a", t), s.tail("a", t)), ("受付件", Some(ken())), "新しい確定の ID に置き換わる");
        s.record("a", "!", None, t);
        assert_eq!((s.get("a", t), s.tail("a", t)), ("受付件!", None), "素通しの文字は ID を消す");
        s.record("a", "受付", Some(uketsuke()), t);
        s.record("a", "\n", None, t);
        assert_eq!((s.get("a", t), s.tail("a", t)), ("受付件!受付\n", None), "改行も消す");
    }

    #[test]
    fn 後ろの一文字を消すと連接_id_も消え_ほかのアプリは残る() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("a", "受付", Some(uketsuke()), t);
        s.record("b", "件", Some(ken()), t);
        s.pop("a");
        assert_eq!((s.get("a", t), s.tail("a", t)), ("受", None));
        assert_eq!((s.get("b", t), s.tail("b", t)), ("件", Some(ken())), "アプリごとに別");
        s.pop("none");
        assert_eq!(s.tail("b", t), Some(ken()), "知らないアプリの pop は何も変えない");
        s.clear_all();
        assert_eq!(s.tail("b", t), None);
    }

    #[test]
    fn 十二時間たつと連接_id_も使わず_次の記録は古い_id_を引き継がない() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("a", "受付", Some(uketsuke()), t);
        assert_eq!(s.tail("a", t + STALE_AFTER - Duration::from_secs(1)), Some(uketsuke()));
        assert_eq!((s.get("a", t + STALE_AFTER), s.tail("a", t + STALE_AFTER)), ("", None), "文字列と同じく使わない");
        s.record("a", "!", None, t + STALE_AFTER);
        assert_eq!((s.get("a", t + STALE_AFTER), s.tail("a", t + STALE_AFTER)), ("!", None));
    }

    #[test]
    fn 追い出されたアプリの連接_id_も消える() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("app0", "受付", Some(uketsuke()), t);
        for i in 1..=10 {
            s.record(&format!("app{i}"), "x", None, t);
        }
        assert_eq!(s.tail("app0", t), None);
    }

    #[test]
    fn ホストの行が覚えていない文字列なら置き換え_連接_id_を捨てる() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        assert_eq!(s.sync_host("a", "@akito", t), HostSync { chars: 6, replaced: true, rel: HostRel::Other }, "何も覚えていない");
        assert_eq!((s.get("a", t), s.tail("a", t)), ("@akito", None));
        s.record("a", "受付", Some(uketsuke()), t);
        assert_eq!(s.sync_host("a", "別の文章", t), HostSync { chars: 4, replaced: true, rel: HostRel::Other });
        assert_eq!((s.get("a", t), s.tail("a", t)), ("別の文章", None), "覚えていた文字列ごと入れ替わる");
    }

    #[test]
    fn 覚えている行がホストの行の後ろと同じなら残し_連接_id_も残る() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("a", "前の行\n受付", Some(uketsuke()), t);
        for host in ["受付", "前に別の字受付", "前の行\n受付", "ずっと前\n前の行\n受付"] {
            assert_eq!(s.sync_host("a", host, t).replaced, false, "{host:?}");
            assert_eq!((s.get("a", t), s.tail("a", t)), ("前の行\n受付", Some(uketsuke())), "{host:?}");
        }
    }

    #[test]
    fn 覚えている行がホストの行より長いか別なら置き換える() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("a", "今日は受付", Some(uketsuke()), t);
        assert!(s.sync_host("a", "受付", t).replaced, "ホストの方が短い (範囲選択で消された)");
        assert_eq!(s.get("a", t), "受付");
        s.record("a", "です", None, t);
        assert!(s.sync_host("a", "受付でした", t).replaced, "末尾が違う");
    }

    #[test]
    fn 覚えている行が空なのにホストの行に文字があれば食い違い() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("a", "前の行\n", None, t);
        assert!(!s.sync_host("a", "", t).replaced, "空の行どうし");
        assert!(!s.sync_host("a", "前の行\n", t).replaced, "ホストも改行で終わる");
        assert!(s.sync_host("a", "別の行の途中", t).replaced, "空は何の後ろでもあるが、ここでは食い違い");
        assert_eq!(s.get("a", t), "別の行の途中");
    }

    #[test]
    fn ホストの行が空なら覚えているものを残す() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("a", "前の行\n受付", Some(uketsuke()), t);
        for host in ["", "前の行\n", "\n", "前の行\r", "\u{2028}", "\u{2029}"] {
            assert_eq!(s.sync_host("a", host, t), HostSync { chars: 0, replaced: false, rel: HostRel::EmptyHost }, "{host:?}");
            assert_eq!((s.get("a", t), s.tail("a", t)), ("前の行\n受付", Some(uketsuke())), "{host:?}: 空のホストは何も消さない");
        }
        assert_eq!(s.sync_host("a", "", t).rel, HostRel::EmptyHost);
        let mut fresh = ContextStore::default();
        assert_eq!(fresh.sync_host("none", "", t), HostSync { chars: 0, replaced: false, rel: HostRel::Same }, "どちらも空");
        assert!(fresh.is_empty(), "知らないアプリで空なら何も作らない");
    }

    #[test]
    fn ホストの行は_改行_cr_行区切り_段落区切りのどれでも切る() {
        for separator in ['\n', '\r', '\u{2028}', '\u{2029}'] {
            let (mut s, t) = (ContextStore::default(), Instant::now());
            s.record("a", "Abc", None, t);
            assert!(!s.sync_host("a", &format!("前の行{separator}Abc"), t).replaced, "{separator:?}: 後ろの行が合っている");
            assert!(s.sync_host("a", &format!("Abc{separator}今日は"), t).replaced, "{separator:?}: 後ろの行が違う");
            assert_eq!(s.get("a", t), "今日は", "{separator:?}");
        }
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("a", "Abc\n", None, t);
        assert!(!s.sync_host("a", "Abc\r\n", t).replaced, "CRLF の後ろは空の行");
        assert!(!s.sync_host("a", "Abc\r", t).replaced, "CR の後ろは空の行");
        assert_eq!(s.get("a", t), "Abc\n");
    }

    #[test]
    fn 覚えている行とホストの行の関係を数える() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        s.record("a", "今日は受付", None, t);
        assert_eq!(s.sync_host("a", "前の字今日は受付", t).rel, HostRel::Same);
        assert_eq!(s.sync_host("a", "今日は受付", t).rel, HostRel::Same);
        assert_eq!(s.sync_host("a", "", t).rel, HostRel::EmptyHost);
        assert_eq!(s.sync_host("a", "今日は", t).rel, HostRel::HostPrefix, "ホストが遅れて、覚えている行の前の方だけ");
        assert_eq!(s.get("a", t), "今日は受付", "前の方だけなら残す (ホストが直前の確定をまだ反映していない)");
        assert_eq!(s.sync_host("a", "別の文章", t).rel, HostRel::Other);
        let mut fresh = ContextStore::default();
        assert_eq!(fresh.sync_host("a", "@akito", t).rel, HostRel::Other, "覚えていない");
        assert_eq!(fresh.sync_host("a", "@akito", t).rel, HostRel::Same);
        assert_eq!([HostRel::Same, HostRel::EmptyHost, HostRel::HostPrefix, HostRel::Other].map(HostRel::code), [0, 1, 2, 3]);
    }

    #[test]
    fn ホストの行は今の行の後ろ百文字だけを使う() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        let host = format!("{}\n{}", "前".repeat(500), "あ".repeat(80) + &"い".repeat(60));
        let got = s.sync_host("a", &host, t);
        assert_eq!(got, HostSync { chars: MAX_CHARS, replaced: true, rel: HostRel::Other });
        assert_eq!(s.get("a", t).chars().count(), MAX_CHARS);
        assert!(s.get("a", t).ends_with('い') && !s.get("a", t).contains('前'));
        assert!(!s.sync_host("a", &host, t).replaced, "同じものをもう一度読んでも残す");
    }

    #[test]
    fn ホストの文字は英語のアプリの票にならず_既存の票は残る() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        votes(&mut s, t, 12, 0);
        assert!(s.is_english_app("a", t));
        s.sync_host("a", "ことばを別の場所から読んだ", t);
        assert!(s.is_english_app("a", t), "票は動かない");
        s.sync_host("b", &"word ".repeat(30), t);
        assert!(!s.is_english_app("b", t), "ホストの英語は票にならない");
        for _ in 0..11 {
            s.record("b", "word ", None, t);
        }
        assert!(!s.is_english_app("b", t), "11 票のまま (ホストの文字は 1 票にもならない)");
    }

    #[test]
    fn 十二時間たった記録はホストの行で作り直し_票も捨てる() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        votes(&mut s, t, 12, 0);
        let later = t + STALE_AFTER;
        assert!(s.sync_host("a", "新しい文章", later).replaced);
        assert_eq!(s.get("a", later), "新しい文章");
        assert!(!s.is_english_app("a", later));
    }

    #[test]
    fn ホストから足したアプリも十個の枠に数える() {
        let (mut s, t) = (ContextStore::default(), Instant::now());
        for i in 0..10 {
            s.record(&format!("app{i}"), "x", None, t);
        }
        s.sync_host("new", "ホスト", t);
        assert_eq!(s.get("new", t), "ホスト");
        assert_eq!(s.get("app0", t), "", "いちばん古いアプリが追い出される");
        assert_eq!(s.get("app1", t), "x");
    }

    #[test]
    fn 仮名と漢字とカタカナで終わる文字列だけが語の続きになる() {
        for word in ["受付", "うけつけ", "ウケツケ", "コーヒー", "人々", "ｱｲｳ", "ｺｰﾋｰ", "行こう。受付", "abcあ"] {
            assert!(ends_with_word(word), "{word}");
        }
        for not_word in ["", "受付。", "受付、", "受付？", "受付！", "受付」", "受付』", "受付・", "受付)", "受付 ", "受付\n", "受付1", "受付a", "受付〜", "受付…", "ab"] {
            assert!(!ends_with_word(not_word), "{not_word:?}");
        }
    }

    #[test]
    fn 末尾が_ascii_のときだけ半角と見る() {
        assert!(ends_ascii("hello"));
        assert!(ends_ascii("hello "), "末尾の空白は見ない");
        assert!(ends_ascii("a1"));
        assert!(ends_ascii("done."));
        assert!(!ends_ascii(""));
        assert!(!ends_ascii("   "));
        assert!(!ends_ascii("今日は"));
        assert!(!ends_ascii("hello。"));
    }

    #[test]
    fn 新しい行の頭では前の行の末尾を見ない() {
        assert!(!ends_ascii("hello\n"));
        assert!(!ends_ascii("hello\n今日は"));
        assert!(ends_ascii("今日は\nhello"));
        assert!(ends_ascii("今日は\nhello \n\nworld"));
    }

    #[test]
    fn 行の頭かインデントだけのときだけ行頭と見る() {
        for c in ["", "x\n", "x\n  ", "\n\t"] {
            assert!(at_line_start(c), "{c:?}");
        }
        for c in ["これは", "hello", "x\n  y"] {
            assert!(!at_line_start(c), "{c:?}");
        }
    }

    fn votes(s: &mut ContextStore, t: Instant, english: usize, japanese: usize) {
        for _ in 0..english {
            s.record("a", "word ", None, t);
        }
        for _ in 0..japanese {
            s.record("a", "ことば", None, t);
        }
    }

    #[test]
    fn 票の分類は仮名漢字があれば日本語_なければ英字で英語_それ以外は票なし() {
        for (text, want) in [
            ("fix ", Some(true)),
            ("PR", Some(true)),
            ("v1.2", Some(true)),
            ("あ", Some(false)),
            ("漢字", Some(false)),
            ("カタカナ", Some(false)),
            ("ｶﾀｶﾅ", Some(false)),
            ("lineに", Some(false)),
            ("artifactを", Some(false)),
            ("123", None),
            ("@", None),
            (" ", None),
            ("\n", None),
            ("ＡＢＣ", None),
            ("😀", None),
        ] {
            assert_eq!(vote_of(text), want, "{text:?}");
        }
    }

    #[test]
    fn 窓の中の英語が七割五分以上で十二票以上のとき英語のアプリ() {
        let t = Instant::now();
        let mut s = ContextStore::default();
        votes(&mut s, t, 11, 0);
        assert!(!s.is_english_app("a", t), "11 票は信用しない");
        votes(&mut s, t, 1, 0);
        assert!(s.is_english_app("a", t));
        let mut s = ContextStore::default();
        votes(&mut s, t, 24, 8);
        assert!(s.is_english_app("a", t));
        let mut s = ContextStore::default();
        votes(&mut s, t, 23, 9);
        assert!(!s.is_english_app("a", t));
        let mut s = ContextStore::default();
        votes(&mut s, t, 32, 32);
        assert!(!s.is_english_app("a", t), "古い英語は窓から出る");
        assert!(!s.is_english_app("b", t), "知らないアプリ");
    }

    #[test]
    fn 票なしの入力は数えず_十二時間で票も消え_追い出しと全消去でも消える() {
        let t = Instant::now();
        let mut s = ContextStore::default();
        votes(&mut s, t, 12, 0);
        s.record("a", "123 \n", None, t);
        assert!(s.is_english_app("a", t));
        assert_eq!(s.entries[0].len, 12);
        s.pop("a");
        assert!(s.is_english_app("a", t), "pop は票に触れない");
        assert!(!s.is_english_app("a", t + STALE_AFTER), "12 時間たつと使わない");
        s.record("a", "word", None, t + STALE_AFTER);
        assert_eq!(s.entries[0].len, 1, "古い票は捨てて数え直す");
        votes(&mut s, t, 12, 0);
        for i in 0..10 {
            s.record(&format!("app{i}"), "x", None, t);
        }
        assert!(!s.is_english_app("a", t), "追い出されると票も消える");
        votes(&mut s, t, 12, 0);
        s.clear_all();
        assert!(!s.is_english_app("a", t));
    }
}
