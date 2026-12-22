//! Installing for the current user, and removing it again. No administrator
//! rights: files in `%LOCALAPPDATA%\Pixust`, registration in HKCU.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, LPARAM, WPARAM},
        System::{
            Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile},
            Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
        },
        UI::{
            Shell::{FOLDERID_LocalAppData, FOLDERID_Programs, IShellLinkW, ShellLink},
            WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE},
        },
    },
    core::{HSTRING, Interface},
};

use crate::{
    assoc, reg,
    settings::{self, DAEMON_CLASS, Lang},
};

pub const EDITOR: &str = "pixust.exe";
pub const DAEMON: &str = "pixust-daemon.exe";

/// Everything an installation touches.
#[derive(Clone, Debug)]
pub struct Layout {
    pub dir: PathBuf,
    pub shortcut: PathBuf,
    /// Registry key standing for `HKCU\Software`.
    pub software: String,
}

impl Layout {
    pub fn current_user() -> Option<Self> {
        Some(Self {
            dir: crate::known_folder(&FOLDERID_LocalAppData)?.join("Pixust"),
            shortcut: crate::known_folder(&FOLDERID_Programs)?.join("Pixust.lnk"),
            software: assoc::SOFTWARE.into(),
        })
    }

    /// The installation that `exe` belongs to.
    pub fn of(exe: &Path) -> Option<Self> {
        Some(Self { dir: exe.parent()?.to_path_buf(), ..Self::current_user()? })
    }

    fn uninstall_key(&self) -> String {
        format!("{}\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Pixust", self.software)
    }

    fn run_key(&self) -> String {
        format!("{}\\Microsoft\\Windows\\CurrentVersion\\Run", self.software)
    }

    pub fn is_installed(&self) -> bool {
        reg::get_string(&self.uninstall_key(), "InstallLocation").is_some_and(|d| Path::new(&d) == self.dir)
    }
}

/// Where [`move_aside`] puts old versions.
fn old_names(path: &Path) -> impl Iterator<Item = PathBuf> {
    (0..20).map(|n| path.with_extension(format!("old{n}")))
}

/// Windows lets a running program be renamed but not replaced or deleted:
/// move it out of the way, so updating works while the editor is open.
fn move_aside(path: &Path) -> io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let old = old_names(path)
        .find(|p| !p.exists() || fs::remove_file(p).is_ok())
        .ok_or_else(|| io::Error::other("too many old versions are still running"))?;
    fs::rename(path, &old)?;
    let _ = fs::remove_file(old);
    Ok(())
}

/// Delete a program for good. One that is running cannot be deleted, but it
/// can move out: to the temp folder, which Windows cleans up.
fn discard(path: &Path) -> io::Result<()> {
    if !path.exists() || fs::remove_file(path).is_ok() {
        return Ok(());
    }
    let temp = |n: u32| std::env::temp_dir().join(format!("pixust-removed-{}-{n}.tmp", std::process::id()));
    let free = (0..100).map(temp).find(|p| !p.exists()).ok_or_else(|| io::Error::other("the temp folder is full"))?;
    // The temp folder may be on another drive.
    fs::rename(path, free).or_else(|_| move_aside(path))
}

/// Delete the leftovers of [`move_aside`] that have stopped running.
fn sweep(dir: &Path) {
    for name in [EDITOR, DAEMON] {
        for old in old_names(&dir.join(name)) {
            let _ = fs::remove_file(old);
        }
    }
}

