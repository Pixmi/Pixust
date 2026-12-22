//! Pixust installer: one file, no administrator rights, nothing downloaded.
//!
//! `pixust-setup [--quiet] [--autostart]`. Its window is the editor's own
//! (`pixust --setup`, run from a temporary folder), so that it looks like
//! Pixust and follows its theme; where that cannot start, the system's task
//! dialog asks instead. Removing Pixust again is the daemon's job
//! (`pixust-daemon --uninstall`, listed in Windows Settings).

#![windows_subsystem = "windows"]

use std::{fs, io::Read, process::Command};

use pixust_win::{
    install::{self, Layout, setup_exit},
    update,
    settings,
};
use windows::{
    Win32::{
        Foundation::HINSTANCE,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{
                TASKDIALOG_BUTTON, TASKDIALOGCONFIG, TASKDIALOGCONFIG_0, TD_ERROR_ICON, TDCBF_CANCEL_BUTTON,
                TDCBF_CLOSE_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION, TDF_USE_HICON_MAIN, TDF_VERIFICATION_FLAG_CHECKED,
                TaskDialogIndirect,
            },
            WindowsAndMessaging::{HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW},
        },
    },
    core::{BOOL, HSTRING, PCWSTR},
};

const ACTION: i32 = 100;

struct Dialog<'a> {
    title: &'a str,
    heading: &'a str,
    text: &'a str,
    /// The button that does something, next to Cancel or Close.
    action: Option<&'a str>,
    /// A checkbox and its state.
    check: Option<(&'a str, bool)>,
    error: bool,
}

impl Dialog<'_> {
    /// Returns whether the action was chosen, and the checkbox.
    fn show(&self) -> (bool, bool) {
        let [title, heading, text] = [self.title, self.heading, self.text].map(HSTRING::from);
        let action = HSTRING::from(self.action.unwrap_or_default());
        let check = HSTRING::from(self.check.map_or("", |c| c.0));
        let buttons = [TASKDIALOG_BUTTON { nButtonID: ACTION, pszButtonText: PCWSTR(action.as_ptr()) }];
        let mut flags = TDF_ALLOW_DIALOG_CANCELLATION;
        if self.check.is_some_and(|c| c.1) {
            flags |= TDF_VERIFICATION_FLAG_CHECKED;
        }
        unsafe {
            let icon = LoadImageW(GetModuleHandleW(None).ok().map(HINSTANCE::from), PCWSTR(1 as _), IMAGE_ICON, 48, 48, LR_DEFAULTCOLOR);
            let main_icon = match icon {
                Ok(i) if !self.error => {
                    flags |= TDF_USE_HICON_MAIN;
                    TASKDIALOGCONFIG_0 { hMainIcon: HICON(i.0) }
                }
                _ => TASKDIALOGCONFIG_0 { pszMainIcon: TD_ERROR_ICON },
            };
            let config = TASKDIALOGCONFIG {
                cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
                dwFlags: flags,
                dwCommonButtons: if self.check.is_some() { TDCBF_CANCEL_BUTTON } else { TDCBF_CLOSE_BUTTON },
                pszWindowTitle: PCWSTR(title.as_ptr()),
                Anonymous1: main_icon,
                pszMainInstruction: PCWSTR(heading.as_ptr()),
                pszContent: PCWSTR(text.as_ptr()),
                cButtons: self.action.is_some() as u32,
                pButtons: buttons.as_ptr(),
                nDefaultButton: ACTION,
                pszVerificationText: if self.check.is_some() { PCWSTR(check.as_ptr()) } else { PCWSTR::null() },
                ..Default::default()
            };
            let (mut pressed, mut checked) = (0, BOOL::default());
            let _ = TaskDialogIndirect(&config, Some(&mut pressed), None, Some(&mut checked));
            (pressed == ACTION, checked.as_bool())
        }
    }
}

const EDITOR_Z: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pixust.exe.z"));
const DAEMON_Z: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pixust-daemon.exe.z"));

