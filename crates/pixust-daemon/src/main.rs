//! Pixust daemon: lives in the tray, owns the capture hotkey, shows the
//! selection overlay, and hands results to the clipboard, the screenshot
//! folder and (on request) the editor.
//!
//! Plain Win32, no GUI framework: idle it is a message loop and a tray icon.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod hdr;
mod i18n;
mod overlay;
mod tray;

use std::{cell::RefCell, path::PathBuf, process::Command};

use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemInformation::GetLocalTime,
        Threading::CreateMutexW,
    },
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
        Input::KeyboardAndMouse::{
            HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey, VK_SNAPSHOT,
        },
        WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, PostMessageW,
            PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetTimer, TranslateMessage, WM_APP, WM_COMMAND,
            WM_DESTROY, WM_HOTKEY, WM_TIMER, WNDCLASSW, WINDOW_EX_STYLE, WS_OVERLAPPED,
        },
    },
};
use windows::core::{HSTRING, w};

use pixust_win::{
    assoc, install,
    settings::{self, DaemonStatus, HotkeyOptions},
    update,
};

/// Sent by the worker thread when a capture is done; the result waits in
/// `RESULTS`. Nothing rides on the message itself: any program may post it.
const WM_CAPTURE_SAVED: u32 = WM_APP + 2;

/// Finished captures, for the window's thread. `None`: cancelled.
static RESULTS: std::sync::Mutex<std::collections::VecDeque<Option<Result<Saved, String>>>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());
/// Looks whether an update check is due: a minute after start, then hourly
/// (a check itself is made once a day; see `update::due`). The result is
/// stored for the editor, which marks its settings button; no notification.
const UPDATE_TIMER: usize = 1;

const HOTKEY_PRTSC: i32 = 1;
const HOTKEY_CUSTOM: i32 = 2;

/// What clicking the current notification does.
#[derive(Clone)]
enum BalloonAction {
    None,
    OpenEditor(PathBuf),
    OpenKeyboardSettings,
}

struct State {
    hwnd: HWND,
    last_capture: Option<PathBuf>,
    balloon: BalloonAction,
    hotkeys: HotkeyOptions,
    /// Which of them Windows gave us.
    active: DaemonStatus,
    /// A capture is running in a process of its own.
    child_running: bool,
    taskbar_created: u32,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(s.borrow_mut().as_mut().expect("state initialised")))
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if std::env::args().any(|a| a == "--uninstall") {
            std::process::exit(uninstall());
        }
        if std::env::args().any(|a| a == "--capture-once") {
            std::process::exit(capture_once());
        }
        if std::env::args().any(|a| a == "--selftest") {
            let r = overlay::selftest();
            let _ = std::fs::write(std::env::temp_dir().join("pixust-daemon-selftest.txt"), format!("{r:?}"));
            return;
        }
        // One daemon per session.
        let _mutex = CreateMutexW(None, true, w!("Local\\PixustDaemon"));
        if windows::Win32::Foundation::GetLastError() == windows::Win32::Foundation::ERROR_ALREADY_EXISTS {
            return;
        }

        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("PixustDaemon");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        });
        // A hidden top-level window (not message-only: the tray menu needs a
        // window that can be brought to the foreground).
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Pixust"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .expect("create main window");

        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                hwnd,
                last_capture: None,
                balloon: BalloonAction::None,
                hotkeys: HotkeyOptions::load(),
                active: DaemonStatus { print_screen: false, custom: false },
                child_running: false,
                taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            })
        });
        apply_hotkeys();
        tray::add(hwnd, &tooltip());
        SetTimer(Some(hwnd), UPDATE_TIMER, 60_000, None);

        // Windows 11 gives PrintScreen to its own Snipping Tool by default.
        // Say so once, and how to change it.
        let wanted = with(|s| s.hotkeys.print_screen);
        if wanted && settings::system_prtsc_snipping() && !settings::prtsc_hint_shown() {
            settings::set_prtsc_hint_shown();
            with(|s| s.balloon = BalloonAction::OpenKeyboardSettings);
            let t = i18n::strings();
            tray::notify(hwnd, t.prtsc_title, &t.prtsc_body.replace("{fallback}", &with(|s| s.hotkeys.custom.to_string())));
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        tray::remove(hwnd);
    }
}

