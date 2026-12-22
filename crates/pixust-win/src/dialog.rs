//! The system's file open dialog, with a file-type filter (GPUI's own
//! prompt has none, so every file in a folder was listed).

use std::path::PathBuf;

use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree},
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog,
            IFileOpenDialog, SIGDN_FILESYSPATH,
        },
    },
    core::{HSTRING, PCWSTR},
};

/// One entry of the dialog's file-type list: its name and the extensions.
pub struct Filter<'a> {
    pub name: &'a str,
    /// Without dots; empty for every file.
    pub exts: &'a [&'a str],
}

/// The `*.png;*.jpg` pattern for these extensions.
fn pattern(exts: &[&str]) -> String {
    if exts.is_empty() { "*.*".into() } else { exts.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";") }
}

/// Ask for files to open. It blocks until the dialog is closed, so call it
/// off the UI thread; `owner` is disabled meanwhile. Empty: cancelled.
pub fn open_files(owner: Option<isize>, title: &str, filters: &[Filter], multiple: bool) -> Vec<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let run = || -> windows::core::Result<Vec<PathBuf>> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST;
            if multiple {
                options |= FOS_ALLOWMULTISELECT;
            }
            dialog.SetOptions(options)?;
            // Kept alive until the dialog has closed.
            let strings: Vec<(HSTRING, HSTRING)> = filters
                .iter()
                .map(|f| (HSTRING::from(f.name), HSTRING::from(pattern(f.exts))))
                .collect();
            let specs: Vec<COMDLG_FILTERSPEC> = strings
                .iter()
                .map(|(n, s)| COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(s.as_ptr()) })
                .collect();
            if !specs.is_empty() {
                dialog.SetFileTypes(&specs)?;
                dialog.SetFileTypeIndex(1)?;
            }
            dialog.SetTitle(&HSTRING::from(title))?;
            dialog.Show(owner.map(|h| HWND(h as _)))?;
            let items = dialog.GetResults()?;
            let mut paths = Vec::new();
            for i in 0..items.GetCount()? {
                let name = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                paths.push(PathBuf::from(name.to_string().unwrap_or_default()));
                CoTaskMemFree(Some(name.0 as *const _));
            }
            Ok(paths)
        };
        // An error is also what cancelling gives.
        run().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert_eq!(pattern(&["png", "jpg"]), "*.png;*.jpg");
        assert_eq!(pattern(&[]), "*.*");
    }
}
