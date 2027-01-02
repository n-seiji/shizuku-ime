use super::*;

const FF: usize = 2304;

thread_local! {
    /// 立っている間、`forward` が K / V を 0 で確保した直後に panic する (途中失敗の再現)。
    pub(super) static INJECT_PANIC: Cell<bool> = const { Cell::new(false) };
}

fn pages(v: &[u8]) -> Pages {
    let mut p = Pages::zeroed(v.len()).unwrap();
    p.copy_from_slice(v);
    p
}

fn rand_qmat(rows: usize, cols: usize, st: &mut u64) -> QMat {
    let nb = rows * cols / 32;
    let qs: Vec<u8> = (0..nb * 32).map(|_| (lcg(st) * 127.0) as i8 as u8).collect();
    let scales: Vec<f32> = (0..nb).map(|_| 0.0005 + lcg(st).abs() * 0.002).collect();
    QMat { rows, cols, qs: pages(&qs), scales }
}

fn rand_vec(n: usize, st: &mut u64) -> Vec<f32> {
    (0..n).map(|_| lcg(st) * 0.1).collect()
}

fn rand_ln(st: &mut u64) -> Ln {
    Ln { w: vec![1.0; DM].iter().map(|v| v + lcg(st) * 0.05).collect(), b: rand_vec(DM, st) }
}

fn rand_lin(rows: usize, cols: usize, st: &mut u64) -> Linear {
    Linear { w: rand_qmat(rows, cols, st), b: rand_vec(rows, st) }
}

/// 形だけ本物と同じ、乱数の重みの小さなモデル (語彙 64)。
fn synthetic_model() -> Model {
    let mut st = 99u64;
    let blocks = (0..NL)
        .map(|_| Block {
            ln1: rand_ln(&mut st),
            ln2: rand_ln(&mut st),
            attn: rand_lin(3 * DM, DM, &mut st),
            proj: rand_lin(DM, DM, &mut st),
            fc: rand_lin(FF, DM, &mut st),
            out: rand_lin(DM, FF, &mut st),
        })
        .collect();
    let wte = rand_qmat(64, DM, &mut st);
    let wpe = rand_vec((MAX_TOKENS + 2) * DM, &mut st);
    let work = Work { scratch: vec![0f32; SCRATCH_ELEMS], cache: Cache::new() };
    Model { wte, wpe, blocks, lnf: rand_ln(&mut st), work: Mutex::new(work) }
}

#[test]
fn 形の揃ったモデルは検査を通り_どこかの形が外れると失敗する() {
    let mut m = synthetic_model();
    assert_eq!(m.check_shapes(), Ok(()));
    m.blocks[3].fc.b.pop();
    assert!(m.check_shapes().is_err(), "bias");
    let mut m = synthetic_model();
    m.blocks[0].ln2.w.push(0.0);
    assert!(m.check_shapes().is_err(), "layer norm");
    let mut m = synthetic_model();
    m.blocks[5].out.w = rand_qmat(DM, FF + 32, &mut 1);
    assert!(m.check_shapes().is_err(), "weight");
    let mut m = synthetic_model();
    m.lnf.b.pop();
    assert!(m.check_shapes().is_err(), "final layer norm");
    let mut m = synthetic_model();
    m.wpe.truncate(DM * 10);
    assert!(m.check_shapes().is_err(), "position table");
}

/// forward の途中で panic しても、木は捨てられて Err になり、次の呼び出しは壊れた結果を信用せず正しい値を返す。
#[test]
fn 採点の途中で_panic_しても木を捨て_次の呼び出しは正しい() {
    let m = synthetic_model();
    let seqs = vec![vec![10, 11, 12], vec![10, 11, 13]];
    let want = m.score(&seqs).unwrap().0;
    m.clear_cache();
    INJECT_PANIC.with(|c| c.set(true));
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let failed = m.score(&seqs);
    std::panic::set_hook(prev_hook);
    INJECT_PANIC.with(|c| c.set(false));
    assert!(failed.is_err());
    assert_eq!(m.lock_work().cache.nodes.len(), 0, "壊れた木は捨てる");
    let got = m.score(&seqs).unwrap().0;
    for (g, w) in got.iter().zip(&want) {
        assert!((g - w).abs() < 1e-3, "{got:?} {want:?}");
    }
    assert!(got.iter().all(|v| v.is_finite()));
}