/// Read the hotkey settings and register them anew.
fn apply_hotkeys() {
    let o = HotkeyOptions::load();
    with(|s| unsafe {
        let hwnd = Some(s.hwnd);
        let _ = UnregisterHotKey(hwnd, HOTKEY_PRTSC);
        let _ = UnregisterHotKey(hwnd, HOTKEY_CUSTOM);
        let mut mods = MOD_NOREPEAT;
        for (on, m) in [(o.custom.ctrl, MOD_CONTROL), (o.custom.alt, MOD_ALT), (o.custom.shift, MOD_SHIFT)] {
            mods |= if on { m } else { HOT_KEY_MODIFIERS(0) };
        }
        s.active = DaemonStatus {
            print_screen: o.print_screen
                && RegisterHotKey(hwnd, HOTKEY_PRTSC, MOD_NOREPEAT, VK_SNAPSHOT.0 as u32).is_ok(),
            custom: RegisterHotKey(hwnd, HOTKEY_CUSTOM, mods, o.custom.vk as u32).is_ok(),
        };
        s.hotkeys = o;
    });
}

fn tooltip() -> String {
    let t = i18n::strings();
    let (active, custom) = with(|s| (s.active, s.hotkeys.custom.to_string()));
    let keys = match (active.print_screen, active.custom) {
        (true, true) => t.keys_both.replace("{fallback}", &custom),
        (true, false) => "PrintScreen".into(),
        (false, true) => custom,
        (false, false) => return "Pixust".into(),
    };
    t.tooltip.replace("{keys}", &keys)
}

/// The hotkey shown in the tray menu.
pub fn hotkey_label() -> String {
    with(|s| match (s.active.print_screen, s.active.custom) {
        (true, _) => "PrtSc".into(),
        (_, true) => s.hotkeys.custom.to_string(),
        _ => String::new(),
    })
}

/// `pixust-daemon --uninstall [--quiet]`, as registered by the installer.
fn uninstall() -> i32 {
    use windows::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO,
        MESSAGEBOX_STYLE, MessageBoxW,
    };
    let quiet = std::env::args().any(|a| a == "--quiet");
    let t = i18n::strings();
    let ask = |text: &str, style: MESSAGEBOX_STYLE| unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("Pixust"), style)
    };
    let Some(layout) = std::env::current_exe().ok().and_then(|e| install::Layout::of(&e)) else { return 2 };
    // A portable copy must not delete the folder it happens to be in.
    if !layout.is_installed() {
        if !quiet {
            ask(t.not_installed, MB_OK | MB_ICONINFORMATION);
        }
        return 2;
    }
    if !quiet && ask(t.uninstall_ask, MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) != IDYES {
        return 1;
    }
    install::stop_daemon();
    match install::uninstall(&layout, assoc::EXTS) {
        Ok(()) => {
            if !quiet {
                ask(t.uninstall_done, MB_OK | MB_ICONINFORMATION);
            }
            0
        }
        Err(e) => {
            if !quiet {
                ask(&e, MB_OK | MB_ICONERROR);
            }
            2
        }
    }
}

fn editor_exe() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("pixust.exe")))
        .unwrap_or_else(|| PathBuf::from("pixust.exe"))
}

pub fn open_editor(arg: Option<&std::ffi::OsStr>) {
    let mut cmd = Command::new(editor_exe());
    if let Some(a) = arg {
        cmd.arg(a);
    }
    let _ = cmd.spawn();
}

