//! Small persistent settings in the registry (HKCU only), shared by the
//! daemon and the editor.

use std::fmt;

use crate::reg;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const OWN_KEY: &str = "Software\\Pixust";
const RUN_VALUE: &str = "Pixust";

fn flag(name: &str, default: bool) -> bool {
    reg::get_dword(OWN_KEY, name).map_or(default, |v| v != 0)
}

fn set_number(name: &str, v: u32) {
    let _ = reg::set_dword(OWN_KEY, name, v);
}

/// Windows 11 "Use the Print screen key to open screen capture". When the
/// value is missing, recent Windows 11 builds treat it as on.
pub fn system_prtsc_snipping() -> bool {
    reg::get_dword("Control Panel\\Keyboard", "PrintScreenKeyForSnippingEnabled").is_none_or(|v| v != 0)
}

pub fn prtsc_hint_shown() -> bool {
    flag("PrtScHintShown", false)
}

pub fn set_prtsc_hint_shown() {
    set_number("PrtScHintShown", 1);
}

/// Look for a newer release once a day.
pub fn check_updates() -> bool {
    flag("CheckUpdates", true)
}

pub fn set_check_updates(on: bool) {
    set_number("CheckUpdates", on as u32);
}

/// Where the editor's window was when it last closed (see
/// `window::placement`).
pub fn window_placement() -> Option<String> {
    reg::get_string(OWN_KEY, "WindowPlacement")
}

pub fn set_window_placement(p: &str) {
    let _ = reg::set_string(OWN_KEY, "WindowPlacement", p);
}

/// The newer version that the last check found.
pub fn update_available() -> Option<String> {
    reg::get_string(OWN_KEY, "UpdateAvailable")
}

pub fn set_update_available(version: Option<&str>) {
    match version {
        Some(v) => drop(reg::set_string(OWN_KEY, "UpdateAvailable", v)),
        None => reg::delete_value(OWN_KEY, "UpdateAvailable"),
    }
}

/// When the last check was made, in seconds since 1970.
pub fn last_update_check() -> u64 {
    reg::get_string(OWN_KEY, "LastUpdateCheck").and_then(|s| s.parse().ok()).unwrap_or(0)
}

pub fn set_last_update_check(t: u64) {
    let _ = reg::set_string(OWN_KEY, "LastUpdateCheck", &t.to_string());
}

/// Whether some copy of Pixust starts at sign-in.
pub fn autostart_enabled() -> bool {
    reg::get_string(RUN_KEY, RUN_VALUE).is_some()
}

/// Whether `daemon` itself does (not a copy that has since moved).
pub fn autostarts(daemon: &std::path::Path) -> bool {
    reg::get_string(RUN_KEY, RUN_VALUE).is_some_and(|c| c.eq_ignore_ascii_case(&run_command(daemon)))
}

fn run_command(daemon: &std::path::Path) -> String {
    format!("\"{}\"", daemon.display())
}

/// Start `daemon` when the user signs in, or stop doing so.
pub fn set_autostart(daemon: Option<&std::path::Path>) {
    match daemon {
        Some(exe) => {
            let _ = reg::set_string(RUN_KEY, RUN_VALUE, &run_command(exe));
        }
        None => reg::delete_value(RUN_KEY, RUN_VALUE),
    }
}

// ---- screenshots folder ------------------------------------------------------

/// The folder the user chose for screenshots, if any.
pub fn save_folder() -> Option<std::path::PathBuf> {
    reg::get_string(OWN_KEY, "SaveFolder").filter(|s| !s.is_empty()).map(Into::into)
}

/// Choose the screenshots folder; `None`: back to the default.
pub fn set_save_folder(dir: Option<&std::path::Path>) {
    match dir {
        Some(d) => {
            let _ = reg::set_string(OWN_KEY, "SaveFolder", &d.to_string_lossy());
        }
        None => reg::delete_value(OWN_KEY, "SaveFolder"),
    }
}

// ---- appearance ---------------------------------------------------------------

/// Light or dark UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ThemeMode {
    /// Follow the Windows setting, live.
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark];
}

pub fn theme_mode() -> ThemeMode {
    match reg::get_dword(OWN_KEY, "Theme") {
        Some(1) => ThemeMode::Light,
        Some(2) => ThemeMode::Dark,
        _ => ThemeMode::System,
    }
}

pub fn set_theme_mode(m: ThemeMode) {
    set_number("Theme", m as u32);
}

/// UI language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    ZhTw,
    En,
    Ja,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::ZhTw, Lang::En, Lang::Ja];

    fn code(self) -> &'static str {
        match self {
            Lang::ZhTw => "zh-TW",
            Lang::En => "en",
            Lang::Ja => "ja",
        }
    }

    /// The language's name in itself, for the language menu.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::ZhTw => "繁體中文",
            Lang::En => "English",
            Lang::Ja => "日本語",
        }
    }

    /// A UI font with the right glyph shapes for the language (Han
    /// characters are drawn differently in Chinese and Japanese fonts).
    pub fn ui_font(self) -> &'static str {
        match self {
            Lang::ZhTw => "Microsoft JhengHei UI",
            Lang::En => "Segoe UI",
            Lang::Ja => "Yu Gothic UI",
        }
    }

    /// The Windows display language, mapped to the languages Pixust has.
    pub fn system() -> Lang {
        use windows::Win32::Globalization::GetUserDefaultUILanguage;
        // Primary language id: low 10 bits of the LANGID.
        match unsafe { GetUserDefaultUILanguage() } & 0x3FF {
            0x04 => Lang::ZhTw, // Chinese (all variants)
            0x11 => Lang::Ja,
            _ => Lang::En,
        }
    }
}