#[test]
fn 毒されたロックでも_木を作り直して使える() {
    let m = synthetic_model();
    let seqs = vec![vec![10, 11]];
    let want = m.score(&seqs).unwrap().0;
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut g = m.work.lock().unwrap();
        g.cache.nodes[0].kv = vec![0.0; KV_LEN];
        g.cache.nodes[1].lp = f32::NAN;
        std::panic::resume_unwind(Box::new("poison"));
    }));
    assert!(m.work.is_poisoned());
    let got = m.score(&seqs).unwrap().0;
    assert!((got[0] - want[0]).abs() < 1e-3);
}

#[test]
fn 未知トークンを含む文は_含まない文の最小スコアに下げる() {
    assert_eq!(floor_unknown(&[-20.0, -11.0, -15.0], &[false, true, false]), Some(vec![-20.0, -20.0, -15.0]));
    assert_eq!(floor_unknown(&[-3.0, -1.0], &[false, false]), Some(vec![-3.0, -1.0]));
    assert_eq!(floor_unknown(&[-3.0, -1.0], &[true, true]), None);
    // 未知の文が審判の最良でも、既知の最小まで下がる。
    let floored = floor_unknown(&[-20.07, -11.32], &[false, true]).unwrap();
    assert_eq!(floored, vec![-20.07, -20.07]);
    assert_eq!(combine(&[-8.75, -16.90], &floored).map(|t| order_by_total(&t)), Some(vec![0, 1]));
}

#[test]
fn 合計が有限でないときは並べ替えず_有限なら大きい順() {
    let order = |engine: &[f32], judge: &[f64]| combine(engine, judge).map(|t| order_by_total(&t));
    assert_eq!(order(&[0.0, 0.0, 0.0], &[-3.0, -1.0, -2.0]), Some(vec![1, 2, 0]));
    assert_eq!(order(&[-1.0, 0.0], &[0.0, -0.5]), Some(vec![1, 0]));
    assert_eq!(order(&[0.0, 0.0], &[f64::NAN, -1.0]), None);
    assert_eq!(order(&[f32::INFINITY, 0.0], &[0.0, -1.0]), None);
    assert_eq!(order(&[0.0, f32::NAN], &[0.0, -1.0]), None);
    assert_eq!(combine(&[-1.0, -2.0], &[-3.0, 0.5]), Some(vec![-4.0, -1.5]));
}

fn lcg(state: &mut u64) -> f32 {
    *state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    ((*state >> 33) as f32 / (1u64 << 31) as f32) * 2.0 - 1.0
}

/// 整数の内積の経路が、f32 に戻した重みでの普通の行列積に (外れ値入りの入力でも) 近い。
#[test]
fn matmul_small_matches_f32_reference() {
    let (rows, cols, m) = (37, 128, 5);
    let mut st = 7u64;
    let nb = rows * cols / 32;
    let qs: Vec<u8> = (0..nb * 32).map(|_| (lcg(&mut st) * 127.0) as i8 as u8).collect();
    let scales: Vec<f32> = (0..nb).map(|_| 0.001 + lcg(&mut st).abs() * 0.02).collect();
    let w = QMat { rows, cols, qs: pages(&qs), scales };
    let mut x: Vec<f32> = (0..m * cols).map(|_| lcg(&mut st) * 3.0).collect();
    x[5] = 120.0; // 外れ値
    x[cols + 70] = -90.0;
    let mut wf = vec![0f32; rows * cols];
    w.dequant_rows(0, rows, &mut wf);
    let mut got = vec![0f32; m * rows];
    w.matmul_small(&x, m, &mut got);
    for i in 0..m {
        for r in 0..rows {
            let want: f32 = (0..cols).map(|c| x[i * cols + c] * wf[r * cols + c]).sum();
            let g = got[i * rows + r];
            assert!((g - want).abs() <= 2e-3 * (1.0 + want.abs()), "[{i},{r}] got {g} want {want}");
        }
    }
}

