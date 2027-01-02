//! 実際の審判を使うので、審判なしで走る tools/scenarios.txt とは別にする。
use std::path::PathBuf;
use std::process::Command;

#[test]
fn standalone_nouns_with_context() {
    let judge = std::env::var_os("SHIZUKU_JUDGE_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("resources/judge"));
    if !judge.is_dir() && std::env::var_os("SHIZUKU_JUDGE_DIR").is_none() {
        eprintln!("skipped: missing judge");
        return;
    }
    let output = Command::new(env!("CARGO_BIN_EXE_shizuku"))
        .env("SHIZUKU_JUDGE_DIR", judge)
        .env("SHIZUKU_DICTIONARY", "dictionary")
        .env_remove("SHIZUKU_SIM_LEARNING")
        .env_remove("SHIZUKU_EXTRA_WORDS")
        .args(["--simulate-file", "tools/standalone_scenarios.txt", "--check-preedit"])
        .output()
        .unwrap();
    let failed: Vec<_> = String::from_utf8_lossy(&output.stdout).lines().enumerate()
        .filter(|(_, line)| !line.starts_with("ok ")).map(|(i, _)| i + 1).collect();
    assert!(output.status.success() && failed.is_empty(), "scenario failures by row {failed:?}");
}
