//! Registry values under HKEY_CURRENT_USER.

use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, RegDeleteKeyW, RegQueryInfoKeyW};
use windows::core::HSTRING;
use windows_registry::{CURRENT_USER, Key, Result, Type};

pub fn get_dword(key: &str, value: &str) -> Option<u32> {
    CURRENT_USER.open(key).ok()?.get_u32(value).ok()
}

/// Text, with the environment variables in a `REG_EXPAND_SZ` filled in.
pub fn get_string(key: &str, value: &str) -> Option<String> {
    let data = CURRENT_USER.open(key).ok()?.get_value(value).ok()?;
    let expand = data.ty() == Type::ExpandString;
    let text = HSTRING::try_from(data).ok()?;
    if expand { expanded(&text) } else { Some(text.to_string_lossy()) }
}

fn expanded(text: &HSTRING) -> Option<String> {
    // Both lengths include the terminating null.
    let mut buf = vec![0u16; unsafe { ExpandEnvironmentStringsW(text, None) } as usize];
    let len = unsafe { ExpandEnvironmentStringsW(text, Some(&mut buf)) } as usize;
    (1..=buf.len()).contains(&len).then(|| String::from_utf16_lossy(&buf[..len - 1]))
}

fn set(key: &str, write: impl FnOnce(&Key) -> Result<()>) -> std::result::Result<(), String> {
    CURRENT_USER.create(key).and_then(|k| write(&k)).map_err(|e| e.message())
}

pub fn set_dword(key: &str, value: &str, v: u32) -> std::result::Result<(), String> {
    set(key, |k| k.set_u32(value, v))
}

/// `value` "" is the key's default value.
pub fn set_string(key: &str, value: &str, s: &str) -> std::result::Result<(), String> {
    set(key, |k| k.set_string(value, s))
}

pub fn delete_value(key: &str, value: &str) {
    let _ = CURRENT_USER.options().write().open(key).and_then(|k| k.remove_value(value));
}

/// Whether a key has no values and no keys in it. Not if that is unknown.
fn is_empty(key: &Key) -> bool {
    let (mut keys, mut values) = (0, 0);
    let known = unsafe {
        RegQueryInfoKeyW(
            HKEY(key.as_raw()),
            None,
            None,
            None,
            Some(&mut keys),
            None,
            None,
            Some(&mut values),
            None,
            None,
            None,
            None,
        )
    };
    known.is_ok() && keys == 0 && values == 0
}

/// Delete a key that has no values and no keys in it.
pub fn delete_if_empty(key: &str) {
    // The key is closed again before it is deleted.
    if CURRENT_USER.open(key).is_ok_and(|k| is_empty(&k)) {
        // Not `remove_tree`: that would also delete what another program
        // puts in there in the meantime, while this refuses a key with keys.
        unsafe {
            let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(key));
        }
    }
}

/// Delete a key and everything in it.
pub fn delete_tree(key: &str) {
    // An empty path would mean all of HKEY_CURRENT_USER.
    assert!(key.contains('\\'), "refusing to delete {key:?}");
    let _ = CURRENT_USER.remove_tree(key);
}

#[cfg(test)]
pub fn exists(key: &str) -> bool {
    CURRENT_USER.open(key).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_back() {
        let key = format!("Software\\PixustTest-reg-{}", std::process::id());
        assert_eq!((get_dword(&key, "n"), get_string(&key, "s")), (None, None), "no key yet");

        set_dword(&key, "n", u32::MAX).unwrap();
        assert_eq!(get_dword(&key, "n"), Some(u32::MAX));
        // Longer than MAX_PATH, not ASCII, and empty; "" is the default value.
        for s in ["截圖\\".repeat(1000).as_str(), "日本語 😀", ""] {
            set_string(&key, "", s).unwrap();
            assert_eq!(get_string(&key, "").as_deref(), Some(s));
        }
        // As an administrator may write a folder.
        CURRENT_USER.create(&key).unwrap().set_expand_string("e", "%SystemRoot%\\截圖").unwrap();
        assert_eq!(get_string(&key, "e"), Some(format!("{}\\截圖", std::env::var("SystemRoot").unwrap())));
        delete_value(&key, "e");
        assert_eq!((get_dword(&key, ""), get_string(&key, "n")), (None, None), "another type");
        assert_eq!((get_dword(&key, "x"), get_string(&key, "x")), (None, None), "no such value");

        delete_if_empty(&key);
        assert!(exists(&key), "has values");
        delete_value(&key, "n");
        delete_value(&key, "");
        assert_eq!(get_dword(&key, "n"), None);
        set_dword(&format!("{key}\\sub"), "n", 1).unwrap();
        delete_if_empty(&key);
        assert!(exists(&key), "has a key");
        delete_tree(&format!("{key}\\sub"));
        delete_if_empty(&key);
        assert!(!exists(&key));
    }
}