pub fn install(l: &Layout, editor: &[u8], daemon: &[u8], version: &str, exts: &[&str]) -> Result<(), String> {
    let text = |e: io::Error| e.to_string();
    fs::create_dir_all(&l.dir).map_err(text)?;
    sweep(&l.dir);
    for (name, data) in [(EDITOR, editor), (DAEMON, daemon)] {
        let (path, new) = (l.dir.join(name), l.dir.join(format!("{name}.new")));
        // Write it out completely before touching the old version.
        fs::write(&new, data).map_err(text)?;
        move_aside(&path).map_err(text)?;
        fs::rename(&new, &path).map_err(text)?;
    }
    let exe = l.dir.join(EDITOR);
    shortcut(&l.shortcut, &exe)?;
    assoc::register(&l.software, &exe, exts)?;

    let key = l.uninstall_key();
    let remove = format!("\"{}\" --uninstall", l.dir.join(DAEMON).display());
    reg::set_string(&key, "DisplayName", "Pixust")?;
    reg::set_string(&key, "DisplayVersion", version)?;
    reg::set_string(&key, "Publisher", "Pixust")?;
    reg::set_string(&key, "DisplayIcon", &format!("{},0", exe.display()))?;
    reg::set_string(&key, "InstallLocation", &l.dir.display().to_string())?;
    reg::set_string(&key, "UninstallString", &remove)?;
    reg::set_string(&key, "QuietUninstallString", &format!("{remove} --quiet"))?;
    reg::set_dword(&key, "EstimatedSize", ((editor.len() + daemon.len()) / 1024) as u32)?;
    reg::set_dword(&key, "NoModify", 1)?;
    reg::set_dword(&key, "NoRepair", 1)
}

/// Remove what [`install`] put there, and the settings. Screenshots stay.
pub fn uninstall(l: &Layout, exts: &[&str]) -> Result<(), String> {
    assoc::unregister(&l.software, exts);
    let ours = format!("\"{}\"", l.dir.join(DAEMON).display());
    if reg::get_string(&l.run_key(), "Pixust").is_some_and(|c| c.eq_ignore_ascii_case(&ours)) {
        reg::delete_value(&l.run_key(), "Pixust");
    }
    reg::delete_tree(&format!("{}\\Pixust", l.software));
    let _ = fs::remove_file(&l.shortcut);
    let mut result = Ok(());
    for name in [EDITOR, DAEMON] {
        // Old versions too: an editor may have stayed open through an update.
        let path = l.dir.join(name);
        for p in old_names(&path).chain([path.clone()]) {
            if let Err(e) = discard(&p) {
                result = Err(e.to_string());
            }
        }
    }
    // Only if empty: anything else in there is not ours to delete.
    let _ = fs::remove_dir(&l.dir);
    // Kept after a failure, so that it can be tried again.
    if result.is_ok() {
        reg::delete_tree(&l.uninstall_key());
    }
    result
}

fn shortcut(path: &Path, target: &Path) -> Result<(), String> {
    let make = || -> windows::core::Result<()> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(target))?;
            if let Some(dir) = target.parent() {
                link.SetWorkingDirectory(&HSTRING::from(dir))?;
            }
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(path), true)
        }
    };
    make().map_err(|e| e.message())
}