/// `pixust-daemon --capture-once [--parent-pid N]`: one capture for the
/// editor's "+" button, without the tray or hotkeys. Saves and copies like
/// the hotkey does and prints the file's path on stdout.
///
/// Exit code: 0 saved (stderr says if copying failed), 1 cancelled, 2 failed
/// (message on stderr).
fn capture_once() -> i32 {
    use std::{cell::Cell, rc::Rc};
    use windows::Win32::{
        Graphics::Dwm::DwmFlush,
        UI::WindowsAndMessaging::AllowSetForegroundWindow,
    };
    let args: Vec<String> = std::env::args().collect();
    let parent = args
        .iter()
        .position(|a| a == "--parent-pid")
        .and_then(|i| args.get(i + 1))
        .and_then(|p| p.parse::<u32>().ok());
    unsafe {
        // The editor hid itself just before starting us: let that reach the
        // screen before grabbing it.
        let _ = DwmFlush();
        let _ = DwmFlush();
    }
    let windows = capture::window_rects();
    let Some(shot) = capture::grab(&hdr::monitors()) else {
        eprintln!("{}", i18n::strings().grab_error);
        return 2;
    };
    let code = Rc::new(Cell::new(1));
    let done = code.clone();
    overlay::show(shot, windows, move |img| {
        if let Some(img) = img {
            match save_and_copy(&img) {
                Ok(Saved { path, clipboard_error }) => {
                    println!("{}", path.display());
                    if let Some(e) = clipboard_error {
                        eprintln!("{e}");
                    }
                    done.set(0);
                }
                Err(e) => {
                    eprintln!("{e}");
                    done.set(2);
                }
            }
        }
        unsafe {
            // We had the foreground; let the editor take it back.
            if let Some(pid) = parent {
                let _ = AllowSetForegroundWindow(pid);
            }
            PostQuitMessage(0);
        }
    });
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    code.get()
}

pub fn start_capture() {
    if overlay::is_open() {
        return;
    }
    // HDR needs Direct3D, whose driver would stay loaded here for good: leave
    // those captures to a process that ends.
    if !hdr::monitors().is_empty() {
        capture_in_child();
        return;
    }
    // Freeze first: the windows list and pixels are taken before anything of
    // ours appears, so menus and tooltips are captured too.
    let windows = capture::window_rects();
    let hwnd = with(|s| s.hwnd);
    let Some(shot) = capture::grab(&[]) else {
        tray::notify(hwnd, i18n::strings().failed_title, i18n::strings().grab_error);
        return;
    };
    overlay::show(shot, windows, move |img| {
        let Some(img) = img else { return };
        let hwnd_raw = hwnd.0 as isize;
        std::thread::spawn(move || {
            post_result(hwnd_raw, Some(save_and_copy(&img)));
        });
    });
}

/// Run `--capture-once` and report its result like our own.
fn capture_in_child() {
    use std::{os::windows::process::CommandExt, process::Stdio};
    use windows::Win32::{System::Threading::CREATE_NO_WINDOW, UI::WindowsAndMessaging::AllowSetForegroundWindow};
    if with(|s| std::mem::replace(&mut s.child_running, true)) {
        return;
    }
    let spawned = std::env::current_exe().and_then(|exe| {
        Command::new(exe)
            .arg("--capture-once")
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    });
    let Ok(child) = spawned else {
        with(|s| s.child_running = false);
        return;
    };
    unsafe {
        // The hotkey gave us the right to the foreground: pass it on.
        let _ = AllowSetForegroundWindow(child.id());
    }
    let hwnd = with(|s| s.hwnd).0 as isize;
    std::thread::spawn(move || {
        let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
        let result = match child.wait_with_output() {
            Ok(o) if o.status.success() => Some(Ok(Saved {
                path: PathBuf::from(text(&o.stdout)),
                clipboard_error: Some(text(&o.stderr)).filter(|e| !e.is_empty()),
            })),
            Ok(o) if o.status.code() == Some(1) => None, // cancelled
            Ok(o) => Some(Err(text(&o.stderr))),
            Err(e) => Some(Err(e.to_string())),
        };
        post_result(hwnd, result);
    });
}