/// The chosen language, or the system's if none was chosen.
pub fn lang() -> Lang {
    reg::get_string(OWN_KEY, "Language")
        .and_then(|s| Lang::ALL.into_iter().find(|l| l.code() == s))
        .unwrap_or_else(Lang::system)
}

pub fn set_lang(l: Lang) {
    let _ = reg::set_string(OWN_KEY, "Language", l.code());
}

// ---- editing and saving -------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditOptions {
    /// Turn freehand strokes that look like a shape into that shape.
    pub recognize_shapes: bool,
    /// Ask before Ctrl+S replaces the opened file.
    pub confirm_overwrite: bool,
    pub jpeg_quality: u8,
    pub webp_lossy: bool,
    /// Used when `webp_lossy`.
    pub webp_quality: u8,
}

impl Default for EditOptions {
    fn default() -> Self {
        Self {
            recognize_shapes: true,
            confirm_overwrite: true,
            jpeg_quality: 90,
            webp_lossy: false,
            webp_quality: 85,
        }
    }
}

impl EditOptions {
    pub fn load() -> Self {
        let d = Self::default();
        let quality = |name, default| reg::get_dword(OWN_KEY, name).map_or(default, |v| v.clamp(1, 100) as u8);
        Self {
            recognize_shapes: flag("RecognizeShapes", d.recognize_shapes),
            confirm_overwrite: flag("ConfirmOverwrite", d.confirm_overwrite),
            jpeg_quality: quality("JpegQuality", d.jpeg_quality),
            webp_lossy: flag("WebpLossy", d.webp_lossy),
            webp_quality: quality("WebpQuality", d.webp_quality),
        }
    }

    pub fn save(&self) {
        set_number("RecognizeShapes", self.recognize_shapes as u32);
        set_number("ConfirmOverwrite", self.confirm_overwrite as u32);
        set_number("JpegQuality", self.jpeg_quality as u32);
        set_number("WebpLossy", self.webp_lossy as u32);
        set_number("WebpQuality", self.webp_quality as u32);
    }
}

// ---- hotkeys ------------------------------------------------------------------

/// A key combination for `RegisterHotKey`: a letter, digit or function key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Virtual-key code.
    pub vk: u16,
}

impl Default for Hotkey {
    fn default() -> Self {
        Self { ctrl: false, alt: true, shift: true, vk: b'S' as u16 }
    }
}

const VK_F1: u16 = 0x70;
const VK_F24: u16 = 0x87;

impl Hotkey {
    /// `key` as "a", "7" or "f9" (any case). `None` if the combination would
    /// take a key needed for typing, or one Windows keeps to itself.
    pub fn new(ctrl: bool, alt: bool, shift: bool, key: &str) -> Option<Self> {
        let key = key.to_ascii_uppercase();
        let b = key.as_bytes();
        let function = key.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()).filter(|n| (1..=24).contains(n));
        let vk = match function {
            Some(n) => VK_F1 + n - 1,
            None if b.len() == 1 && b[0].is_ascii_alphanumeric() => b[0] as u16,
            None => return None,
        };
        let allowed = match function {
            Some(4) if alt => false,          // closes windows
            Some(12) => ctrl || alt || shift, // plain F12 belongs to debuggers
            Some(_) => true,
            None => ctrl || alt,
        };
        allowed.then_some(Self { ctrl, alt, shift, vk })
    }

    /// Like [`Hotkey::new`], for a key as typed: Shift+4 may arrive as "$"
    /// without Shift. Which digit that is depends on the keyboard layout.
    pub fn typed(ctrl: bool, alt: bool, shift: bool, key: &str) -> Option<Self> {
        use windows::Win32::UI::Input::KeyboardAndMouse::VkKeyScanW;
        if let &[c] = key.encode_utf16().collect::<Vec<_>>().as_slice()
            && !key.as_bytes()[0].is_ascii_alphanumeric()
        {
            // Low byte: the key; bit 8: with Shift. -1: no such key.
            let scan = unsafe { VkKeyScanW(c) } as u16;
            let vk = (scan & 0xFF) as u8;
            if scan != u16::MAX && vk.is_ascii_digit() {
                return Self::new(ctrl, alt, shift || scan & 0x100 != 0, &(vk as char).to_string());
            }
        }
        Self::new(ctrl, alt, shift, key)
    }

    pub fn parse(s: &str) -> Option<Self> {
        let (mods, key) = s.rsplit_once('+').unwrap_or(("", s));
        let has = |m: &str| mods.split('+').any(|x| x.eq_ignore_ascii_case(m));
        Self::new(has("Ctrl"), has("Alt"), has("Shift"), key)
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if on {
                f.write_str(name)?;
            }
        }
        match self.vk {
            VK_F1..=VK_F24 => write!(f, "F{}", self.vk - VK_F1 + 1),
            vk => write!(f, "{}", vk as u8 as char),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotkeyOptions {
    pub print_screen: bool,
    pub custom: Hotkey,
}

impl HotkeyOptions {
    pub fn load() -> Self {
        Self {
            print_screen: flag("UsePrintScreen", true),
            custom: reg::get_string(OWN_KEY, "Hotkey").and_then(|s| Hotkey::parse(&s)).unwrap_or_default(),
        }
    }

    pub fn save(&self) {
        set_number("UsePrintScreen", self.print_screen as u32);
        let _ = reg::set_string(OWN_KEY, "Hotkey", &self.custom.to_string());
    }
}

// ---- talking to the daemon ----------------------------------------------------

/// Window class of the daemon's hidden window.
pub const DAEMON_CLASS: &str = "PixustDaemon";

/// Which hotkeys a running daemon managed to register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DaemonStatus {
    pub print_screen: bool,
    pub custom: bool,
}

