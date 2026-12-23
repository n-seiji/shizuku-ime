#![forbid(unsafe_code)]

// english_split.rs - 英単語のあとに助詞などが続く打鍵列 (artifactni) を、英単語とかなに分ける。
// かなの単位に頼らず打鍵列を切り直す (artifactwo の two は とぉ ではなく t + を)。

use crate::romaji_converter::{RomajiConverter, UNITS};

/// 英単語の直後に来てよいかなの始まり。include の de や partner の ne を切らないよう、よく使う助詞などに限る。
const TAILS: &[&str] = &[
    "に", "を", "が", "は", "で", "と", "の", "も", "へ", "から", "まで", "より", "って", "する", "して",
    "した", "しま", "され", "させ", "でき",
];

/// 短い辞書語は日本語の打ちかけと紛れる (in, den)。
pub const DICTIONARY_MIN_LEN: usize = 4;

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
const SUFFIXES: [&str; 9] = ["s", "es", "d", "ed", "ing", "er", "ers", "ly", "ful"];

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
    let hyphen = raw.contains('-');
    if raw.len() < 3 || !(is_typed_word(raw) || (hyphen && !raw.contains("--") && raw.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'))) {
        return None;
    }
    let (whole, pending_keys) = if hyphen { convert_with_hyphen(raw, finished) } else { convert(raw, finished) };
    // 「のでの」のように助詞が三つ重なる場合、英単語 + の + 辞書の名詞を優先する。
    if let [first, second, (_, particle), noun @ ..] = whole.as_slice()
        && particle == "の" && [first, second].iter().all(|(_, kana)| PARTICLES.contains(&kana.as_str()))
        && let head = &raw[..first.0.len() + second.0.len()]
        && head.len() >= DICTIONARY_MIN_LEN && is_dictionary_word(head)
        && !has_ascii(noun) && starts_with_noun(noun, NOUN_MIN_KANA, &is_japanese_reading, &is_dictionary_word)
    {
        return Some(Split { head: head.to_owned(), tail: whole.into_iter().skip(2).collect(), pending: pending_keys });
    }
    if hyphen {
        return None;
    }
    let letters_only = raw.bytes().all(|b| b.is_ascii_lowercase());
    let foreign = has_ascii(&whole);
    // 名詞の打鍵そのものが英単語 (gitmain の main) なら、英単語の並びとして名詞にしない。
    let is_english_keys = |keys: &str| is_dev_word(keys) || knows(keys) || is_dictionary_word(keys);
    // noun_ok: 続きが助詞でなく辞書の名詞 (3 かな以上の見出し) で始まっていてもよい。開発用語の頭だけに許す。
    let split_at = |i: usize, noun_ok: bool| {
        let (head, rest) = raw.split_at(i);
        let (tail, pending) = convert(rest, finished);
        if has_ascii(&tail) {
            return None;
        }
        // webdeveloper の de は助詞ではない。できる、でも等の自然な読みは残す。
        if rest.len() >= DICTIONARY_MIN_LEN && !natural_kana(&tail) && is_english_keys(rest) {
            return None;
        }
        if !starts_with_particle(&tail) {
            if !noun_ok {
                return None;
            }
            // てすとn は Enter で「てすとん」になり、名詞として切れない。
            let settled = if pending == "n" { &convert(rest, true).0 } else { &tail };
            if !starts_with_noun(settled, NOUN_MIN_KANA, &is_japanese_reading, &is_english_keys) {
                return None;
            }
        }
        Some(Split { head: head.to_string(), tail, pending })
    };
    // 開発用語の一覧の語は、長さにも かな読みにもよらず頭にする (一覧は、読みが日常の日本語にならない語だけを入れる約束)。
    // ただし打鍵全体のかな (未確定の子音の手前まで) の先頭が、頭のかなより長い辞書の見出しになるなら (jointo = ジョイント, todonotumari = とどのつまり)、見出しをまたぐので頭にしない。
    // 見出しの前方一致 (とどが は とどがわ の先頭) までは見ない: todoga まで英語でなくなるため。打鍵の途中 (todono〜todonotumar) は todoの… で、見出しになった時点 (todonotumari) で日本語に戻る。
    // gitwo の two は t が頭にも掛かる。最長の見出しの最終単位に入る前に切ると日本語が壊れる。
    let last_headword_start = std::cell::LazyCell::new(|| {
        let units = if pending_keys.is_empty() { &whole } else { &convert(raw, true).0 };
        let (mut at, mut last, mut reading) = (0, 0, String::new());
        for (typed, kana) in units {
            if kana.chars().any(|c| c.is_ascii_alphabetic()) {
                break;
            }
            for c in kana.chars() {
                reading.push(c);
                if is_japanese_reading(&reading) {
                    last = at;
                }
            }
            at += typed.len();
        }
        last
    });
    // 全体の変換で、かな 1 つ分 (と 1 つの英字) の打鍵が終わる位置。
    let unit_ends: Vec<usize> = whole
        .iter()
        .scan(0, |end, (typed, _)| {
            *end += typed.len();
            Some(*end)
        })
        .collect();
    // dom|ineito の「み」は切らない。web|apuri のように手前ですでに「うぇ」などの外来音になった場合は名詞を優先する。
    let noun_boundary = |i| match unit_ends.binary_search(&i) {
        Ok(_) => true,
        Err(before) => !natural_kana(&whole[..before]) || (has_ascii(&whole[..before]) && !is_word_prefix(raw)),
    };
    let known_word = |head: &str| knows(head) || (head.len() >= DICTIONARY_MIN_LEN && is_dictionary_word(head));
    // 知られた語は長い順。日本語の見出しをまたぐ場合は開発用語でも切らない。
    for i in (2..raw.len()).rev() {
        let head = &raw[..i];
        let dev = is_dev_word(head);
        if !(dev || (known_word(head) && not_japanese(head, &is_japanese_reading))) {
            continue;
        }
        if i > *last_headword_start && let Some(split) = split_at(i, dev && noun_boundary(i)) {
            return Some(split);
        }
    }
    // Go と「ご」のように読みが重なる語は大文字始まりに限る。Node を No + で に戻さない。
    if known_head_only {
        if is_word_prefix(raw) {
            return None;
        }
        let i = unit_ends.iter().rev().copied().find(|&i| {
            (2..=WORD_MAX_LEN).contains(&i) && i < raw.len() && is_dictionary_word(&raw[..i]) && !not_japanese(&raw[..i], &is_japanese_reading)
        })?;
        let split = split_at(i, false)?;
        if i >= DICTIONARY_MIN_LEN && is_particle(&split.tail, &split.pending) {
            return Some(split);
        }
        if is_english_keys(&raw[i..]) {
            return None;
        }
        let tail = split.tail_kana();
        let rest = TAILS.iter().find_map(|particle| tail.strip_prefix(particle))?;
        // Gohan のような固有名詞を Go + はん と読まないよう、助詞の後ろにも語が必要。
        let has_word = rest.char_indices().skip(1).take(NOUN_MAX_KANA - 1)
            .any(|(i, c)| is_japanese_reading(&rest[..i + c.len_utf8()]));
        return has_word.then_some(split);
    }
    if !letters_only {
        return None;
    }
    // 未知の語は短い順。長い順だと artifactwokousinnsite を artifactwokousinn + して と切ってしまう。
    if foreign {
        let japanese_end = unit_ends.get(JAPANESE_RUN_MIN - 1).filter(|_| {
            clean_run(whole.iter().take(JAPANESE_RUN_MIN).map(|(_, kana)| kana.as_str())) == JAPANESE_RUN_MIN
        });
        for i in 2..raw.len() {
            let head = &raw[..i];
            if head.ends_with(['a', 'i', 'u', 'e', 'o']) {
                continue;
            }
            if japanese_end.is_some_and(|&end| i >= end) && !is_known_form(head, |w| is_dev_word(w) || known_word(w)) {
                continue;
            }
            if let Some(split) = split_at(i, false) {
                return Some(split);
            }
        }
    }
    if !raw.contains(FOREIGN_LETTERS) || is_word_prefix(raw) || knows(raw) {
        return None;
    }
    // 助詞で始まらない続きを許す分け方。外来語の綴りらしい頭と、日本語として自然な続きだけに絞る。
    // 打ちかけの未確定ローマ字 (loginj の j) は、かなにしきれない印にしない。
    // 全体の変換で かな 1 つ分の途中 (leann の lean|n は ん=nn の内側) になる位置では切らない。
    // 全体がかなにしきれない (null の l が ASCII のまま残る) ときは foreign で、続きがカタカナ語で始まる場合 (nulltyekku → null + チェック) に限る。
    let relaxed_at = |i: usize| {
        let (head, rest) = raw.split_at(i);
        if !unit_ends.contains(&i) || !head.contains(FOREIGN_LETTERS) || rest.contains(FOREIGN_TAIL_LETTERS) {
            return None;
        }
        if head.len() < DICTIONARY_MIN_LEN || !known_word(head) || !not_japanese(head, &is_japanese_reading) {
            return None;
        }
        let (tail, pending) = convert(rest, finished);
        let has_unit = !tail.is_empty() || !pending.is_empty();
        if has_ascii(&tail) || !has_unit {
            return None;
        }
        // 続きの打鍵そのものが英単語 (fire, fan) やその前方一致なら、カタカナ語として切らない。末尾の未確定の n は、Enter と同じに ん として判定する。
        let katakana_word = !(is_dictionary_word(rest) || is_word_prefix(rest)) && {
            let settled = if pending == "n" { &convert(rest, true).0 } else { &tail };
            starts_with_katakana_word(settled, &is_japanese_reading)
        };
        if !(katakana_word || (!foreign && natural_kana(&tail))) {
            return None;
        }
        Some(Split { head: head.to_string(), tail, pending })
    };
    (2..raw.len()).rev().find_map(relaxed_at)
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

/// 助詞の後ろと形容詞の連体形の語尾。名詞の途中で英単語を拾わないための境界。
pub fn can_precede_noun(kana: &str, has_prefix: bool) -> bool {
    (has_prefix && kana == "い") || PARTICLES.contains(&kana)
}

pub fn dev_head_len(raw: &str, dev: impl Fn(&str) -> bool) -> Option<usize> {
    (2..=raw.len().min(WORD_MAX_LEN)).rev().find(|&i| raw.is_char_boundary(i) && dev(&raw[..i]))
}

/// APIをcurlで… のように助詞の後で英語に戻るときも、削除用に元の打鍵を一文字ずつ残す。
pub fn split_after_particle(head: &str, raw: &str, is_dev_word: impl Fn(&str) -> bool) -> Option<Split> {
    if !raw.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    let (units, _) = convert(raw, false);
    let mut len = 0;
    let mut particle = String::new();
    let mut boundary = None;
    for (i, (keys, kana)) in units.iter().enumerate() {
        len += keys.len();
        particle.push_str(kana);
        if !PARTICLES.iter().any(|p| p.starts_with(&particle)) {
            break;
        }
        let rest = &raw[len..];
        if PARTICLES.contains(&particle.as_str()) && let Some(end) = dev_head_len(rest, &is_dev_word) {
            boundary = Some((i + 1, rest, end));
        }
    }
    let (count, rest, end) = boundary?;
    let mut tail: Vec<_> = units.into_iter().take(count).collect();
    let (word, suffix) = rest.split_at(end);
    let (kana, pending) = convert(suffix, false);
    if !kana.is_empty() && (has_ascii(&kana) || !starts_with_particle(&kana)) {
        return None;
    }
    tail.extend(word.chars().map(|c| (c.to_string(), c.to_string())));
    tail.extend(kana);
    Some(Split { head: head.to_owned(), tail, pending })
}

/// web|sa-ba- や web|burauza の境界は、全体を先にかなにすると長音や促音に吸収される。
pub fn dev_loanword(raw: &str, finished: bool, dev: impl Fn(&str) -> bool, reading: impl Fn(&str) -> bool, prefix: impl Fn(&str) -> bool, english: impl Fn(&str) -> bool) -> Option<Split> {
    if !(raw.contains('-') || raw.as_bytes().windows(2).any(|w| w[0] == w[1]))
        || !raw.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') || raw.contains("--") {
        return None;
    }
    let end = dev_head_len(raw, dev)?;
    let (head, rest) = raw.split_at(end);
    if rest.find('-').map_or_else(|| head.as_bytes().last() != rest.as_bytes().first(), |i| i < 2) {
        return None;
    }
    let (tail, pending) = convert_with_hyphen(rest, finished);
    if has_ascii(&tail) || english(rest) {
        return None;
    }
    let split = Split { head: head.to_owned(), tail, pending };
    (starts_with_noun(&split.tail, NOUN_MIN_KANA, &reading, &english)
        || (rest.contains('-') && prefix(&split.tail_kana()))).then_some(split)
}

/// 打鍵 raw が全部かなになり、そのかな全体が `PARTICLES` の語か。
pub fn stem_is_particle(raw: &str) -> bool {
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
        let min = if settled.get(1).is_some_and(|(_, kana)| kana == "ー") { 2 } else { NOUN_MIN_KANA };
        if !starts_with_noun(&settled, min, &is_japanese_reading, &is_english_keys) {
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
mod tests;
