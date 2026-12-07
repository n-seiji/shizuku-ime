#![forbid(unsafe_code)]

// english_split.rs - 英単語のあとに助詞などが続く打鍵列 (artifactni) を、英単語とかなに分ける。
// かなの単位に頼らず打鍵列を切り直す (artifactwo の two は とぉ ではなく t + を)。

use crate::romaji_converter::{RomajiConverter, UNITS};

/// 英単語の直後に来てよいかなの始まり。include の de や partner の ne を切らないよう、よく使う助詞などに限る。
const TAILS: &[&str] = &[
    "に", "を", "が", "は", "で", "と", "の", "も", "へ", "から", "まで", "より", "って", "する", "して",
    "した", "しま", "され", "させ", "でき",
];

/// 辞書の英単語を頭に使う最小の長さ (Composer::is_typing_english の MIN_LEN と同じ)。
const DICTIONARY_MIN_LEN: usize = 4;

/// 続きの先頭をカタカナ語の読みと見なす最小のかな数 (`starts_with_katakana_word`)。
const KATAKANA_WORD_MIN_KANA: usize = 3;

/// 開発用語のあとに続く名詞 (devkankyou の かんきょう) と見なす辞書の見出しの最小のかな数。短い見出し (かん, いち) は日本語の打ちかけと紛れる。
const NOUN_MIN_KANA: usize = 3;
/// 名詞と見なす見出しの最大のかな数。長い読みで辞書の問い合わせを増やさないための上限 (辞書の見出しはほぼこれより短い)。
const NOUN_MAX_KANA: usize = 10;

/// 変換できない子音の手前でかなが何単位続いたら、きれいな日本語の打ち間違いと見なして英語にしないか。
/// 辞書に無い頭を子音で終わる外来の綴りとして切るのも、これ未満のときだけ。`Composer::stray_consonant_is_english` と共有する。
pub const JAPANESE_RUN_MIN: usize = 4;

/// 複合語 (datasource) の各部分の最小の長さ。
const COMPOUND_PART_MIN: usize = 4;

/// 語のあとにそのまま付く活用・派生の語尾。
const SUFFIXES: [&str; 8] = ["s", "es", "d", "ed", "ing", "er", "ers", "ly"];

/// 語尾が付くときに語末が変わる形 (generate → generating, commit → committed) の語尾。
const STEM_CHANGING_SUFFIXES: [&str; 4] = ["ing", "ed", "er", "ers"];

/// 知られた語 (表の英語・開発用語の一覧・覚えた語) の最長の長さ。表の英語は 20 字 (buckminsterfullerene)、開発用語は 14 字 (infrastructure)、
/// 覚えた語は 24 字まで (`english_memory::is_memorable`)。データがこれを超えたらテストが落ちる。
pub const WORD_MAX_LEN: usize = 24;

const fn longest(list: &[&str]) -> usize {
    let mut max = 0;
    let mut i = 0;
    while i < list.len() {
        if list[i].len() > max {
            max = list[i].len();
        }
        i += 1;
    }
    max
}

/// 知られた語の形 (`is_known_form`) の最長の長さ: 語 2 つの複合語に語尾が付いた形 (活用形は語 1 つ + 語尾 + 重ねた子音 1 字で、これより短い)。
/// これより長い打鍵列は語の判定に問い合わせず、知られた形ではない。打鍵列全体を毎打鍵調べても、打鍵列が長くなるほど遅くならないようにする。
pub const KNOWN_FORM_MAX_LEN: usize = 2 * WORD_MAX_LEN + longest(&SUFFIXES);

/// 打鍵列 typed が、知られた語 (`is_known`) そのもの、その活用形・派生形、または知られた語 2 つの複合語か。
/// 活用形は `SUFFIXES` を付けた形と、語末の変わる形 (queries ← query, generating ← generate, committed ← commit)。
/// 複合語は各部分が 4 文字以上 (datasource, readonly, autocomplete) で、`SUFFIXES` が付いてもよい。
/// `Composer::stray_consonant_is_english` と `split` が共有する (かなが長く続いても英語として扱う語の判定)。
pub fn is_known_form(typed: &str, is_known: impl Fn(&str) -> bool) -> bool {
    // 知られた語の形は `KNOWN_FORM_MAX_LEN` 以下。長い打鍵列 (長い日本語) は、複合語・語尾の探索 (打鍵列の長さの 2 乗) に入らず否定する。
    if typed.len() > KNOWN_FORM_MAX_LEN {
        return false;
    }
    let compound = |word: &str| {
        (COMPOUND_PART_MIN..=word.len().saturating_sub(COMPOUND_PART_MIN))
            .any(|i| word.is_char_boundary(i) && is_known(&word[..i]) && is_known(&word[i..]))
    };
    let base = |word: &str| is_known(word) || compound(word);
    let doubled = |stem: &str| matches!(stem.as_bytes(), [.., x, y] if x == y && x.is_ascii_alphabetic()) && is_known(&stem[..stem.len() - 1]);
    base(typed)
        || SUFFIXES.iter().any(|end| typed.strip_suffix(end).is_some_and(base))
        || ["ies", "ied"].iter().any(|end| typed.strip_suffix(end).is_some_and(|stem| is_known(&format!("{stem}y"))))
        || STEM_CHANGING_SUFFIXES.iter().any(|end| {
            typed.strip_suffix(end).is_some_and(|stem| is_known(&format!("{stem}e")) || doubled(stem))
        })
}

/// 打鍵列 typed が、知られた語の形 (`is_known_form`) の頭に、`TAILS` の語の始まり (かな 1 つ分を含む途中まで) を打ちかけた形か。
/// 続きは、かなが `TAILS` の語で始まる (split が切る形) か、`TAILS` の語の途中のかな (か は から の途中) と 2 字以下の未確定のローマ字だけ。
/// 打ちかけの間 (commandka, commandkar) も、切れたあと (commandkara) と同じく英語の頭として扱うための判定。
pub fn is_known_form_with_tail(typed: &str, is_known: impl Fn(&str) -> bool) -> bool {
    // 頭は知られた語の形なので `KNOWN_FORM_MAX_LEN` 以下: 切る位置もそこまで。頭の判定 (頭だけで決まる) を、続き全体を読むローマ字変換 (`is_tail_start`) より先にする。
    let last = KNOWN_FORM_MAX_LEN.min(typed.len().saturating_sub(1));
    (2..=last).any(|i| typed.is_char_boundary(i) && is_known_form(&typed[..i], &is_known) && is_tail_start(&typed[i..]))
}

/// 名詞のあとによく続くが `TAILS` に無い語。ここでは切らない (確定は今までどおり打鍵のまま) が、
/// 知られた語のあとに続いても かな に戻さず英語の表示を保つ (commandnado を こっまんdなど にしない)。
const NOUN_FOLLOWERS: [&str; 12] = ["だ", "など", "なら", "なの", "なん", "みたい", "じゃ", "かも", "しか", "ばかり", "たち", "や"];

/// 続き rest が、`TAILS` か `NOUN_FOLLOWERS` の語で始まるかな、またはその語の途中までのかなと短い未確定のローマ字か。
fn is_tail_start(rest: &str) -> bool {
    let followers = || TAILS.iter().chain(NOUN_FOLLOWERS.iter());
    if !rest.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    let (units, pending) = convert(rest, false);
    if has_ascii(&units) {
        return false;
    }
    let mut prefix = String::new();
    if units.iter().any(|(_, kana)| {
        prefix.push_str(kana);
        followers().any(|tail| *tail == prefix)
    }) {
        return true;
    }
    pending.len() <= 2 && (prefix.is_empty() || followers().any(|tail| tail.len() > prefix.len() && tail.starts_with(&prefix)))
}

/// 助詞で始まらない続き (loginjinihiraku の じに…) を許すとき、頭に含まれているべき字。
/// 日本語のローマ字ではほぼ使わない (l, x は小文字かなだけ)。time + い (timei) のような日本語の打ち間違いを切らないための歯止め。
const FOREIGN_LETTERS: [char; 4] = ['l', 'q', 'v', 'x'];

/// 助詞で始まらない続きの打鍵に含まれていたら切らない字。続きが外来語の綴りの一部だと見なす。
const FOREIGN_TAIL_LETTERS: [char; 5] = ['l', 'q', 'v', 'x', 'c'];

/// 前のかなが i 段のとき (きょう, じゃ) に限り続けてよい小さいかな。
const YOUON: [char; 3] = ['ゃ', 'ゅ', 'ょ'];
const I_ROW: [char; 12] = ['き', 'し', 'ち', 'に', 'ひ', 'み', 'り', 'ぎ', 'じ', 'ぢ', 'び', 'ぴ'];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    pub head: String,
    /// かなの部分の (打鍵, かな) の組。
    pub tail: Vec<(String, String)>,
    /// かなの部分の未確定のローマ字。
    pub pending: String,
}

impl Split {
    /// かなの部分の読み (未確定のローマ字は含めない)。
    pub fn tail_kana(&self) -> String {
        self.tail.iter().map(|(_, kana)| kana.as_str()).collect()
    }

    pub fn display(&self) -> String {
        std::iter::once(self.head.as_str())
            .chain(self.tail.iter().map(|(_, kana)| kana.as_str()))
            .chain(std::iter::once(self.pending.as_str()))
            .collect()
    }
}

/// 打鍵列をかなにした (打鍵, かな) の組と、残ったローマ字。finished なら残りも確定する。
fn convert(raw: &str, finished: bool) -> (Vec<(String, String)>, String) {
    let mut conv = RomajiConverter::new();
    let mut units = Vec::new();
    let mut typed = String::new();
    for ch in raw.chars() {
        typed.push(ch);
        if let Some(kana) = conv.process_input(ch) {
            let carry = conv.buffer();
            let split = typed.strip_suffix(carry).map_or(typed.len(), str::len);
            let rest = typed.split_off(split);
            units.push((std::mem::replace(&mut typed, rest), kana));
        }
    }
    if let Some(kana) = finished.then(|| conv.flush()).flatten() {
        units.push((std::mem::take(&mut typed), kana));
    }
    (units, conv.buffer().to_string())
}

/// `convert` に `-` (長音 ー) を足したもの。`-` の手前の未確定のローマ字は、かなにしきれなければ (k-) ascii のまま残る。
fn convert_with_hyphen(raw: &str, finished: bool) -> (Vec<(String, String)>, String) {
    let mut units = Vec::new();
    let mut parts = raw.split('-').peekable();
    let mut pending = String::new();
    while let Some(part) = parts.next() {
        let last = parts.peek().is_none();
        let (mut chunk, rest) = convert(part, finished || !last);
        units.append(&mut chunk);
        if last {
            pending = rest;
        } else {
            units.push(("-".to_string(), "ー".to_string()));
        }
    }
    (units, pending)
}

fn has_ascii(units: &[(String, String)]) -> bool {
    units.iter().any(|(_, kana)| kana.chars().any(|c| c.is_ascii_alphabetic()))
}

