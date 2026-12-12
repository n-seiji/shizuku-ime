//! 入力メニューの項目 (タイトルと、クリックで何が起きるか)。Cocoa を使わないので単体でテストできる。
use crate::session::ConversionMode;

/// 最新版の .pkg。IME は開くよう macOS に頼むだけで、取得はブラウザが行う (IME 自身は通信しない)。
pub const DOWNLOAD_URL: &str = "https://github.com/n-seiji/shizuku-ime/releases/latest/download/Shizuku.pkg";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    ToggleConversionMode,
    OpenDownload,
}

/// メニュー項目を上から順に返す。アクションが None の項目は押せない (表示だけ)。
pub fn items(mode: ConversionMode) -> Vec<(String, Option<MenuAction>)> {
    let mode_title = match mode {
        ConversionMode::Live => "ライブ変換をオフにする",
        ConversionMode::Space => "ライブ変換をオンにする",
    };
    vec![
        (mode_title.to_string(), Some(MenuAction::ToggleConversionMode)),
        (format!("Shizuku {}", env!("CARGO_PKG_VERSION")), None),
        ("最新版をダウンロード…".to_string(), Some(MenuAction::OpenDownload)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_lists_toggle_then_version_line_then_download() {
        let items = items(ConversionMode::Space);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0], ("ライブ変換をオンにする".to_string(), Some(MenuAction::ToggleConversionMode)));
        assert!(items[1].0.contains(env!("CARGO_PKG_VERSION")));
        assert_eq!(items[1].1, None);
        assert_eq!(items[2].1, Some(MenuAction::OpenDownload));
    }

    #[test]
    fn toggle_title_follows_the_mode() {
        assert_eq!(items(ConversionMode::Live)[0].0, "ライブ変換をオフにする");
    }
}