fn leaf(parent: u32, tok: u32, depth: u32, stamp: u64) -> Node {
    Node { parent, tok, depth, stamp, kv: vec![0.0], lp: 0.0, ..Node::default() }
}

/// 共通の接頭辞は同じノードを通り、上限を超えたら古い葉から捨てる (根と今回のノードは残る)。
#[test]
fn cache_shares_prefixes_and_evicts_old_leaves() {
    let mut c = Cache::new();
    c.nodes.push(leaf(0, BOS, 0, 0));
    c.stamp = 1;
    let mut pending = Vec::new();
    let a = c.child(0, 10, &mut pending);
    let b = c.child(a, 11, &mut pending);
    let a2 = c.child(0, 10, &mut pending);
    let b2 = c.child(a2, 11, &mut pending);
    assert_eq!(b, b2);
    assert_eq!(pending.len(), 2);
    assert_eq!(c.path(b), vec![0, a, b]);
    // 古い世代の葉をたくさん作ってから、新しい世代で 1 本だけ使う
    for t in 0..(MAX_NODES as u32 + 50) {
        let id = c.child(a, 1000 + t, &mut pending);
        c.nodes[id as usize].kv = vec![0.0];
    }
    c.stamp = 2;
    let keep = c.child(0, 10, &mut pending);
    let keep2 = c.child(keep, 11, &mut pending);
    c.nodes[a as usize].kv = vec![0.0];
    c.nodes[b as usize].kv = vec![0.0];
    c.evict();
    assert!(c.live() <= MAX_NODES);
    assert_eq!(c.nodes[0].tok, BOS);
    assert_eq!(c.path(keep2), vec![0, a, b]);
}

/// 本物のモデルの置き場所。無ければ `None` (git に入らないので、無い環境では飛ばす)。
fn real_judge() -> Option<Judge> {
    let dir = std::env::var_os("SHIZUKU_JUDGE_DIR")
        .map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/judge"), Into::into);
    if !dir.join("model_q8_0.gguf").exists() || !dir.join("tokenizer.json").exists() {
        eprintln!("skip: no judge model in resources/judge");
        return None;
    }
    Some(Judge::open(&dir).expect("judge model exists but cannot be loaded"))
}

/// 文脈の下での審判だけの順位 (engine のスコアは同じとして)。
fn judged_order(judge: &Judge, context: &str, texts: &[&str]) -> Vec<usize> {
    let (scores, unknown, _) = judge.score(context, texts).unwrap();
    order_by_total(&combine(&vec![0.0; texts.len()], &floor_unknown(&scores, &unknown).unwrap()).unwrap())
}

/// 実際の審判で、`text` の対数尤度 − `over` の対数尤度 (文脈なし)。
fn real_margin(judge: &Judge, context: &str, text: &str, over: &str) -> f64 {
    let (scores, unknown, _) = judge.score(context, &[text, over]).unwrap();
    margin_of(&scores, &unknown).unwrap()
}

#[test]
fn 英語が自然な語は余裕を超えて英語が勝ち_日本語が自然な語は負ける() {
    let Some(judge) = real_judge() else { return };
    // 測った差 (文脈なし): issue +11.9 (いっ末), home +6.1 (褒め), made -5.4 (まで), kite -4.1 (来て), kitto -10.3 (きっと)。
    assert!(real_margin(&judge, "", "issue", "いっ末") >= 4.0);
    assert!(real_margin(&judge, "", "home", "褒め") >= 4.0);
    assert!(real_margin(&judge, "", "made", "まで") < 4.0);
    assert!(real_margin(&judge, "", "kite", "来て") < 4.0);
    assert!(real_margin(&judge, "", "kitto", "きっと") < 4.0);
}