/// 辞書の英単語を頭に使ってよいか。日本語の打ちかけと紛れないよう 4 文字以上で、かな読みが日本語の語なら使わない。
fn dictionary_head(head: &str, is_word: &impl Fn(&str) -> bool, is_japanese: &impl Fn(&str) -> bool) -> bool {
    head.len() >= DICTIONARY_MIN_LEN && is_word(head) && not_japanese(head, is_japanese)
}

/// 頭のかな読みが日本語の語でないか。かなにしきれない語 (commit の こっみt) は日本語の語になりえない。
fn not_japanese(head: &str, is_japanese: &impl Fn(&str) -> bool) -> bool {
    let (units, pending) = convert(head, true);
    let kana: String = units.iter().map(|(_, k)| k.as_str()).collect();
    has_ascii(&units) || !pending.is_empty() || !is_japanese(&kana)
}

/// かな c が前のかな prev のあとに来て、外来語の綴りの切れ端 (ぁぃぅぇぉゎ、i 段でないあとのゃゅょ) か。
fn foreign_kana(prev: Option<char>, c: char) -> bool {
    matches!(c, 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'ゎ') || (YOUON.contains(&c) && !prev.is_some_and(|p| I_ROW.contains(&p)))
}

/// 続きのかなが、外来語の綴りの切れ端ではなく日本語として自然か。ぁぃぅぇぉゎは含まず、ゃゅょは i 段のあとだけ。
fn natural_kana(tail: &[(String, String)]) -> bool {
    let mut prev = None;
    for c in tail.iter().flat_map(|(_, kana)| kana.chars()) {
        if foreign_kana(prev, c) {
            return false;
        }
        prev = Some(c);
    }
    true
}

/// 単位ごとのかな (kanas) の先頭から、ASCII のまま残った子音も外来語の切れ端 (ceiling の せいぃ) も含まない単位がいくつ続くか。
/// 打鍵がローマ字でない区切り (数字・記号) は呼ぶ側が渡さない。
pub fn clean_run<'a>(kanas: impl IntoIterator<Item = &'a str>) -> usize {
    let mut prev = None;
    let mut run = 0;
    for kana in kanas {
        for c in kana.chars() {
            if c.is_ascii_alphabetic() || foreign_kana(prev, c) {
                return run;
            }
            prev = Some(c);
        }
        run += 1;
    }
    run
}

/// 続きのかなの先頭が、辞書にあるカタカナ語の読み (ちぇっく → チェック, ふぁいる, ぺーじ) で、その読みに小さいかな (ぇ ぁ) が含まれ、残りが自然なかなか。
/// 読みは 3 かな以上に限る (ふぁ だけで語と見なさない)。辞書の問い合わせは `has_reading` と同じ (見出しがカタカナ語かどうかは見ない。小さいかなを含む読みは外来語だけ)。
fn starts_with_katakana_word(tail: &[(String, String)], is_reading: &impl Fn(&str) -> bool) -> bool {
    let mut prefix = String::new();
    for (n, (_, kana)) in tail.iter().enumerate() {
        prefix.push_str(kana);
        let unit = [(String::new(), prefix.clone())];
        if prefix.chars().count() >= KATAKANA_WORD_MIN_KANA && !natural_kana(&unit) && is_reading(&prefix) && natural_kana(&tail[n + 1..]) {
            return true;
        }
    }
    false
}

/// 続きのかなの先頭が `TAILS` の助詞か。
fn starts_with_particle(tail: &[(String, String)]) -> bool {
    let mut prefix = String::new();
    tail.iter().any(|(_, kana)| {
        prefix.push_str(kana);
        TAILS.contains(&prefix.as_str())
    })
}

/// 名詞が続けて並ぶ数の上限 (`starts_with_noun`)。
const MAX_NOUNS: usize = 2;

/// 続きのかなの先頭が、辞書の見出し (min かな以上) の名詞で、そのあとが何も無いか、助詞で始まる自然なかなか、さらに別の名詞 (2 かな以上) のどれかか。
/// 名詞は続けて `MAX_NOUNS` 個まで (devkankyoukouchiku → dev環境構築)。それより長い名詞だけの並びは分けない。続きが長くても辞書を引く回数がこれで抑えられる。
/// 見出しの前方一致だけでは足りない (かんきょ + う は名詞の途中なので使わない)。
/// 最初の名詞の打鍵がそれ自体英単語 (gitmain の main) なら名詞と見なさない (is_english_keys)。
fn starts_with_noun(tail: &[(String, String)], min: usize, is_reading: &impl Fn(&str) -> bool, is_english_keys: &impl Fn(&str) -> bool) -> bool {
    let mut chain = NounChain { tail, is_reading, ends: vec![None; tail.len()], memo: vec![[None; MAX_NOUNS]; tail.len()] };
    chain.noun_ends(0, min).into_iter().any(|e| {
        let keys: String = tail[..e].iter().map(|(keys, _)| keys.as_str()).collect();
        !is_english_keys(&keys) && chain.follows(e, MAX_NOUNS - 1)
    })
}

/// `starts_with_noun` の、位置ごとの名詞の終わりと判定の控え。
struct NounChain<'a, R> {
    tail: &'a [(String, String)],
    is_reading: &'a R,
    /// 位置から始まる 2 かな以上の名詞の終わりの位置。
    ends: Vec<Option<Vec<usize>>>,
    /// (位置, 残りの名詞の数 - 1) の `follows`。
    memo: Vec<[Option<bool>; MAX_NOUNS]>,
}

impl<R: Fn(&str) -> bool> NounChain<'_, R> {
    /// 位置 k から始まる名詞 (min かな以上、`NOUN_MAX_KANA` かなまでの見出し) の終わりの位置。
    fn noun_ends(&self, k: usize, min: usize) -> Vec<usize> {
        let (mut reading, mut count, mut ends) = (String::new(), 0, Vec::new());
        for (e, (_, kana)) in self.tail.iter().enumerate().skip(k) {
            reading.push_str(kana);
            count += kana.chars().count();
            if count > NOUN_MAX_KANA {
                break;
            }
            if count >= min && (self.is_reading)(&reading) {
                ends.push(e + 1);
            }
        }
        ends
    }

    /// tail[k..] が空か、助詞で始まる自然なかなか、あと left 個までの名詞のあとがまたそうなるか。
    fn follows(&mut self, k: usize, left: usize) -> bool {
        let rest = &self.tail[k..];
        if rest.is_empty() || (starts_with_particle(rest) && natural_kana(rest)) {
            return true;
        }
        if left == 0 {
            return false;
        }
        if let Some(known) = self.memo[k][left - 1] {
            return known;
        }
        let ends = match &self.ends[k] {
            Some(ends) => ends.clone(),
            None => self.noun_ends(k, 2),
        };
        self.ends[k] = Some(ends.clone());
        let found = ends.into_iter().any(|e| self.follows(e, left - 1));
        self.memo[k][left - 1] = Some(found);
        found
    }
}

/// `split_by` の掛け方。known_head_only なら、語として知られた頭 (開発用語、確定済み、辞書の英単語) の分け方だけを返し、
/// 語でない頭 (子音で終わる外来の綴り) と、助詞で始まらない続きを許す分け方 (l q v x を含む語) は試さない。
#[derive(Clone, Copy, Default)]
pub struct SplitMode {
    pub finished: bool,
    pub known_head_only: bool,
}