/// Install the two programs, choose whether the daemon starts at sign-in,
/// and start it: all that the installer does, whichever window it shows.
pub fn install_and_start(l: &Layout, editor: &[u8], daemon: &[u8], version: &str, autostart: bool) -> Result<(), String> {
    stop_daemon();
    install(l, editor, daemon, version, assoc::EXTS)?;
    let daemon = l.dir.join(DAEMON);
    settings::set_autostart(autostart.then_some(daemon.as_path()));
    std::process::Command::new(daemon).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// The installer's words, shared by its window in the editor
/// (`pixust --setup`) and the system dialog it falls back on.
pub struct SetupText {
    pub title: &'static str,
    /// `{0}`: version.
    pub ask: &'static str,
    /// `{0}`: version.
    pub ask_update: &'static str,
    pub note: &'static str,
    /// `{0}`: folder.
    pub folder: &'static str,
    pub install: &'static str,
    pub update: &'static str,
    pub cancel: &'static str,
    pub autostart: &'static str,
    pub installing: &'static str,
    pub done: &'static str,
    pub done_detail: &'static str,
    pub open: &'static str,
    pub close: &'static str,
    pub failed: &'static str,
    /// The unpacked files changed before they were installed.
    pub changed: &'static str,
}

pub fn setup_text(lang: Lang) -> SetupText {
    match lang {
        Lang::ZhTw => SetupText {
            title: "安裝 Pixust",
            ask: "安裝 Pixust {0}",
            ask_update: "更新為 Pixust {0}",
            note: "只為你的帳號安裝，不需要系統管理員權限。",
            folder: "安裝位置：{0}",
            install: "安裝",
            update: "更新",
            cancel: "取消",
            autostart: "開機時自動啟動截圖服務",
            installing: "正在安裝…",
            done: "Pixust 已安裝完成",
            done_detail: "截圖服務已在系統匣執行。快捷鍵和檔案關聯可以在 Pixust 的設定頁調整。",
            open: "開啟 Pixust",
            close: "關閉",
            failed: "安裝失敗",
            changed: "暫存資料夾中的檔案在安裝前被更動過，已停止安裝。",
        },
        Lang::En => SetupText {
            title: "Install Pixust",
            ask: "Install Pixust {0}",
            ask_update: "Update to Pixust {0}",
            note: "Installs for your account only. No administrator rights are needed.",
            folder: "Folder: {0}",
            install: "Install",
            update: "Update",
            cancel: "Cancel",
            autostart: "Start the screenshot service with Windows",
            installing: "Installing…",
            done: "Pixust is installed",
            done_detail: "The screenshot service is running in the tray. Hotkeys and file associations are on Pixust's settings page.",
            open: "Open Pixust",
            close: "Close",
            failed: "Installation failed",
            changed: "The unpacked files changed before they could be installed, so nothing was installed.",
        },
        Lang::Ja => SetupText {
            title: "Pixust のインストール",
            ask: "Pixust {0} をインストール",
            ask_update: "Pixust {0} に更新",
            note: "現在のユーザーのみにインストールします。管理者権限は不要です。",
            folder: "インストール先：{0}",
            install: "インストール",
            update: "更新",
            cancel: "キャンセル",
            autostart: "Windows の起動時にキャプチャサービスを開始",
            installing: "インストールしています…",
            done: "Pixust をインストールしました",
            done_detail: "キャプチャサービスがトレイで動作しています。ショートカットキーとファイルの関連付けは設定ページで変更できます。",
            open: "Pixust を開く",
            close: "閉じる",
            failed: "インストールに失敗しました",
            changed: "展開したファイルがインストール前に変更されたため、インストールを中止しました。",
        },
    }
}

/// How `pixust --setup` ends, as its exit code.
pub mod setup_exit {
    pub const INSTALLED: i32 = 0;
    pub const CANCELLED: i32 = 1;
    pub const FAILED: i32 = 2;
}

/// Ask a running daemon to quit, and wait until it has.
pub fn stop_daemon() {
    unsafe {
        let Ok(hwnd) = FindWindowW(&HSTRING::from(DAEMON_CLASS), None) else { return };
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid);
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        if let Ok(p) = process {
            WaitForSingleObject(p, 3000);
            let _ = CloseHandle(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_update_uninstall() {
        let base = std::env::temp_dir().join(format!("pixust-install-test-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let l = Layout {
            dir: base.join("Pixust"),
            shortcut: base.join("Pixust.lnk"),
            software: format!("Software\\PixustTest-install-{}", std::process::id()),
        };
        install(&l, b"editor 1", b"daemon 1", "1.0", &["png"]).unwrap();
        assert!(l.is_installed() && l.shortcut.exists());
        assert!(assoc::is_registered(&l.software, &l.dir.join(EDITOR)));

        install(&l, b"editor 2", b"daemon 2", "2.0", &["png"]).unwrap();
        assert_eq!(fs::read(l.dir.join(EDITOR)).unwrap(), b"editor 2");
        assert_eq!(fs::read_dir(&l.dir).unwrap().count(), 2, "no leftovers");

        // Someone else's file keeps the folder alive.
        fs::write(l.dir.join("notes.txt"), b"mine").unwrap();
        reg::set_string(&l.run_key(), "Pixust", &format!("\"{}\"", l.dir.join(DAEMON).display())).unwrap();
        uninstall(&l, &["png"]).unwrap();
        assert!(!l.is_installed() && !l.shortcut.exists());
        assert!(reg::get_string(&l.run_key(), "Pixust").is_none());
        let left: Vec<_> = fs::read_dir(&l.dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["notes.txt"]);

        fs::remove_dir_all(&base).unwrap();
        reg::delete_tree(&l.software);
    }
}