#[test]
fn 英語として打つ語は読みに退けられず_日本語の文節は退けられる() {
    let Some(judge) = real_judge() else { return };
    // 退ける境は -2 (VETO_MARGIN)。測った差 (文脈なし): issue +11.9, rename +1.3 (最小), line +2.7, hello +8.2。
    // 日本語の文節: imago -9.3 (今後), anode -4.8 (あので), kiwano -4.1 (際の)。
    for (word, reading) in [("issue", "いっ末"), ("rename", "れなめ"), ("line", "ぃね"), ("hello", "へっぉ")] {
        assert!(real_margin(&judge, "", word, reading) > -2.0, "{word}");
    }
    for (word, reading) in [("imago", "今後"), ("anode", "あので"), ("kiwano", "際の")] {
        assert!(real_margin(&judge, "", word, reading) <= -2.0, "{word}");
    }
}

#[test]
fn 英語のアプリの行頭では_code_data_time_が英語に勝ち_made_kite_kore_は負ける() {
    let Some(judge) = real_judge() else { return };
    // 測った差 (文脈 `fix the bug\n`): code +7.8, data +9.4, time +12.9。made -3.2, kite +0.0, kore +0.6。
    // more は +6.1 (漏れ) で英語に勝つ。英語のアプリの行頭では more も英語になる (既知の限界。英語を打つ前提なので許容)。
    let ctx = "fix the bug\n";
    for (word, reading) in [("code", "子で"), ("data", "だた"), ("time", "ちめ")] {
        assert!(real_margin(&judge, ctx, word, reading) >= 4.0, "{word}");
    }
    for (word, reading) in [("made", "まで"), ("kite", "来て"), ("kore", "これ")] {
        assert!(real_margin(&judge, ctx, word, reading) < 4.0, "{word}");
    }
    // 文脈が空だと code は +2.8 で 4 に届かない (既知の限界)。
}

#[test]
fn 英文のあとの_code_は英語が勝つが_文脈なしの_more_も差だけでは勝つ() {
    let Some(judge) = real_judge() else { return };
    // `claude ` のあとの code は +6.7 (子で) で 4 を超える。文脈なしの more は +7.2 (漏れ) で、差だけでは code と分けられない。
    // more を日本語のままにするのは、RustEngine::prefers_text の「文脈が ASCII で終わるときだけ」で、差の閾値ではない。
    assert!(real_margin(&judge, "claude ", "code", "子で") >= 4.0);
    assert!(real_margin(&judge, "", "more", "漏れ") >= 4.0);
    assert!(real_margin(&judge, "claude ", "kite", "きて") < 4.0);
    assert!(real_margin(&judge, "claude ", "made", "まで") < 4.0);
}

#[test]
fn 机の_のあとの_した_は_下_を_舌_より上に置く() {
    let Some(judge) = real_judge() else { return };
    let texts = ["舌", "下"];
    let ranked = judged_order(&judge, "机の", &texts);
    assert_eq!(texts[ranked[0]], "下", "{ranked:?}");
}

#[test]
fn 文脈が空のときの系列は従来の単独の符号化と同じ() {
    let dir = std::env::var_os("SHIZUKU_JUDGE_DIR")
        .map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/judge"), Into::into);
    let Ok(tok) = Tokenizer::from_file(&dir.join("tokenizer.json")) else {
        eprintln!("skip: no tokenizer.json in resources/judge");
        return;
    };
    let texts = ["今日は", "Hello world", "机の上", "", "Tokyo タワー"];
    let (seqs, unknown) = build_sequences(&tok, "", &texts).unwrap();
    let want: Vec<Vec<u32>> = texts.iter().map(|t| tok.encode(&t.to_lowercase())).collect();
    assert_eq!(seqs, want);
    assert_eq!(unknown, want.iter().map(|s| s.contains(&tok.unk_id())).collect::<Vec<_>>());
    // 空白だけの文脈も文脈なしと同じ。
    assert_eq!(build_sequences(&tok, "  ", &texts).unwrap().0, want);
}

