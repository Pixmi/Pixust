//! Whether a newer Pixust is out, from the GitHub repository's latest
//! release, and its installer. WinHTTP, so that the daemon gains no
//! dependency for a request it makes once a day.

use std::{
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE},
        Networking::WinHttp::*,
        Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
        System::Threading::{CreateMutexW, ReleaseMutex},
    },
    core::{HSTRING, PCWSTR, w},
};

use crate::settings;

pub const REPO: &str = "Pixmi/Pixust";
/// Ed25519 public key (hex) of the key that signs each release's
/// SHA256SUMS.txt (`pixust-sign`, kept offline by the maintainer).
pub const PUBLIC_KEY: &str = "9d47eac2108e7ebef8713ae4660839c361499da08054dcf7e49669f507069580";
/// How often the daemon looks.
pub const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Why a check or an update failed; the editor words it in the user's
/// language.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// From Windows (network, files): its message is already localised.
    System(String),
    /// GitHub answered with this status.
    Http(u32),
    /// An answer that is not what GitHub sends.
    BadAnswer,
    /// The installer is missing from SHA256SUMS.txt, or does not match it.
    Checksum,
    /// SHA256SUMS.txt is not signed with Pixust's key.
    Signature,
    /// The installer ended with this code.
    Installer(Option<i32>),
    /// Another Pixust is updating.
    Busy,
}

fn system(e: impl ToString) -> Error {
    Error::System(e.to_string())
}

fn win(e: windows::core::Error) -> Error {
    Error::System(e.message())
}

/// The release's page, with its notes.
pub fn page_url(version: &str) -> String {
    format!("https://github.com/{REPO}/releases/tag/v{version}")
}

/// A file attached to the release, as the release workflow names them.
pub fn asset_url(version: &str, name: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/v{version}/{name}")
}

pub fn setup_name(version: &str) -> String {
    format!("Pixust-{version}-setup-x64.exe")
}

/// `major.minor.patch` of a tag such as `v1.2.3`. A pre-release (`v1.2.3-rc1`)
/// is never offered.
fn parse(v: &str) -> Option<(u32, u32, u32)> {
    let mut parts = v.strip_prefix('v').unwrap_or(v).split('.').map(|p| p.parse::<u32>().ok());
    let v = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(v)
}

/// The version in `tag`, if it is newer than `current`.
pub fn newer(tag: &str, current: &str) -> Option<String> {
    let (t, c) = (parse(tag)?, parse(current)?);
    (t > c).then(|| format!("{}.{}.{}", t.0, t.1, t.2))
}

