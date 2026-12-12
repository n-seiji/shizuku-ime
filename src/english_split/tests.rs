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
    let table = crate::loanword::parse(include_str!("../../resources/loanwords.tsv"));
    let longest_table = crate::loanword::words(&table).into_iter().map(str::len).max().unwrap_or(0);
    let longest_dev = crate::loanword::parse_words(include_str!("../../resources/dev_words.txt")).iter().map(String::len).max().unwrap_or(0);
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
    let words = crate::loanword::parse_words(include_str!("../../resources/dev_words.txt"));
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
