//! Win32 calls on the editor's window, by raw HWND (GPUI does not expose
//! these).

use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, MonitorFromRect},
    Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
    UI::WindowsAndMessaging::{
        GetCursorPos, GetWindowPlacement, PostMessageW, SW_HIDE, SW_SHOW, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED,
        SW_SHOWNORMAL, SetForegroundWindow, SW_HIDE as HIDE, SetWindowPlacement, ShowWindow, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
    },
};
use windows::core::BOOL;

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut _)
}

fn set_bool(raw: isize, attr: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE, on: bool) {
    let v = BOOL::from(on);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd(raw),
            attr,
            &v as *const _ as *const _,
            size_of::<BOOL>() as u32,
        );
    }
}

/// Dark or light title bar (and Mica tint), independent of the system theme.
pub fn set_dark_title_bar(raw: isize, dark: bool) {
    set_bool(raw, DWMWA_USE_IMMERSIVE_DARK_MODE, dark);
}

/// Open the window's system menu (move, size, close...) at the pointer.
pub fn show_system_menu(raw: isize) {
    // What the taskbar sends for this; not in the SDK headers. Posted, so
    // that the menu's message loop does not run inside our caller.
    const WM_POPUPSYSTEMMENU: u32 = 0x0313;
    let mut p = POINT::default();
    unsafe {
        if GetCursorPos(&mut p).is_ok() {
            let at = LPARAM((((p.y & 0xFFFF) << 16) | (p.x & 0xFFFF)) as isize);
            let _ = PostMessageW(Some(hwnd(raw)), WM_POPUPSYSTEMMENU, WPARAM(0), at);
        }
    }
}

/// Hide at once, without the fade-out animation (the screen is captured
/// right after).
pub fn hide(raw: isize) {
    set_bool(raw, DWMWA_TRANSITIONS_FORCEDISABLED, true);
    unsafe {
        let _ = ShowWindow(hwnd(raw), SW_HIDE);
    }
}

/// Where the window is, to open there next time: its restored position and
/// size, in physical pixels, and whether it is maximized, as
/// `left,top,right,bottom,maximized`.
pub fn placement(raw: isize) -> Option<String> {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe { GetWindowPlacement(hwnd(raw), &mut p).ok()? };
    let max = p.showCmd == SW_SHOWMAXIMIZED.0 as u32
        || (p.showCmd == SW_SHOWMINIMIZED.0 as u32 && p.flags.contains(WPF_RESTORETOMAXIMIZED));
    let r = p.rcNormalPosition;
    Some(format!("{},{},{},{},{}", r.left, r.top, r.right, r.bottom, max as u8))
}

/// What `placement` wrote; `None` if it is not that, or too small (or too
/// far out) to be a window.
pub fn parse_placement(s: &str) -> Option<([i32; 4], bool)> {
    const FAR: u32 = 1_000_000;
    let v: Vec<i32> = s.split(',').map(|x| x.trim().parse().ok()).collect::<Option<_>>()?;
    let [l, t, r, b, max] = v[..] else { return None };
    if v[..4].iter().any(|x| x.unsigned_abs() > FAR) {
        return None;
    }
    (r - l >= 200 && b - t >= 150 && matches!(max, 0 | 1)).then_some(([l, t, r, b], max == 1))
}

/// Whether `placement`'s text can be restored: its title bar is on some
/// screen (not on a monitor since unplugged, say).
pub fn placement_fits(s: &str) -> bool {
    let Some(([l, t, r, _], _)) = parse_placement(s) else { return false };
    // The placement is in workspace coordinates: off by the primary
    // monitor's taskbar when that is at the top or on the left.
    let (dx, dy) = unsafe {
        let primary = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(primary, &mut info).as_bool() {
            (info.rcWork.left - info.rcMonitor.left, info.rcWork.top - info.rcMonitor.top)
        } else {
            (0, 0)
        }
    };
    let title_bar = RECT { left: l + dx, top: t + dy, right: r + dx, bottom: t + dy + 40 };
    !unsafe { MonitorFromRect(&title_bar, MONITOR_DEFAULTTONULL) }.is_invalid()
}

/// Show the window where `placement` saw it. Whether it did.
pub fn restore_placement(raw: isize, s: &str) -> bool {
    if !placement_fits(s) {
        return false;
    }
    let Some(([l, t, r, b], max)) = parse_placement(s) else { return false };
    let mut p = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        showCmd: HIDE.0 as u32,
        rcNormalPosition: RECT { left: l, top: t, right: r, bottom: b },
        ..Default::default()
    };
    unsafe {
        // First still hidden: on a monitor of another scale, Windows then
        // rescales the window, and the second call puts back the size.
        let _ = SetWindowPlacement(hwnd(raw), &p);
        p.showCmd = if max { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL }.0 as u32;
        SetWindowPlacement(hwnd(raw), &p).is_ok()
    }
}

pub fn show_and_focus(raw: isize) {
    unsafe {
        let _ = ShowWindow(hwnd(raw), SW_SHOW);
        let _ = SetForegroundWindow(hwnd(raw));
    }
    set_bool(raw, DWMWA_TRANSITIONS_FORCEDISABLED, false);
}

#[cfg(test)]
mod tests {
    use super::parse_placement;

    #[test]
    fn placement_text() {
        assert_eq!(parse_placement("-1900,100,-700,900,1"), Some(([-1900, 100, -700, 900], true)));
        assert_eq!(parse_placement("10,20,1210,820,0"), Some(([10, 20, 1210, 820], false)));
        assert_eq!(parse_placement("10,20,50,820,0"), None);
        assert_eq!(parse_placement("10,20,1210,820"), None);
        assert_eq!(parse_placement("10,20,1210,820,2"), None);
        assert_eq!(parse_placement("x"), None);
        assert_eq!(parse_placement("-2147483648,0,2147483647,800,0"), None);
    }
}