impl DaemonStatus {
    const ALIVE: isize = 1;
    const PRINT_SCREEN: isize = 2;
    const CUSTOM: isize = 4;

    /// The daemon's reply to [`settings_changed_message`].
    pub fn to_reply(self) -> isize {
        Self::ALIVE
            | if self.print_screen { Self::PRINT_SCREEN } else { 0 }
            | if self.custom { Self::CUSTOM } else { 0 }
    }

    fn from_reply(r: isize) -> Option<Self> {
        (r & Self::ALIVE != 0)
            .then_some(Self { print_screen: r & Self::PRINT_SCREEN != 0, custom: r & Self::CUSTOM != 0 })
    }
}

/// Window message that tells the daemon to read its settings again.
pub fn settings_changed_message() -> u32 {
    use windows::{Win32::UI::WindowsAndMessaging::RegisterWindowMessageW, core::w};
    unsafe { RegisterWindowMessageW(w!("PixustSettingsChanged")) }
}

/// Have a running daemon apply the current settings. `None`: not running.
pub fn notify_daemon() -> Option<DaemonStatus> {
    use windows::{
        Win32::{
            Foundation::{LPARAM, WPARAM},
            UI::WindowsAndMessaging::{FindWindowW, SMTO_ABORTIFHUNG, SendMessageTimeoutW},
        },
        core::HSTRING,
    };
    unsafe {
        let hwnd = FindWindowW(&HSTRING::from(DAEMON_CLASS), None).ok()?;
        let mut reply = 0usize;
        let (w, l) = (WPARAM(0), LPARAM(0));
        SendMessageTimeoutW(hwnd, settings_changed_message(), w, l, SMTO_ABORTIFHUNG, 500, Some(&mut reply));
        DaemonStatus::from_reply(reply as isize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_codes_roundtrip() {
        for l in Lang::ALL {
            assert_eq!(Lang::ALL.into_iter().find(|x| x.code() == l.code()), Some(l));
        }
    }

    #[test]
    fn hotkeys_roundtrip() {
        assert_eq!(Hotkey::default().to_string(), "Alt+Shift+S");
        for s in ["Alt+Shift+S", "Ctrl+Shift+A", "Alt+7", "Ctrl+Alt+Shift+F12", "F9", "F24"] {
            assert_eq!(Hotkey::parse(s).map(|h| h.to_string()).as_deref(), Some(s));
        }
        for s in ["A", "Shift+A", "Alt+F4", "F12", "Ctrl+", "", "Ctrl+Enter", "F25", "Ctrl+é"] {
            assert_eq!(Hotkey::parse(s), None, "{s}");
        }
    }

    #[test]
    fn typed_digits() {
        use windows::Win32::UI::Input::KeyboardAndMouse::VkKeyScanW;
        // Whatever this machine's layout types with Shift+4, if anything.
        let typed = (0x21u8..0x7F).find(|&c| unsafe { VkKeyScanW(c as u16) } == 0x100 | b'4' as i16);
        if let Some(c) = typed {
            let h = Hotkey::typed(true, false, false, &(c as char).to_string()).map(|h| h.to_string());
            assert_eq!(h.as_deref(), Some("Ctrl+Shift+4"));
        }
        assert_eq!(Hotkey::typed(false, true, true, "s"), Some(Hotkey::default()));
        assert_eq!(Hotkey::typed(true, false, false, "enter"), None);
        assert_eq!(Hotkey::typed(true, false, false, ""), None);
    }

    #[test]
    fn daemon_replies_roundtrip() {
        for (p, c) in [(false, false), (true, false), (false, true), (true, true)] {
            let s = DaemonStatus { print_screen: p, custom: c };
            assert_eq!(DaemonStatus::from_reply(s.to_reply()), Some(s));
        }
        assert_eq!(DaemonStatus::from_reply(0), None, "an older daemon does not answer");
    }
}
