use std::time::Instant;

use super::{judge, take_last_ms};

/// `--judge-bench <testset.tsv>`: 読み (1 列目)、正解 (2 列目、`|` 区切り)、任意で文脈 (3 列目、直前に確定した文字列) の表を、
/// 実際のエンジン + 審判の経路で変換して top-1 と時間を出す。文脈のある行は、文脈なしと文脈ありの両方で変換して比べる。
pub fn bench_cli(path: &str) -> i32 {
    use crate::composer::CandidateEngine;
    let Ok(text) = std::fs::read_to_string(path) else {
        eprintln!("cannot read {path}");
        return 2;
    };
    let Some(core) = crate::kkc::shared_core() else {
        eprintln!("dictionary unavailable");
        return 2;
    };
    let mut engine = crate::kkc::RustEngine::new();
    let t0 = Instant::now();
    if judge().is_none() {
        eprintln!("judge unavailable (set SHIZUKU_JUDGE_DIR)");
        return 2;
    }
    println!("load {:.0} ms", t0.elapsed().as_secs_f64() * 1e3);
    let (mut n, mut base_ok, mut judged_ok) = (0usize, 0usize, 0usize);
    // 文脈のある行だけの集計: 行数、文脈なしの top-1、文脈ありの top-1。
    let (mut n_ctx, mut plain_ok, mut ctx_ok) = (0usize, 0usize, 0usize);
    let mut ms = Vec::new();
    // 文脈が前の行から変わった最初の変換 (接頭辞の KV が共有できない) と、前の行と同じ文脈で続けた最初の変換。
    let (mut first_ms, mut again_ms) = (Vec::new(), Vec::new());
    let mut prev_ctx = "";
    let mut rev = 0;
    for line in text.lines() {
        let mut cols = line.split('\t');
        let (Some(reading), Some(gold)) = (cols.next(), cols.next()) else { continue };
        let context = cols.next().unwrap_or("");
        let gold: Vec<&str> = gold.split('|').collect();
        rev += 1;
        // 審判なしの engine の順 (比較の基準) と、実際の経路 (審判あり)。
        let base: Vec<String> = core.convert_all(reading).main.iter().map(|c| c.text.replace('\u{1F}', "")).collect();
        engine.set_context("", None, false);
        let live = engine.convert(rev, reading);
        if let Some(m) = take_last_ms() {
            ms.push(m);
        }
        let hit = |cands: &[String]| cands.first().is_some_and(|c| gold.contains(&c.as_str()));
        n += 1;
        base_ok += usize::from(base.first().is_some_and(|c| gold.contains(&c.as_str())));
        judged_ok += usize::from(hit(&live));
        if context.is_empty() {
            continue;
        }
        engine.set_context(context, None, false);
        let with_ctx = engine.convert(rev, reading);
        let fresh = context != prev_ctx;
        if let Some(m) = take_last_ms() {
            if fresh { &mut first_ms } else { &mut again_ms }.push(m);
        }
        prev_ctx = context;
        n_ctx += 1;
        plain_ok += usize::from(hit(&live));
        ctx_ok += usize::from(hit(&with_ctx));
    }
    let pct = |v: &mut Vec<f64>, p: f64| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        v.get(((v.len() as f64 - 1.0) * p).round() as usize).copied().unwrap_or(0.0)
    };
    println!("n={n} engine top1={base_ok} judged top1={judged_ok}");
    println!("judge ms over {} decisions: median {:.1} p95 {:.1} max {:.1}", ms.len(), pct(&mut ms, 0.5), pct(&mut ms, 0.95), pct(&mut ms, 1.0));
    if n_ctx > 0 {
        println!("with context: rows={n_ctx} judged top1 without context={plain_ok} with context={ctx_ok}");
        for (label, v) in [("first key after a context change", &mut first_ms), ("same context as the previous row", &mut again_ms)] {
            println!("judge ms, {label} ({} decisions): median {:.1} p95 {:.1}", v.len(), pct(v, 0.5), pct(v, 0.95));
        }
    }
    0
}