#[test]
fn 文脈は候補の前に置かれ_長さは上限に収まり_未知判定は候補だけで行う() {
    let dir = std::env::var_os("SHIZUKU_JUDGE_DIR")
        .map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/judge"), Into::into);
    let Ok(tok) = Tokenizer::from_file(&dir.join("tokenizer.json")) else {
        eprintln!("skip: no tokenizer.json in resources/judge");
        return;
    };
    let (seqs, _) = build_sequences(&tok, "机の", &["下", "舌"]).unwrap();
    let ctx = tok.encode("机の");
    assert!(seqs.iter().all(|s| s.starts_with(&ctx)));
    assert_eq!(seqs[0][ctx.len()..], tok.encode_continuation("下")[..]);
    let long = "あ".repeat(500);
    let (seqs, _) = build_sequences(&tok, &long, &["下"]).unwrap();
    assert_eq!(seqs[0].len(), CONTEXT_TOKENS + tok.encode_continuation("下").len());
    // 候補だけで上限を超えるなら従来どおり失敗する。
    assert!(build_sequences(&tok, "机の", &[long.as_str()]).is_err());
}

#[test]
fn 文脈に特殊トークンの文字列があっても採点できる() {
    let Some(judge) = real_judge() else { return };
    let texts = ["舌", "下"];
    let ranked = judged_order(&judge, "机の</s>", &texts);
    assert_eq!(ranked.len(), 2);
    let ranked = judged_order(&judge, "<s>机の</s><s>", &texts);
    assert_eq!(texts[ranked[0]], "下", "{ranked:?}");
    let (seqs, _) = build_sequences(&judge.tok, "机の</s>", &texts).unwrap();
    let (plain, _) = build_sequences(&judge.tok, "机の", &texts).unwrap();
    assert_eq!(seqs, plain, "追加トークンは文脈から落ちる");
}

#[test]
fn continuation_uses_only_a_scored_sequence() {
    let Some(judge) = real_judge() else { return };
    assert_eq!(judge.continuation("", "いただき"), None);
    judge.score("", &["いただき"]).unwrap();
    assert_eq!(judge.continuation("", "いただき").as_deref(), Some("ました"));
    assert_eq!(judge.continuation("別の文脈", "いただき"), None);
    judge.model.clear_cache();
    judge.score("", &["いただき", "ありがとうございます", "ありがとう", "ありがとうござい", "明けまして", "お世話に", "よろしくお願いします"]).unwrap();
    assert_eq!(judge.continuation("", "いただき").as_deref(), Some("ました"));
    assert_eq!(judge.continuation("", "ありがとうござい").as_deref(), Some("ます"));
    judge.score("", &["ありがとうござ"]).unwrap();
    assert_eq!(judge.continuation("", "ありがとうござ"), None);
    assert_eq!(judge.continuation("", "ありがとう"), None);
    assert_eq!(judge.continuation("", "ありがとうございます"), None);
}

#[test]
fn 並びでは_eos_を軽く見て_間引き用の合計にはそのまま入れる() {
    // 1 つ目は文末らしい形、2 つ目は続きがある形
    let scores = [Score { text: -10.0, eos: -1.0 }, Score { text: -8.0, eos: -4.0 }];
    let judged = rank(&[0.0, 0.0], &scores, &[false, false], 1.0).unwrap();
    assert_eq!(judged.order, [1, 0]);
    assert_eq!(judged.totals, [-11.0, -12.0]);
    assert_eq!(judged.likelihood, [-10.5, -10.0]);
}

#[test]
fn 審判の重みを上げると_僅差のときだけ審判の順になる() {
    let scores = [Score { text: -20.0, eos: -4.0 }, Score { text: -18.0, eos: -4.0 }];
    let order = |engine: [f32; 2], weight: f64| rank(&engine, &scores, &[false, false], weight).unwrap().order;
    assert_eq!(order([-10.0, -13.0], 1.0), [0, 1], "engine の差 3 が審判の差 2 より大きい");
    assert_eq!(order([-10.0, -13.0], SHORT_WEIGHT), [1, 0], "審判の差は 4 になる");
    assert_eq!(order([-10.0, -15.0], SHORT_WEIGHT), [0, 1], "engine の差が大きければ変わらない");
}
