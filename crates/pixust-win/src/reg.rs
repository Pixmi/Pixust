//! Registry values under HKEY_CURRENT_USER.

use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, REG_DWORD, REG_SZ, REG_VALUE_TYPE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey,
    RegCreateKeyW, RegDeleteKeyValueW, RegDeleteKeyW, RegDeleteTreeW, RegGetValueW, RegOpenKeyW,
    RegQueryInfoKeyW, RegSetValueExW,
};
use windows::core::HSTRING;

pub fn get_dword(key: &str, value: &str) -> Option<u32> {
    let (mut data, mut size) = (0u32, size_of::<u32>() as u32);
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut _ as *mut _),
            Some(&mut size),
        )
        .is_ok()
        .then_some(data)
    }
}

pub fn get_string(key: &str, value: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
        .is_ok()
        .then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
    }
}

fn set(key: &str, value: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> Result<(), String> {
    unsafe {
        let mut hk = HKEY::default();
        RegCreateKeyW(HKEY_CURRENT_USER, &HSTRING::from(key), &mut hk).ok().map_err(|e| e.message())?;
        let r = RegSetValueExW(hk, &HSTRING::from(value), None, kind, Some(data)).ok().map_err(|e| e.message());
        let _ = RegCloseKey(hk);
        r
    }
}

pub fn set_dword(key: &str, value: &str, v: u32) -> Result<(), String> {
    set(key, value, REG_DWORD, &v.to_le_bytes())
}

/// `value` "" is the key's default value.
pub fn set_string(key: &str, value: &str, s: &str) -> Result<(), String> {
    let bytes: Vec<u8> = s.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
    set(key, value, REG_SZ, &bytes)
}

pub fn delete_value(key: &str, value: &str) {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(value));
    }
}

/// Delete a key that has no values and no keys in it.
pub fn delete_if_empty(key: &str) {
    unsafe {
        let mut hk = HKEY::default();
        if RegOpenKeyW(HKEY_CURRENT_USER, &HSTRING::from(key), &mut hk).is_err() {
            return;
        }
        let (mut keys, mut values) = (0, 0);
        let known =
            RegQueryInfoKeyW(hk, None, None, None, Some(&mut keys), None, None, Some(&mut values), None, None, None, None)
                .is_ok();
        let _ = RegCloseKey(hk);
        if known && keys == 0 && values == 0 {
            let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(key));
        }
    }
}

/// Delete a key and everything in it.
pub fn delete_tree(key: &str) {
    // An empty path would mean all of HKEY_CURRENT_USER.
    assert!(key.contains('\\'), "refusing to delete {key:?}");
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key));
    }
}

#[cfg(test)]
pub fn exists(key: &str) -> bool {
    unsafe {
        let mut hk = HKEY::default();
        let found = RegOpenKeyW(HKEY_CURRENT_USER, &HSTRING::from(key), &mut hk).is_ok();
        let _ = RegCloseKey(hk);
        found
    }
}
