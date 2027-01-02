#![forbid(unsafe_code)]

// composer.rs - 未確定文の状態機械: 入力単位(ローマ字+かな) + 同期変換候補 + フェーズ。
// 候補は {text, source} で持ち、リランキング後も Source::Engine の元の順位 (engine の添字) を持ち続ける。
// ローマ字そのまま(raw)など engine 以外の候補は順位を持たない。

use std::borrow::Cow;
use std::cell::RefCell;

use crate::context;
use crate::deps::Lexicon;
use crate::english_split;
use crate::kkc::tail::Tail;
use crate::kkc::live_backspace;
use crate::romaji_converter::{self, RomajiConverter};
use crate::symbols;
use crate::translit::{self, Form};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub text: String,
    pub source: Source,
}

/// `CandidateEngine::convert` が返した順位 (`words` を引く添字)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineRank(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Engine(EngineRank),
    /// 記号 1 つの異体候補。
    Symbol,
    Raw,
    Hiragana,
    Katakana,
    /// カタカナ語に対応する英単語。
    Loanword,
    Surname,
    Emoji,
    /// 読みと文脈からモデルが作った文。語の情報はない。
    Generated,
    /// かな混じり (Mixed) で表示中の読みそのもの。
    MixedReading,
}

impl Candidate {
    fn engine_rank(&self) -> Option<EngineRank> {
        match self.source {
            Source::Engine(rank) => Some(rank),
            _ => None,
        }
    }
}

/// 確定の結果。英語の記憶は「何を覚えるべきか」だけを持ち、実行は Session が行う。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Committed {
    pub text: String,
    /// 英語として確定した語。
    pub english: Vec<String>,
    /// 候補一覧から英字そのもの (done, the) を選んで確定した語。以後その語を英語で打つ合図 (`Composer::picked_english`)。
    /// `english` と分けるのは、commitComposition (フォーカス喪失など) では「選んだ」とは見なさず学習しないため。
    pub picked: Option<String>,
    /// 確定した文字列の最後の文節 (最後の語の右の連接 ID と、読み・表記)。確定が engine の候補で終わるときだけ Some (`CandidateEngine::committed_tail`)。
    pub tail: Option<Tail>,
}

pub trait CandidateEngine {
    fn convert(&mut self, revision: u64, hiragana: &str) -> Vec<String>;
    /// ライブ入力で同じ読みの続きを打ったときの変換。previous は直前の下線のうち読みが確定した部分。
    fn convert_extending(&mut self, revision: u64, hiragana: &str, _previous: &str) -> Vec<String> {
        self.convert(revision, hiragana)
    }
    /// `convert` と同じだが、読みの左に組成の別の部分 (英単語、固定した語) がある。直前に確定した語は読みの左隣ではないので、その連接 ID では始めない。
    /// 左の語を使わない engine は `convert` のままでよい。
    fn convert_after_head(&mut self, revision: u64, hiragana: &str) -> Vec<String> {
        self.convert(revision, hiragana)
    }
    /// `convert_after_head` と同じだが、読みの左が英単語で、読みがその直後から始まる (merge + した)。英単語を名詞と見なして変換できる engine は、これを上書きする。
    fn convert_after_english_head(&mut self, revision: u64, hiragana: &str) -> Vec<String> {
        self.convert_after_head(revision, hiragana)
    }
    fn cancel(&mut self);
    /// 変換の文脈 (アプリで直前に確定した文字列。空なら文脈なし) と、その最後の文節 (`tail`。無ければ文頭から変換する)、そのアプリが英語を打つアプリか。キーごとに、変換する前に渡される。
    fn set_context(&mut self, _context: &str, _tail: Option<Tail>, _english_app: bool) {}
    fn noun_suffix(&self, _reading: &str) -> Option<String> {
        None
    }

    /// 確定した文脈から、読みのままの表記にも次点にも十分な差をつけた第 1 候補か。
    fn confident_short(&self, _revision: u64) -> bool {
        false
    }

    fn completes_compound(&self, _revision: u64) -> bool {
        false
    }

    /// 次の変換が読みの前に付ける、確定した文節の読みの音数 (かな)。無ければ 0。確定せずに続けて打ったときは、文節の分だけ読みが長く、live 変換はそれだけ早く表示を変換する。
    fn carried_kana(&self) -> usize {
        0
    }
    /// 数字を読みの前に付けて変換した直近の変換 (`revision`) で、並べ替えと間引きのあとに返した第 1 候補が、数字 + 助数詞 1 語 (10 + にち = 日。後ろの句読点は数えない) か。名詞 (あさ = 朝) や数字が直前にないときは false。
    fn counter_follows_digits(&self, _revision: u64) -> bool {
        false
    }
    /// 直前に確定した文字列の今の行が数字で終わっているか。その続きに打つ小文字の英字は、単位 (10cm の cm) かもしれない。
    fn digits_precede(&self) -> bool {
        false
    }
    /// ひらがなの読みがそのまま辞書の見出しにあるか (made → まで)。英単語として切り分ける前の衝突確認に使う。
    fn has_reading(&self, _hiragana: &str) -> bool {
        false
    }
    /// `text` の方が `over` より、いまの文脈で文として自然か。審判の差が余裕を超えたときだけ true。審判が使えない engine は false。
    fn prefers_text(&mut self, _text: &str, _over: &str) -> bool {
        false
    }
    /// ひらがなの読みで始まる辞書の見出しがあるか (あぴー → アピール)。英単語の直後の `-` が長音として続くかの確認に使う。
    fn has_reading_prefix(&self, _hiragana: &str) -> bool {
        false
    }
    /// 英字 `raw` より読み `reading` (engine の第 1 候補) の方が、はっきり文として自然か。審判が使えない engine は false。
    fn rejects_english(&mut self, _raw: &str, _reading: &str) -> bool {
        false
    }
    /// 辞書を開けているか。開けていない間は見出しの判定ができないので、英単語の自動判定をしない。
    fn has_dictionary(&self) -> bool {
        true
    }
    /// Space で補う姓の表記と、最初のページに出せるかどうか。
    fn surnames_for(&self, _hiragana: &str) -> Vec<(String, bool)> { Vec::new() }
    /// 読み全体がちょうど `hiragana` の記号語 (かっこ -> `()` `（）`、かお -> 顔文字)。変換には入れず、Space の候補にだけ並べる。辞書の順。
    fn symbols_for(&self, _hiragana: &str) -> Vec<String> {
        Vec::new()
    }
    /// 直近の `convert` の候補 `index` の語列 ((表記, カタカナの読み))。読むだけで、学習用の状態は取り出さない。
    /// 語の情報を持たない engine や、世代の合わない呼び出しは None。
    fn words(&self, _revision: u64, _index: usize) -> Option<Vec<(String, String)>> {
        None
    }
    /// 候補一覧を開くとき (`begin_conversion`) に、直近の `convert` (`revision`) の第 1 候補の 1 文節を別の全文経路の文節に替えた候補を作る。(`words` / `committed_tail` の添字, 表記) を返す。
    /// 添字は `convert` が返した候補の数から続く。`shown` は一覧に入れる表記の全部 (同じ表記は返さない。第 1 候補を含まなければ何も返さない)。変換のたびには呼ばない。
    fn swapped_candidates(&mut self, _revision: u64, _shown: &[String]) -> Vec<(usize, String)> {
        Vec::new()
    }
    /// 候補一覧を開くときに、左文脈と読みから作った文のうち、読みが辞書で確かめられて `shown` にないものを 1 件返す。変換のたびには呼ばない。
    fn generated_candidate(&mut self, _revision: u64, _hiragana: &str, _shown: &[String]) -> Option<String> {
        None
    }
    /// カタカナの読みで、表記が漢字 1 字の見出しが辞書にあるか。live 変換の Backspace が読みを切り分けるのに使う。
    fn has_kanji_reading(&self, _katakana: &str, _kanji: char) -> bool {
        false
    }
    /// 直近の `convert` の候補 `index` の表記を全部つないだものが `committed` の末尾にそのまま現れるとき、その最後の文節 (最後の語の右の連接 ID と、読み・表記)。
    /// 語の情報を持たない engine、世代の合わない呼び出し、末尾が違う (英字や未確定のローマ字が続く) 確定は None。
    fn committed_tail(&self, _revision: u64, _index: usize, _committed: &str) -> Option<Tail> {
        None
    }
}

/// 未確定文の局面。Empty は未確定文が無い状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Empty,
    /// かなを入力中(未変換)。
    Composing,
    /// 変換を取り消して、かなをそのまま表示している。
    Reverted,
    /// 候補を選択中。window は候補ウィンドウを出している間 true。
    Converting { selected: usize, window: bool },
    /// 英単語をそのまま入力中(かな変換しない)。
    Literal,
    /// かな入力の途中で大文字を打ち、英単語を続けている局面。スペースでは raw と並べて変換できる。
    Mixed,
    /// ローマ字の末尾が変換しきれず、組成全体を英単語として扱う局面。確定は raw、変換は raw が第 1 候補。
    Dangling,
    /// 字種変換(カタカナ・全角英数など)の結果を表示している。確定は表示中の文字列で、学習しない。
    Transliterated(Form),
}

/// かなの区切りのあとに英字の区切りだけが続く組成の、かな部分の読みと英字。
struct KanaThenLiteral {
    kana: String,
    literal: String,
}

/// 組成の末尾の、大文字だけの略語 (2 文字以上) か大文字で始まる英字の語とそのあとの小文字の打鍵 (`Composer::acronym_run`)。
struct AcronymRun {
    /// 略語の最初の区切りの位置。手前はかな (空でもよい)。
    start: usize,
    head: String,
    /// 略語のあとの最初の区切りの位置。
    tail_start: usize,
    /// 略語のあとの小文字の打鍵。
    tail_raw: String,
    /// 略語のあとの区切りがすでにかなになっている (`fold_acronym` で組み替え済み) か。
    folded: bool,
    /// 頭の直前が数字 (組成の中の数字か、確定済みの数字) か。単位 (16GB の GB、4K の K) は数字のあとだけ頭になる。
    after_number: bool,
    /// 頭の直前が、かなにしきれず残った英字・数字で終わるかな (組成の中の数字 16) か。単位の読みのときだけ頭を止めない。
    after_leftover: bool,
}

impl AcronymRun {
    /// 頭が、略語の規則 (助詞か名詞が続けば分ける) で分ける頭か。大文字で始まる英字だけの語 (Rust) は、語として知られた頭だけを見る別の規則。
    fn splits_as_acronym(&self) -> bool {
        english_split::is_acronym(&self.head) || english_split::is_versioned_word(&self.head) || (self.after_number && english_split::is_unit_head(&self.head))
    }
}

/// 入力中の打鍵の解釈。Empty は未確定文が無い状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Typing {
    Empty,
    Kana,
    /// 英語を打っていると判定した間。打鍵ごとに判定し直し、engine の変換は止める。
    English,
    Literal,
    Mixed,
}

/// flush 後の組成の扱い。
enum Settle {
    /// 英単語とかなの混在 (Mixed) に組み替える。
    Mixed(english_split::Split),
    Dangling,
    Unchanged,
}

/// 組成全体が英単語のときの判定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// 読みを使う。
    Kana,
    /// かなの読みが辞書の見出しでない語。審判が読みを選ばない限り英語。
    Word,
    /// かなの読みが辞書の見出しでもある語を、審判が英語と決めた。学習しない (Judged の語を覚えると、審判の推測が規則 1 の英語として固定されてしまうため)。
    Judged,
}

/// 読みが変わらない間 (= 同じ generation の間) 生き続ける、飾りなしの候補列。
#[derive(Debug)]
struct ReadingCands {
    generation: u64,
    list: Vec<Candidate>,
}

/// 候補を選んでいる間の状態。list は空でない。
#[derive(Debug)]
struct Selection {
    list: Vec<Candidate>,
    cursor: usize,
    /// 候補ウィンドウを出している間 true。
    window: bool,
    /// カーソルが 1 ページ目 (数字キーで選べる先頭 9 件) の外へ出たら true。パネルがスクロールして行の見え方が分からなくなるので、
    /// 数字キーで選ばない。先頭 (#1) に戻ればパネルも最上段なので false に戻る。
    scrolled: bool,
}

/// 数字に挟まれると、打ったままの半角に戻す記号 (`symbol_after_digit`)。
const DIGIT_SYMBOLS: [&str; 5] = [".", ",", ":", "/", "-"];

/// 数字キーで選べる先頭の件数。
const DIGIT_PICKS: usize = 9;

impl Selection {
    /// カーソルを index へ動かし、候補ウィンドウを出す状態にする。scrolled の更新はここだけ。
    fn move_to(&mut self, index: usize) {
        self.cursor = index;
        self.window = true;
        self.scrolled = index != 0 && (self.scrolled || index >= DIGIT_PICKS);
    }
}

/// 組成の段階。局面ごとにしか意味のないデータは variant の中に置く。打鍵の解釈 (Typing) は段階をまたいで Composer が持つ。
#[derive(Debug)]
enum Stage {
    Editing,
    /// 変換を取り消して読みを表示している。Typing::Kana のときだけ。
    /// kept は、取り消す直前に見えていた (飾り付きの) 候補列。再変換はこの列から続ける。
    Reverted { kept: Option<Vec<Candidate>> },
    Selecting(Selection),
    /// 字種変換の結果を表示している。
    Transliterated {
        form: Form,
        text: String,
        kept: Option<Vec<Candidate>>,
    },
}

/// live 変換の Backspace で残した、見えているとおりに固定する読みの先頭部分。
/// 読み (ひらがな) の先頭から順に並ぶ (表記, カタカナの読み)。固定した読みの長さは語の読みの合計。
#[derive(Debug, Clone)]
struct Pin {
    words: Vec<(String, String)>,
}

impl Pin {
    fn reading_len(&self) -> usize {
        self.words.iter().map(|(_, ruby)| ruby.chars().count()).sum()
    }

    fn surface(&self) -> String {
        self.words.iter().map(|(surface, _)| surface.as_str()).collect()
    }

    fn ruby(&self) -> String {
        self.words.iter().map(|(_, ruby)| ruby.as_str()).collect()
    }
}

/// 組成の 1 区切り。
#[derive(Debug, Clone)]
enum Segment {
    /// 1 回の入力で生まれた (打鍵, かな) の組。部分削除後は keys をかなで置き換える。
    Kana { keys: String, kana: String },
    /// 大文字から始めた英単語など、かな変換せずそのまま入れた部分。
    Literal(String),
}

impl Segment {
    fn has_ascii_kana(&self) -> bool {
        matches!(self, Segment::Kana { kana, .. } if kana.chars().any(|c| c.is_ascii_alphabetic()))
    }

    fn keys(&self) -> &str {
        match self {
            Segment::Kana { keys, .. } => keys,
            Segment::Literal(text) => text,
        }
    }

