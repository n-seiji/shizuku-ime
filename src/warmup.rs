#![forbid(unsafe_code)]

// warmup.rs - 起動直後の最初の打鍵を遅くしない先回り。背景スレッドで、メインスレッドは待たない。
// - tables: 英単語・絵文字の表 (LazyLock) を作る。初回の打鍵で作ると 10〜19 ms かかる。
//   メインスレッドが LazyLock を待つことがあるので、優先度が逆転しないよう USER_INTERACTIVE で走らせる。
//   judge-preload とは別スレッド (モデルの読み込みを遅らせない)。
// トレースは固定語と数字だけ (パスもユーザー文字列も書かない)。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

static STARTED: AtomicBool = AtomicBool::new(false);
static TABLES_MS: OnceLock<f64> = OnceLock::new();

/// 一度しか true を返さない。
fn claim(flag: &AtomicBool) -> bool {
    !flag.swap(true, Ordering::Relaxed)
}

/// 起動時に一度だけ呼ぶ。2 回目以降は何もしない。
pub fn start() {
    if !claim(&STARTED) {
        return;
    }
    let spawned = std::thread::Builder::new().name("warmup-tables".to_string()).spawn(|| {
        crate::platform::set_qos_user_interactive();
        warm_tables();
    });
    if spawned.is_err() {
        crate::platform::log("warmup: thread failed to start");
    }
}

fn warm_tables() {
    crate::trace::record("warmup", "step=tables phase=start");
    let t0 = Instant::now();
    crate::loanword::warm();
    crate::emoji::warm();
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    let _ = TABLES_MS.set(ms);
    crate::trace::record("warmup", &format!("step=tables phase=end ms={ms:.0}"));
}

/// `--simulate` の要約用。終わっていなければ `running` (スレッドは待たない)。
pub fn summary() -> String {
    format_summary(TABLES_MS.get().copied())
}

fn format_summary(tables_ms: Option<f64>) -> String {
    match tables_ms {
        Some(ms) => format!("warmup: tables {ms:.0} ms"),
        None => "warmup: tables running".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 要約は終わっていれば_ms_続いていれば_running() {
        assert_eq!(format_summary(Some(13.6)), "warmup: tables 14 ms");
        assert_eq!(format_summary(None), "warmup: tables running");
    }

    #[test]
    fn start_は一度しか動かない() {
        let flag = AtomicBool::new(false);
        assert!(claim(&flag));
        assert!(!claim(&flag));
    }

    #[test]
    fn 表の_warm_は何度呼んでも壊れない() {
        crate::loanword::warm();
        crate::emoji::warm();
        crate::loanword::warm();
    }
}
