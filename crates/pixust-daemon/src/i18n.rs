//! The daemon's user-visible text in each language. `{keys}`, `{fallback}`
//! and `{0}` are filled in by the caller.

use pixust_win::settings::{self, Lang};

pub struct Strings {
    pub font: &'static str,
    pub overlay_hint: &'static str,
    /// Tray tooltip; `{keys}` is the hotkey text.
    pub tooltip: &'static str,
    /// `{fallback}` is the fallback hotkey.
    pub keys_both: &'static str,
    pub prtsc_title: &'static str,
    /// `{fallback}` is the fallback hotkey.
    pub prtsc_body: &'static str,
    pub saved_title: &'static str,
    pub saved_body: &'static str,
    /// The file was written but the clipboard was not.
    pub saved_only_title: &'static str,
    pub failed_title: &'static str,
    pub grab_error: &'static str,
    /// `{0}` is the error.
    pub save_error: &'static str,
    pub clipboard_error: &'static str,
    pub menu_capture: &'static str,
    pub menu_open_last: &'static str,
    pub menu_open_file: &'static str,
    pub menu_open_folder: &'static str,
    pub menu_settings: &'static str,
    pub menu_exit: &'static str,
    pub not_installed: &'static str,
    pub uninstall_ask: &'static str,
    pub uninstall_done: &'static str,
}

static ZH_TW: Strings = Strings {
    font: "Microsoft JhengHei UI",
    overlay_hint: "拖曳選取範圍 · 點一下選取視窗 · 空白鍵 整個螢幕 · Esc 取消",
    tooltip: "Pixust：按 {keys} 截圖",
    keys_both: "PrintScreen 或 {fallback}",
    prtsc_title: "PrintScreen 目前由系統剪取工具使用",
    prtsc_body: "要用 PrintScreen 截圖，請到「設定 > 協助工具 > 鍵盤」關閉「使用 Print Screen 鍵開啟螢幕截圖」（按一下開啟）。也可以直接用 {fallback}。",
    saved_title: "截圖已複製到剪貼簿",
    saved_body: "按一下開啟編輯器",
    saved_only_title: "截圖已儲存，但沒有複製到剪貼簿",
    failed_title: "截圖失敗",
    grab_error: "無法讀取螢幕畫面",
    save_error: "無法儲存截圖：{0}",
    clipboard_error: "無法複製到剪貼簿：{0}",
    menu_capture: "截圖",
    menu_open_last: "開啟最近的截圖",
    menu_open_file: "開啟圖片…",
    menu_open_folder: "開啟截圖資料夾",
    menu_settings: "設定…",
    menu_exit: "結束 Pixust",
    not_installed: "這是免安裝版，不需要解除安裝：結束 Pixust 後刪除資料夾即可。",
    uninstall_ask: "要解除安裝 Pixust 嗎？\n\n設定會一併刪除，截圖會保留。",
    uninstall_done: "Pixust 已解除安裝。",
};

static EN: Strings = Strings {
    font: "Segoe UI",
    overlay_hint: "Drag to select · Click a window · Space for the whole screen · Esc to cancel",
    tooltip: "Pixust: press {keys} to capture",
    keys_both: "PrintScreen or {fallback}",
    prtsc_title: "PrintScreen is used by the Snipping Tool",
    prtsc_body: "To capture with PrintScreen, turn off \"Use the Print screen key to open screen capture\" in Settings > Accessibility > Keyboard (click to open). Or use {fallback}.",
    saved_title: "Screenshot copied to the clipboard",
    saved_body: "Click to open it in the editor",
    saved_only_title: "Screenshot saved, but not copied to the clipboard",
    failed_title: "Screenshot failed",
    grab_error: "Could not read the screen",
    save_error: "Could not save the screenshot: {0}",
    clipboard_error: "Could not copy to the clipboard: {0}",
    menu_capture: "Capture",
    menu_open_last: "Open latest screenshot",
    menu_open_file: "Open image…",
    menu_open_folder: "Open screenshots folder",
    menu_settings: "Settings…",
    menu_exit: "Quit Pixust",
    not_installed: "This is a portable copy; there is nothing to uninstall. Quit Pixust and delete its folder.",
    uninstall_ask: "Uninstall Pixust?\n\nIts settings are removed too. Your screenshots stay.",
    uninstall_done: "Pixust has been uninstalled.",
};

static JA: Strings = Strings {
    font: "Yu Gothic UI",
    overlay_hint: "ドラッグで範囲を選択 · クリックでウィンドウ · Space で画面全体 · Esc でキャンセル",
    tooltip: "Pixust：{keys} でキャプチャ",
    keys_both: "PrintScreen または {fallback}",
    prtsc_title: "PrintScreen は Snipping Tool が使用中です",
    prtsc_body: "PrintScreen でキャプチャするには、「設定 > アクセシビリティ > キーボード」で「PrintScreen キーを使用して画面キャプチャを開く」をオフにしてください（クリックで開きます）。{fallback} も使えます。",
    saved_title: "スクリーンショットをクリップボードにコピーしました",
    saved_body: "クリックしてエディターで開く",
    saved_only_title: "保存しましたが、クリップボードにコピーできませんでした",
    failed_title: "キャプチャに失敗しました",
    grab_error: "画面を読み取れません",
    save_error: "スクリーンショットを保存できません：{0}",
    clipboard_error: "クリップボードにコピーできません：{0}",
    menu_capture: "キャプチャ",
    menu_open_last: "最新のスクリーンショットを開く",
    menu_open_file: "画像を開く…",
    menu_open_folder: "スクリーンショットのフォルダーを開く",
    menu_settings: "設定…",
    menu_exit: "Pixust を終了",
    not_installed: "これはポータブル版のため、アンインストールは不要です。Pixust を終了してフォルダーを削除してください。",
    uninstall_ask: "Pixust をアンインストールしますか？\n\n設定も削除されます。スクリーンショットは残ります。",
    uninstall_done: "Pixust をアンインストールしました。",
};

/// Strings in the current language. Read from the registry on every call,
/// so a change made in the editor applies without restarting.
pub fn strings() -> &'static Strings {
    match settings::lang() {
        Lang::ZhTw => &ZH_TW,
        Lang::En => &EN,
        Lang::Ja => &JA,
    }
}