    fn reading(&self) -> &str {
        match self {
            Segment::Kana { kana, .. } => kana,
            Segment::Literal(text) => text,
        }
    }

    /// 数字だけを、かなの区切りとして打ったもの。
    fn is_digits(&self) -> bool {
        matches!(self, Segment::Kana { keys, .. } if !keys.is_empty() && keys.bytes().all(|b| b.is_ascii_digit()))
    }

    fn is_literal(&self) -> bool {
        matches!(self, Segment::Literal(_))
    }

    /// 子音 1 打鍵だけから生まれたかな (kk の っ、nk の ん)。母音を打っていないので、かなにする意図があったとは言えない。
    fn is_bare_consonant(&self) -> bool {
        match self {
            Segment::Kana { keys, .. } => matches!(keys.as_bytes(), [b] if b.is_ascii_lowercase() && !b"aiueo".contains(b)),
            Segment::Literal(_) => false,
        }
    }

    /// 英語分割の英単語 (Literal) とかな部分 (Kana) を、区切りの並びにする。
    /// 子音が残っていれば (artifactwok の k) 打鍵のままのかなとして末尾に持つ。
    fn from_split(split: english_split::Split) -> impl Iterator<Item = Segment> {
        let english_split::Split { head, tail, pending } = split;
        (!head.is_empty()).then_some(Segment::Literal(head)).into_iter()
            .chain(tail.into_iter().map(|(keys, kana)| Segment::Kana { keys, kana }))
            .chain((!pending.is_empty()).then(|| Segment::Kana { keys: pending.clone(), kana: pending }))
    }
}

/// 変換する読み (tail) の左に何があるか。
#[derive(Clone, Copy)]
enum Left<'a> {
    /// 組成の先頭。直前に確定した語の続き (`CandidateEngine::convert`)。
    Start(&'a str),
    /// 組成の別の部分 (固定した語、英単語以外の頭)。文頭から (`convert_after_head`)。
    Head,
    /// 英単語。読みはその直後から始まる (`convert_after_english_head`)。
    EnglishHead,
}

/// ひらがな (長音を含む)。
fn is_kana_char(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{3096}' | 'ー')
}

const PUNCT_KANA: [&str; 6] = ["。", "、", "！", "？", "「", "」"];
/// 1 回の変換で入れる、辞書の記号語 (`CandidateEngine::symbols_for`) の上限。候補が際限なく長くならないための数で、
/// 実際にこれを超える読みはかおもじ・やじるし・えがお・きごうだけ (辞書の value が高い順に残す)。
pub(crate) const SYMBOL_WORD_MAX: usize = 30;
/// live 変換は、読みがこの文字数 (かな) を超えてから表示を変換する。これ以下はひらがなのまま (Space の変換は別)。
const LIVE_MIN_KANA: usize = 2;
/// 持ち回す文節があるとき、live が変換する打った読みの最小のかな数 (`carried_converts`)。
const CARRIED_MIN_KANA: usize = 2;
/// 数字を含む語 (Vue3) の、数字の前の英字を英単語と見なす最小の長さ。
const VERSIONED_WORD_MIN_LEN: usize = 3;
/// 確定済みの数字のすぐ後ろで、数え方として変換する最小の音節数 (超えたら)。1 音節は助詞や並べる印と区別できない。
const LIVE_MIN_SYLLABLES_AFTER_DIGITS: usize = 1;
/// 未確定のローマ字がこれだけのとき、読みには `PENDING_N_KANA` を足して見せる (`Composer::pending_kana`)。
const PENDING_N: &str = "n";

/// ひらがな・カタカナ (長音と記号は含まない)。
fn is_kana_letter(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{3096}' | '\u{30A1}'..='\u{30FA}')
}

/// 打鍵列の先頭の `/` (英語の語の前に打つ) を除いたもの。
fn strip_slash(raw: &str) -> &str {
    raw.strip_prefix('/').unwrap_or(raw)
}
const PENDING_N_KANA: &str = "ん";

/// 大文字で始まる語の分割は、語として知られた頭だけを見る (`Composer::split_acronym_run`)。
const KNOWN_HEAD: english_split::SplitMode = english_split::SplitMode { finished: false, known_head_only: true };

/// 候補列の各候補の末尾 `old` を `new` に置き換えた候補列。末尾が `old` でない候補があれば None (使い回せない)。
fn swap_suffix(list: &[Candidate], old: &str, new: &str) -> Option<Vec<Candidate>> {
    list.iter().map(|c| Some(Candidate { text: format!("{}{new}", c.text.strip_suffix(old)?), source: c.source })).collect()
}

/// 略語の手前の変換 (prefixes) と、略語 + 続きの変換 (tails) をつなぐ。手前を変換しなければ before_rest をそのまま付ける。
/// 続きの候補を先に (手前は第 1 候補)、そのあとに手前の別候補 (続きは第 1 候補) を並べる。engine の添字は続きのもの。
fn join_acronym_candidates(prefixes: &[Candidate], tails: &[Candidate], before_rest: &str, pending: &str) -> Vec<Candidate> {
    let join = |before: &str, tail: &Candidate| Candidate { text: format!("{before}{}{pending}", tail.text), source: tail.source };
    let mut list: Vec<Candidate> = Vec::new();
    let mut push = |candidate: Candidate| {
        if !list.iter().any(|c| c.text == candidate.text) {
            list.push(candidate);
        }
    };
    match (prefixes.first(), tails.first()) {
        (Some(first), Some(first_tail)) => {
            tails.iter().for_each(|t| push(join(&first.text, t)));
            prefixes.iter().skip(1).for_each(|p| push(join(&p.text, first_tail)));
        }
        (None, _) => tails.iter().for_each(|t| push(join(before_rest, t))),
        (Some(_), None) => {}
    }
    list
}

pub struct Composer<E: CandidateEngine, L: Lexicon> {
    engine: E,
    segments: Vec<Segment>,
    /// 未確定のローマ字 (まだかなにならない打鍵) の唯一の持ち主。
    romaji: RomajiConverter,
    hiragana: String,
    typing: Typing,
    /// Typing::English が、打鍵中の表示で英字として見えていたか。flush が初めて英語と見なした組成は false。
    english_shown: bool,
    english_context: bool,
    /// 英語分割で英単語にまとめる前の区切りと未確定の打鍵。取り消しで分割前の打鍵中に戻すために持つ。
    split_origin: Option<(Vec<Segment>, String)>,
    /// `fold_acronym` が作った、略語の手前 (固定のあとの残り) の見え方の候補。手前の読みと固定の長さが同じ間は変換し直さずに使い回し、固定中に組み替えを戻すときの候補列も作り直す。
    acronym_prefix: Option<(String, Vec<Candidate>)>,
    /// 略語の規則 (`fold_acronym`) が、`-` を長音として読んで組み替えた略語の (区切りの位置, 略語)。
    /// 打鍵に `-` を含む組み替えのうち、略語の規則が作ったものだけを持つ (助詞の組み替えのあとに `-` をかな入力した組成は持たない)。
    /// 設定は `fold_acronym` の成功時だけ (その略語以降の記録は作り直す)、消すのは `clear` (確定・取り消し)。
    hyphen_folds: Vec<(usize, String)>,
    /// `english_split` の最後の (打鍵列, 結果)。打ちかけ・打ち終えの順。1 打鍵の中で下線・確定・live 変換が同じ分割を何度も引くので、打鍵列が変わるまで使い回す。
    /// 英語の記憶は確定のあとにしか変わらず、確定で消す (`clear`)。
    split_memo: RefCell<[Option<(String, Option<english_split::Split>)>; 2]>,
    /// live 変換で英語分割を表示している間の、(英単語, かな部分, 英単語 + 変換したかなの候補列)。
    /// 見えている分割と、Enter で確定される分割 (未確定のローマ字を確定かなとした分割) が違えば両方持つ。
    /// 打鍵が英単語とかな部分を変えなければ変換し直さない。`reading` とは別に持つ。
    /// 分割を表示している間は読み全体を変換しない (engine の直前の変換と `candidates()` を食い違わせない)。
    live_split: Vec<(String, String, Vec<Candidate>)>,
    reading: ReadingCands,
    stage: Stage,
    live: bool,
    /// 固定中の先頭部分。あるあいだ `reading` の候補は残りの読み (固定した分のあと) の変換結果。
    pin: Option<Pin>,
    /// 組成全体 (raw) が英単語のときの判定。raw が違えば読まない。
    word_verdict: Option<(String, Verdict)>,
    lexicon: L,
}

impl<E: CandidateEngine, L: Lexicon> Composer<E, L> {
    pub fn new(engine: E, lexicon: L) -> Self {
        Self {
            engine,
            segments: Vec::new(),
            romaji: RomajiConverter::new(),
            hiragana: String::new(),
            typing: Typing::Empty,
            english_shown: false,
            english_context: false,
            split_origin: None,
            acronym_prefix: None,
            hyphen_folds: Vec::new(),
            split_memo: RefCell::new([None, None]),
            live_split: Vec::new(),
            reading: ReadingCands { generation: 0, list: Vec::new() },
            stage: Stage::Editing,
            live: false,
            pin: None,
            word_verdict: None,
            lexicon,
        }
    }

    pub fn set_language_context(&mut self, context: &str, english_app: bool) {
        self.english_context = context::english_lead(context, english_app).is_some_and(|lead| {
            let Some(word) = context::current_line(lead).split_whitespace().next_back() else { return true };
            (context.ends_with([' ', '.']) && word.is_ascii() && word.bytes().any(|b| b.is_ascii_alphabetic()))
                || word.strip_suffix('-').is_some_and(|w| self.lexicon.is_dev_word(w))
        });
    }

    pub fn set_live(&mut self, live: bool) {
        if self.live != live {
            self.live = live;
            self.unpin();
            self.sync_live_split();
            self.resync_live_mixed();
        }
    }

    pub fn is_live(&self) -> bool {
        self.live
    }

    pub fn phase(&self) -> Phase {
        match &self.stage {
            Stage::Editing => match self.typing {
                Typing::Empty => Phase::Empty,
                Typing::Kana => Phase::Composing,
                Typing::English => Phase::Dangling,
                Typing::Literal => Phase::Literal,
                Typing::Mixed => Phase::Mixed,
            },
            Stage::Reverted { .. } => Phase::Reverted,
            Stage::Selecting(s) => Phase::Converting { selected: s.cursor, window: s.window },
            Stage::Transliterated { form, .. } => Phase::Transliterated(*form),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.hiragana.is_empty()
    }

    /// いま見えている候補列。選択中と、選択中だった列を持ち越している取り消し・字種変換の間は飾り付き。
    pub fn candidates(&self) -> &[Candidate] {
        match &self.stage {
            Stage::Selecting(s) => &s.list,
            Stage::Reverted { kept: Some(list) } | Stage::Transliterated { kept: Some(list), .. } => list,
            // 固定中の reading.list は残りの読みだけの候補で、見えている文字列 (固定 + 残り) と食い違う。
            _ if self.pin.is_some() => &[],
            // 英語分割を表示している間は、読み全体の候補を見せない (見えている文字列と食い違う)。
            _ if !self.live_split.is_empty() => &[],
            _ => &self.reading.list,
        }
    }

    /// 打鍵したままの ASCII 文字列(かなに変換済みの分と未変換の分)。
    pub fn raw(&self) -> String {
        self.segments
            .iter()
            .map(Segment::keys)
            .chain(std::iter::once(self.romaji.buffer()))
            .collect()
    }

    pub fn display(&self) -> Cow<'_, str> {
        match &self.stage {
            Stage::Selecting(s) => Cow::Borrowed(&s.list[s.cursor].text),
            Stage::Editing
                if (self.typing == Typing::Kana && self.live_converts_from_start(&self.hiragana)) || (self.typing == Typing::Mixed && self.live) =>
            {
                let converted = self.converted_first();
                match &self.pin {
                    None => Cow::Borrowed(converted.map_or(self.hiragana.as_str(), |c| c.text.as_str())),
                    Some(pin) => Cow::Owned(pin.surface() + converted.map_or(self.rest(), |c| c.text.as_str())),
                }
            }
            Stage::Transliterated { text, .. } => Cow::Borrowed(text),
            _ => Cow::Borrowed(&self.hiragana),
        }
    }

    /// 下線付きで見せる文字列。表示の決定はここだけ。
    pub fn preedit(&self) -> String {
        // 英語を打っていて打鍵列全体が英単語なら、確定 (`settle`) と同じに語の途中で切れる分割 (gitig + のれ) より語そのものを見せる。
        if self.shows_whole_word() {
            return self.raw();
        }
        if let Some(split) = self.shown_split() {
            return self.split_view(&split);
        }
        if (self.typing == Typing::English && self.is_kana_editing()) || self.is_typing_english() {
            return self.raw();
        }
        self.kana_view()
    }

    /// 英語として扱わないときの、見せる文字列と Enter で確定する文字列 (どちらもここから出す)。
    /// 読み (display) に、未確定のローマ字を足したもの。n だけなら読みが ん として含んでいる (`pending_kana`)。
    /// ただし、かなが 1 つも無く子音だけ (k, nk, kk) なら、かなにする意図が無いので打鍵のまま見せる。
    fn kana_view(&self) -> String {
        if self.has_romaji() && self.segments.iter().all(Segment::is_bare_consonant) {
            return self.raw();
        }
        let pending = if self.pending_kana().is_empty() { self.romaji.buffer() } else { "" };
        format!("{}{pending}", self.display())
    }

    /// Enter で確定される文字列 (状態は変えない)。表示 (`preedit`) と同じ判定で、未確定ローマ字は表示のまま足す。
    /// かな入力中は、確定の前に行う flush が局面を英語に変える分 (merge, artifactni) も見込む。
    pub fn commit_preview(&self) -> String {
        match self.settle(self.is_typing_english(), true) {
            Settle::Mixed(split) => self.split_view(&split),
            Settle::Dangling => self.raw(),
            Settle::Unchanged if self.phase() == Phase::Dangling => self.raw(),
            Settle::Unchanged => self.kana_view(),
        }
    }

    /// 組成全体を form の字種で表示する。直前も同じ種類の字種変換なら、英数形は大文字小文字を巡らせる。
    pub fn transliterate(&mut self, requested: Form) -> bool {
        if self.hiragana.is_empty() {
            return false;
        }
        self.unpin();
        let current = match &self.stage {
            Stage::Transliterated { form, .. } => Some(*form),
            _ => None,
        };
        let requested = translit::as_typed_first(requested, &self.raw());
        let form = translit::next_form(current, requested);
        let rendered = translit::render(form, &self.hiragana, &self.raw());
        if let Stage::Transliterated { form: f, text, .. } = &mut self.stage {
            *f = form;
            *text = rendered;
            return true;
        }
        let kept = match std::mem::replace(&mut self.stage, Stage::Editing) {
            Stage::Editing => None,
            Stage::Reverted { kept } => kept,
            Stage::Selecting(s) => {
                // 設計書は「Transliterated → Space は typing のまま」だが、候補選択中からの字種変換だけは Dangling を Kana に落とす。
                // 候補選択中は読みの変換結果を見ていて、取り消し (revert) と同じく読みに戻るため。Editing からの字種変換は Dangling のまま。
                self.leave_english();
                Some(s.list)
            }
            Stage::Transliterated { .. } => unreachable!("handled above"),
        };
        self.stage = Stage::Transliterated { form, text: rendered, kept };
        true
    }