/// raw を 英単語 + 助詞などで始まるかな に分ける (`Composer::lowercase_split` が辞書を渡す)。分けられなければ None。
/// 英単語と見なすのは、全体がかなにしきれない (artifact の rt)、英語として確定したことのある語、
/// または辞書の英単語 (4 文字以上。merge, commit) のいずれか。
/// ただし、そのかな読みが日本語の語なら見なさない (made → まで)。辞書の英単語にも確定済みの語 (knows) にも掛ける
/// (done を英語で選んだ後でも donewo を done + を にしない)。かなにしきれない語 (git) は確定済みなら分ける。
/// 上の分け方で見つからず、全体がかなにしきれて、頭に l q v x を含む語 (login) のときに限り、助詞で始まらない続きでも分ける (loginjinihiraku → login + じに…)。
/// 同じ頭 (l q v x を含む語) なら、全体がかなにしきれなくても (null の l)、続きがカタカナ語の読み (3 かな以上で小さいかなを含む。ちぇっく, ふぁいる) で始まり、そのあとが自然なかななら分ける (nulltyekku → null + ちぇっく)。
/// 開発用語の一覧 (`is_dev_word`) の語は、長さやかな読みにかかわらず、続きが助詞などで始まるか、辞書の名詞 (3 かな以上の見出し。devkankyou → dev環境) で始まるなら頭にする (gitwo → gitを, tokenga → tokenが)。ただし打鍵全体のかなの先頭が、頭のかなより長い辞書の見出し になるなら (jointo = ジョイント, todonotumari) 頭にしない。
/// 全体がまだ英単語の途中 (informa) なら分けない。
/// 「全体がかなにしきれる」は、打ちかけ (finished でない) なら末尾の未確定ローマ字 (loginj の j) を含んでよい。
/// finished は Enter などで打ち終えたとき。途中なら末尾の未確定ローマ字を許す。
pub fn split_by(
    raw: &str,
    mode: SplitMode,
    knows: impl Fn(&str) -> bool,
    is_dictionary_word: impl Fn(&str) -> bool,
    is_word_prefix: impl Fn(&str) -> bool,
    is_japanese_reading: impl Fn(&str) -> bool,
    is_dev_word: impl Fn(&str) -> bool,
) -> Option<Split> {
    let SplitMode { finished, known_head_only } = mode;
    // 数字 (k8s) は開発用語の頭のときだけ通す。それ以外の分け方 (下の 2 つ) は小文字だけの打鍵に限る。
    if raw.len() < 3 || !is_typed_word(raw) {
        return None;
    }
    let letters_only = raw.bytes().all(|b| b.is_ascii_lowercase());
    let (whole, _) = convert(raw, finished);
    let foreign = has_ascii(&whole);
    // 名詞の打鍵そのものが英単語 (gitmain の main) なら、英単語の並びとして名詞にしない。
    let is_english_keys = |keys: &str| is_dev_word(keys) || knows(keys) || is_dictionary_word(keys);
    // noun_ok: 続きが助詞でなく辞書の名詞 (3 かな以上の見出し) で始まっていてもよい。開発用語の頭だけに許す。
    let split_at = |i: usize, noun_ok: bool| {
        let (head, rest) = raw.split_at(i);
        let (tail, pending) = convert(rest, finished);
        if has_ascii(&tail) || (finished && !pending.is_empty()) {
            return None;
        }
        let starts_with_tail = starts_with_particle(&tail);
        // 末尾の未確定の n は、Enter と同じに ん として判定する (てすとn は てすとん で、名詞のあとに続かない)。
        let settled = if pending == "n" { convert(rest, true).0 } else { tail.clone() };
        let starts_with_noun = noun_ok && starts_with_noun(&settled, NOUN_MIN_KANA, &is_japanese_reading, &is_english_keys);
        (starts_with_tail || starts_with_noun).then(|| Split { head: head.to_string(), tail, pending })
    };
    // 開発用語の一覧の語は、長さにも かな読みにもよらず頭にする (一覧は、読みが日常の日本語にならない語だけを入れる約束)。
    // ただし打鍵全体のかな (未確定の子音の手前まで) の先頭が、頭のかなより長い辞書の見出しになるなら (jointo = ジョイント, todonotumari = とどのつまり)、見出しをまたぐので頭にしない。
    // 見出しの前方一致 (とどが は とどがわ の先頭) までは見ない: todoga まで英語でなくなるため。打鍵の途中 (todono〜todonotumar) は todoの… で、見出しになった時点 (todonotumari) で日本語に戻る。
    // 全体のかなは 1 回だけ作り (打ちかけでも Enter でも同じ判定になるよう、未確定の n は ん として)、見出しになる長さを覚える。
    let whole_reading = std::cell::OnceCell::new();
    // 全体を確定まで変換した単位 (crosses_headword と clean_units が共有する)。
    let finished_units = std::cell::OnceCell::new();
    let crosses_headword = |head: &str| {
        // (単位の打鍵の始まる位置, その単位までのかなの数) の並びと、見出しになるかなの数。かなにならない単位 (未確定の子音) の手前まで。
        let (starts, headword_lens): &(Vec<(usize, usize)>, Vec<usize>) = whole_reading.get_or_init(|| {
            let units = finished_units.get_or_init(|| convert(raw, true).0);
            let (mut at, mut count, mut kana) = (0, 0, String::new());
            let mut starts = Vec::new();
            for (typed, k) in units.iter().take_while(|(_, k)| !k.chars().any(|c| c.is_ascii_alphabetic())) {
                kana.push_str(k);
                count += k.chars().count();
                starts.push((at, count));
                at += typed.len();
            }
            let lens = kana.char_indices().map(|(i, c)| i + c.len_utf8()).filter(|&end| is_japanese_reading(&kana[..end])).map(|end| kana[..end].chars().count()).collect();
            (starts, lens)
        });
        // 頭の打鍵に掛かる単位までが頭のかな (gitwo の two は t が頭にも掛かるので、ぎとぉ までが頭)。
        let head_len = starts.iter().take_while(|(at, _)| *at < head.len()).last().map_or(0, |(_, count)| *count);
        headword_lens.iter().any(|&n| n > head_len)
    };
    // 全体の変換で、かな 1 つ分 (と 1 つの英字) の打鍵が終わる位置。名詞が続く分け方は、日本語の音の途中 (dom|ineito は み の途中) では切らない。
    let unit_ends: Vec<usize> = whole
        .iter()
        .scan(0, |end, (typed, _)| {
            *end += typed.len();
            Some(*end)
        })
        .collect();
    let dev_head = |head: &str| is_dev_word(head) && !crosses_headword(head);
    // 確定済みの語・辞書の英単語の頭も、打鍵全体のかなの先頭が頭より長い見出しになるなら頭にしない (meritto = メリット、merit + と にしない)。
    let is_word = |head: &str| {
        dev_head(head)
            || (((knows(head) && not_japanese(head, &is_japanese_reading)) || dictionary_head(head, &is_dictionary_word, &is_japanese_reading))
                && !crosses_headword(head))
    };
    // 助詞で始まらない続きを許す分け方。外来語の綴りらしい頭と、日本語として自然な続きだけに絞る。
    // 打ちかけの未確定ローマ字 (loginj の j) は、かなにしきれない印にしない。
    // 全体の変換で かな 1 つ分の途中 (leann の lean|n は ん=nn の内側) になる位置では切らない。
    // 全体がかなにしきれない (null の l が ASCII のまま残る) ときは foreign で、続きがカタカナ語で始まる場合 (nulltyekku → null + チェック) に限る。
    let relaxed_at = |boundaries: &[usize], i: usize| {
        let (head, rest) = raw.split_at(i);
        if !boundaries.contains(&i) || !head.contains(FOREIGN_LETTERS) || rest.contains(FOREIGN_TAIL_LETTERS) {
            return None;
        }
        let word = (knows(head) && head.len() >= DICTIONARY_MIN_LEN && not_japanese(head, &is_japanese_reading))
            || dictionary_head(head, &is_dictionary_word, &is_japanese_reading);
        if !word {
            return None;
        }
        let (tail, pending) = convert(rest, finished);
        let has_unit = !tail.is_empty() || !pending.is_empty();
        if has_ascii(&tail) || (finished && !pending.is_empty()) || !has_unit {
            return None;
        }
        // 続きの打鍵そのものが英単語 (fire, fan) やその前方一致なら、カタカナ語として切らない。末尾の未確定の n は、Enter と同じに ん として判定する。
        let katakana_word = !(is_dictionary_word(rest) || is_word_prefix(rest)) && {
            let settled = if pending == "n" { convert(rest, true).0 } else { tail.clone() };
            starts_with_katakana_word(&settled, &is_japanese_reading)
        };
        if !(katakana_word || (!foreign && natural_kana(&tail))) {
            return None;
        }
        Some(Split { head: head.to_string(), tail, pending })
    };
    let relaxed = || {
        if !raw.contains(FOREIGN_LETTERS) || is_word_prefix(raw) || knows(raw) {
            return None;
        }
        let boundaries: Vec<usize> = whole
            .iter()
            .scan(0, |end, (typed, _)| {
                *end += typed.len();
                Some(*end)
            })
            .collect();
        (2..raw.len()).rev().find_map(|i| relaxed_at(&boundaries, i))
    };
    // 知られた語の形 (parameters, deployed, datasource)。かなが長く続く頭でも、打ち間違いでなく英語の頭として切る。
    let known_form = |head: &str| is_known_form(head, |w| knows(w) || is_dev_word(w) || (w.len() >= DICTIONARY_MIN_LEN && is_dictionary_word(w)));
    // 先頭から数えた、ローマ字からかなになった単位の終わりの位置 (clean_run まで)。頭の手前のかなが何単位続くかの数え直しをしない。
    let clean_ends = std::cell::OnceCell::new();
    let clean_units = |i: usize| {
        let ends: &Vec<usize> = clean_ends.get_or_init(|| {
            let units = finished_units.get_or_init(|| convert(raw, true).0);
            let run = clean_run(units.iter().map(|(_, kana)| kana.as_str()));
            units.iter().take(run).scan(0, |end, (typed, _)| {
                *end += typed.len();
                Some(*end)
            }).collect()
        });
        ends.iter().take_while(|&&end| end <= i).count()
    };
    // 語と分かる頭を先に、長い順で試す。語でない頭 (子音で終わる外来の綴り) は短い順で試す。長い順だと
    // artifactwokousinnsite を artifactwokousinn + して と切ってしまうため。
    (2..raw.len())
        .rev()
        .find_map(|i| is_word(&raw[..i]).then(|| split_at(i, dev_head(&raw[..i]) && unit_ends.contains(&i))).flatten())
        .or_else(|| {
            if known_head_only {
                return None;
            }
            (2..raw.len()).find_map(|i| {
                let consonant_end = !raw[..i].ends_with(['a', 'i', 'u', 'e', 'o']);
                (letters_only && consonant_end && foreign && (clean_units(i) < JAPANESE_RUN_MIN || known_form(&raw[..i]))).then(|| split_at(i, false)).flatten()
            })
        })
        .or_else(|| (letters_only && !known_head_only).then(relaxed).flatten())
}