/// Hand a finished capture to the window's thread. `None`: cancelled.
fn post_result(hwnd: isize, result: Option<Result<Saved, String>>) {
    RESULTS.lock().unwrap_or_else(|e| e.into_inner()).push_back(result);
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_CAPTURE_SAVED, WPARAM(0), LPARAM(0));
    }
}

/// A capture that is on disk.
struct Saved {
    path: PathBuf,
    /// Why it is not on the clipboard, if it is not.
    clipboard_error: Option<String>,
}

fn save_and_copy(img: &image::RgbaImage) -> Result<Saved, String> {
    let png = encode_png(img);
    let clip = pixust_win::copy_image(img, Some(&png));
    let path = new_capture_path();
    std::fs::write(&path, &png).map_err(|e| i18n::strings().save_error.replace("{0}", &e.to_string()))?;
    let clipboard_error = clip.err().map(|e| i18n::strings().clipboard_error.replace("{0}", &e));
    Ok(Saved { path, clipboard_error })
}

fn encode_png(img: &image::RgbaImage) -> Vec<u8> {
    let mut buf = Vec::new();
    let enc = image::codecs::png::PngEncoder::new_with_quality(
        &mut buf,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    );
    image::ImageEncoder::write_image(enc, img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgba8)
        .expect("in-memory PNG encoding cannot fail");
    buf
}

/// `Pictures\Pixust\Pixust_20261219_153012.png`, never overwriting.
fn new_capture_path() -> PathBuf {
    let t = unsafe { GetLocalTime() };
    let stem = format!(
        "Pixust_{:04}{:02}{:02}_{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    let dir = pixust_win::screenshot_dir();
    let mut path = dir.join(format!("{stem}.png"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem}_{n}.png"));
        n += 1;
    }
    path
}

fn on_balloon_click() {
    match with(|s| std::mem::replace(&mut s.balloon, BalloonAction::None)) {
        BalloonAction::OpenEditor(p) => open_editor(Some(p.as_os_str())),
        BalloonAction::OpenKeyboardSettings => {
            pixust_win::shell_open(pixust_win::KEYBOARD_SETTINGS);
        }
        BalloonAction::None => {}
    }
}

pub fn last_capture() -> Option<PathBuf> {
    with(|s| s.last_capture.clone())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            start_capture();
            LRESULT(0)
        }
        tray::WM_TRAY => {
            tray::on_message(hwnd, wp, lp, on_balloon_click);
            LRESULT(0)
        }
        WM_CAPTURE_SAVED => {
            let Some(result) = RESULTS.lock().unwrap_or_else(|e| e.into_inner()).pop_front() else {
                return LRESULT(0);
            };
            with(|s| s.child_running = false);
            match result {
                None => {}
                Some(Ok(Saved { path, clipboard_error })) => {
                    with(|s| {
                        s.last_capture = Some(path.clone());
                        s.balloon = BalloonAction::OpenEditor(path);
                    });
                    let t = i18n::strings();
                    let title = if clipboard_error.is_some() { t.saved_only_title } else { t.saved_title };
                    tray::notify(hwnd, title, t.saved_body);
                }
                Some(Err(e)) => {
                    with(|s| s.balloon = BalloonAction::None);
                    tray::notify(hwnd, i18n::strings().failed_title, &e);
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == UPDATE_TIMER => {
            unsafe { SetTimer(Some(hwnd), UPDATE_TIMER, 60 * 60 * 1000, None) };
            if update::due() {
                // A failure (offline, say) is tried again in an hour.
                std::thread::spawn(|| drop(update::check_and_store()));
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            tray::on_command(wp.0 as u32 & 0xFFFF);
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        m if m == settings::settings_changed_message() => {
            apply_hotkeys();
            tray::set_tip(hwnd, &tooltip());
            LRESULT(with(|s| s.active.to_reply()))
        }
        m if STATE.with(|s| s.borrow().as_ref().is_some_and(|s| s.taskbar_created == m)) => {
            // Explorer restarted: the tray icon is gone, add it back.
            tray::add(hwnd, &tooltip());
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}