/// `tag_name` of GitHub's answer for a release: all that is needed of it.
/// Looked for before the release notes (`body`), which could quote it.
fn tag_name(json: &str) -> Option<&str> {
    let head = json.find("\"body\"").map_or(json, |i| &json[..i]);
    let rest = &head[head.find("\"tag_name\"")? + 10..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    rest.get(..rest.find('"')?)
}

/// A newer version than this one, from the latest release. `Ok(None)`: this
/// is the latest, or no release has been published.
pub fn check() -> Result<Option<String>, Error> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let json = match get(&url, 1 << 20) {
        Ok(b) => b,
        // No release yet (or the repository cannot be seen).
        Err(Error::Http(404)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let json = String::from_utf8_lossy(&json);
    let tag = tag_name(&json).ok_or(Error::BadAnswer)?;
    Ok(newer(tag, env!("CARGO_PKG_VERSION")))
}

/// Check, and remember the result for the editor.
pub fn check_and_store() -> Result<Option<String>, Error> {
    let found = check()?;
    settings::set_last_update_check(now());
    settings::set_update_available(found.as_deref());
    Ok(found)
}

/// The newer version that the last check found, if this is still older.
/// Nothing while checking is turned off: the user asked not to hear of it.
pub fn stored() -> Option<String> {
    if !settings::check_updates() {
        return None;
    }
    settings::update_available().and_then(|v| newer(&v, env!("CARGO_PKG_VERSION")))
}

/// Whether the daemon should look now.
pub fn due() -> bool {
    let (last, now) = (settings::last_update_check(), now());
    // A last check in the future: the clock was wrong then, or is now.
    settings::check_updates() && (last > now || now - last >= INTERVAL.as_secs())
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The SHA-256 in a `SHA256SUMS.txt` (`<hex>  <name>` lines) for `name`.
pub fn sum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (hash, file) = l.trim().split_once(char::is_whitespace)?;
        (file.trim().trim_start_matches('*') == name && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

pub fn sha256_hex(data: &[u8]) -> Result<String, Error> {
    let mut out = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    if status.is_err() {
        return Err(Error::System(format!("SHA-256: {:#x}", status.0)));
    }
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

/// Whether `sig` (a hex Ed25519 signature, as `pixust-sign` writes it) is
/// `public_key`'s signature of exactly `data`.
pub fn signed(data: &[u8], sig: &[u8], public_key: &str) -> bool {
    use ed25519_compact::{PublicKey, Signature};
    let unhex = |s: &[u8]| -> Option<Vec<u8>> {
        let s = std::str::from_utf8(s).ok()?.trim();
        if !s.len().is_multiple_of(2) {
            return None;
        }
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
    };
    let (Some(sig), Some(pk)) = (unhex(sig), unhex(public_key.as_bytes())) else { return false };
    let (Ok(sig), Ok(pk)) = (Signature::from_slice(&sig), PublicKey::from_slice(&pk)) else { return false };
    pk.verify(data, &sig).is_ok()
}

/// Whether this program is the installed copy, which an update replaces
/// (a portable copy is left alone: its user downloads the zip).
pub fn is_installed_copy() -> bool {
    let (Ok(exe), Some(l)) = (std::env::current_exe(), crate::install::Layout::current_user()) else { return false };
    let same = |a: &std::path::Path, b: &std::path::Path| {
        a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
    };
    exe.parent().is_some_and(|d| same(d, &l.dir)) && l.is_installed()
}

/// This process's update: the version, and whether it is installed. It
/// outlives the settings page, which is made anew each time it opens.
static PROGRESS: Mutex<Option<(String, bool)>> = Mutex::new(None);

pub fn progress() -> Option<(String, bool)> {
    PROGRESS.lock().ok()?.clone()
}

fn set_progress(p: Option<(String, bool)>) {
    if let Ok(mut g) = PROGRESS.lock() {
        *g = p;
    }
}

/// One update at a time, across every Pixust window and process.
struct Lock(HANDLE);

impl Lock {
    fn take() -> Result<Self, Error> {
        unsafe {
            let h = CreateMutexW(None, true, w!("Local\\PixustUpdate")).map_err(win)?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(h);
                return Err(Error::Busy);
            }
            Ok(Self(h))
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

/// Download the installer of `version`, check it against the release's
/// SHA256SUMS.txt, and run it quietly. It stops and restarts the daemon,
/// and replaces the editor even while it runs (the old file is set aside).
///
/// SHA256SUMS.txt must carry a signature by Pixust's offline key
/// (`PUBLIC_KEY`), so a release that someone else published is refused even
/// though it comes from the same repository. Its file names hold the
/// version, so an older signed list cannot stand in for a newer release; and
/// only a newer version is ever offered, so this cannot downgrade.
pub fn install(version: &str) -> Result<(), Error> {
    let _lock = Lock::take()?;
    set_progress(Some((version.to_string(), false)));
    let result = download_and_run(version);
    set_progress(result.is_ok().then(|| (version.to_string(), true)));
    if result.is_ok() {
        settings::set_update_available(None);
    }
    result
}

fn download_and_run(version: &str) -> Result<(), Error> {
    let temp = std::env::temp_dir();
    // Left by an update whose editor was closed while it ran.
    if let Ok(entries) = std::fs::read_dir(&temp) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with("pixust-update-") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let name = setup_name(version);
    let sums = get(&asset_url(version, "SHA256SUMS.txt"), 64 * 1024)?;
    let sig = match get(&asset_url(version, "SHA256SUMS.txt.sig"), 1024) {
        Err(Error::Http(404)) => return Err(Error::Signature),
        r => r?,
    };
    if !signed(&sums, &sig, PUBLIC_KEY) {
        return Err(Error::Signature);
    }
    let want = sum_for(&String::from_utf8_lossy(&sums), &name).ok_or(Error::Checksum)?;
    let setup = get(&asset_url(version, &name), 64 << 20)?;
    if sha256_hex(&setup)? != want {
        return Err(Error::Checksum);
    }
    // A new folder of our own, never one that is already there.
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let dir = temp.join(format!("pixust-update-{}-{nanos:08x}", std::process::id()));
    std::fs::create_dir(&dir).map_err(system)?;
    let path = dir.join(&name);
    let result = std::fs::write(&path, &setup).map_err(system).and_then(|_| {
        let status = std::process::Command::new(&path).arg("--quiet").status().map_err(system)?;
        if status.success() { Ok(()) } else { Err(Error::Installer(status.code())) }
    });
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// Close a WinHTTP handle when dropped.
struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn open(h: *mut core::ffi::c_void) -> Result<Handle, Error> {
    if h.is_null() { Err(win(windows::core::Error::from_thread())) } else { Ok(Handle(h)) }
}

/// GET an https URL (redirects followed), at most `max` bytes.
pub fn get(url: &str, max: usize) -> Result<Vec<u8>, Error> {
    let rest = url.strip_prefix("https://").ok_or(Error::BadAnswer)?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let path = if path.is_empty() { "/" } else { path };
    let agent = HSTRING::from(format!("Pixust/{}", env!("CARGO_PKG_VERSION")));
    unsafe {
        let session = open(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000);
        let connect = open(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = open(WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let headers: Vec<u16> = "Accept: application/vnd.github+json\r\n".encode_utf16().collect();
        let err = win;
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0).map_err(err)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(err)?;
        let mut status = 0u32;
        let mut len = 4u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut _),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(err)?;
        if status != 200 {
            return Err(Error::Http(status));
        }
        let mut body = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0u32;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read).map_err(err)?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buf[..read as usize]);
            if body.len() > max {
                return Err(Error::BadAnswer);
            }
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(newer("v0.2.0", "0.1.0").as_deref(), Some("0.2.0"));
        assert_eq!(newer("v0.10.0", "0.9.9").as_deref(), Some("0.10.0"));
        assert_eq!(newer("1.0.0", "0.1.0").as_deref(), Some("1.0.0"));
        assert_eq!(newer("v0.1.0", "0.1.0"), None);
        assert_eq!(newer("v0.0.9", "0.1.0"), None);
        assert_eq!(newer("v0.2.0-rc1", "0.1.0"), None);
        assert_eq!(newer("v0.2", "0.1.0"), None);
        assert_eq!(newer("nightly", "0.1.0"), None);
    }

    #[test]
    fn tag_from_json() {
        assert_eq!(tag_name(r#"{"url":"x","tag_name": "v1.2.3","name":"y"}"#), Some("v1.2.3"));
        assert_eq!(tag_name("{\n  \"tag_name\" :\"v2.0.0\"\n}"), Some("v2.0.0"));
        assert_eq!(tag_name(r#"{"message":"Not Found"}"#), None);
        // Notes that quote the key come after the real one, or are ignored.
        assert_eq!(tag_name(r#"{"tag_name":"v1.0.0","body":"\"tag_name\": \"v9.0.0\""}"#), Some("v1.0.0"));
    }

    #[test]
    fn sha256() {
        assert_eq!(sha256_hex(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn sums() {
        let a = "a".repeat(64);
        let b = "B".repeat(64);
        let text = format!("{a}  Pixust-1.0.0-portable-x64.zip\r\n{b} *Pixust-1.0.0-setup-x64.exe\r\n");
        assert_eq!(sum_for(&text, "Pixust-1.0.0-setup-x64.exe"), Some("b".repeat(64)));
        assert_eq!(sum_for(&text, "Pixust-1.0.0-portable-x64.zip"), Some(a));
        assert_eq!(sum_for(&text, "Pixust-2.0.0-setup-x64.exe"), None);
    }

    /// RFC 8032, section 7.1, test 2 (one byte of message).
    const RFC_PK: &str = "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c";
    const RFC_SIG: &str = "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da\
                           085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00";

    #[test]
    fn signatures() {
        assert!(signed(&[0x72], RFC_SIG.as_bytes(), RFC_PK));
        assert!(signed(&[0x72], format!("{RFC_SIG}\r\n").as_bytes(), RFC_PK));
        assert!(!signed(&[0x73], RFC_SIG.as_bytes(), RFC_PK));
        let mut flipped = RFC_SIG.to_string();
        flipped.replace_range(0..1, "8");
        assert!(!signed(&[0x72], flipped.as_bytes(), RFC_PK));
        let other_pk = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
        assert!(!signed(&[0x72], RFC_SIG.as_bytes(), other_pk));
        assert!(!signed(&[0x72], b"", RFC_PK));
        assert!(!signed(&[0x72], &RFC_SIG.as_bytes()[..100], RFC_PK));
        assert!(!signed(&[0x72], RFC_SIG.as_bytes(), ""));
    }

    #[test]
    fn public_key_is_set() {
        assert_eq!(PUBLIC_KEY.len(), 64, "run pixust-sign keygen and put the public key in PUBLIC_KEY");
        assert!(PUBLIC_KEY.bytes().all(|b| b.is_ascii_hexdigit()));
    }

    /// Needs the network: `cargo test -p pixust-win -- --ignored`.
    #[test]
    #[ignore]
    fn live_request() {
        let json = get("https://api.github.com/repos/rust-lang/rust/releases/latest", 1 << 20).unwrap();
        assert!(tag_name(&String::from_utf8_lossy(&json)).is_some());
        assert!(get("https://api.github.com/repos/rust-lang/no-such-repo-here/releases/latest", 1 << 20)
            .unwrap_err()
            == Error::Http(404));
    }
}