/// 英単語の頭になりうる打鍵か。小文字で始まり、小文字・数字 (k8s) だけ。
fn is_typed_word(raw: &str) -> bool {
    raw.bytes().next().is_some_and(|b| b.is_ascii_lowercase()) && raw.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// 続き全体がこのかなのとき、英単語の綴りでもある (でも demo, まで made, して site) 続きは略語のあとの助詞として分ける。
/// `TAILS` のうち 1 かなの助詞と から まで より って する して した に、短い助詞の組み合わせ (でも とか とも では にも とは のは のも のが のを のに へは へも) を足したもの
/// (`TAILS` の しま / され / させ / でき は含まない)。ので (node) は PCnode / XMLnode と紛れるので入れない。
const PARTICLES: &[&str] = &[
    "に", "を", "が", "は", "で", "と", "の", "も", "へ", "から", "まで", "より", "って", "する", "して", "した", "でも", "とか", "とも", "では",
    "には", "にも", "とは", "のは", "のも", "のが", "のを", "のに", "へは", "へも",
];

/// かなの組 tail が余りなく (pending なし) `PARTICLES` の語になるか。
fn is_particle(tail: &[(String, String)], pending: &str) -> bool {
    let whole: String = tail.iter().map(|(_, kana)| kana.as_str()).collect();
    pending.is_empty() && PARTICLES.contains(&whole.as_str())
}

/// 打鍵 raw が全部かなになり、そのかな全体が `PARTICLES` の語か。
fn stem_is_particle(raw: &str) -> bool {
    let (tail, pending) = convert(raw, false);
    !has_ascii(&tail) && is_particle(&tail, &pending)
}

/// 打鍵 raw が英単語の途中か、その活用・複数形 (encoded, tokens) の語幹が英単語の途中か。
fn looks_english(raw: &str, is_english_prefix: &impl Fn(&str) -> bool) -> bool {
    is_english_prefix(raw) || ["ed", "d", "es", "s", "ing"].iter().any(|suffix| raw.strip_suffix(suffix).is_some_and(|stem| stem.len() >= 3 && is_english_prefix(stem)))
}

/// 略語として扱う頭か。大文字で始まり、大文字と数字だけで 2 文字以上 (URL, PC, G7, MP3, UTF8, H2O)。大文字 1 文字 (X, T)、数字で始まるもの (4K, 3D)、小文字まじり (IPv6, Web3) は含めない。
/// 小文字まじりの語は `is_versioned_word`、数字のあとの単位は `is_unit_head` が頭にする。
pub fn is_acronym(head: &str) -> bool {
    head.len() >= 2 && head.bytes().next().is_some_and(|b| b.is_ascii_uppercase()) && head.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// 数字を含む、大文字で始まる英数字の語の頭か (Vue3, IPv6, Windows11, OAuth2, K8s)。大文字と数字だけの語 (G7) は `is_acronym` が先に取る。
/// 英字だけの語 (Rust) と違い、数字が語の終わりを示すので、続く小文字の打鍵との境目が決まる (知られた語かは `Composer::knows_versioned_head` が見る)。
pub fn is_versioned_word(head: &str) -> bool {
    head.bytes().next().is_some_and(|b| b.is_ascii_uppercase()) && head.bytes().all(|b| b.is_ascii_alphanumeric()) && head.bytes().any(|b| b.is_ascii_digit())
}

/// 数字のあとの単位の頭か。大文字 1 文字 (K, W)、または小文字にすると単位の表 (`UNITS`) の語になる英字の語 (GB, Hz)。
/// 数字の直後 (`Composer::acronym_run` が確かめる) でなければ頭にしない。
pub fn is_unit_head(head: &str) -> bool {
    head.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
        && head.bytes().all(|b| b.is_ascii_alphabetic())
        && (head.len() == 1 || UNITS.contains(&head.to_ascii_lowercase().as_str()))
}

/// 最長の単位 (kcal) の長さ。`unit_tail_len` の探索の上限。
const UNIT_MAX_LEN: usize = longest(&UNITS);

/// 数字のあとの大文字の頭 head (H) に続く小文字の打鍵 tail_raw の先頭が、頭と合わせて単位の表の語 (hz) になるなら、頭に足す長さ。ならなければ 0。
/// 最も長い単位を取る。単位の続きの文字は、助詞の始まりになる文字 (pt の t) もあるので、数字のあとの大文字の直後に限って見る。
pub fn unit_tail_len(head: &str, tail_raw: &str) -> usize {
    if !head.bytes().all(|b| b.is_ascii_uppercase()) || head.is_empty() {
        return 0;
    }
    (1..=tail_raw.len().min(UNIT_MAX_LEN)).rev().find(|&n| tail_raw.is_char_boundary(n) && UNITS.contains(&(head.to_ascii_lowercase() + &tail_raw[..n]).as_str())).unwrap_or(0)
}

/// 大文字で始まる英字だけの語の頭か (Rust, GitHub)。大文字 1 文字 (組み替える前の R) も含む。
pub fn is_capitalized(head: &str) -> bool {
    head.bytes().next().is_some_and(|b| b.is_ascii_uppercase()) && head.bytes().all(|b| b.is_ascii_alphabetic())
}

/// 大文字だけの略語 head のあとに小文字の続き tail_raw が打たれたとき、略語 + かな に分ける。分けられなければ None。
/// head は略語、数字を含む大文字始まりの語 (Vue3)、数字の直後 (after_number) の単位 (K, GB, Hz)。
/// 続きが助詞など (`TAILS`) で始まり、最後まで全部かなにしきれるときに限る。打ちかけの未確定ローマ字 (urlmok の k) は、小文字の英単語 + 助詞と同じに残して表示する (n だけは ん)。
/// 歯止め: 続き全体が英単語なら切らない (PCmode の mode, XMLnode の node)。略語を小文字にした全体が英単語のときも切らない (NOde。こちらは助詞でも優先しない)。
/// `is_english` は英単語か (`Composer::is_english_word_raw` と同じ基準)。ただし続きが余りなくかなになり、そのかな全体が `PARTICLES` の語なら、続きが英単語でも分ける (PCdemo → PCでも, PCmade → PCまで)。
pub fn split_acronym(
    head: &str,
    tail_raw: &str,
    after_number: bool,
    is_english: impl Fn(&str) -> bool,
    is_japanese_reading: impl Fn(&str) -> bool,
    is_english_keys: impl Fn(&str) -> bool,
    is_english_prefix: impl Fn(&str) -> bool,
    is_english_with_particle: impl Fn(&str) -> bool,
) -> Option<Split> {
    if !(is_acronym(head) || is_versioned_word(head) || (after_number && is_unit_head(head))) || tail_raw.is_empty() || !tail_raw.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') {
        return None;
    }
    // `-` は長音として読み、続きが辞書の名詞のときだけ分ける (PCyu-za- → PCユーザー)。続きの先頭の `-` (URL-encoded)、`-` の連続 (--) は分けない。
    let hyphen = tail_raw.contains('-');
    if hyphen && (tail_raw.starts_with('-') || tail_raw.contains("--")) {
        return None;
    }
    let (mut tail, mut pending) = convert_with_hyphen(tail_raw, false);
    if pending == "n" {
        // 末尾の n だけは、確定で ん になる (小文字の英語分割と同じ)。
        (tail, pending) = convert_with_hyphen(tail_raw, true);
    }
    if has_ascii(&tail) {
        return None;
    }
    // や は略語のあとの助詞だけに足す (小文字の英単語のあとでは playa, papaya のような語と紛れる)。
    // 数字のあとの大文字 1 文字 (4K の K) の頭は、続く語の頭の 1 文字とも読める (3Winga の W + いんが、3Gitto の G + いっと) ので、助詞で始まるときだけ分ける。名詞では分けない。
    if head.len() == 1 && !starts_with_particle(&tail) {
        return None;
    }
    let starts_with_tail = starts_with_particle(&tail) || tail.first().is_some_and(|(_, kana)| kana == "や");
    // 助詞で始まらなくても、続きが辞書の名詞 (3 かな以上の見出し) で始まるなら分ける (PRsakusei → PR作成)。開発用語の頭の名詞 (devkankyou) と同じ規則。
    // 末尾の未確定の n は ん として判定する (`split` と同じ)。
    // `-` を含む続きは、助詞で始まっていても名詞として読めるときだけ分ける (de-ta は データ、でー ではない)。
    if !starts_with_tail || hyphen {
        let settled = if pending == "n" { convert_with_hyphen(tail_raw, true).0 } else { tail.clone() };
        if !starts_with_noun(&settled, NOUN_MIN_KANA, &is_japanese_reading, &is_english_keys) {
            return None;
        }
        // 続きが英単語の綴りの途中 (URLencode の encode は encoder の途中、config は configure の途中) なら、名詞と助詞に読めても切らない。
        // 続きが「英単語 + 助詞」に分けられるとき (URLsessionwo) も切らない: 略語のあとの英単語は、打鍵のままにする。
        if looks_english(tail_raw, &is_english_prefix) || is_english_with_particle(tail_raw) {
            return None;
        }
    }
    // `-` を打った続きが英語のハイフン語 (re-do, re-run, game-changer) なら、読みが名詞になっても切らない。
    // `-` を除いた打鍵が英単語 (または英単語 + 助詞)、または最初の `-` までが 4 文字以上の英単語のとき。短い語 (me, no, so) は、me-ru (メール) のような読みと紛れるので見ない。
    if hyphen {
        let joined: String = tail_raw.split('-').collect();
        let first = tail_raw.split('-').next().unwrap_or_default();
        let english = |w: &str| is_english(w) || is_english_keys(w);
        // 英単語 (4 文字以上) + 助詞 (redowo, rerunwo)。
        let word_then_particle = (4..joined.len()).filter(|&i| joined.is_char_boundary(i) && english(&joined[..i])).any(|i| starts_with_particle(&convert(&joined[i..], true).0));
        if english(&joined) || is_english_with_particle(&joined) || word_then_particle || (first.len() >= 4 && english(first)) {
            return None;
        }
    }
    let particle = is_particle(&tail, &pending);
    // 続き全体が英単語、またはその複数形 (modes, tokens) なら切らない。ただし語幹のかなが助詞 (demos の demo) なら複数形とは見なさない。
    let plural = tail_raw.strip_suffix('s').is_some_and(|stem| is_english(stem) && !stem_is_particle(stem));
    let word = is_english(tail_raw) || plural;
    if is_english(&(head.to_ascii_lowercase() + tail_raw)) || (!particle && word) {
        return None;
    }
    Some(Split { head: head.to_string(), tail, pending })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(
        raw: &str,
        finished: bool,
        knows: impl Fn(&str) -> bool,
        is_dictionary_word: impl Fn(&str) -> bool,
        is_word_prefix: impl Fn(&str) -> bool,
        is_japanese_reading: impl Fn(&str) -> bool,
        is_dev_word: impl Fn(&str) -> bool,
    ) -> Option<Split> {
        split_by(raw, SplitMode { finished, known_head_only: false }, knows, is_dictionary_word, is_word_prefix, is_japanese_reading, is_dev_word)
    }

    fn shown(raw: &str) -> Option<String> {
        split(raw, false, |_| false, |_| false, |_| false, |_| false, |_| false).map(|s| s.display())
    }

    #[test]
    fn 英単語のあとの助詞をかなにする() {
        assert_eq!(shown("artifactni").as_deref(), Some("artifactに"));
        assert_eq!(shown("artifactwotsukau").as_deref(), Some("artifactをつかう"));
        assert_eq!(shown("artifactnisuru").as_deref(), Some("artifactにする"));
    }

    #[test]
    fn 助詞のあとに長い日本語が続いても英単語の直後で分ける() {
        assert_eq!(shown("artifactwokousinnsite").as_deref(), Some("artifactをこうしんして"));
        assert_eq!(dict_split("artifactwokousinnsite", &["artifact"], &[]).as_deref(), Some("artifactをこうしんして"));
        assert_eq!(shown("githubwokousinnsite").as_deref(), Some("githubをこうしんして"));
    }

    #[test]
    fn 途中のローマ字は残して表示する() {
        assert_eq!(shown("artifactnis").as_deref(), Some("artifactにs"));
    }

    #[test]
    fn 打ち終えたら残りのローマ字が変換できないものは分けない() {
        assert_eq!(split("artifactnish", true, |_| false, |_| false, |_| false, |_| false, |_| false), None);
        let done = split("artifactnin", true, |_| false, |_| false, |_| false, |_| false, |_| false).unwrap();
        assert_eq!(done.display(), "artifactにん");
    }

    #[test]
    fn 英単語の中の音は助詞と見なさない() {
        assert_eq!(shown("include"), None);
        assert_eq!(shown("partner"), None);
        assert_eq!(shown("standard"), None);
    }

    #[test]
    fn かなにしきれる日本語は分けない() {
        assert_eq!(shown("kitto"), None);
        assert_eq!(shown("kantanni"), None);
        assert_eq!(shown("kyouhaishaniiku"), None);
    }

    #[test]
    fn 打ちかけの子音があっても日本語は分けない() {
        assert_eq!(shown("saikinnhaz"), None);
        assert_eq!(shown("sakihodohanasitakenndesug"), None);
        assert_eq!(shown("kittok"), None);
    }

    #[test]
    fn かなが_4_単位以上続いたあとの子音で終わる語は辞書に無くても英単語の頭にしない() {
        assert_eq!(shown("kyouhaiitenkidesuneksdesu"), None);
        assert_eq!(shown("hogehogehoeksdesu"), None);
        // 4 単位に満たなければ今までどおり分ける。
        assert_eq!(shown("hogeksdesu").as_deref(), Some("hogeksです"));
    }

    const KNOWN: [&str; 14] = [
        "maintain", "repository", "query", "generate", "rebase", "commit", "run", "data", "source", "read", "only", "auto", "complete", "git",
    ];

    fn known_form(typed: &str) -> bool {
        is_known_form(typed, |w| KNOWN.contains(&w))
    }

    #[test]
    fn 知られた語とその活用形と複合語は知られた形と見なす() {
        for typed in [
            "gits", "maintainers", "maintaining", "maintained", "maintainer", "repositories", "queries", "queried",
            "generating", "generated", "rebasing", "rebaser",
            "committed", "committing", "committer", "running",
            "datasource", "readonly", "autocomplete", "datasources", "autocompleted",
        ] {
            assert!(known_form(typed), "{typed}");
        }
    }

    #[test]
    fn 知られた語に見えない打鍵列は知られた形と見なさない() {
        for typed in ["", "s", "hogehogehoeks", "kyouhaiitenkidesuneks", "gitx", "gitsx", "datax", "dataso", "queryies", "ing", "ies"] {
            assert!(!known_form(typed), "{typed}");
        }
        // 複合語の部分は 4 文字以上 (git + read は 3 文字の git があるので対象外)。
        assert!(!known_form("gitread"));
    }

    /// 問い合わせの回数と、問い合わせた語のいちばん長い長さを数える語の判定。
    struct Counting {
        calls: std::cell::Cell<usize>,
        longest: std::cell::Cell<usize>,
    }

    impl Counting {
        fn new() -> Self {
            Self { calls: std::cell::Cell::new(0), longest: std::cell::Cell::new(0) }
        }
        fn ask(&self, word: &str) -> bool {
            self.calls.set(self.calls.get() + 1);
            self.longest.set(self.longest.get().max(word.len()));
            false
        }
    }

    #[test]
    fn 知られた語の形の上限より長い打鍵列は_語の判定に問い合わせずに否定する() {
        let too_long = "a".repeat(KNOWN_FORM_MAX_LEN + 1);
        assert!(!is_known_form(&too_long, |_| panic!("語の判定に問い合わせてはいけない")));
        // 上限ちょうどは問い合わせる (複合語の頭の部分を引く)。
        let counting = Counting::new();
        assert!(!is_known_form(&"a".repeat(KNOWN_FORM_MAX_LEN), |w| counting.ask(w)));
        assert!(counting.calls.get() > 0);
    }

    #[test]
    fn 知られた語の形の上限は_最長の語2つの複合語に最長の語尾が付いた形まで通す() {
        let (a, b) = ("a".repeat(WORD_MAX_LEN), "b".repeat(WORD_MAX_LEN));
        let typed = format!("{a}{b}ers");
        assert_eq!(typed.len(), KNOWN_FORM_MAX_LEN);
        assert!(is_known_form(&typed, |w| w == a || w == b));
        assert!(!is_known_form(&format!("{typed}s"), |w| w == a || w == b));
    }

    #[test]
    fn 知られた語の形の問い合わせは_打鍵列が長くなっても増えず_上限より長い語を引かない() {
        let phrase = "kyouhaiitenkidesune";
        let counted = |len: usize| {
            let counting = Counting::new();
            let typed: String = phrase.repeat(len / phrase.len() + 1).chars().take(len).collect();
            assert!(!is_known_form_with_tail(&typed, |w| counting.ask(w)), "len {len}");
            assert!(!is_known_form(&typed, |w| counting.ask(w)), "len {len}");
            assert!(counting.longest.get() <= KNOWN_FORM_MAX_LEN, "len {len}: {}", counting.longest.get());
            counting.calls.get()
        };
        let at_cap = counted(KNOWN_FORM_MAX_LEN + 2);
        assert!(at_cap > 0);
        for len in [200, 1000, 5000] {
            assert_eq!(counted(len), at_cap, "len {len}");
        }
    }

    #[test]
    fn 知られた語の形の上限は_表と開発用語の一覧と覚える語の最長以上() {
        let table = crate::loanword::parse(include_str!("../resources/loanwords.tsv"));
        let longest_table = crate::loanword::words(&table).into_iter().map(str::len).max().unwrap_or(0);
        let longest_dev = crate::loanword::parse_words(include_str!("../resources/dev_words.txt")).iter().map(String::len).max().unwrap_or(0);
        assert!(longest_table > 0 && longest_dev > 0, "データが読めていない");
        assert!(longest_table.max(longest_dev) <= WORD_MAX_LEN, "table {longest_table} dev {longest_dev}");
        assert!(crate::english_memory::is_memorable(&"a".repeat(WORD_MAX_LEN)));
        assert!(!crate::english_memory::is_memorable(&"a".repeat(WORD_MAX_LEN + 1)));
        assert_eq!(longest(&SUFFIXES), 3);
    }

    #[test]
    fn かなの単位は_ascii_のまま残ったかなと外来語の切れ端の手前まで数える() {
        let clean_units = |raw: &str| clean_run(convert(raw, true).0.iter().map(|(_, kana)| kana.as_str()));
        assert_eq!(clean_units("hogehogehoeks"), 6);
        assert_eq!(clean_units("kyouhaiitenki"), 8);
        assert_eq!(clean_units("hogeks"), 2);
        assert_eq!(clean_units("ceilingfan"), 2, "せい の次の ぃ で止まる");
        assert_eq!(clean_units("katta"), 3, "kat の っ も 1 単位");
    }

    #[test]
    fn 英語として確定したことのある語は母音で終わっても詰まりがなくても分ける() {
        assert_eq!(split("mergeni", false, |w| w == "merge", |_| false, |_| false, |_| false, |_| false).map(|s| s.display()).as_deref(), Some("mergeに"));
        assert_eq!(split("openni", false, |w| w == "open", |_| false, |_| false, |_| false, |_| false).map(|s| s.display()).as_deref(), Some("openに"));
        assert_eq!(split("openni", false, |_| false, |_| false, |_| false, |_| false, |_| false), None);
    }

    fn dict_split(raw: &str, words: &[&str], japanese: &[&str]) -> Option<String> {
        split(raw, false, |_| false, |w| words.contains(&w), |_| false, |k| japanese.contains(&k), |_| false).map(|s| s.display())
    }

    #[test]
    fn 辞書の英単語は母音で終わっても助詞の前で分ける() {
        assert_eq!(dict_split("mergesite", &["merge"], &[]).as_deref(), Some("mergeして"));
        assert_eq!(dict_split("mergeshite", &["merge"], &[]).as_deref(), Some("mergeして"));
        assert_eq!(dict_split("mergeni", &["merge"], &[]).as_deref(), Some("mergeに"));
    }

    #[test]
    fn 辞書の英単語でも読みが日本語の語なら分けない() {
        assert_eq!(dict_split("madeni", &["made"], &["まで"]), None);
        assert_eq!(dict_split("madeni", &["made"], &[]).as_deref(), Some("madeに"));
    }

    /// 開発用語の一覧が words のとき (見出しは じょいんと、とどのつまり だけ) の分けた表示。
    fn dev_split(raw: &str, words: &[&str]) -> Option<String> {
        const READINGS: [&str; 2] = ["じょいんと", "とどのつまり"];
        split(raw, false, |_| false, |_| false, |_| false, |k| READINGS.contains(&k), |w| words.contains(&w)).map(|s| s.display())
    }

    #[test]
    fn 開発用語は3文字でも読みが日本語の語でも英語の頭にする() {
        assert_eq!(dev_split("gitwo", &["git"]).as_deref(), Some("gitを"));
        assert_eq!(dev_split("tokenga", &["token"]).as_deref(), Some("tokenが"));
        assert_eq!(dev_split("apiwo", &["api"]).as_deref(), Some("apiを"));
        assert_eq!(dev_split("jirasite", &["jira"]).as_deref(), Some("jiraして"));
        assert_eq!(dev_split("uvwo", &["uv"]).as_deref(), Some("uvを"));
        // 打鍵全体のかな読みが見出しなら (ジョイント) 頭にしない。
        assert_eq!(dev_split("jointo", &["join"]), None);
        // 見出しをまたぐ切り方もしない (ジョイント + マット、とどのつまり の途中)。
        assert_eq!(dev_split("jointowo", &["join"]), None);
        assert_eq!(dev_split("jointoha", &["join"]), None);
        assert_eq!(dev_split("jointosuru", &["join"]), None);
        assert_eq!(dev_split("todonotumari", &["todo"]), None);
        // 見出しになるまで (todono〜todonotumar) は英語の頭のまま。見出しの前方一致までは見ない (todoga の とどが は とどがわ の先頭)。
        assert_eq!(dev_split("todonotuma", &["todo"]).as_deref(), Some("todoのつま"));
        assert_eq!(dev_split("todonotumar", &["todo"]).as_deref(), Some("todoのつまr"));
        assert_eq!(dev_split("todonotumarinokoto", &["todo"]), None);
        // 頭のかなと同じ長さまでの見出し (とど) では止めない。
        assert_eq!(dev_split("todowo", &["todo"]).as_deref(), Some("todoを"));
        assert_eq!(dev_split("todoga", &["todo"]).as_deref(), Some("todoが"));
    }

    #[test]
    fn 一覧の語すべてが助詞の前で英語の頭になる() {
        let words = crate::loanword::parse_words(include_str!("../resources/dev_words.txt"));
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        assert!(words.len() > 300 && words.contains(&"main"));
        for w in &words {
            for (tail, kana) in [("wo", "を"), ("ga", "が"), ("de", "で"), ("nisuru", "にする")] {
                for finished in [false, true] {
                    // 打鍵全体は見出しでなく、辞書の英単語でも覚えた語でもなくても分ける。
                    let s = split(&format!("{w}{tail}"), finished, |_| false, |_| false, |_| false, |_| false, |x| words.contains(&x));
                    assert_eq!(s.map(|s| s.display()), Some(format!("{w}{kana}")), "{w}{tail} finished={finished}");
                }
            }
        }
    }

    /// 開発用語の一覧が words、辞書の見出しが headwords のときの分けた表示 (打ちかけ)。
    fn noun_split(raw: &str, words: &[&str], headwords: &[&str]) -> Option<String> {
        split(raw, false, |_| false, |_| false, |_| false, |k| headwords.contains(&k), |w| words.contains(&w)).map(|s| s.display())
    }

    #[test]
    fn 名詞の並びが長くても辞書の問い合わせは続く名詞の数と長さの上限で抑えられる() {
        // api + しすてむ x 40: 名詞の切り方を全部たどると指数時間になる (しすてむ は し|すてむ, しす|てむ ... と切れる)。
        let nouns = ["しすてむ", "しす", "てむ", "すて"];
        let calls = std::cell::Cell::new(0usize);
        let is_reading = |k: &str| {
            calls.set(calls.get() + 1);
            nouns.contains(&k)
        };
        // 最後の ず が名詞にも助詞にもならないので、どの切り方も失敗する (全部たどる)。
        let raw = format!("api{}zu", "sisutemu".repeat(40));
        assert_eq!(split(&raw, false, |_| false, |_| false, |_| false, is_reading, |w| w == "api"), None);
        assert!(calls.get() < 40_000, "is_reading was called {} times", calls.get());
    }

    #[test]
    fn 開発用語のあとに辞書の名詞が続くなら分ける() {
        let nouns = ["かんきょう"];
        assert_eq!(noun_split("devkankyou", &["dev"], &nouns).as_deref(), Some("devかんきょう"));
        assert_eq!(noun_split("stgkankyoude", &["stg"], &nouns).as_deref(), Some("stgかんきょうで"));
        // 名詞のあとの打ちかけの子音は残す。
        assert_eq!(noun_split("devkankyoud", &["dev"], &nouns).as_deref(), Some("devかんきょうd"));
    }

    #[test]
    fn 名詞の打鍵がそれ自体英単語なら名詞の続きにしない() {
        // main は開発用語で、まいん (マイン) は辞書の見出し。gitmain は英単語 2 つで、git + マイン ではない。
        assert_eq!(noun_split("gitmain", &["git", "main"], &["まいん"]), None);
        assert_eq!(split("mergemain", false, |_| false, |w| w == "merge", |_| false, |k| k == "まいん", |w| w == "main" || w == "merge"), None);
        assert_eq!(noun_split("devkankyou", &["dev"], &["かんきょう"]).as_deref(), Some("devかんきょう"));
    }

    #[test]
    fn 名詞で始まる分け方は開発用語の頭に限る() {
        let nouns = ["かんきょう"];
        // 開発用語でない頭 (辞書の英単語も、語でない綴りも) は名詞が続いても分けない。
        assert_eq!(noun_split("devkankyou", &[], &nouns), None);
        assert_eq!(split("buildkankyou", false, |_| false, |w| w == "build", |_| false, |k| nouns.contains(&k), |_| false), None);
    }

    #[test]
    fn 名詞は3かな以上の見出しで終わりが自然なかなのときだけ使う() {
        // 2 かなの語 (かん) や、見出しでない読みでは分けない。
        assert_eq!(noun_split("devkan", &["dev"], &["かん"]), None);
        assert_eq!(noun_split("devkankyou", &["dev"], &["かんきょ"]), None);
        // 名詞のあとが外来語の綴りの切れ端 (ふぁ) なら分けない。
        assert_eq!(noun_split("devkankyoufa", &["dev"], &["かんきょう"]), None);
        // 名詞のあとが英字のまま (kankyouhx) なら打ち終えたときは分けない。
        assert_eq!(split("devkankyouh", true, |_| false, |_| false, |_| false, |k| k == "かんきょう", |w| w == "dev"), None);
    }

    #[test]
    fn 名詞のあとの打ちかけの_n_は確定と同じく_ん_として判定する() {
        let nouns = ["てすと", "かん"];
        let both = |raw: &str| (noun_split(raw, &["dev"], &nouns), split(raw, true, |_| false, |_| false, |_| false, |k| nouns.contains(&k), |w| w == "dev").map(|s| s.display()));
        // てすと + ん は名詞のあとに続かないので、打ちかけでも分けない (Enter で ん になれば分けないのと同じ)。
        assert_eq!(both("devtesuton"), (None, None));
        // てすと + かん は名詞 + 名詞なので、どちらでも分ける。
        assert_eq!(both("devtesutokan"), (Some("devてすとかn".to_string()), Some("devてすとかん".to_string())));
    }

    #[test]
    fn 名詞を使う分け方は日本語の音の途中では切らない() {
        // dom|ineito は み の途中、pip|erinn は ぺ の途中。見出し (いねいと, えりん) が続いて見えても日本語のカタカナ語として読む。
        assert_eq!(noun_split("domineito", &["dom"], &["いねいと"]), None);
        assert_eq!(noun_split("piperinn", &["pip"], &["えりん"]), None);
        // 音の切れ目 (a|pi の あぴ のあと) なら分ける。
        assert_eq!(noun_split("apikankyou", &["api"], &["かんきょう"]).as_deref(), Some("apiかんきょう"));
    }

    #[test]
    fn 名詞を使う分け方でも見出しをまたぐ日本語は分けない() {
        // mainichi (まいにち) と、名詞が続くだけの日本語の読み。
        assert_eq!(noun_split("mainichi", &["main"], &["まいにち", "いち"]), None);
        assert_eq!(noun_split("mainichikankyou", &["main"], &["まいにち", "かんきょう"]).as_deref(), None);
    }

    #[test]
    fn 数字を含む開発用語のあとの助詞も分ける() {
        assert_eq!(dev_split("k8sni", &["k8s"]).as_deref(), Some("k8sに"));
        assert_eq!(dev_split("base64wo", &["base64"]).as_deref(), Some("base64を"));
        assert_eq!(dev_split("s3de", &["s3"]).as_deref(), Some("s3で"));
        assert_eq!(dev_split("ec2ga", &["ec2"]).as_deref(), Some("ec2が"));
        // 数字を含んでも一覧の語でなければ分けない。
        assert_eq!(dev_split("kyou1ni", &["k8s"]), None);
        assert_eq!(dev_split("abc1ni", &[]), None);
        assert_eq!(shown("abc1ni"), None);
        assert_eq!(shown("abc1niwo"), None);
    }

    #[test]
    fn 開発用語でも続きが助詞で始まらなければ分けない() {
        assert_eq!(dev_split("todoke", &["todo"]), None);
        assert_eq!(dev_split("tokei", &["toke"]), None);
        assert_eq!(dev_split("gitai", &["git"]), None);
        assert_eq!(dev_split("wo", &["git"]), None);
    }

    #[test]
    fn 辞書の英単語は4文字未満なら分けない() {
        assert_eq!(dict_split("atoni", &["ato"], &[]), None);
    }

    #[test]
    fn 辞書に無い語や助詞が続かない語は分けない() {
        assert_eq!(dict_split("mergesite", &[], &[]), None);
        assert_eq!(dict_split("merger", &["merge"], &[]), None);
    }

    #[test]
    fn かなにしきれない辞書の語は読みを引かずに分ける() {
        // commit は こっみt になるので、日本語の語かは問わない。
        assert_eq!(dict_split("commitni", &["commit"], &["こっみ"]).as_deref(), Some("commitに"));
    }

    #[test]
    fn 確定済みの語も読みが日本語の語なら分けない() {
        let s = split("madeni", false, |w| w == "made", |_| false, |_| false, |_| true, |_| false);
        assert_eq!(s, None);
        let s = split("donewo", false, |w| w == "done", |_| false, |_| false, |_| true, |_| false);
        assert_eq!(s, None);
    }

    #[test]
    fn 確定済みの語は読みが日本語の語でなければ分ける() {
        let s = split("madeni", false, |w| w == "made", |_| false, |_| false, |_| false, |_| false);
        assert_eq!(s.map(|s| s.display()).as_deref(), Some("madeに"));
        // git は ぎt になり、かなにしきれないので日本語の語になりえない。
        let s = split("gitni", false, |w| w == "git", |_| false, |_| false, |_| true, |_| false);
        assert_eq!(s.map(|s| s.display()).as_deref(), Some("gitに"));
    }

    /// 辞書の語 words と、前方一致の語 prefixes を持つ語彙で分ける。
    fn relaxed(raw: &str, finished: bool, words: &[&str], prefixes: &[&str]) -> Option<String> {
        split(
            raw,
            finished,
            |_| false,
            |w| words.contains(&w),
            |w| prefixes.iter().any(|p| p.starts_with(w)),
            |_| false,
            |_| false,
        )
        .map(|s| s.display())
    }

    #[test]
    fn 助詞で始まらない続きでも外来語らしい頭なら分ける() {
        assert_eq!(relaxed("loginjini", true, &["login"], &["login"]).as_deref(), Some("loginじに"));
        assert_eq!(relaxed("loginjinihiraku", true, &["login"], &["login"]).as_deref(), Some("loginじにひらく"));
        assert_eq!(relaxed("loginkyouha", true, &["login"], &["login"]).as_deref(), Some("loginきょうは"));
    }

    #[test]
    fn 頭に続く打ちかけのローマ字は残して表示する() {
        assert_eq!(relaxed("loginj", false, &["login"], &["login"]).as_deref(), Some("loginj"));
        assert_eq!(relaxed("loginj", true, &["login"], &["login"]), None);
    }

    #[test]
    fn かな1つ分の途中では切らない() {
        // lean|n は ん (nn) の内側。プリエディットと確定結果がずれる。
        assert_eq!(relaxed("leann", false, &["lean"], &["lean"]), None);
    }

    #[test]
    fn 確定したことのある語全体は分けない() {
        let s = split("loginji", false, |w| w == "loginji", |w| w == "login", |_| false, |_| false, |_| false);
        assert_eq!(s, None);
    }

    #[test]
    fn 頭に外来の字が無ければ助詞で始まらない続きは分けない() {
        assert_eq!(relaxed("timei", false, &["time"], &["time"]), None);
        assert_eq!(relaxed("sakeiku", false, &["sake"], &["sake"]), None);
    }

    #[test]
    fn 全体が英単語の途中なら分けない() {
        assert_eq!(relaxed("informa", false, &["inform"], &["information"]), None);
    }

    #[test]
    fn 助詞で始まる分け方があればそちらを使う() {
        assert_eq!(relaxed("lineni", false, &["line", "linen"], &["line", "linen"]).as_deref(), Some("lineに"));
        assert_eq!(relaxed("linksite", false, &["link", "links"], &["link", "links"]).as_deref(), Some("linkして"));
    }

    #[test]
    fn 全体が英単語に見える打鍵列は分けない() {
        assert_eq!(relaxed("playtime", true, &["play", "time"], &["play", "time"]), None);
        assert_eq!(relaxed("lockfile", true, &["lock", "file"], &["lock", "file"]), None);
        assert_eq!(relaxed("filetype", true, &["file", "type"], &["file", "type"]), None);
    }

    #[test]
    fn 小さいかなや外来の字を含む続きは分けない() {
        // fa は ふぁ、la は ぁ になる。
        assert_eq!(relaxed("loginfa", true, &["login"], &["login"]), None);
        assert_eq!(relaxed("loginlo", true, &["login"], &["login"]), None);
        assert_eq!(relaxed("logincha", true, &["login"], &["login"]), None);
    }

    /// 語彙を持たない (どの綴りも英単語でない) まま、略語 + 続きを分けた表示。
    fn acronym(head: &str, tail: &str) -> Option<String> {
        split_acronym(head, tail, false, |_| false, |_| false, |_| false, |_| false, |_| false).map(|s| s.display())
    }

    #[test]
    fn 略語のあとの助詞をかなにする() {
        assert_eq!(acronym("URL", "mo").as_deref(), Some("URLも"));
        assert_eq!(acronym("PC", "wo").as_deref(), Some("PCを"));
        assert_eq!(acronym("PR", "no").as_deref(), Some("PRの"));
        assert_eq!(acronym("API", "wotataku").as_deref(), Some("APIをたたく"));
        assert_eq!(acronym("PR", "desu").as_deref(), Some("PRです"));
        assert_eq!(acronym("PC", "womotteitte").as_deref(), Some("PCをもっていって"));
    }

    #[test]
    fn 数字で終わる大文字始まりの語は頭として助詞をかなにする() {
        for head in ["Vue3", "IPv6", "Python3", "Windows11", "OAuth2", "Base64", "Tokyo2020", "K8s"] {
            assert!(is_versioned_word(head) && !is_acronym(head), "{head}");
            assert_eq!(acronym(head, "wo").map(|s| s.replace(head, "")).as_deref(), Some("を"), "{head}");
        }
        assert_eq!(acronym("IPv6", "nitaiousuru").as_deref(), Some("IPv6にたいおうする"));
        // 大文字だけの語、数字で終わらない語、小文字始まり、記号まじりは対象外。
        for head in ["Rust", "vue3", "iPhone15", "Vue-3", "3D", ""] {
            assert!(!is_versioned_word(head), "{head}");
        }
        // 続きが英単語や助詞でない綴りなら切らない。
        for tail in ["s", "starts", "bucket"] {
            assert_eq!(acronym("Phase2", tail), None, "{tail}");
        }
    }

    #[test]
    fn 数字のあとの単位の頭は大文字_1_文字か単位の表の語() {
        for head in ["K", "W", "GB", "MB", "Hz", "Gb", "FPS"] {
            assert!(is_unit_head(head), "{head}");
        }
        for head in ["OS", "G7", "IP", "Rust", "k", "kb", ""] {
            assert!(!is_unit_head(head), "{head}");
        }
        let after_digits = |head: &str, tail: &str| split_acronym(head, tail, true, |_| false, |_| false, |_| false, |_| false, |_| false).map(|s| s.display());
        assert_eq!(after_digits("K", "wo").as_deref(), Some("Kを"));
        assert_eq!(after_digits("Hz", "no").as_deref(), Some("Hzの"));
        assert_eq!(after_digits("OS", "de").as_deref(), Some("OSで"));
        // 大文字 1 文字は助詞で始まるときだけ。名詞 (いんが、いっと) は続く語の頭の 1 文字とも読めるので分けない。
        let nouns = |k: &str| split_acronym("W", "inga", true, |_| false, |kana| kana == k, |_| false, |_| false, |_| false).map(|s| s.display());
        assert_eq!(nouns("いんが"), None);
        assert_eq!(split_acronym("GB", "inga", true, |_| false, |kana| kana == "いんが", |_| false, |_| false, |_| false).map(|s| s.display()).as_deref(), Some("GBいんが"));
        // 数字のあとでなければ、1 文字や単位は頭にしない。
        assert_eq!(acronym("K", "wo"), None);
        assert_eq!(acronym("Hz", "no"), None);
        // 大文字 1 文字 (H) に続く小文字が単位の表の語 (hz) になるときだけ、その長さ。
        assert_eq!(unit_tail_len("H", "zno"), 1);
        assert_eq!(unit_tail_len("G", "bno"), 1);
        assert_eq!(unit_tail_len("K", "cal"), 3);
        assert_eq!(unit_tail_len("H", "no"), 0);
        assert_eq!(unit_tail_len("G", "kitta"), 0);
        assert_eq!(unit_tail_len("OS", "z"), 0);
    }

    #[test]
    fn 略語でない頭も_打ちかけの子音を残して分ける() {
        let any = |head: &str, tail: &str, after: bool| split_acronym(head, tail, after, |_| false, |_| false, |_| false, |_| false, |_| false).map(|s| s.display());
        // 打つたびに下線が打鍵とかなを行き来しないよう、略語 (URLもk) と同じに扱う。
        assert_eq!(any("Vue3", "wok", false).as_deref(), Some("Vue3をk"));
        assert_eq!(any("K", "hat", true).as_deref(), Some("Kはt"));
        assert_eq!(any("URL", "mok", false).as_deref(), Some("URLもk"));
    }

    #[test]
    fn 略語のあとの打ちかけのローマ字は残し_nだけはんにする() {
        assert_eq!(acronym("URL", "mok").as_deref(), Some("URLもk"));
        assert_eq!(acronym("URL", "mon").as_deref(), Some("URLもん"));
    }

    #[test]
    fn 略語のあとが助詞で始まらないか_かなにしきれなければ分けない() {
        for tail in ["s", "m", "name", "server", "data", "kit", "file", "document", "memory", "error"] {
            assert_eq!(acronym("URL", tail), None, "{tail}");
        }
        assert_eq!(acronym("DB", "name"), None);
    }

    #[test]
    fn 大文字で始まる英字だけの語() {
        assert!(is_capitalized("R") && is_capitalized("Rust") && is_capitalized("GitHub"));
        assert!(!is_capitalized("") && !is_capitalized("rust") && !is_capitalized("iPhone") && !is_capitalized("Rust1") && !is_capitalized("R-"));
    }

    #[test]
    fn 略語は大文字2文字以上だけ() {
        assert!(is_acronym("PC") && is_acronym("HTTP"));
        assert!(!is_acronym("X") && !is_acronym("Url") && !is_acronym("pc") && !is_acronym("4K") && !is_acronym("3D") && !is_acronym("IPv6") && !is_acronym("Web3") && !is_acronym("77"));
        assert!(is_acronym("G7") && is_acronym("MP3") && is_acronym("UTF8") && is_acronym("H2O") && is_acronym("P1"));
        assert_eq!(acronym("U", "mo"), None);
        assert_eq!(acronym("Url", "mo"), None);
        assert_eq!(acronym("URL", "Mo"), None);
        assert_eq!(acronym("URL", ""), None);
    }

    #[test]
    fn 続き全体が英単語なら略語でも切らない() {
        let words = |w: &str| matches!(w, "mode" | "node" | "today" | "token");
        let shown = |tail: &str| split_acronym("PC", tail, false, words, |_| false, |_| false, |_| false, |_| false).map(|s| s.display());
        assert_eq!(shown("mo").as_deref(), Some("PCも"));
        assert_eq!(shown("mod").as_deref(), Some("PCもd"), "語の途中はかな表示");
        assert_eq!(shown("mode"), None);
        assert_eq!(shown("node"), None);
        assert_eq!(shown("today"), None);
        assert_eq!(shown("token"), None);
        assert_eq!(shown("modo").as_deref(), Some("PCもど"));
    }

    #[test]
    fn 英単語でもある助詞の組み合わせは歯止めより分けるほうを優先する() {
        let words = |w: &str| matches!(w, "demo" | "made" | "site" | "kara" | "tomo" | "toka" | "node" | "mode");
        let shown = |tail: &str| split_acronym("PC", tail, false, words, |_| false, |_| false, |_| false, |_| false).map(|s| s.display());
        assert_eq!(shown("demo").as_deref(), Some("PCでも"));
        assert_eq!(shown("made").as_deref(), Some("PCまで"));
        assert_eq!(shown("site").as_deref(), Some("PCして"));
        assert_eq!(shown("kara").as_deref(), Some("PCから"));
        assert_eq!(shown("tomo").as_deref(), Some("PCとも"));
        assert_eq!(shown("toka").as_deref(), Some("PCとか"));
        assert_eq!(shown("node"), None, "ので は入れない");
        assert_eq!(shown("mode"), None, "もで は組み合わせにない");
    }

    #[test]
    fn 略語を小文字にした全体が英単語なら切らない() {
        let r = split_acronym("NO", "de", false, |w| w == "node", |_| false, |_| false, |_| false, |_| false);
        assert_eq!(r, None);
    }

    /// 略語 + 続きを、見出しの読み readings、英単語 words、英単語の前方一致 prefixes を持つ語彙で分けた表示。
    fn acronym_noun(head: &str, tail: &str, readings: &[&str], words: &[&str], prefixes: &[&str]) -> Option<String> {
        acronym_noun_with(head, tail, readings, words, prefixes, &[])
    }

    /// `acronym_noun` に、英単語 + 助詞に分けられる続き with_particle を足したもの。
    fn acronym_noun_with(head: &str, tail: &str, readings: &[&str], words: &[&str], prefixes: &[&str], with_particle: &[&str]) -> Option<String> {
        split_acronym(
            head,
            tail,
            false,
            |w| words.contains(&w),
            |k| readings.contains(&k),
            |w| words.contains(&w),
            |w| prefixes.iter().any(|p| p.starts_with(w)),
            |w| with_particle.contains(&w),
        )
        .map(|s| s.display())
    }

    #[test]
    fn 略語のあとが辞書の名詞なら助詞がなくても分ける() {
        let readings = ["さくせい", "せつぞく", "かんきょう", "こうちく", "めもり"];
        assert_eq!(acronym_noun("PR", "sakusei", &readings, &[], &[]).as_deref(), Some("PRさくせい"));
        assert_eq!(acronym_noun("DB", "setuzoku", &readings, &[], &[]).as_deref(), Some("DBせつぞく"));
        assert_eq!(acronym_noun("CI", "kankyou", &readings, &[], &[]).as_deref(), Some("CIかんきょう"));
        assert_eq!(acronym_noun("PR", "sakuseiwo", &readings, &[], &[]).as_deref(), Some("PRさくせいを"));
        assert_eq!(acronym_noun("PR", "sakuseisita", &readings, &[], &[]).as_deref(), Some("PRさくせいした"));
        assert_eq!(acronym_noun("CI", "kankyoukouchiku", &readings, &[], &[]).as_deref(), Some("CIかんきょうこうちく"));
        assert_eq!(acronym_noun("USB", "memori", &readings, &[], &[]).as_deref(), Some("USBめもり"));
    }

    #[test]
    fn 略語のあとの長音を含む名詞はーとして読んで分ける() {
        let readings = ["ゆーざー", "さーばー", "ぱらめーた", "のーと", "でーた"];
        assert_eq!(acronym_noun("PC", "yu-za-", &readings, &[], &[]).as_deref(), Some("PCゆーざー"));
        assert_eq!(acronym_noun("API", "sa-ba-ni", &readings, &[], &[]).as_deref(), Some("APIさーばーに"));
        assert_eq!(acronym_noun("URL", "parame-ta", &readings, &[], &[]).as_deref(), Some("URLぱらめーた"));
        assert_eq!(acronym_noun("G7", "no-to", &readings, &[], &[]).as_deref(), Some("G7のーと"));
        // 助詞で始まる続きも、名詞として読めるときだけ (de-ta は でーた。で + ー ではない)。
        assert_eq!(acronym_noun("DB", "de-ta", &readings, &[], &[]).as_deref(), Some("DBでーた"));
        assert_eq!(acronym_noun("DB", "de-", &readings, &[], &[]), None);
        assert_eq!(acronym_noun("URL", "mo-", &readings, &[], &[]), None);
    }

    #[test]
    fn 略語のあとの長音は先頭と連続と見出しの途中と数字まじりでは分けない() {
        let readings = ["ゆーざー", "さーばー"];
        for tail in ["-yu-za-", "yu--za-", "yu-za", "yu-z", "yu-", "yu-za2-", "yu-ZA-"] {
            assert_eq!(acronym_noun("PC", tail, &readings, &[], &[]), None, "{tail}");
        }
        // 英語のハイフン語 (名詞の読みにならない) は分けない。
        for tail in ["first-class", "pre-commit", "e-mail", "x-ray"] {
            assert_eq!(acronym_noun("API", tail, &readings, &["first", "pre", "x"], &["first", "pre"]), None, "{tail}");
        }
    }

    #[test]
    fn 略語のあとの英語のハイフン語は分けない() {
        let readings = ["れーど", "がめー", "めーる", "ゆーざー"];
        let words = ["redo", "game", "me", "e"];
        // `-` を除いた打鍵が英単語 (redo)、英単語 + 助詞 (redowo)、最初の `-` までが 4 文字以上の英単語 (game-)。
        for tail in ["re-do", "re-dowo", "game-", "game-changer"] {
            assert_eq!(acronym_noun("API", tail, &readings, &words, &[]), None, "{tail}");
        }
        // 短い英単語 (me) で始まる ー の語 (me-ru) は、名詞の読みなので分ける。
        assert_eq!(acronym_noun("API", "me-ru", &readings, &words, &[]).as_deref(), Some("APIめーる"));
        assert_eq!(acronym_noun("API", "yu-za-", &readings, &words, &[]).as_deref(), Some("APIゆーざー"));
    }

    #[test]
    fn 略語のあとだけやを助詞にする() {
        assert_eq!(acronym("URL", "ya").as_deref(), Some("URLや"));
        assert_eq!(acronym("CMOS", "ya").as_deref(), Some("CMOSや"));
        // や のあとに助詞が続く打ち方 (URLやを…) も、や + 続きのかなになる。
        assert_eq!(acronym("PC", "yawo").as_deref(), Some("PCやを"));
        // 英単語は切らない (USAyard, URLyahoo)。
        assert_eq!(acronym_noun("USA", "yard", &[], &["yard"], &[]), None);
        assert_eq!(acronym_noun("URL", "yahoo", &[], &["yahoo"], &[]), None);
        // 小文字の英語のあとでは や は助詞にしない。
        assert_eq!(shown("playa"), None);
        assert_eq!(shown("gitya"), None);
    }

    #[test]
    fn 数字を含む略語のあとの助詞や名詞もかなにする() {
        assert_eq!(acronym("G7", "no").as_deref(), Some("G7の"));
        assert_eq!(acronym("MP3", "de").as_deref(), Some("MP3で"));
        assert_eq!(acronym("EC2", "wotukau").as_deref(), Some("EC2をつかう"));
        assert_eq!(acronym("H2O", "wo").as_deref(), Some("H2Oを"));
        assert_eq!(acronym("G20", "mo").as_deref(), Some("G20も"));
        // 数字だけ、数字で終わらない語、小文字で始まる語は頭にならない。
        for head in ["4K", "3D", "77", "iOS17", "Rust", "3Dx"] {
            assert_eq!(acronym(head, "no"), None, "{head}");
        }
        let readings = ["さくせい"];
        assert_eq!(acronym_noun("G7", "sakusei", &readings, &[], &[]).as_deref(), Some("G7さくせい"));
        // 続きが英単語 (G7 + 1 文字ずつ打つ名前) のときは今までどおり。
        assert_eq!(acronym("S3", "bucket"), None);
        assert_eq!(acronym("UTF8", "s"), None);
    }

    #[test]
    fn 略語のあとの名詞は見出しになるまでと名詞のあとが続かないときは分けない() {
        let readings = ["さくせい", "かんきょう", "かん", "てすと"];
        // 見出しの途中、2 かな以下の見出し。
        for tail in ["sakus", "sakuse", "kankyo", "kan", "kankyoukou"] {
            assert_eq!(acronym_noun("CI", tail, &readings, &[], &[]), None, "{tail}");
        }
        // 末尾の未確定の n は ん として判定する (てすとん は名詞のあとに続かない)。
        assert_eq!(acronym_noun("CI", "tesuto", &readings, &[], &[]).as_deref(), Some("CIてすと"));
        assert_eq!(acronym_noun("CI", "tesuton", &readings, &[], &[]), None);
        // 名詞のあとの打ちかけの子音は残して表示する。
        assert_eq!(acronym_noun("CI", "kankyouk", &readings, &[], &[]).as_deref(), Some("CIかんきょうk"));
    }

    #[test]
    fn 略語のあとの名詞の打鍵が英単語なら分けない() {
        // まいん (main) は見出しだが、打鍵が英単語。
        assert_eq!(acronym_noun("PR", "main", &["まいん"], &["main"], &[]), None);
        // 続き全体が英単語 (memory の めもり は見出しでも、memory 自体が英単語)。
        assert_eq!(acronym_noun("GPU", "memori", &["めもり"], &["memori"], &[]), None);
        // 略語を小文字にした全体が英単語。
        assert_eq!(acronym_noun("NO", "demo", &["でも"], &["nodemo"], &[]), None);
    }

    #[test]
    fn 略語のあとが辞書にない英単語の綴りなら名詞と助詞に読めても分けない() {
        // encode は辞書にないが encoder の途中: えんこ + で。encoded も (語幹 encode が途中)。
        let readings = ["えんこ", "めもり"];
        let prefixes = ["encoder", "memorial"];
        assert_eq!(acronym_noun("URL", "encode", &readings, &[], &prefixes), None);
        assert_eq!(acronym_noun("URL", "encodes", &readings, &[], &prefixes), None);
        assert_eq!(acronym_noun("URL", "encoded", &readings, &[], &prefixes), None);
        // 名詞ひとつで終わっても、英単語の途中 (memori は memorial の途中) なら分けない。助詞が続けば (memoriwo) 分ける。
        assert_eq!(acronym_noun("USB", "memori", &readings, &[], &prefixes), None);
        assert_eq!(acronym_noun("USB", "memoriwo", &readings, &[], &prefixes).as_deref(), Some("USBめもりを"));
        assert_eq!(acronym_noun("URL", "enco", &readings, &[], &prefixes), None);
    }

    #[test]
    fn 略語のあとが英単語と助詞に分けられる続きなら名詞に読めても分けない() {
        let readings = ["せっし", "さくせい"];
        // せっしおん + を は名詞 + 助詞に読めるが、session + を にも分けられるので切らない。
        assert_eq!(acronym_noun_with("URL", "sessionwo", &["せっしおん"], &[], &[], &["sessionwo"]), None);
        assert_eq!(acronym_noun_with("URL", "sessionwo", &["せっしおん"], &[], &[], &[]).as_deref(), Some("URLせっしおんを"));
        assert_eq!(acronym_noun_with("PR", "sakuseiwo", &readings, &[], &[], &["sessionwo"]).as_deref(), Some("PRさくせいを"));
    }

    #[test]
    fn 略語のあとの名詞でも小文字の頭が略語でない語や単独の1文字は今まで通り() {
        let readings = ["さくせい"];
        assert_eq!(acronym_noun("P", "sakusei", &readings, &[], &[]), None);
        assert_eq!(acronym_noun("Pr", "sakusei", &readings, &[], &[]), None);
        assert_eq!(acronym_noun("PR", "Sakusei", &readings, &[], &[]), None);
    }

    /// 辞書の語 words、前方一致の語 prefixes、見出しの読み readings を持つ語彙で、打ち終えたあとに分けた表示。
    fn katakana(raw: &str, words: &[&str], prefixes: &[&str], readings: &[&str]) -> Option<String> {
        split(raw, true, |_| false, |w| words.contains(&w), |w| prefixes.iter().any(|p| p.starts_with(w)), |k| readings.contains(&k), |_| false).map(|s| s.display())
    }

    #[test]
    fn 頭が外来の綴りで続きがカタカナ語なら小さいかなを含んでいても分ける() {
        let readings = ["ちぇっく", "ふぁいる", "ぺーじ"];
        // null / build は全体がかなにしきれない (l, d が残る) が、続きがカタカナ語なら分ける。
        assert_eq!(katakana("nulltyekkuga", &["null"], &["null", "nullable"], &readings).as_deref(), Some("nullちぇっくが"));
        assert_eq!(katakana("nulltyekku", &["null"], &["null", "nullable"], &readings).as_deref(), Some("nullちぇっく"));
        assert_eq!(katakana("buildfairu", &["build"], &["build", "buildfile"], &readings).as_deref(), Some("buildふぁいる"));
        assert_eq!(katakana("loginpe-zi", &["login"], &["login"], &readings), None, "- は英語分割の対象外");
        // 全体がかなにしきれる頭 (login) でも、小さいかなを含む続きが語なら分ける。
        assert_eq!(katakana("loginfairu", &["login"], &["login"], &readings).as_deref(), Some("loginふぁいる"));
    }

    #[test]
    fn 続きがカタカナ語の読みで始まらなければ小さいかなを含む続きは今までどおり分けない() {
        let readings = ["ちぇっく", "ふぁいる"];
        // 読みが見出しにない、または 3 かな未満 (ふぁ)。
        assert_eq!(katakana("nulltyekku", &["null"], &["null"], &[]), None);
        assert_eq!(katakana("loginfa", &["login"], &["login"], &["ふぁ"]), None);
        assert_eq!(katakana("loginfa", &["login"], &["login"], &readings), None);
        // 頭に l q v x が無い語 (test, api) は対象外。
        assert_eq!(katakana("testkeesu", &["test"], &["test"], &["けえす"]), None);
        assert_eq!(katakana("apifairu", &["api"], &["api"], &readings), None);
        // 全体が英単語の綴り (nullable, buildfile) のままなら分けない。
        assert_eq!(katakana("nullable", &["null"], &["null", "nullable"], &readings), None);
        assert_eq!(katakana("buildfile", &["build", "file"], &["build", "buildfile"], &readings), None);
        // 続きが読みのあとに小さいかなを残すなら分けない。
        assert_eq!(katakana("nulltyekkufa", &["null"], &["null"], &readings), None);
    }

    #[test]
    fn 続きの打鍵そのものが英単語か英単語の前方一致ならカタカナ語として切らない() {
        let readings = ["ふぃれ", "ふぁれ", "ふぇあ", "ふぁん", "ふぃん", "ふぁいる"];
        let words = ["wild", "real", "null", "ceiling", "full", "fire", "fare", "fan", "fin", "feature"];
        let prefixes = ["wild", "real", "null", "ceiling", "full", "fire", "fare", "fan", "fin", "feature", "fi", "fil", "file"];
        for raw in ["wildfire", "realfare", "nullfeature", "ceilingfan", "fullfin", "nullfin"] {
            assert_eq!(katakana(raw, &words, &prefixes, &readings), None, "{raw}");
        }
        // 前方一致 (fil → file の途中) でも切らない。
        assert_eq!(katakana("nullfil", &["null"], &["null", "fil"], &["ふぃる"]), None);
        // 英単語でない続きなら切る。
        assert_eq!(katakana("nullfairu", &["null"], &["null"], &readings).as_deref(), Some("nullふぁいる"));
    }

    #[test]
    fn 末尾の未確定のnは打ちかけでも打ち終えても同じに判定する() {
        // loginfan: 打ちかけの ふぁ (2 かな) と n、Enter では ふぁん (3 かな)。どちらも切るか、どちらも切らない。
        let readings = ["ふぁん"];
        let at = |finished: bool| split("loginfan", finished, |_| false, |w| w == "login", |w| "login".starts_with(w), |k| readings.contains(&k), |_| false).map(|s| s.display());
        assert_eq!(at(false).is_some(), at(true).is_some());
        assert_eq!(at(true).as_deref(), Some("loginふぁん"));
        assert_eq!(at(false).as_deref(), Some("loginふぁn"));
    }

    #[test]
    fn 小さいかなを含まない日本語は続きが語でも外来の綴りの全体では分けない() {
        // 全体がかなにしきれない (null の l) とき、続きが自然なかなというだけでは null + こんにちは と分けない (今までどおり子音で終わる頭で分かれる)。
        assert_eq!(katakana("nullkonnnichiha", &["null"], &["null"], &["こんにちは"]).as_deref(), Some("nullkonnにちは"));
    }
}