    /// 読みに足して見せる、未確定のローマ字のかな。n だけなら ん (次の打鍵で `mina` の な や `ny` に差し替わる)、それ以外は空。
    /// かなを入力中 (Typing::Kana の Editing) で、Enter の flush が組成を英語として扱い直さない (raw で確定しない) ときだけ。
    /// 扱い直す組成 (ASCII のまま残ったかながある) は、n も打鍵のまま見せる。英語分割は読みに ん を足す側で、`shown_split` が打ち終えた形の分割に切り替える。この条件を決めるのはここだけ。
    /// 判定は `settle(.., enter = true)`、つまり Enter の確定と同じ判定 (Space や記号のキーの flush ではなく)。下線と Enter の確定が同じ文字列になるように、Enter が flush して英語 (raw) に直さない組成だけ ん を足す。
    /// `kyouha5kmn` は Enter の判定ではかなのままなので、下線も確定も 今日は5kmん。
    fn pending_kana(&self) -> &'static str {
        let folded = matches!(self.stage, Stage::Editing)
            && self.typing == Typing::Kana
            && !self.segments.is_empty()
            && self.romaji.buffer() == PENDING_N
            && !self.segments.iter().all(Segment::is_bare_consonant)
            && matches!(self.settle(self.is_typing_english(), true), Settle::Unchanged);
        if folded { PENDING_N_KANA } else { "" }
    }

    /// 見えている読み: 確定した区切りのかなに、未確定の n を ん として足したもの。
    fn shown_reading(&self) -> String {
        self.segments.iter().map(Segment::reading).chain(std::iter::once(self.pending_kana())).collect()
    }

    fn sync_hiragana(&mut self) {
        self.hiragana = self.shown_reading();
    }

    /// 未確定の n を ん として見せるかの変化を、読みと候補に反映する。読みが変わったときだけ、新しい世代で変換し直す。
    /// 英語を打っている間は変換しないので、読みの ん を外すだけ。
    fn sync_pending_kana(&mut self) {
        if self.shown_reading() == self.hiragana {
            return;
        }
        if matches!(self.stage, Stage::Editing) && self.typing == Typing::Kana {
            self.refresh();
        } else {
            self.sync_hiragana();
        }
    }

    /// 未確定のローマ字が変わった打鍵のあとの後始末。英語かの判定を直してから、n を ん として見せるかを読みに反映する。
    fn settle_pending(&mut self) {
        self.track_english();
        self.sync_pending_kana();
    }

    fn reset_candidates(&mut self) {
        self.reading.generation += 1;
        self.reading.list.clear();
        self.live_split.clear();
        if let Stage::Reverted { kept } | Stage::Transliterated { kept, .. } = &mut self.stage {
            *kept = None;
        }
    }

    fn refresh(&mut self) {
        // 更新で捨てる読みと表示を、この打鍵の並べ替えまで使う。未確定の子音は含めない。
        let live = self.live && self.typing == Typing::Kana && matches!(self.stage, Stage::Editing)
            && self.pin.is_none() && self.live_split.is_empty() && !self.hiragana.is_empty();
        let converted = (live && self.converted_first().is_some() && self.live_converts_from_start(&self.hiragana))
            .then(|| std::mem::take(&mut self.reading.list[0].text));
        self.reset_candidates();
        self.stage = Stage::Editing;
        // 読みの ん (`pending_kana`) は Kana の入力中だけ足すので、読みを作る前に局面を Kana にしておく。
        self.typing = Typing::Kana;
        let next = self.shown_reading();
        let old = std::mem::replace(&mut self.hiragana, next);
        if self.hiragana.is_empty() {
            self.pin = None;
            self.typing = Typing::Empty;
            return;
        }
        self.word_verdict = None;
        if self.is_typing_english() {
            self.enter_english();
            return;
        }
        if let Some(forms) = self.symbol_variants() {
            self.pin = None;
            self.reading.list = forms
                .iter()
                .map(|form| Candidate {
                    text: (*form).to_string(),
                    source: Source::Symbol,
                })
                .collect();
            return;
        }
        if !self.live_converts(&self.hiragana) || !self.pin_matches_reading() {
            self.pin = None;
        }
        // 打鍵列全体が英単語なら、live の分割を見せる前に英語かを判定する (分割が判定を飛ばすと、Enter の flush のあと
        // 下線 (語そのもの) と確定 (分割) が食い違う: maintain → mainたいん)。英語でなければ、これまでどおり分割を見せる。
        let judged_first = self.live && self.is_whole_word_typed();
        if !judged_first {
            self.sync_live_split();
        }
        if self.live_split.is_empty() {
            let previous = if live && self.hiragana.starts_with(&old) {
                converted.as_deref().unwrap_or(&old)
            } else {
                ""
            };
            self.reading.list = self.convert_reading_extending(previous);
            self.enter_english_if_word();
            if judged_first && self.typing != Typing::English {
                self.sync_live_split();
                if !self.live_split.is_empty() {
                    // 分割を見せている間は、読み全体の候補を持たない (`candidates`)。
                    self.reading.list.clear();
                }
            }
        }
    }

    /// 組成全体が英単語なら判定し、英語になったら英語を打っている局面に入る (読みの候補は捨てる)。
    fn enter_english_if_word(&mut self) {
        self.judge_word();
        if self.is_typing_english() {
            self.reset_candidates();
            self.enter_english();
        }
    }

    /// 英語を打っている局面に入る。読みの候補は呼び出し側で捨て済み。
    fn enter_english(&mut self) {
        self.pin = None;
        self.typing = Typing::English;
        self.sync_hiragana();
        self.english_shown = true;
        self.sync_live_split();
    }

    /// 固定した先頭部分が、いまの読みの先頭と合っているか。固定が無ければ true。
    fn pin_matches_reading(&self) -> bool {
        self.pin.as_ref().is_none_or(|pin| {
            let head: String = self.hiragana.chars().take(pin.reading_len()).collect();
            head.chars().count() == pin.reading_len() && translit::to_katakana(&head) == pin.ruby()
        })
    }

    /// 固定した先頭部分のあとの読み。固定が無ければ読み全体。
    fn rest(&self) -> &str {
        let skip = self.pin.as_ref().map_or(0, Pin::reading_len);
        let at = self.hiragana.char_indices().nth(skip).map_or(self.hiragana.len(), |(i, _)| i);
        &self.hiragana[at..]
    }

    /// 読みの候補列 (`reading.list`) の第 1 候補が engine の変換結果ならそれ。記号の異体などは None。
    fn converted_first(&self) -> Option<&Candidate> {
        self.reading.list.first().filter(|c| c.engine_rank().is_some())
    }

    /// 固定を外して読み全体を変換し直す。読みはそのまま。
    fn unpin(&mut self) {
        if self.pin.take().is_none() {
            return;
        }
        self.reset_candidates();
        if matches!(self.stage, Stage::Editing) && self.typing == Typing::Kana {
            self.reading.list = self.convert_reading();
            self.enter_english_if_word();
        } else {
            self.resync_live_mixed();
        }
    }

    fn convert_reading(&mut self) -> Vec<Candidate> {
        self.convert_reading_extending("")
    }

    fn convert_reading_extending(&mut self, previous: &str) -> Vec<Candidate> {
        let rest = self.rest().to_string();
        let head = match self.segments.first() {
            Some(Segment::Literal(head)) => head.clone(),
            _ => String::new(),
        };
        let tail = rest.strip_prefix(head.as_str()).unwrap_or(&rest).to_string();
        self.convert_parts(&head, &tail, previous)
    }

    /// 読みの `->` を `>` としてエンジンに渡して変換し、返った候補の同じ位置の `>` を `->` に戻す。
    /// エンジンに `-` を見せないので、学習や順位が矢印のために崩れない。
    /// `left` は読みの左の様子 (`Left`)。
    fn convert_with_arrows(&mut self, reading: &str, left: Left<'_>) -> Vec<String> {
        let generation = self.reading.generation;
        let convert = |engine: &mut E, reading: &str| match left {
            Left::Start("") => engine.convert(generation, reading),
            Left::Start(previous) => engine.convert_extending(generation, reading, previous),
            Left::Head => engine.convert_after_head(generation, reading),
            Left::EnglishHead => engine.convert_after_english_head(generation, reading),
        };
        if !reading.contains("->") {
            return convert(&mut self.engine, reading);
        }
        let plain = reading.replace("->", ">");
        // 読みの中で、何番目の `>` が矢印だったか。
        let mut arrow_slots = Vec::new();
        let mut rest = reading;
        while let Some(at) = rest.find('>') {
            arrow_slots.push(at > 0 && rest.as_bytes()[at - 1] == b'-');
            rest = &rest[at + 1..];
        }
        let mut texts = convert(&mut self.engine, &plain);
        for text in &mut texts {
            if text.matches('>').count() != arrow_slots.len() {
                continue;
            }
            let mut index = 0;
            *text = text
                .chars()
                .map(|ch| {
                    if ch != '>' {
                        return ch.to_string();
                    }
                    index += 1;
                    if arrow_slots[index - 1] { "->".to_string() } else { ">".to_string() }
                })
                .collect();
        }
        texts
    }

    /// 組成全体が記号 1 つだけのときの異体候補。かなと混ざれば None(辞書変換に任せる)。
    fn symbol_variants(&self) -> Option<&'static [&'static str]> {
        match self.segments.as_slice() {
            [_] => symbols::variants(&self.hiragana),
            _ => None,
        }
    }

    /// 組成全体が記号 1 つだけか。学習の対象にしない。
    pub fn is_symbol(&self) -> bool {
        self.symbol_variants().is_some()
    }

    /// 未確定のローマ字を確定かなとして取り込む。変換しきれない子音が残れば (`enter` の `r`) 局面を Dangling にする。
    pub fn flush_romaji(&mut self) {
        self.flush_romaji_as(false);
    }

    /// enter は、Enter で確定するための flush か (`settle`)。
    fn flush_romaji_as(&mut self, enter: bool) {
        let english = self.is_typing_english();
        let keys = self.romaji.buffer().to_string();
        let flush = self.romaji.flush();
        self.absorb_flush(english, keys, flush, enter);
    }

    /// 確定のための flush。表示がかな + 未確定のローマ字のままなら (kyout)、flush しない:
    /// 子音を ASCII のかなとして取り込むと、英語の合図 (`stray_consonant_is_english`) に当たる組成は、表示と違う raw で確定してしまう。
    /// その場合は `commit_preview` が未確定のローマ字を表示のまま足す。英語として扱い直す組成だけ flush する。
    /// かなが 1 つも無い (子音だけの k, n) ときは、打鍵のまま ASCII のかなとして取り込み (n を ん にしない)、raw で確定する。
    pub fn flush_romaji_for_commit(&mut self) {
        if self.has_romaji() && self.segments.is_empty() {
            let english = self.is_typing_english();
            let keys = self.romaji.buffer().to_string();
            self.romaji.clear();
            self.absorb_flush(english, keys.clone(), Some(keys), true);
            return;
        }
        let shown_as_kana = self.has_romaji()
            && matches!(self.stage, Stage::Editing)
            && self.typing == Typing::Kana
            && matches!(self.settle(self.is_typing_english(), true), Settle::Unchanged);
        if !shown_as_kana {
            self.flush_romaji_as(true);
        }
    }

    /// english は、未確定のローマ字を残した状態で英語と見なせていたか。
    fn absorb_flush(&mut self, english: bool, keys: String, flush: Option<String>, enter: bool) {
        if let Some(kana) = flush {
            self.push_kana(keys, &kana);
        }
        match self.settle(english, enter) {
            Settle::Mixed(split) => self.fix_english_split(split),
            Settle::Dangling => {
                self.pin = None;
                self.typing = Typing::English;
            }
            Settle::Unchanged => {}
        }
        if self.typing == Typing::English {
            self.english_shown = english;
        }
    }

    /// ローマ字を確定し終えた組成が、英語として扱い直されるか。
    /// enter は、Enter で確定するときの判定か (`commit_preview` と Enter の flush)。それ以外の flush (Space、数字、記号のキー) の判定は enter が false。
    fn settle(&self, english: bool, enter: bool) -> Settle {
        // 打鍵列全体が英単語なら、語の途中で切れる分割 (refactor の refac + と + r) より語そのものを優先する。
        if english && self.is_whole_word_typed() {
            return Settle::Dangling;
        }
        if let Some(split) = self.shown_split() {
            return Settle::Mixed(split);
        }
        // かなにしきれない打鍵 (ASCII のかな) が残っていれば、子音の手前のかなが短い・知られた語の形など英語の合図があるときだけ英語 (`stray_consonant_is_english`)。
        // ただし Enter の確定 (enter) は、下線 (`is_typing_english`) が英語にする組成 (英語になりうる文字だけの打鍵列) のときだけ英語にする (kyouha5km や ?.vucm は下線と同じかなで確定)。
        // Enter 以外の flush (Space・数字・記号のキー) は、合図があれば今までどおり英語 (min(x の次の `)`、a11y)。
        // ただし英語になりうる文字だけでない打鍵列 (数字・記号を含む) では、末尾に残った子音だけが合図。そのあとにかなが続く (kyouha5km + hasitta の km) なら、下線のとおり日本語のまま句読点を打つ。
        let typed = self.typed_text();
        let ascii_kana_english = self.stray_consonant_is_english(&typed)
            && (self.is_english_charset(&typed) || (!enter && self.ends_with_ascii_kana()));
        if self.is_kana_editing() && (english || ascii_kana_english) {
            return Settle::Dangling;
        }
        Settle::Unchanged
    }

    /// 組成が、変換できずに ASCII のまま残ったかなで終わっているか (そのあとにかなが続かない)。
    fn ends_with_ascii_kana(&self) -> bool {
        self.segments.last().is_some_and(Segment::has_ascii_kana)
    }

    /// 打鍵列 (先頭の `/` は除く)。
    fn typed_text(&self) -> String {
        strip_slash(&self.raw()).to_string()
    }

    fn is_kana_editing(&self) -> bool {
        matches!(self.stage, Stage::Editing) && matches!(self.typing, Typing::Kana | Typing::English)
    }

    /// 打鍵のあと、英語を打っているかの判定を状態に反映する。
    /// 英語になった時点で読みの候補は捨てる。
    fn track_english(&mut self) {
        if !self.is_kana_editing() {
            return;
        }
        let raw = self.raw();
        if self.is_english_charset(&raw) && self.is_whole_word(&raw) {
            // 打鍵を消して全体が英単語になった (mades → made)。変換と判定は refresh が 1 度で行う。
            self.refresh();
            return;
        }
        self.word_verdict = None;
        match (self.is_typing_english(), self.typing == Typing::English) {
            (true, false) => {
                self.pin = None;
                self.reset_candidates();
                self.typing = Typing::English;
                self.english_shown = true;
            }
            (false, true) => {
                self.refresh();
                return;
            }
            _ => {}
        }
        self.sync_live_split();
    }

    /// live 変換で英語分割を表示している間、英単語 + かな部分の変換を保つ。
    /// 英単語とかな部分が変わらない打鍵 (未確定のローマ字だけが動く) では変換し直さない。
    fn sync_live_split(&mut self) {
        // 語そのものを見せている間 (`shows_whole_word`) は、語を切る分割を保たない。
        let shown = if self.live && !self.shows_whole_word() { self.shown_split() } else { None };
        let settled = shown.as_ref().and_then(|_| self.english_split(true));
        let mut wanted: Vec<(String, String)> = Vec::new();
        for split in shown.into_iter().chain(settled) {
            let key = (split.head.clone(), split.tail_kana());
            if !wanted.contains(&key) {
                wanted.push(key);
            }
        }
        let unchanged = wanted.len() == self.live_split.len()
            && wanted.iter().zip(&self.live_split).all(|((head, tail), (h, t, _))| head == h && tail == t);
        if unchanged {
            return;
        }
        let was_split = !self.live_split.is_empty();
        if !wanted.is_empty() {
            self.pin = None;
        }
        self.live_split = wanted
            .into_iter()
            .map(|(head, tail)| {
                let list = self.convert_mixed(&head, &tail);
                (head, tail, list)
            })
            .collect();
        // 分割が消えたら、飛ばしていた読み全体の変換を戻す。
        if was_split && self.live_split.is_empty() && self.typing == Typing::Kana && matches!(self.stage, Stage::Editing) {
            self.reading.list = self.convert_reading();
        }
    }

    /// 下線付きで見せ、Enter で確定する英語分割。
    /// 見えている分割に未確定のローマ字が付いている間 (artifactwok の artifactをk) は、その表示のまま確定する。
    /// 変換するのは読み (pending を含めない) だけで、pending は変換結果のあとにそのまま付く (`fix_english_split`、下線 (`preedit`) と同じ)。
    /// n だけは対象外: 確定で ん になり、分割の読みに入る (kousin の n)。
    /// 子音が未確定のローマ字か区切りかで分割を変えない (Space の flush で取り込んだあとに取り消しても同じ表示)。
    fn shown_split(&self) -> Option<english_split::Split> {
        self.english_split(false).filter(|s| !s.pending.is_empty() && s.pending != PENDING_N).or_else(|| self.english_split(true))
    }

    /// いま見えている英語分割の、変換済みの表示 (英単語 + 変換したかな)。変換が無い・分割が違うなら None。
    fn live_split_text(&self, split: &english_split::Split) -> Option<&str> {
        if !self.live {
            return None;
        }
        let tail = split.tail_kana();
        let (_, _, list) = self.live_split.iter().find(|(head, kana, _)| *head == split.head && *kana == tail)?;
        list.first().filter(|c| c.engine_rank().is_some()).map(|c| c.text.as_str())
    }

    /// 同じ分割を、下線 (`preedit`) と Enter (`commit_preview`) で同じ文字列にする出し方。
    fn split_view(&self, split: &english_split::Split) -> String {
        match self.live_split_text(split) {
            Some(text) => text.to_string() + &split.pending,
            None => split.display(),
        }
    }

    /// 英単語 head のあとに、かな tail をエンジンで変換したものを付けた候補列。head が空なら tail の変換結果だけ。
    /// tail が組成の先頭でない (head がある、先頭が固定されている) ときは、直前に確定した語の続きではないので、文頭から変換する。
    fn convert_mixed(&mut self, head: &str, tail: &str) -> Vec<Candidate> {
        self.convert_parts(head, tail, "")
    }

    fn convert_parts(&mut self, head: &str, tail: &str, previous: &str) -> Vec<Candidate> {
        let left = if head.is_empty() && self.pin.is_none() {
            Left::Start(previous)
        } else if self.pin.is_none() && head.starts_with(|c: char| c.is_ascii_alphabetic()) && tail.starts_with(is_kana_char) {
            // 英単語の直後から始まる続きは、英単語を名詞と見なして変換する (pin があれば、直後とは限らないので BOS のまま)。
            Left::EnglishHead
        } else {
            Left::Head
        };
        let mut list: Vec<Candidate> = Vec::new();
        for (engine_index, text) in self.convert_with_arrows(tail, left).into_iter().enumerate() {
            let text = format!("{head}{text}");
            if !list.iter().any(|c| c.text == text) {
                list.push(Candidate { text, source: Source::Engine(EngineRank(engine_index)) });
            }
        }
        list
    }

    /// 取り消しや字種変換で読みに戻るとき、英語の判定は持ち越さない。
    fn leave_english(&mut self) {
        if self.typing == Typing::English {
            self.typing = Typing::Kana;
            if self.reading.list.is_empty() {
                // 英語を打っている間は変換していないので、読みに戻る前に変換しておく。
                self.reading.list = self.convert_reading();
            }
        }
    }

    /// 小文字の打鍵 raw の英語分割。控え (`split_memo`) を通らない。
    fn split_uncached(&self, raw: &str, finished: bool) -> Option<english_split::Split> {
        self.lowercase_split(raw, english_split::SplitMode { finished, known_head_only: false })
    }

    fn dev_loanword(&self, raw: &str, finished: bool) -> Option<english_split::Split> {
        if !self.live || self.is_english_word_raw(raw) {
            return None;
        }
        english_split::dev_loanword(raw, finished, |w| self.lexicon.is_dev_word(w),
            |kana| self.engine.has_reading(kana), |kana| self.engine.has_reading_prefix(kana), |w| self.is_english_word_raw(w))
    }

    fn after_japanese(&self, raw: &str, finished: bool) -> Option<english_split::Split> {
        if !self.live || !raw.is_ascii() || self.segments.len() < 2 {
            return None;
        }
        // ローマ字の途中では切らず、かなの区切りで始まる開発用語を探す。
        let mut len = 0;
        let (prefix, rest) = self.segments.iter().enumerate()
            .take_while(|(_, s)| s.reading().chars().all(is_kana_char))
            .find_map(|(i, segment)| {
                len += segment.keys().len();
                let rest = &raw[len..];
                if rest.len() < 3 || !english_split::can_precede_noun(segment.reading(), i > 0) {
                    return None;
                }
                english_split::dev_head_len(rest, |w| w.len() >= 3 && self.lexicon.is_dev_word(w))
                    // 名詞を先に確定すると助詞から始まる。deserialize の de などは切らない。
                    .filter(|&end| i > 0 || !self.lexicon.is_english_prefix(&raw[..len + end]))
                    .map(|_| (&self.segments[..=i], rest))
            })?;
        let plain = || english_split::Split { head: rest.to_owned(), tail: Vec::new(), pending: String::new() };
        let split = if self.is_english_word_raw(rest) {
            // 「荷物がとど…」のように後続がかなだけで読める間は、日本語の続きを優先する。
            if !self.has_romaji() && !self.has_ascii_kana()
                && (prefix.len() > 1 || self.engine.has_reading(&self.hiragana)
                    || self.hiragana.strip_prefix(prefix[0].reading()).is_some_and(|kana| self.engine.has_reading(kana)))
            {
                return None;
            }
            plain()
        } else {
            self.split_uncached(rest, finished).filter(|s| self.lexicon.is_dev_word(&s.head))
                .or_else(|| self.dev_loanword(rest, finished))
                .or_else(|| (self.has_ascii_kana() && rest.bytes().all(|b| b.is_ascii_lowercase())).then(plain))?
        };
        let mut tail: Vec<_> = prefix.iter().map(|s| (s.keys().to_owned(), s.reading().to_owned())).collect();
        tail.extend(split.head.chars().map(|c| (c.to_string(), c.to_string())));
        tail.extend(split.tail);
        Some(english_split::Split { head: String::new(), tail, pending: split.pending })
    }

    /// 英単語のあとに助詞などが続く組成 (artifactni → artifact + に)。finished は打ち終えたとき。
    pub fn english_split(&self, finished: bool) -> Option<english_split::Split> {
        if !self.is_kana_editing() {
            return None;
        }
        let raw = self.raw();
        if let Some((_, split)) = self.split_memo.borrow()[usize::from(finished)].as_ref().filter(|(held, _)| *held == raw) {
            return split.clone();
        }
        let split = self.after_japanese(&raw, finished).or_else(|| self.split_uncached(&raw, finished)).or_else(|| self.dev_loanword(&raw, finished))
            .filter(|s| !self.cuts_unit(s.head.len()) && !self.unfinished_loanword(&self.hiragana));
        self.split_memo.borrow_mut()[usize::from(finished)] = Some((raw, split.clone()));
        split
    }

    /// 英単語を 1 つの単位にまとめ、かな混じり (Mixed) として確定・変換できるようにする。
    /// 変換候補は、かなの部分をエンジンで変換したものに英単語を前に付けたもの (artifactを使う)。
    fn fix_english_split(&mut self, split: english_split::Split) {
        let tail = split.tail_kana();
        let origin = (self.segments.clone(), self.romaji.buffer().to_string());
        self.pin = None;
        let head_text = split.head.clone();
        let pending = split.pending.clone();
        self.segments = Segment::from_split(split).collect();
        self.romaji.clear();
        self.sync_hiragana();
        self.reset_candidates();
        self.stage = Stage::Editing;
        self.typing = Typing::Mixed;
        self.split_origin = Some(origin);
        self.reading.list = self.convert_mixed(&head_text, &tail);
        for candidate in &mut self.reading.list {
            candidate.text.push_str(&pending);
        }
    }

    /// 英語を打っていると見なせる局面。英字のまま表示し、Enter の確定もその英字にする (表示と確定は同じ判定を共有する)。
    /// かなの途中に変換できない子音が挟まった (merge の めrげ) 組成は、子音の手前でかなが 4 単位に満たないか、打鍵列が知られた語の形かその途中 (`stray_consonant_is_english`)。
    /// それより長くかなが続くとき (ほげほげほえks) は、かなにしきれない子音があっても英語にしない。
    /// 子音が挟まらなくても、かなにしきれない打鍵が残り、
    /// 打鍵列全体が英語として確定したことのある語・開発用語の一覧の語 (git) か 4 文字以上の英単語 (enter) になっていれば英語。
    /// 一覧の語は数字を含んでよい (base64)。打鍵列全体がその語になったときだけで、手前 (base6) や一覧にない数字付き (kyou1) は対象外 (`is_english_charset`)。
    /// 先頭が `/` でも、残りがその語なら同じ (/posts)。表の短い語は日本語の打ちかけ (in, den) と紛れるので外す。
    /// 語でない打鍵列に子音が残っただけ (kyout) は英語とせず、かな表示のまま確定する (`kana_view`)。
    pub fn is_typing_english(&self) -> bool {
        let raw = self.raw();
        let typed = strip_slash(&raw);
        self.is_kana_editing()
            && self.is_english_charset(typed)
            && (self.stray_consonant_is_english(typed)
                || (self.has_romaji() && self.is_english_word_raw(typed))
                || self.is_verdict(&raw, Verdict::Word)
                || self.is_verdict(&raw, Verdict::Judged)
                || self.contextual_prefix(typed)
                || (self.has_romaji() && self.extends_dev_word(typed)))
    }

    pub fn is_english_starter(&self) -> bool {
        if !self.live || self.pin.is_some() {
            return false;
        }
        let raw = self.raw();
        if raw.len() < 2 || !crate::loanword::is_common_english(&raw) || english_split::stem_is_particle(&raw) {
            return false;
        }
        // 外来語辞書にも出る綴りは、単独の漢字に変換できるときに英語と断定しない。
        !self.converted_first().is_some_and(|c| {
            (self.lexicon.is_english_word(&raw) && c.text.chars().all(crate::kkc::elem::is_kanji))
                || (!self.hiragana.contains(['ぁ', 'ぃ', 'ぅ', 'ぇ', 'ぉ']) && c.text == translit::to_katakana(&self.hiragana))
        })
    }

    fn contextual_prefix(&self, typed: &str) -> bool {
        if !self.english_context || typed.is_empty() {
            return false;
        }
        if self.lexicon.is_english_prefix(typed)
            || english_split::is_known_form(typed, |w| w.len() >= 3 && self.lexicon.is_english_word(w))
        {
            return true;
        }
        // 外来音の後ろの子音で英字表示を崩さない。次の母音で日本語の続きか再判定する。
        self.segments.first().is_some_and(|head| {
            head.reading().ends_with(['ぁ', 'ぃ', 'ぅ', 'ぇ', 'ぉ'])
                && self.lexicon.is_english_prefix(head.keys())
                && typed.strip_prefix(head.keys()).is_some_and(|tail| tail.bytes().all(|b| !b"aiueo".contains(&b)))
        })
    }

    fn extends_dev_word(&self, typed: &str) -> bool {
        typed.strip_suffix(|c: char| c.is_ascii_lowercase()).is_some_and(|head| {
            self.lexicon.is_dev_word(head) && head.bytes().all(|b| b.is_ascii_lowercase())
        })
    }

    /// かなにしきれず ASCII のまま残った子音を、英語の合図として扱うか (`is_typing_english` と `settle` が共有する)。
    /// 子音の手前でかなが `JAPANESE_RUN_MIN` 単位以上続いていれば、きれいな日本語の打ち間違いと見なして合図にしない (ほげほげほえks)。
    /// ただし打鍵列が知られた語の形 (`english_split::is_known_form`: 語、活用形、複合語) かその途中なら、今までどおり英語 (appointment, maintainers, datasource)。
    /// 知られた語の形 + 助詞などの打ちかけ (`english_split::is_known_form_with_tail`: commandg, commandka, appendsur) も英語。続けて打つと commandが / commandから で切れるので、その手前でかなに見せない。typed は先頭の `/` を除いた打鍵列。
    fn stray_consonant_is_english(&self, typed: &str) -> bool {
        let known = |text: &str| english_split::is_known_form(text, |w| self.is_english_word_raw(w));
        self.has_ascii_kana()
            && ((self.clean_japanese_units() < english_split::JAPANESE_RUN_MIN && !self.unit_then_kana())
                || known(typed)
                || english_split::is_known_form_with_tail(typed, |w| self.is_english_word_raw(w))
                || self.lexicon.is_english_prefix(typed)
                || self.lexicon.is_dev_word_prefix(typed))
    }

    /// 数字を確定した直後の組成が、単位表の単位 (`end_unit_after_digits` が終えた cm) で始まり、そのあとにきれいなかな (`clean_run` が最後まで数える。外来語の切れ端 ぃ ぇ を含まない) だけが続くか。
    /// 続くかな (kitta) があれば、単位の英字は英語の合図ではない。表にない先頭の子音 (5g, 3stage) は当てはまらない。
    /// 打ちかけの子音 (10cmkit の t) は待つ: 子音のたびに下線が英字へ戻らないよう、略語のあと (PCはt) と同じに扱う。その代わり 5msec は 5msえc になる。
    /// かなにならずに残った英字 (3kbyte の y) があれば当てはまらない。
    fn unit_then_kana(&self) -> bool {
        if !self.engine.digits_precede() {
            return false;
        }
        let run = self.segments.iter().take_while(|s| s.has_ascii_kana()).count();
        let unit: String = self.segments[..run].iter().map(Segment::keys).collect();
        let rest = &self.segments[run..];
        romaji_converter::UNITS.contains(&unit.as_str())
            && !rest.is_empty()
            && rest.iter().all(|s| matches!(s, Segment::Kana { .. }))
            && english_split::clean_run(rest.iter().map(Segment::reading)) == rest.len()
    }

    /// かなの先頭から、ローマ字からかなになった単位 (kyo, ha, ん, tte の っ, 長音 ー) がいくつ続くか (`english_split::clean_run`)。
    /// 単位は `Segment::Kana` 1 つ。ASCII のまま残ったかな、外来語の切れ端 (ぃ ぇ)、数字・記号の区切りで止まる。
    fn clean_japanese_units(&self) -> usize {
        let letters = self.segments.iter().map_while(|s| match s {
            Segment::Kana { keys, kana } if keys.bytes().all(|b| b.is_ascii_lowercase()) || (keys == "-" && kana == "ー") => Some(kana.as_str()),
            _ => None,
        });
        english_split::clean_run(letters)
    }

    /// 打鍵列全体が、未確定のローマ字もかなにしきれない文字も残らない英単語か。
    fn is_whole_word(&self, raw: &str) -> bool {
        self.romaji.buffer().is_empty() && !self.has_ascii_kana() && self.is_english_word_raw(raw)
    }

    /// 組成全体が英単語なら、英語として打つかを判定して持つ。そうでなければ持たない。
    /// かなの読みが辞書の見出しでない語 (issue → いっすえ) は、審判が読みの方をはっきり選ばない限り英語 (審判がなくても英語)。
    /// 見出しでもある語 (made, home) は、審判が英語を選んだときだけ英語。比べる相手は engine の第 1 候補。
    /// ただし、候補一覧から選んで英語として確定したことのある語 (done → どね) は見出しでも前者と同じ扱い: 審判が読みをはっきり選ばない限り英語。
    /// 審判がまだ読み込めていない間は却下しないので、そのときは必ず英語になる。
    /// 開発用語の一覧 (dev_words.txt) の語は、見出しかどうかにも審判の却下にもよらず必ず英語 (api → あぴ にしない)。審判は小さいモデルで、api や repo のような語を読みの方に寄せてしまうため。一覧の語は、読みが日本語の語になる語を入れない約束で選んでいる。覚えた語と表の語 (loanwords.tsv) は、上の判定のまま。
    /// 固定中は表示と比べ、英語になるときだけ固定が外れる (`enter_english`)。raw が変わりうる所 (refresh / track_english / unpin) で呼ぶ。
    fn judge_word(&mut self) {
        let raw = self.raw();
        let eligible = self.is_kana_editing()
            && self.is_english_charset(&raw)
            && self.is_whole_word(&raw)
            && self.engine.has_dictionary();
        if !eligible {
            self.word_verdict = None;
            return;
        }
        // 比べる相手は engine の第 1 候補 (live の短い読みはひらがな表示でも同じ)。固定中は固定した分 + 残りの変換 (読みに戻すと見えている表示が変わる)。
        let converted = self.converted_first().map(|c| c.text.clone());
        let first = match &self.pin {
            Some(pin) => Some(pin.surface() + converted.as_deref().unwrap_or_else(|| self.rest())),
            None => converted,
        };
        let verdict = if self.lexicon.is_dev_word(&raw) {
            Verdict::Word
        } else if self.engine.has_reading(&self.hiragana) && !self.lexicon.knows_english(&raw) {
            match first {
                Some(over) if self.engine.prefers_text(&raw, &over) => Verdict::Judged,
                _ => Verdict::Kana,
            }
        } else {
            match first {
                Some(reading) if self.engine.rejects_english(&raw, &reading) => Verdict::Kana,
                _ => Verdict::Word,
            }
        };
        self.word_verdict = Some((raw, verdict));
    }

    // flush で「このwebsa」が英字のまま固定される前に、長音を含む読みを調べる。
    pub fn continues_dev_loanword(&self) -> bool {
        if !self.live || self.has_romaji() || self.pin.is_some() || !matches!(self.phase(), Phase::Dangling | Phase::Composing) {
            return false;
        }
        let extended = self.raw() + "-";
        self.dev_loanword(&extended, false).is_some() || self.after_japanese(&extended, false).is_some()
    }

    /// Dangling の英単語の直後の `-` を、英単語の区切りではなく長音として読みに続けるか。
    /// 英語と判定された語のかな読み + ー で始まる見出しがあるときだけ (api-ru → アピール)。なければ英語のまま確定して `-` を入れる (repo-name, test-case)。
    /// 組成の途中の日本語に続く英単語 (kyouhaapi-) は対象外 (全体が 1 つの英単語のときだけ)。
    /// 英単語 + かな (Mixed。英語分割 gitwo、略語のあとのかな URLmo, FIFAkokusaisakka) の末尾がかなで、未確定の打鍵が無いときの `-` も、かなだけの組成と同じに長音として読みに続ける (`punct_continues_kana` の句読点と同じ条件)。
    /// 読みの途中の英語の語 (Dangling) は、上の条件のときだけ。
    pub fn hyphen_continues_kana(&self) -> bool {
        if self.punct_continues_kana() {
            return true;
        }
        let raw = self.raw();
        self.phase() == Phase::Dangling
            && self.pin.is_none()
            && self.is_verdict(&raw, Verdict::Word)
            && self.romaji.buffer().is_empty()
            && !self.hiragana.is_empty()
            && !self.has_ascii_kana()
            && self.engine.has_reading_prefix(&format!("{}ー", self.hiragana))
    }

    /// 数字 (と数字のあとの Mark) を、かなだけの組成と同じに、かなの数字として読みへ続けるか。句読点と同じ条件。
    /// 呼ぶ側は、先に未確定のローマ字を flush している (`URLmon3kai` の n は ん になってから)。
    pub fn digit_continues_kana(&self) -> bool {
        self.punct_continues_kana()
    }

    /// 英単語 + かな (Mixed) の末尾がかなで、ASCII のまま残った子音が無いとき、句読点をかなだけの組成と同じに読みへ続けるか。
    pub fn punct_continues_kana(&self) -> bool {
        self.phase() == Phase::Mixed
            && matches!(self.segments.last(), Some(last @ Segment::Kana { .. }) if !last.has_ascii_kana())
    }

    pub fn closed_by_punct_after_english_head(&self) -> bool {
        self.segments.iter().any(Segment::is_literal)
            && matches!(self.segments.last(), Some(Segment::Kana { kana, .. }) if PUNCT_KANA.contains(&kana.as_str()))
    }

    /// 組成全体 (raw) の判定が `verdict` か。
    fn is_verdict(&self, raw: &str, verdict: Verdict) -> bool {
        matches!(&self.word_verdict, Some((r, v)) if r == raw && *v == verdict)
    }

    /// 下線が分割ではなく打鍵列そのままの英単語になるか。未確定のローマ字が残っている英単語か、英語を打っている英単語 (`settle` が英語分割より先に語そのものにするのと同じ)。
    /// 下線 (`preedit`) と、live の分割を保つか (`sync_live_split`) が共有する。
    fn shows_whole_word(&self) -> bool {
        self.is_whole_word_typed() && (self.has_romaji() || self.is_typing_english())
    }

    /// 打鍵列全体 (先頭の `/` は除く) が英単語か。ローマ字が確定済みでもよい。
    fn is_whole_word_typed(&self) -> bool {
        let raw = self.raw();
        let typed = strip_slash(&raw);
        self.is_kana_editing() && self.is_english_charset(typed) && self.is_english_word_raw(typed)
    }

    /// 英語を打っている途中 (Dangling) に数字を打つと、続けて開発用語の数字付きの語 (md5, utf8) か、その途中 (utf1) になるか。
    /// なるなら数字で確定せず組成に足す。ならない数字 (git1) は今までどおり確定して数字を入れる。
    pub fn digit_continues_dev_word(&self, digit: &str) -> bool {
        self.phase() == Phase::Dangling && self.pin.is_none() && self.romaji.buffer().is_empty() && self.is_english_charset(&(self.raw() + digit))
    }

    /// 打鍵列が英語の候補になりうる文字だけか。小文字の英字だけ、または開発用語の一覧の数字を含む語 (base64) かその途中 (base6)。
    /// 一覧の数字を含む語のあとに英字だけが続く打鍵列 (es6g, k8skankyou) も含む: 英字の組成 (gitg) と同じに、語のあとの英字で英語のままにする。
    /// 一覧の語に当たらない数字付きの打鍵列 (kyou1, git1) は今までどおり英語として扱わない。
    fn is_english_charset(&self, typed: &str) -> bool {
        let is_letter = |b: u8| b.is_ascii_lowercase();
        if typed.bytes().all(is_letter) {
            return true;
        }
        if !typed.bytes().next().is_some_and(is_letter) || !typed.bytes().all(|b| is_letter(b) || b.is_ascii_digit()) {
            return false;
        }
        let after_digits = typed.rfind(|c: char| c.is_ascii_digit()).map_or(0, |i| i + 1);
        self.lexicon.is_dev_word_prefix(typed) || (after_digits..typed.len()).any(|i| self.lexicon.is_dev_word(&typed[..i]))
    }

    /// 打鍵列全体が英語として確定したことのある語か、開発用語の一覧の語か、4 文字以上の英単語か。
    /// 表の短い語は日本語の打ちかけと紛れる (in, den) ので、4 文字未満は一覧の語 (git) だけ。
    fn is_english_word_raw(&self, raw: &str) -> bool {
        self.lexicon.knows_english(raw)
            || self.lexicon.is_dev_word(raw)
            || (raw.len() >= english_split::DICTIONARY_MIN_LEN && self.lexicon.is_english_word(raw))
    }

    /// 変換できずに ASCII のまま残った文字が組成に含まれるか。英単語の合図の 1 つだが、これだけでは英語にしない (`stray_consonant_is_english`)。英字の区切りは数えない。
    fn has_ascii_kana(&self) -> bool {
        self.segments.iter().any(Segment::has_ascii_kana)
    }

    /// 小文字 1 文字ぶんの打鍵をローマ字として受ける。
    pub fn type_romaji(&mut self, text: &str) {
        self.type_romaji_key(text);
        self.end_unit_after_digits();
    }

    /// 数字 (確定済みの数字、または組成の中の数字) の直後から始まる英字の、区切りの位置。直後が数字でなければ None。
    fn letters_after_digits(&self) -> Option<usize> {
        let digits_end = self.segments.iter().rposition(|s| matches!(s, Segment::Kana { keys, .. } if keys.bytes().all(|b| b.is_ascii_digit())));
        (digits_end.is_some() || self.engine.digits_precede()).then(|| digits_end.map_or(0, |i| i + 1))
    }

    /// 数字の直後の打鍵が、ちょうど単位 (cm) になったら、そこでローマ字を終える: 打鍵を 1 字ずつの ASCII の区切りにして、
    /// 未確定のローマ字を残さない。続く英字は新しいローマ字になる (10cmaru は cm + ある。c + ま + る にしない)。Backspace も 1 字ずつ戻る。
    fn end_unit_after_digits(&mut self) {
        let Some(start) = self.letters_after_digits().filter(|_| self.is_kana_editing()) else {
            return;
        };
        let typed: String = self.segments[start..].iter().map(Segment::keys).chain(std::iter::once(self.romaji.buffer())).collect();
        if !romaji_converter::UNITS.contains(&typed.as_str()) {
            return;
        }
        self.romaji.clear();
        self.segments.truncate(start);
        self.segments.extend(typed.chars().map(|ch| Segment::Kana { keys: ch.to_string(), kana: ch.to_string() }));
        self.refresh();
    }

    /// 数字の直後の英字が、ちょうど終えた単位 (cm) か。Backspace が最後の子音をローマ字に戻す (`thaw_failed_consonant`) と、続く母音と組になって単位が割れる (cm + a が c + ま) ので、戻さない。
    fn ends_with_unit_after_digits(&self) -> bool {
        self.letters_after_digits().is_some_and(|start| {
            let typed: String = self.segments[start..].iter().map(Segment::keys).collect();
            romaji_converter::UNITS.contains(&typed.as_str())
        })
    }

    /// 打鍵列の長さ head_len の頭が、終えた単位 (`end_unit_after_digits`) の途中で切れるか。英語分割 (rp + も) が単位を割らないために見る。
    fn cuts_unit(&self, head_len: usize) -> bool {
        let Some(start) = self.letters_after_digits() else {
            return false;
        };
        let from: usize = self.segments[..start].iter().map(|s| s.keys().len()).sum();
        let singles: String = self.segments[start..]
            .iter()
            .map_while(|s| match s {
                Segment::Kana { keys, kana } if keys == kana && keys.len() == 1 && keys.bytes().all(|b| b.is_ascii_lowercase()) => Some(keys.as_str()),
                _ => None,
            })
            .collect();
        romaji_converter::UNITS.iter().any(|unit| singles.starts_with(unit) && (from + 1..from + unit.len()).contains(&head_len))
    }

    fn type_romaji_key(&mut self, text: &str) {
        self.split_origin = None;
        let mut pending = self.romaji.buffer().to_string();
        pending.push_str(text);
        let kana: String = text
            .chars()
            .filter_map(|ch| self.romaji.process_input(ch.to_ascii_lowercase()))
            .collect();
        if kana.is_empty() {
            self.settle_pending();
            return;
        }
        // 確定した単位の打鍵は、ローマ字に残った未確定の打鍵 (`tt` の 2 つ目の t など) を除いたもの。
        let keys = pending.strip_suffix(self.romaji.buffer()).unwrap_or(&pending).to_string();
        self.push_kana(keys, &kana);
    }

    // Literal で始めると、続きの日本語や矢印まで英字入力になる。
    pub fn start_hyphen(&mut self) {
        self.push_kana("-".to_string(), "-");
    }

    pub fn is_leading_hyphen(&self) -> bool {
        self.hiragana == "-" && !self.has_romaji()
    }

    /// 数字・記号をそのままの打鍵として追加する (既定の和文表記があればそれをかなとして使う)。
    pub fn type_text(&mut self, text: &str) {
        debug_assert!(self.romaji.buffer().is_empty(), "romaji is flushed before text keys");
        self.split_origin = None;
        let kana = symbols::default_form(text).unwrap_or(text);
        if kana.is_empty() {
            return;
        }
        // 数字 + 記号 + 数字 (3.5, 1,000, 3:00, 3/4, 1-3) は、記号を打ったままの半角に戻す (数字のあとの長音や中黒は、数や範囲の区切りでしかない)。
        if text.bytes().all(|b| b.is_ascii_digit()) && self.symbol_after_digit() {
            if let Some(Segment::Kana { keys, kana }) = self.segments.last_mut() {
                kana.clone_from(keys);
            }
        }
        // 矢印: `-` の直後の `>` は長音をやめて `->` にする。`<` の直後の `-` は長音にしない (`<-`)。
        let last_kana = match self.segments.last() {
            Some(Segment::Kana { kana, .. }) => Some(kana.as_str()),
            _ => None,
        };
        match (last_kana, text) {
            (Some("。"), "/") if matches!(self.raw().as_str(), "." | "..") => {
                for segment in &mut self.segments {
                    *segment = Segment::Literal(".".to_string());
                }
                self.push_literal("/");
            }
            (Some("-"), "-") if self.is_leading_hyphen() => self.push_literal("-"),
            (Some("ー"), ">") => {
                self.segments.pop();
                self.push_kana("->".to_string(), "->");
            }
            (Some("<"), "-") => self.push_kana(text.to_string(), text),
            _ => self.push_kana(text.to_string(), kana),
        }
    }

    /// 組成が、数字のあとに和文になった `.` `,` `:` `/` `-` (。 、 ： ・ ー) で終わるか。数字が続くと打ったままの半角に戻す記号 (`type_text`)。
    /// 数字は組成の中にあるか、確定済み (組成がその記号 1 つで始まり、engine の文脈の末尾が数字) のどちらでもよい。
    pub fn symbol_after_digit(&self) -> bool {
        let Some(Segment::Kana { keys, kana }) = self.segments.last() else {
            return false;
        };
        keys != kana && DIGIT_SYMBOLS.contains(&keys.as_str()) && self.follows_digit(self.segments.len() - 1)
    }

    /// 区切り index の直前が数字か。先頭の区切りなら、確定済みの文字列の末尾が数字か。
    fn follows_digit(&self, index: usize) -> bool {
        match index.checked_sub(1) {
            Some(before) => self.segments[before].is_digits(),
            None => self.engine.digits_precede(),
        }
    }

    fn push_kana(&mut self, keys: String, kana: &str) {
        self.segments.push(Segment::Kana { keys, kana: kana.to_string() });
        self.refresh();
    }

    /// 記号 1 文字をローマ字の続きとして受け取れるか (`n'` → ん)。
    pub fn accepts_romaji(&self, ch: char) -> bool {
        self.romaji.accepts(ch)
    }

    /// 未確定のローマ字があるか。
    pub fn has_romaji(&self) -> bool {
        !self.romaji.buffer().is_empty()
    }

    /// 未確定のローマ字を 1 文字消す。
    pub fn backspace_romaji(&mut self) {
        self.romaji.handle_backspace();
        if self.thaw_failed_consonant() {
            self.refresh();
        }
        self.settle_pending();
    }

    /// 未確定のローマ字が空になったとき、直前の打鍵で ASCII のかなになった子音 (hoek + s の k) を未確定のローマ字に戻す。
    /// 消した打鍵より前の状態に戻すので、次の打鍵がその子音と組み合わさる (k + a → か)。戻したら true (読みが変わるので呼び出し側が作り直す)。
    /// かな入力の組成 (英字の区切りを含まない) だけ。
    fn thaw_failed_consonant(&mut self) -> bool {
        let thawed = matches!(self.stage, Stage::Editing)
            && matches!(self.typing, Typing::Kana | Typing::English)
            && self.romaji.buffer().is_empty()
            && !self.segments.iter().any(Segment::is_literal)
            && !self.ends_with_unit_after_digits()
            && matches!(self.segments.last(), Some(Segment::Kana { keys, kana }) if keys == kana && keys.bytes().all(|b| b.is_ascii_lowercase()));
        if let (true, Some(Segment::Kana { keys, .. })) = (thawed, self.segments.last()) {
            let keys = keys.clone();
            self.segments.pop();
            self.romaji.set_buffer(&keys);
        }
        thawed
    }

    /// 未確定のローマ字を捨てる。
    pub fn clear_romaji(&mut self) {
        self.romaji.clear();
        self.sync_pending_kana();
    }

    /// テスト用: 打鍵 raw と、それで確定したかな kana を追加する (kana が空なら raw は次に持ち越す)。
    /// carry は未確定のまま残る打鍵で、確定した単位には含めない。
    #[cfg(test)]
    pub fn push_input(&mut self, raw: &str, kana: &str, carry: &str) {
        let mut pending = self.romaji.buffer().to_string();
        pending.push_str(raw);
        self.romaji.clear();
        if kana.is_empty() {
            self.romaji.set_buffer(&pending);
            self.sync_pending_kana();
            return;
        }
        let split = pending.strip_suffix(carry).map_or(pending.len(), str::len);
        self.romaji.set_buffer(&pending[split..]);
        self.push_kana(pending[..split].to_string(), kana);
    }

    /// テスト用: 外の RomajiConverter が flush で返したかなを取り込む。
    #[cfg(test)]
    pub fn push_flush(&mut self, flush: Option<String>) {
        let english = self.is_typing_english();
        let keys = self.romaji.buffer().to_string();
        self.romaji.clear();
        self.absorb_flush(english, keys, flush, false);
    }

    pub fn push_literal(&mut self, text: &str) {
        // 略語のあとのかなは、小文字の続きを打ったら打鍵を足したあとにもう一度判定する (URLmo + d は mode の途中)。
        // 大文字・数字・記号は、組み替えたかなの後ろにそのまま付く (小文字の英語分割のあとと同じ)。
        // 組み替え済みの略語があるまま、組み替えない英字を足すとき (keep) は、見えている候補列と固定をそのまま保ち、足した文字を各候補の後ろに付ける。
        let folded_before = self.in_literal_composition() && self.has_folded_acronym();
        let unfolded = text.bytes().all(|b| b.is_ascii_lowercase()) && self.unfold_acronym();
        // 戻したが組み替え直せないときも、手前に組み替え済みの略語が残っていれば同じに扱う (打った英字を後ろに付ける)。
        let keep = (folded_before && !unfolded) || (unfolded && self.has_folded_acronym());
        let converted = if unfolded && self.pin.is_none() { None } else { self.live_mixed_kept() };
        if converted.is_none() && !keep {
            self.pin = None;
            if !self.candidates().is_empty() {
                self.engine.cancel();
            }
        }
        self.split_origin = None;
        let split = if self.typing == Typing::English { self.english_split(false) } else { None };
        if let Some(split) = split {
            // 英語分割を表示している間の大文字は、見えているとおり (英単語+かな) の後ろに付ける。
            self.segments = Segment::from_split(split)
                .chain(std::iter::once(Segment::Literal(text.to_string())))
                .collect();
            self.romaji.clear();
        } else if self.typing == Typing::English && self.english_shown && matches!(self.stage, Stage::Editing) {
            // 英語を打っている途中の大文字は、表示している英字の続きにする (かなには戻さない)。
            let word = self.raw() + text;
            self.romaji.clear();
            self.segments.clear();
            self.segments.push(Segment::Literal(word));
        } else {
            self.segments.push(Segment::Literal(text.to_string()));
        }
        self.sync_hiragana();
        if keep {
            self.reading.list.iter_mut().for_each(|c| c.text.push_str(text));
        }
        if self.fold_acronym() {
            self.sync_hiragana();
        } else if !keep {
            self.sync_live_mixed(converted);
        }
        self.stage = Stage::Editing;
        self.typing = self.literal_typing();
    }

    /// 組成の末尾が「大文字だけの略語 (2 文字以上) か、大文字で始まる英字の語 (Rust, GitHub) + 小文字」なら、その位置と打鍵。手前に英字の区切りがあるとき (Tokyo + URL) は対象外。
    /// 略語のあとの区切りは、打った小文字 (Literal) か、`fold_acronym` が打鍵のまま (keys) かなにしたもの (Kana) だけ。
    fn acronym_run(&self) -> Option<AcronymRun> {
        let upper = |s: &Segment| matches!(s, Segment::Literal(t) if !t.is_empty() && t.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()));
        let letters = |s: &Segment| matches!(s, Segment::Literal(t) if !t.is_empty() && t.bytes().all(|b| b.is_ascii_alphabetic()));
        // 数字を含む語 (Vue3, IPv6) は、数字より前の小文字の打鍵も頭に含める。
        let word = |s: &Segment| matches!(s, Segment::Literal(t) if !t.is_empty() && t.bytes().all(|b| b.is_ascii_alphanumeric()));
        let lower = |s: &Segment| match s {
            Segment::Literal(t) => t.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'),
            Segment::Kana { keys, .. } => !keys.is_empty() && keys.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'),
        };
        let last_upper = self.segments.iter().rposition(|s| !lower(s))?;
        let tail = &self.segments[last_upper + 1..];
        if tail.is_empty() {
            return None;
        }
        // 略語の頭 (大文字と数字の区切り) を先に試し、略語でなければ英字の区切りを遡った語の頭、数字を含む語の頭を試す。
        let in_head: [&dyn Fn(&Segment) -> bool; 3] = [&upper, &letters, &word];
        let (start, head, after_number, after_leftover) = in_head.iter().find_map(|in_head| {
            if !in_head(&self.segments[last_upper]) {
                return None;
            }
            let start = (0..last_upper).rev().take_while(|&i| in_head(&self.segments[i])).last().unwrap_or(last_upper);
            let head: String = self.segments[start..=last_upper].iter().map(Segment::keys).collect();
            let after_number = self.follows_digit(start);
            // 手前が英字の区切り (Tokyo + URL) や、かなにしきれず残った英字・数字 (macOS の c, 1OS の 1) なら、頭にしない。
            // ただし数字のあとの単位 (16GB, 5G) は、手前の数字を残りとは見ない。
            let after_leftover = match start.checked_sub(1).map(|i| &self.segments[i]) {
                Some(Segment::Literal(_)) => return None,
                Some(Segment::Kana { kana, .. }) if kana.chars().last().is_some_and(|c| c.is_ascii_alphanumeric()) => {
                    if !(after_number && english_split::is_unit_head(&head)) {
                        return None;
                    }
                    true
                }
                _ => false,
            };
            (english_split::is_acronym(&head) || english_split::is_capitalized(&head) || self.is_versioned_head(&head)).then_some((start, head, after_number, after_leftover))
        })?;
        let tail_raw: String = tail.iter().map(Segment::keys).collect();
        let folded = tail.iter().any(|s| !s.is_literal());
        // `-` を含む組み替え済みのかなは、略語の規則が作ったもの (`hyphen_folds`) だけを、略語の続きとして打鍵から判定し直す。
        // 助詞の組み替え (APIno) のあとに `-` をかな入力した組成 (APInosa-ba-、APIha-ikkai) は、`-` なしの規則 (main) の組み替えなので、判定し直さず、かなを 1 文字ずつ消す。
        if folded && tail_raw.contains('-') && !self.hyphen_folds.iter().any(|(s, h)| *s == start && *h == head) {
            return None;
        }
        // 頭に続く小文字のうち、頭と合わせて 1 つの綴りになる分は頭に含める (組み替え済みなら、頭の区切りがすでにそうなっている)。続きが残らない (16Hz だけ) なら分けない。
        let extension = if folded || !tail.iter().all(|s| s.keys().len() == 1) { 0 } else { self.head_extension(&head, &tail_raw, after_number) };
        if extension > 0 && extension == tail.len() {
            return None;
        }
        let run = |extension: usize| AcronymRun {
            start,
            head: head.clone() + &tail_raw[..extension],
            tail_start: last_upper + 1 + extension,
            tail_raw: tail_raw[extension..].to_string(),
            folded,
            after_number,
            after_leftover,
        };
        // 単位の続きの文字は助詞の頭の文字でもある (4Kmo の m、4Kga の g)。延ばさずに分けられるなら延ばさない: 4Kmonita- は K + もにたー、10Kmmo は Km + も。
        if extension > 0 && !english_split::is_versioned_word(&head) && self.split_acronym_run(&run(0)).is_some() {
            return Some(run(0));
        }
        Some(run(extension))
    }

    /// `fold_acronym` で組み替えた略語のあとのかなを、打った小文字の英字に戻す。打鍵の列は変わらない。戻したら true。
    /// 固定中、または手前に組み替え済みの略語があるときは、固定と手前の見え方を保つので、控えた手前の候補 (`fold_acronym` が控えたもの) に打った英字を付けた候補列に戻す。
    fn unfold_acronym(&mut self) -> bool {
        if !self.in_literal_composition() && !self.in_hyphen_fold_kana() {
            return false;
        }
        let Some(run) = self.acronym_run().filter(|run| run.folded) else {
            return false;
        };
        self.segments.truncate(run.tail_start);
        self.segments.extend(run.tail_raw.chars().map(|ch| Segment::Literal(ch.to_string())));
        if self.pin.is_some() || self.has_folded_acronym() {
            let literal = format!("{}{}", run.head, run.tail_raw);
            let prefix = self.acronym_prefix.iter().flat_map(|(_, list)| list);
            self.reading.list = prefix.map(|c| Candidate { text: format!("{}{literal}", c.text), source: c.source }).collect();
        }
        self.sync_hiragana();
        true
    }

    /// 英字入力 (Literal / Mixed) の組成を編集中で、未確定のローマ字が無い。略語の組み替えと打ち直しができる状態。
    fn in_literal_composition(&self) -> bool {
        matches!(self.stage, Stage::Editing) && matches!(self.typing, Typing::Literal | Typing::Mixed) && self.romaji.buffer().is_empty()
    }

    /// 略語の規則が `-` を長音として読んで組み替えたあと、続きをかな入力している間 (`-` を打つと Typing::Kana になる)。
    /// この間も打鍵から判定し直せるようにして、Backspace の単位を組み替えた直後 (Mixed) と同じ 1 打鍵にする。
    fn in_hyphen_fold_kana(&self) -> bool {
        matches!(self.stage, Stage::Editing) && self.typing == Typing::Kana && self.romaji.buffer().is_empty() && !self.hyphen_folds.is_empty()
    }

    /// `fold_acronym` で組み替えた略語 (Literal の略語の直後にかな) を含むか。句読点を足した (`Typing::Kana` に戻った) あとも含む。
    fn has_folded_acronym(&self) -> bool {
        // 大文字 1 文字 (R) は組み替える前の語の頭 (Rust の R) なので、かなが続いても組み替え済みとは見ない。
        // 数字のあとの大文字 1 文字 (16W の W) と数字を含む語 (Vue3) は、頭として組み替える前の語の頭 (R) とは違うので、かなが続けば組み替え済み。
        self.segments.windows(2).enumerate().any(|(i, w)| {
            let head = matches!(&w[0], Segment::Literal(t) if english_split::is_acronym(t) || self.is_versioned_head(t) || (t.len() > 1 && english_split::is_capitalized(t)) || (english_split::is_unit_head(t) && self.follows_digit(i)));
            head && matches!(&w[1], Segment::Kana { .. })
        })
    }

    /// 略語 head のあとの小文字の打鍵 tail_raw を、略語 + かな に分けられるなら分け方 (`english_split::split_acronym` に辞書を渡す)。
    /// 大文字で始まる英字の語 (Rust, GitHub) なら、小文字にした全体が英単語そのものでなく、小文字の英語分割が語として知られた頭 (`known_head_only`) で語の大文字のあとまで切るときだけ、打ったままの大文字小文字の頭で分ける。
    /// 大文字で始めたのは英語を打っているからで、知らない語の綴り (Insignia) をかなにしないための絞り込み。
    fn split_acronym_run(&self, run: &AcronymRun) -> Option<english_split::Split> {
        let (head, tail_raw) = (run.head.as_str(), run.tail_raw.as_str());
        if english_split::is_versioned_word(head) && !english_split::is_acronym(head) && !self.knows_versioned_head(head) {
            return None;
        }
        if !english_split::is_acronym(head) && !english_split::is_versioned_word(head) {
            // 数字のあとの大文字 1 文字 (3Rustde の R) も、語として知られた頭なら大文字で始まる語の規則が先 (単位の読みは、その規則が切らないときだけ)。
            // 手前の数字のかな (kyouha3Rustde) は単位の読みのときだけ頭を止めないので、大文字で始まる語の規則は今までどおり頭にしない。
            if let Some(split) = self.split_capitalised_word(head, tail_raw).filter(|_| !run.after_leftover) {
                return Some(split);
            }
            if !run.splits_as_acronym() {
                return None;
            }
        }
        if english_split::is_acronym(head)
            && !self.lexicon.is_english_prefix(tail_raw) && !self.is_english_word_raw(tail_raw)
            && let Some(split) = english_split::split_after_particle(head, tail_raw, |w| self.lexicon.is_dev_word(w))
        {
            return Some(split);
        }
        english_split::split_acronym(
            head,
            tail_raw,
            run.after_number,
            |w| self.is_english_word_raw(w),
            |kana| self.engine.has_reading(kana),
            |w| self.lexicon.knows_english(w) || self.lexicon.is_dev_word(w) || self.lexicon.is_english_word(w),
            |w| self.lexicon.is_english_prefix(w),
            |w| self.split_uncached(w, false).is_some(),
        )
    }

    /// 数字を含む語の頭か。数字で終わる語。K8s のように数字のあとの小文字まで開発用語の語は、組み替え済み (頭の区切りが K8s) でも頭にする。
    fn is_versioned_head(&self, head: &str) -> bool {
        english_split::is_versioned_word(head) && (head.ends_with(|c: char| c.is_ascii_digit()) || self.lexicon.is_dev_word(&head.to_ascii_lowercase()))
    }

    /// 頭 head のあとの小文字の打鍵 tail_raw の先頭が、頭と合わせて 1 つの綴りになるなら、頭に足す長さ。
    /// 数字で終わる語 (K8) は、合わせて開発用語 (k8s) になる分。数字のあとの大文字 (H) は、合わせて単位の表の語 (Hz) になる分。どちらでもなければ 0。
    fn head_extension(&self, head: &str, tail_raw: &str, after_number: bool) -> usize {
        if english_split::is_versioned_word(head) {
            let lower = head.to_ascii_lowercase();
            return (1..=tail_raw.len().min(english_split::WORD_MAX_LEN)).rev().find(|&n| self.lexicon.is_dev_word(&(lower.clone() + &tail_raw[..n]))).unwrap_or(0);
        }
        if after_number { english_split::unit_tail_len(head, tail_raw) } else { 0 }
    }

    /// 大文字で始まる英字だけの語 (Rust, GitHub) を、語として知られた頭 (`known_head_only`) + かな に分ける。`split_acronym_run` の説明を参照。
    fn split_capitalised_word(&self, head: &str, tail_raw: &str) -> Option<english_split::Split> {
        let raw = (head.to_string() + tail_raw).to_ascii_lowercase();
        if self.is_english_word_raw(&raw) {
            return None;
        }
        let split = self.lowercase_split(&raw, KNOWN_HEAD)?;
        // 未確定の n は、Enter で ん になる小文字の分割と同じに、打ち終えた分割で見る。
        let split = if split.pending == PENDING_N { self.lowercase_split(&raw, english_split::SplitMode { finished: true, ..KNOWN_HEAD }).unwrap_or(split) } else { split };
        let covered = split.head.len().checked_sub(head.len())?;
        // 小文字のあとの大文字 1 つで終わる頭 (PowerS) は、その大文字が次の語の始まりなので、直後では切らない。
        if covered == 0 && head.ends_with(|c: char| c.is_ascii_uppercase()) && head[..head.len() - 1].ends_with(|c: char| c.is_ascii_lowercase()) {
            return None;
        }
        Some(english_split::Split { head: head.to_string() + &tail_raw[..covered], ..split })
    }

    /// 大文字で始まり数字を含む語 (Vue3) の、数字の前の英字が語として知られているか (大文字で始まる英字だけの語 Rust と同じ理由で、知らない綴りはかなにしない)。
    /// 綴り全体が開発用語 (ipv6) でも、英字の部分が語の活用形・複数形 (Windows) でもよい。3 文字の語 (Web, Win) も見る: 数字が語の終わりを示すので、4 文字未満の語が日本語の打ちかけと紛れる心配は小さい。
    fn knows_versioned_head(&self, head: &str) -> bool {
        let lower = head.to_ascii_lowercase();
        let letters = lower.trim_end_matches(|c: char| c.is_ascii_digit());
        self.is_english_word_raw(&lower)
            || english_split::is_known_form(letters, |w| self.is_english_word_raw(w) || (w.len() >= VERSIONED_WORD_MIN_LEN && self.lexicon.is_english_word(w)))
    }

    /// 小文字の打鍵 raw を、英単語 + 助詞などで始まるかな に分けられるなら分け方 (`english_split::split_by` に辞書を渡す)。
    fn lowercase_split(&self, raw: &str, mode: english_split::SplitMode) -> Option<english_split::Split> {
        english_split::split_by(
            raw,
            mode,
            |w| self.lexicon.knows_english(w),
            |w| self.lexicon.is_english_word(w),
            |w| self.lexicon.is_english_prefix(w),
            |kana| self.engine.has_reading(kana),
            |w| self.lexicon.is_dev_word(w),
        )
    }

    /// 略語 + 助詞などで始まるかな の組成なら、略語を英語の頭 (Literal)、続きをかなの区切りに組み替え、変換の候補を作る。組み替えたら true。
    /// 手前のかなは、live 変換で十分な長さがあれば変換する (その分の変換を先に、続きの変換を最後に行う: engine の添字は最後の変換のもの)。
    /// 手前が固定されているときは固定を保ち、固定のあとの残りだけを手前として扱う (`display` が固定 + 候補の先頭を見せる)。
    fn fold_acronym(&mut self) -> bool {
        let Some(run) = self.acronym_run() else {
            return false;
        };
        let split = self.split_acronym_run(&run);
        let Some(split) = split else {
            return false;
        };
        let before: Vec<Segment> = self.segments[..run.start].to_vec();
        self.hyphen_folds.retain(|(start, _)| *start < run.start);
        if run.tail_raw.contains('-') {
            self.hyphen_folds.push((run.start, run.head.clone()));
        }
        let pinned = self.pin.as_ref().map_or(0, Pin::reading_len);
        let before_rest: String = before.iter().map(Segment::reading).collect::<String>().chars().skip(pinned).collect();
        let reused = self.reusable_before(&run, &before, &before_rest, pinned);
        let head = split.head.clone();
        let pending = split.pending.clone();
        let tail_kana = split.tail_kana();
        self.segments = before.iter().cloned().chain(Segment::from_split(split)).collect();
        self.split_origin = None;
        self.reset_candidates();
        let prefixes = match reused {
            Some(list) => list,
            None if self.converts_before(&before, &before_rest) => self.convert_mixed("", &before_rest),
            None => Vec::new(),
        };
        let tails = self.convert_mixed(&head, &tail_kana);
        let mut list = join_acronym_candidates(&prefixes, &tails, &before_rest, &pending);
        self.put_hiragana_first(&mut list, prefixes.first().map_or(before_rest.as_str(), |p| p.text.as_str()), &head, &tail_kana, &pending);
        self.reading.list = list;
        self.acronym_prefix = Some((format!("{pinned}:{before_rest}"), prefixes));
        true
    }

    /// 略語の手前のかなを engine で変換するか (かなだけで、固定中か live で十分な長さがあるとき)。
    fn converts_before(&self, before: &[Segment], before_rest: &str) -> bool {
        let kana_only = !before.is_empty() && before.iter().all(|s| matches!(s, Segment::Kana { .. }) && !s.has_ascii_kana());
        kana_only && !before_rest.is_empty() && (self.pin.is_some() || self.live_converts(before_rest))
    }

    /// 略語の手前の見え方の候補を、変換し直さずに使えるなら返す。
    /// 控えた結果 (`acronym_prefix`) は、手前の読みと固定の長さが同じ間だけ使い回す。手前が組み替え済みの略語を含むときは、見えている候補列から今回の略語の打鍵を除いたものを使う。
    /// 手前を変換しない条件 (非 live) でも、手前がかなだけなら控えの変換結果は使わない。
    fn reusable_before(&self, run: &AcronymRun, before: &[Segment], before_rest: &str, pinned: usize) -> Option<Vec<Candidate>> {
        let convert = self.converts_before(before, before_rest);
        let kana_only = !before.is_empty() && before.iter().all(|s| matches!(s, Segment::Kana { .. }) && !s.has_ascii_kana());
        let key = format!("{pinned}:{before_rest}");
        let cached = self.acronym_prefix.as_ref().filter(|(k, list)| *k == key && !(convert && list.is_empty()));
        if let Some((_, list)) = cached {
            return Some(if kana_only && !convert { Vec::new() } else { list.clone() });
        }
        let typed: String = self.segments[run.start..].iter().map(Segment::keys).collect();
        (!kana_only && before.iter().any(Segment::is_literal)).then(|| swap_suffix(&self.reading.list, &typed, "")).flatten()
    }

    /// live で続きが `LIVE_MIN_KANA` かな以下なら、変換しないひらがなの候補を先頭に入れる (変換結果は後ろに残るので、Space で変換できる)。
    fn put_hiragana_first(&self, list: &mut Vec<Candidate>, base: &str, head: &str, tail_kana: &str, pending: &str) {
        if !self.live || self.live_converts(tail_kana) || (tail_kana.ends_with('ー') && self.engine.has_reading(tail_kana)) {
            return;
        }
        let hiragana = format!("{base}{head}{tail_kana}{pending}");
        if let Some(source) = list.first().map(|c| c.source) {
            list.retain(|c| c.text != hiragana);
            list.insert(0, Candidate { text: hiragana, source });
        }
    }

    /// 英字入力を含む組成の打鍵の解釈。英字だけなら Literal、かなが混じれば Mixed。
    fn literal_typing(&self) -> Typing {
        // -- の1文字目は、2文字目を消したとき日本語に戻れるよう Kana のまま残す。
        let start = usize::from(self.hiragana.starts_with("--"));
        if self.segments[start..].iter().all(Segment::is_literal) {
            Typing::Literal
        } else {
            Typing::Mixed
        }
    }

    fn kana_then_literal(&self) -> Option<KanaThenLiteral> {
        let (kana, literal) = self.segments.split_at(self.segments.iter().position(Segment::is_literal)?);
        if kana.is_empty() || !literal.iter().all(Segment::is_literal) || self.has_ascii_kana() {
            return None;
        }
        Some(KanaThenLiteral { kana: kana.iter().map(Segment::reading).collect(), literal: literal.iter().map(Segment::keys).collect() })
    }

    fn live_mixed_parts(&self) -> Option<KanaThenLiteral> {
        self.kana_then_literal().filter(|parts| self.live_converts(&parts.kana))
    }

    fn live_mixed_kept(&self) -> Option<KanaThenLiteral> {
        if !matches!(self.stage, Stage::Editing) || (self.pin.is_none() && self.reading.list.is_empty()) {
            return None;
        }
        match self.typing {
            Typing::Mixed => self.live_mixed_parts(),
            _ if self.is_live_kana() => Some(KanaThenLiteral { kana: self.hiragana.clone(), literal: String::new() }),
            _ => None,
        }
    }

    fn sync_live_mixed(&mut self, converted: Option<KanaThenLiteral>) {
        let Some(KanaThenLiteral { kana, literal }) = self.live_mixed_parts() else {
            self.pin = None;
            self.reset_candidates();
            return;
        };
        let reused = converted.filter(|old| old.kana == kana).and_then(|old| swap_suffix(&self.reading.list, &old.literal, &literal));
        if let Some(list) = reused {
            self.reading.list = list;
            return;
        }
        self.pin = None;
        self.reset_candidates();
        let heads = self.convert_mixed("", &kana);
        self.reading.list = heads.into_iter().map(|c| Candidate { text: c.text + &literal, source: c.source }).collect();
    }

    fn resync_live_mixed(&mut self) {
        if matches!(self.stage, Stage::Editing) && self.unfold_acronym() {
            // 戻した打鍵は組み替えたときと同じなので、ふつうはもう一度組み替えられる。
            // `-` を重ねた打鍵 (PCyu-za--) は組み替えられず、打ったままの英字になる (切り替えずに Enter したときと同じ)。
            self.fold_acronym();
            self.sync_hiragana();
            self.typing = self.literal_typing();
            return;
        }
        if matches!(self.stage, Stage::Editing) && self.typing == Typing::Mixed && self.kana_then_literal().is_some() {
            let converted = self.live_mixed_kept();
            self.sync_live_mixed(converted);
        }
    }

    // 外来語の途中で英語と日本語に切ると、webusai が web + 雨際 になる。
    fn unfinished_loanword(&self, reading: &str) -> bool {
        reading.contains(['ぁ', 'ぃ', 'ぅ', 'ぇ', 'ぉ'])
            && self.engine.has_reading_prefix(reading)
            && !self.engine.has_reading(reading)
    }

    /// live 変換が表示を変換する長さの読みか。かなだけを数え、未確定のローマ字・記号・数字・長音は数えない。
    fn live_converts(&self, reading: &str) -> bool {
        self.live && reading.chars().filter(|&c| is_kana_letter(c)).count() > LIVE_MIN_KANA
    }

    /// 組成の先頭から始まる読み (略語の頭のあとの続きではない) について、live 変換が表示を変換する長さか。
    /// 確定済みの数字のすぐ後ろで 2 音節の読みは、エンジンが数字の後ろに助数詞を読んだとき (10 + にち = 日) だけ変換する。名詞 (3 + あさ) と語尾 (かも) は変換せず、1 音節 (か・や・は・つ) は数え方と助詞や並べる印を区別できないので変換しない。
    /// 確定した文節を頭に付けて変換するときは、その読みも数える (確定せずに続けて打ったのと同じ長さ)。
    fn live_converts_from_start(&self, reading: &str) -> bool {
        if !(self.live_converts(reading) || self.counter_after_digits(reading) || self.carried_converts(reading)
            || (self.live && self.engine.confident_short(self.reading.generation))) {
            return false;
        }
        // 「フィード馬」のような途中の当て字だけを避ける。「設定ファ」の先頭や「チェックで」は戻さない。
        match self.converted_first().and_then(|c| c.text.find(crate::kkc::elem::is_kanji)) {
            None | Some(0) => true,
            Some(_) => !self.unfinished_loanword(reading),
        }
    }

    /// 1 かなを一律に変換すると「今日は + に」が「二」になるため、直前の語と一語になる場合だけ許す。
    fn carried_converts(&self, reading: &str) -> bool {
        let typed = reading.chars().filter(|&c| is_kana_letter(c)).count();
        self.live && reading.chars().next().is_some_and(is_kana_letter) && typed + self.engine.carried_kana() > LIVE_MIN_KANA
            && (typed >= CARRIED_MIN_KANA || self.engine.completes_compound(self.reading.generation))
    }

    /// 数字のすぐ後ろの、数え方として変換する読みか。音節で数える (小さい ゃゅょ ぁぃぅぇぉ は前のかなと 1 つ): しゅ は 1 音節なので、語の途中 (3syuukann) で 3種 に変えない。
    fn counter_after_digits(&self, reading: &str) -> bool {
        self.live
            && Self::syllable_count(reading) > LIVE_MIN_SYLLABLES_AFTER_DIGITS
            && self.engine.counter_follows_digits(self.reading.generation)
    }

    /// かなの音節数。小さい かな (拗音・外来音の ゃゅょ ぁぃぅぇぉ ゎ) は前のかなに付くので数えない。
    fn syllable_count(reading: &str) -> usize {
        reading
            .chars()
            .filter(|&c| is_kana_letter(c) && !"ぁぃぅぇぉゃゅょゎァィゥェォャュョヮ".contains(c))
            .count()
    }

    /// live 変換でかなを入力中で、英語としては扱われていない。短い読みはひらがなのままなので含めない。
    fn is_live_kana(&self) -> bool {
        matches!(self.stage, Stage::Editing)
            && self.typing == Typing::Kana
            && self.live_converts_from_start(&self.hiragana)
            && self.shown_split().is_none()
            && !self.is_typing_english()
    }

    /// live 変換の Backspace が消す読みの文字数と、消したあとに固定する語列。
    /// 見えている最後の 1 文字に当たる読みを、固定した語と残りの第 1 候補の語列から決める。当てはまらなければ None。
    fn live_drop(&self) -> Option<(usize, Vec<(String, String)>)> {
        if !self.is_live_kana() {
            return None;
        }
        let mut words = self.pin.as_ref().map_or_else(Vec::new, |pin| pin.words.clone());
        let mut displayed = self.pin.as_ref().map_or_else(String::new, Pin::surface);
        if !self.rest().is_empty() {
            let first = self.reading.list.first()?;
            let rank = first.engine_rank()?;
            let rest_words = self.engine.words(self.reading.generation, rank.0)?;
            words.extend(rest_words.into_iter().map(|(surface, ruby)| (surface.replace('\u{1F}', ""), ruby)));
            displayed.push_str(&first.text);
        }
        let refs: Vec<(&str, &str)> = words.iter().map(|(surface, ruby)| (surface.as_str(), ruby.as_str())).collect();
        let dropped =
            live_backspace::drop_len(&refs, &self.hiragana, &displayed, |suffix, kanji| self.engine.has_kanji_reading(suffix, kanji))?;
        words.pop();
        words.extend(dropped.kept);
        Some((dropped.len, words))
    }

    /// 末尾の読みを 1 文字消す。区切りが空になったら外す。
    fn pop_reading_char(&mut self) {
        let Some(last) = self.segments.last_mut() else {
            return;
        };
        let emptied = match last {
            // `->` の `>` を消したら、元の長音に戻る。
            Segment::Kana { keys, kana } if keys == "->" && kana == "->" => {
                *keys = "-".to_string();
                *kana = "ー".to_string();
                false
            }
            Segment::Kana { keys, kana } => {
                kana.pop();
                *keys = kana.clone();
                kana.is_empty()
            }
            Segment::Literal(text) => {
                text.pop();
                text.is_empty()
            }
        };
        if emptied {
            self.segments.pop();
        }
    }

    pub fn backspace(&mut self) -> bool {
        if self.segments.is_empty() {
            return false;
        }
        self.split_origin = None;
        // 英字で見えている末尾は、裏のかな (ve → ゔぇ、ge → げ) でなく打鍵を 1 文字戻す。
        if self.is_kana_editing() && !self.has_romaji()
            && let Some(Segment::Kana { keys, .. }) = self.segments.last()
            && keys.len() > 1 && keys.bytes().all(|b| b.is_ascii_lowercase())
            && self.shown_split().is_some_and(|s| s.display().ends_with(keys))
        {
            self.romaji.set_buffer(&keys[..keys.len() - 1]);
            self.segments.pop();
            self.refresh();
            return true;
        }
        // 組み替えた略語を含む組成は、句読点を足して Typing::Kana に戻っていても、英字入力 (Literal / Mixed) として消し、打鍵のとおり判定し直す。
        let acronym = matches!(self.stage, Stage::Editing) && self.romaji.buffer().is_empty() && self.has_folded_acronym();
        // 略語のあとのかなは、打った小文字に戻してから 1 打鍵消し、もう一度判定する。
        // 大文字で始まる語 (Rust + で) は、小文字の英語分割と同じに、かなを 1 文字ずつ消す。
        let unfolded = self.acronym_run().is_some_and(|run| run.splits_as_acronym()) && self.unfold_acronym();
        let literal_typing = matches!(self.typing, Typing::Literal | Typing::Mixed);
        let was_literal = literal_typing || acronym;
        let converted = if literal_typing && (!unfolded || self.pin.is_some()) { self.live_mixed_kept() } else { None };
        // live 変換中は、見えている最後の 1 文字に当たる読みを消し、残りは見えているまま固定する。分からなければ 1 文字。
        let dropped = if acronym { None } else { self.live_drop() };
        let rest_was_empty = self.rest().is_empty();
        let popped = self.segments.last().and_then(|s| s.reading().chars().last());
        for _ in 0..dropped.as_ref().map_or(1, |(count, _)| *count) {
            self.pop_reading_char();
        }
        self.reform_symbol_after_digit();
        match dropped {
            Some((_, words)) => self.pin = (!words.is_empty()).then_some(Pin { words }),
            // 固定した語どうしが合わないときは固定を外す。残りの変換が合わないときは固定を保つ。
            None if rest_was_empty => self.pin = None,
            None => {}
        }
        // 英単語の部分を消しきったら、残ったかなは通常の組成に戻す。
        // 頭のあとに数字をかなとして打った組成は、数字が残る間はかなだけの組成と同じに、読みから作り直す (Mixed に戻すと、続きの小文字が打鍵のまま残る)。
        if was_literal && self.segments.iter().any(Segment::is_literal) && !self.kana_after_digit() {
            self.sync_hiragana();
            self.resync_after_backspace(acronym, popped, converted);
            self.typing = self.literal_typing();
        } else {
            self.thaw_failed_consonant();
            self.refresh();
        }
        true
    }

    /// 数字を消して、数字のあとの半角に戻していた `.` `,` `:` `/` `-` が末尾に残ったら、打ち直したときと同じ和文に戻す。
    fn reform_symbol_after_digit(&mut self) {
        let Some(last) = self.segments.len().checked_sub(1) else {
            return;
        };
        if !self.follows_digit(last) {
            return;
        }
        if let Segment::Kana { keys, kana } = &mut self.segments[last] {
            if DIGIT_SYMBOLS.contains(&keys.as_str()) && kana == keys {
                *kana = symbols::default_form(keys).unwrap_or(keys).to_string();
            }
        }
    }

    /// 英字の区切り (頭) のあとに、数字をかなの区切りとして打った組成か。打った数字のあとは、かなだけの組成と同じにローマ字をかなにする。
    pub fn kana_after_digit(&self) -> bool {
        let Some(head) = self.segments.iter().rposition(Segment::is_literal) else {
            return false;
        };
        self.segments[head + 1..].iter().any(Segment::is_digits)
    }

    /// Backspace のあと、英字入力の組成の候補列を作り直す。組み替え直せればそれを使い、組み替え済みの略語が残るなら見えている候補列から消した文字を除いて保つ
    /// (大文字・数字を足したあと、2 つ目の略語の組み替えを戻したあと)。どちらもできなければ、かなと英字の組成として変換し直す。
    fn resync_after_backspace(&mut self, acronym: bool, popped: Option<char>, converted: Option<KanaThenLiteral>) {
        if self.fold_acronym() {
            self.sync_hiragana();
            return;
        }
        let kept = (acronym && self.has_folded_acronym()).then_some(popped).flatten().and_then(|ch| swap_suffix(&self.reading.list, &ch.to_string(), ""));
        match kept {
            Some(list) => self.reading.list = list,
            None => self.sync_live_mixed(converted),
        }
    }

    /// 組成を捨てて空に戻す(何も確定しない)。
    pub fn discard(&mut self) {
        self.engine.cancel();
        self.clear();
    }

    /// 組成の状態を空に戻す。discard と commit の共通の後始末。
    fn clear(&mut self) {
        self.pin = None;
        self.segments.clear();
        self.split_origin = None;
        self.acronym_prefix = None;
        self.hyphen_folds.clear();
        self.split_memo.take();
        self.romaji.clear();
        self.hiragana.clear();
        self.reset_candidates();
        self.stage = Stage::Editing;
        self.typing = Typing::Empty;
        self.word_verdict = None;
    }

    pub fn revert(&mut self) {
        if self.phase() == Phase::Empty {
            return;
        }
        let kept = match std::mem::replace(&mut self.stage, Stage::Editing) {
            Stage::Selecting(s) => Some(s.list),
            Stage::Reverted { kept } | Stage::Transliterated { kept, .. } => kept,
            Stage::Editing => None,
        };
        self.unpin();
        // 英語分割でできた Mixed は、打った英字ではないので、分割前のかなの打鍵中に戻す (続きを打てば分割し直す)。
        if let Some((segments, pending)) = self.split_origin.take() {
            self.segments = segments;
            self.romaji.set_buffer(&pending);
            self.refresh();
            return;
        }
        // 英字入力 (Literal / Mixed) は局面を保って入力中に戻る。読みだけを表示する Reverted に入れるのはかなだけ。
        if matches!(self.typing, Typing::Literal | Typing::Mixed) {
            return;
        }
        self.leave_english();
        self.stage = Stage::Reverted { kept };
    }

    /// 候補一覧で選んでいる候補が、打鍵列そのままの英単語 (done, the) なら、その語。確定するとき「英語として選んだ」と見なして学習する。
    /// 英単語 (3 文字以上の辞書の語) だけに絞り、kazu や donewo のような読みの打ちかけは覚えない。
    /// かな混じり (Mixed) と、審判が決めた分 (Judged) は対象外 (Mixed は確定文字列が raw と一致しないので text == raw で外れる)。
    fn picked_english(&self) -> Option<String> {
        let Stage::Selecting(s) = &self.stage else {
            return None;
        };
        let raw = self.raw();
        let chosen = &s.list[s.cursor];
        let memorable = raw.len() >= 3 && raw.bytes().all(|b| b.is_ascii_lowercase()) && self.lexicon.is_english_word(&raw);
        (memorable && chosen.text == raw && chosen.engine_rank().is_none() && !self.is_verdict(&raw, Verdict::Judged)).then_some(raw)
    }

    /// 確定する。英語の記憶は実行せず、何を覚えるべきかを返すだけ。実行と可否の判定は Session が行う。
    pub fn commit(&mut self) -> Committed {
        let phase = self.phase();
        let text = self.commit_preview();
        let mut english = Vec::new();
        // 審判が英語と決めた分は学習しない (読みが見出しの語を、間違いごと固定しないため)。
        if phase == Phase::Dangling && !self.is_verdict(&self.raw(), Verdict::Judged) && !self.contextual_prefix(&text) {
            english.push(text.clone());
        }
        // 大文字で始まる語の候補から日本語を選んだときは、その綴りを英語として覚えない。
        let picked_japanese = self.typing == Typing::Literal && matches!(self.stage, Stage::Selecting(_)) && text != self.hiragana;
        if !picked_japanese {
            english.extend(self.segments.iter().filter(|s| s.is_literal()).map(|s| s.keys().to_string()));
        }
        let picked = self.picked_english();
        let tail = self.commit_tail(&text);
        self.clear();
        Committed { text, english, picked, tail }
    }

    /// 確定する文字列 `text` が、見えている engine の候補の語で終わるときの、その最後の文節 (`Tail`)。`clear` の前に呼ぶ (読みの世代が進む前に engine へ聞く)。
    /// 英字を含む組成で変換の世代と末尾が対応するのは、英単語の後ろの読みを変換したときと、英字全体をかなとして変換したとき。
    /// 末尾が一致するかは engine が表記で確かめる (未確定のローマ字や英字が続く確定、直前の変換と別の候補列は None)。
    /// 確定が語で終わらない (句読点・括弧・記号) ときも None: 次の文や文節は語の続きではなく、文頭から変換する。
    fn commit_tail(&self, text: &str) -> Option<Tail> {
        if !context::ends_with_word(text) || !self.live_split.is_empty() {
            return None;
        }
        let split = self.split_origin.is_some() || self.acronym_prefix.is_some();
        if !split && self.typing != Typing::Literal && self.segments.iter().any(Segment::is_literal) {
            return None;
        }
        let rank = match &self.stage {
            Stage::Selecting(s) => s.list[s.cursor].engine_rank(),
            Stage::Editing if self.live && split => self.converted_first().and_then(Candidate::engine_rank),
            Stage::Editing if self.typing == Typing::Kana && self.live_converts_from_start(&self.hiragana) => {
                self.converted_first().and_then(Candidate::engine_rank)
            }
            _ => None,
        }?;
        self.engine.committed_tail(self.reading.generation, rank.0, text)
    }

    /// Session が engine の文脈の設定と取り消しに使う。
    pub fn engine_mut(&mut self) -> &mut E {
        &mut self.engine
    }

}

mod candidates;

#[cfg(test)]
mod tests;