fn unpack(z: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(z).read_to_end(&mut out).map_err(|e| e.to_string())?;
    // Every Windows program starts with "MZ".
    if out.starts_with(b"MZ") { Ok(out) } else { Err("this installer was built without its programs".into()) }
}

fn run(layout: &Layout, autostart: bool) -> Result<(), String> {
    let (editor, daemon) = (unpack(EDITOR_Z)?, unpack(DAEMON_Z)?);
    install::install_and_start(layout, &editor, &daemon, env!("CARGO_PKG_VERSION"), autostart)
}

/// Install through the editor's window. `None`: it could not run, or ended
/// in a way it never chooses (a crash), so the task dialog should ask.
fn with_window(autostart: bool) -> Option<i32> {
    let (editor, daemon) = (unpack(EDITOR_Z).ok()?, unpack(DAEMON_Z).ok()?);
    // A new folder: one that is already there may hold someone else's files
    // (a DLL beside the program would be loaded).
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.subsec_nanos();
    let dir = std::env::temp_dir().join(format!("pixust-setup-{}-{nanos:08x}", std::process::id()));
    fs::create_dir(&dir).ok()?;
    // The window installs what it reads back from the folder: only if it is
    // still what was unpacked.
    let sums = format!("{},{}", update::sha256_hex(&editor).ok()?, update::sha256_hex(&daemon).ok()?);
    let code = (|| {
        fs::write(dir.join(install::EDITOR), &editor).ok()?;
        fs::write(dir.join(install::DAEMON), &daemon).ok()?;
        let mut cmd = Command::new(dir.join(install::EDITOR));
        cmd.args(["--setup", "--expect", &sums]);
        if autostart {
            cmd.arg("--autostart");
        }
        cmd.status().ok()?.code()
    })();
    let _ = fs::remove_dir_all(&dir);
    code.filter(|c| [setup_exit::INSTALLED, setup_exit::CANCELLED, setup_exit::FAILED].contains(c))
}

fn main() {
    let arg = |a: &str| std::env::args().any(|x| x == a);
    let t = install::setup_text(settings::lang());
    let quiet = arg("--quiet");
    let fail = |e: &str| {
        if !quiet {
            Dialog { title: t.title, heading: t.failed, text: e, action: None, check: None, error: true }.show();
        }
        std::process::exit(2);
    };
    let Some(layout) = Layout::current_user() else { return fail("no user folder") };
    let mut autostart = settings::autostart_enabled() || arg("--autostart");
    if !quiet && let Some(code) = with_window(arg("--autostart")) {
        std::process::exit(code);
    }
    if !quiet {
        let update = layout.is_installed();
        let (go, checked) = Dialog {
            title: t.title,
            heading: &(if update { t.ask_update } else { t.ask }).replace("{0}", env!("CARGO_PKG_VERSION")),
            text: &format!("{}\n\n{}", t.note, t.folder.replace("{0}", &layout.dir.display().to_string())),
            action: Some(if update { t.update } else { t.install }),
            // Updating keeps the choice made before.
            check: Some((t.autostart, autostart || !update)),
            error: false,
        }
        .show();
        if !go {
            std::process::exit(1);
        }
        autostart = checked;
    }
    if let Err(e) = run(&layout, autostart) {
        return fail(&e);
    }
    if !quiet {
        let (open, _) = Dialog {
            title: t.title,
            heading: t.done,
            text: t.done_detail,
            action: Some(t.open),
            check: None,
            error: false,
        }
        .show();
        if open {
            let _ = Command::new(layout.dir.join(install::EDITOR)).spawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_is_whole_or_refused() {
        match option_env!("PIXUST_PAYLOAD") {
            Some(dir) => {
                for (z, name) in [(EDITOR_Z, install::EDITOR), (DAEMON_Z, install::DAEMON)] {
                    assert!(unpack(z).unwrap() == std::fs::read(format!("{dir}/{name}")).unwrap(), "{name}");
                }
            }
            None => assert!(unpack(EDITOR_Z).is_err()),
        }
    }
}
