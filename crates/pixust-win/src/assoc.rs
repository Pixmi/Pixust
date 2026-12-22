//! Registering Pixust as a program that opens image files, for this user.
//!
//! This puts Pixust on "Open with" lists and in Settings > Default apps.
//! Windows only lets the user pick the default program, so we never touch an
//! extension's current default; [`open_default_apps`] shows them where.

use std::path::Path;

use windows::{
    Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify},
    core::w,
};

use crate::reg;

/// Where the registration goes. Tests use a key of their own.
pub const SOFTWARE: &str = "Software";
/// Every extension the editor opens.
pub const EXTS: &[&str] =
    &["png", "jpg", "jpeg", "bmp", "webp", "gif", "tif", "tiff", "ico", "heic", "heif", "avif", "jxr", "wdp", "hdp", "svg", "svgz"];
const APP: &str = "Applications\\pixust.exe";

fn prog_id(ext: &str) -> String {
    format!("Pixust.{ext}")
}

fn command(exe: &Path) -> String {
    format!("\"{}\" \"%1\"", exe.display())
}

/// Register `exe` for the extensions (lower case, without the dot).
pub fn register(software: &str, exe: &Path, exts: &[&str]) -> Result<(), String> {
    let classes = format!("{software}\\Classes");
    let app = format!("{classes}\\{APP}");
    let caps = format!("{software}\\Pixust\\Capabilities");
    let icon = format!("{},0", exe.display());
    reg::set_string(&app, "FriendlyAppName", "Pixust")?;
    reg::set_string(&format!("{app}\\shell\\open\\command"), "", &command(exe))?;
    reg::set_string(&caps, "ApplicationName", "Pixust")?;
    reg::set_string(&caps, "ApplicationDescription", "Pixust image viewer and screenshot tool")?;
    reg::set_string(&caps, "ApplicationIcon", &icon)?;
    for ext in exts {
        let id = prog_id(ext);
        let key = format!("{classes}\\{id}");
        reg::set_string(&key, "", &format!("{} Image", ext.to_uppercase()))?;
        reg::set_string(&format!("{key}\\DefaultIcon"), "", &icon)?;
        reg::set_string(&format!("{key}\\shell\\open\\command"), "", &command(exe))?;
        reg::set_string(&format!("{classes}\\.{ext}\\OpenWithProgids"), &id, "")?;
        reg::set_string(&format!("{app}\\SupportedTypes"), &format!(".{ext}"), "")?;
        reg::set_string(&format!("{caps}\\FileAssociations"), &format!(".{ext}"), &id)?;
    }
    reg::set_string(&format!("{software}\\RegisteredApplications"), "Pixust", &caps)?;
    changed();
    Ok(())
}

pub fn unregister(software: &str, exts: &[&str]) {
    let classes = format!("{software}\\Classes");
    reg::delete_value(&format!("{software}\\RegisteredApplications"), "Pixust");
    reg::delete_tree(&format!("{software}\\Pixust\\Capabilities"));
    reg::delete_tree(&format!("{classes}\\{APP}"));
    for ext in exts {
        reg::delete_value(&format!("{classes}\\.{ext}\\OpenWithProgids"), &prog_id(ext));
        reg::delete_tree(&format!("{classes}\\{}", prog_id(ext)));
        // We may have been the first to mention this extension.
        reg::delete_if_empty(&format!("{classes}\\.{ext}\\OpenWithProgids"));
        reg::delete_if_empty(&format!("{classes}\\.{ext}"));
    }
    changed();
}

/// Whether `exe` itself is registered (not a copy that has since moved).
pub fn is_registered(software: &str, exe: &Path) -> bool {
    reg::get_string(&format!("{software}\\Classes\\{APP}\\shell\\open\\command"), "") == Some(command(exe))
        && reg::get_string(&format!("{software}\\RegisteredApplications"), "Pixust").is_some()
}

fn changed() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) }
}

/// Pixust's page in Settings > Default apps.
pub fn open_default_apps() {
    crate::shell_open(w!("ms-settings:defaultapps?registeredAppUser=Pixust"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_and_cleans_up() {
        let root = format!("Software\\PixustTest-assoc-{}", std::process::id());
        let exe = Path::new("C:\\Apps\\Pix ust\\pixust.exe");
        // Another program's entry must survive us.
        let png = format!("{root}\\Classes\\.png\\OpenWithProgids");
        reg::set_string(&png, "Other.png", "").unwrap();

        register(&root, exe, &["png", "jpg"]).unwrap();
        assert!(is_registered(&root, exe));
        assert!(!is_registered(&root, Path::new("D:\\moved\\pixust.exe")));
        assert_eq!(
            reg::get_string(&format!("{root}\\Classes\\Pixust.jpg\\shell\\open\\command"), "").as_deref(),
            Some("\"C:\\Apps\\Pix ust\\pixust.exe\" \"%1\"")
        );
        assert!(reg::get_string(&png, "Pixust.png").is_some());

        unregister(&root, &["png", "jpg"]);
        assert!(!is_registered(&root, exe));
        assert!(reg::get_string(&png, "Pixust.png").is_none());
        assert!(reg::get_string(&format!("{root}\\Classes\\Pixust.jpg"), "").is_none());
        assert!(reg::get_string(&png, "Other.png").is_some(), "in use by another program");
        assert!(!reg::exists(&format!("{root}\\Classes\\.jpg")), "nothing left of ours");
        reg::delete_tree(&root);
    }
}
