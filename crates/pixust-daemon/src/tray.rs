//! Tray icon, its menu and notifications.

use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Shell::{
            NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_LARGE_ICON, NIIF_NOSOUND, NIIF_USER, NIM_ADD, NIM_DELETE,
            NIM_MODIFY, NIM_SETVERSION, NIN_BALLOONUSERCLICK, NIN_SELECT, NOTIFY_ICON_DATA_FLAGS,
            NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            DestroyIcon,
            AppendMenuW, CreatePopupMenu, DestroyMenu, GetSystemMetrics, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW,
            MF_GRAYED, MF_SEPARATOR, MF_STRING, PostMessageW, SM_CXICON, SM_CXSMICON, SYSTEM_METRICS_INDEX, SetForegroundWindow,
            TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_CONTEXTMENU, WM_NULL,
            DestroyWindow,
        },
    },
};
use windows::core::PCWSTR;

pub const WM_TRAY: u32 = WM_APP + 1;
const ICON_ID: u32 = 1;
/// NIN_SELECT | NINF_KEY (not exported by the windows crate).
const NIN_KEYSELECT: u32 = NIN_SELECT | 0x1;

const CMD_CAPTURE: u32 = 1;
const CMD_OPEN_LAST: u32 = 2;
const CMD_OPEN_FILE: u32 = 3;
const CMD_OPEN_FOLDER: u32 = 4;
const CMD_SETTINGS: u32 = 5;
const CMD_EXIT: u32 = 6;

fn copy_wide<const N: usize>(dst: &mut [u16; N], s: &str) {
    let mut i = 0;
    for c in s.encode_utf16().take(N - 1) {
        dst[i] = c;
        i += 1;
    }
    dst[i] = 0;
}

fn base(hwnd: HWND, flags: NOTIFY_ICON_DATA_FLAGS) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        uFlags: flags,
        ..Default::default()
    }
}

pub fn add(hwnd: HWND, tip: &str) {
    let mut nid = base(hwnd, NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP);
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = make_icon(SM_CXSMICON);
    copy_wide(&mut nid.szTip, tip);
    nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
        // The shell has made its own copy.
        let _ = DestroyIcon(nid.hIcon);
    }
}

/// Change the tooltip (after a language change).
pub fn set_tip(hwnd: HWND, tip: &str) {
    let mut nid = base(hwnd, NIF_TIP | NIF_SHOWTIP);
    copy_wide(&mut nid.szTip, tip);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

pub fn remove(hwnd: HWND) {
    let nid = base(hwnd, NOTIFY_ICON_DATA_FLAGS(0));
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

thread_local! {
    /// Loaded for the first notification, then kept.
    static BALLOON_ICON: HICON = make_icon(SM_CXICON);
}

/// A notification from the tray icon (a toast on Windows 10/11).
pub fn notify(hwnd: HWND, title: &str, text: &str) {
    let mut nid = base(hwnd, NIF_INFO);
    copy_wide(&mut nid.szInfoTitle, title);
    copy_wide(&mut nid.szInfo, text);
    nid.hBalloonIcon = BALLOON_ICON.with(|i| *i);
    nid.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON | NIIF_NOSOUND;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

pub fn on_message(hwnd: HWND, wp: WPARAM, lp: LPARAM, on_balloon_click: fn()) {
    // NOTIFYICON_VERSION_4: LOWORD(lParam) = event, wParam = anchor point.
    let event = (lp.0 & 0xFFFF) as u32;
    match event {
        NIN_SELECT | NIN_KEYSELECT => crate::start_capture(),
        WM_CONTEXTMENU => {
            let p = POINT { x: (wp.0 & 0xFFFF) as i16 as i32, y: ((wp.0 >> 16) & 0xFFFF) as i16 as i32 };
            show_menu(hwnd, p);
        }
        NIN_BALLOONUSERCLICK => on_balloon_click(),
        _ => {}
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn show_menu(hwnd: HWND, p: POINT) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let t = crate::i18n::strings();
        let items: Vec<(u32, String, bool)> = vec![
            (CMD_CAPTURE, format!("{}\t{}", t.menu_capture, crate::hotkey_label()), true),
            (CMD_OPEN_LAST, t.menu_open_last.into(), crate::last_capture().is_some()),
            (CMD_OPEN_FILE, t.menu_open_file.into(), true),
            (CMD_OPEN_FOLDER, t.menu_open_folder.into(), true),
            (0, String::new(), true),
            (CMD_SETTINGS, t.menu_settings.into(), true),
            (0, String::new(), true),
            (CMD_EXIT, t.menu_exit.into(), true),
        ];
        let mut keep = Vec::new();
        for (id, label, enabled) in items {
            if id == 0 {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                continue;
            }
            let mut flags = MF_STRING;
            if !enabled {
                flags |= MF_GRAYED;
            }
            let w = wide(&label);
            let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(w.as_ptr()));
            keep.push(w);
        }
        // Required so the menu closes when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_BOTTOMALIGN,
            p.x,
            p.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        if cmd.0 != 0 {
            on_command(cmd.0 as u32);
        }
        if cmd.0 == CMD_EXIT as i32 {
            let _ = DestroyWindow(hwnd);
        }
    }
}

pub fn on_command(id: u32) {
    match id {
        CMD_CAPTURE => crate::start_capture(),
        CMD_OPEN_LAST => {
            if let Some(p) = crate::last_capture() {
                crate::open_editor(Some(p.as_os_str()));
            }
        }
        CMD_OPEN_FILE => crate::open_editor(Some(std::ffi::OsStr::new("--open"))),
        CMD_OPEN_FOLDER => {
            let _ = std::process::Command::new("explorer").arg(pixust_win::screenshot_dir()).spawn();
        }
        CMD_SETTINGS => crate::open_editor(Some(std::ffi::OsStr::new("--settings"))),
        _ => {}
    }
}

/// The app icon (resource 1, built from `assets/brand/pixust.ico`) at one of
/// the system's icon sizes, so Windows picks the matching image instead of scaling.
fn make_icon(size: SYSTEM_METRICS_INDEX) -> HICON {
    unsafe {
        let size = GetSystemMetrics(size);
        let Ok(module) = GetModuleHandleW(None) else { return HICON::default() };
        LoadImageW(Some(module.into()), PCWSTR(1 as _), IMAGE_ICON, size, size, LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0))
            .unwrap_or_default()
    }
}
