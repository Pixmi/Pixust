//! Signs a release's `SHA256SUMS.txt`, so that Pixust's updater can tell a
//! release of ours from one that someone else published. Run by the
//! maintainer on their own computer; it is never shipped.
//!
//!     pixust-sign keygen <key file>      make a key (prints its public half)
//!     pixust-sign pubkey <key file>      print the public half again
//!     pixust-sign sign <key file> <file> write <file>.sig
//!     pixust-sign verify <file>          check <file>.sig against the
//!                                        public key built into Pixust
//!
//! Keep the key file outside the repository, and a copy of it offline: an
//! update can only be signed with it.

use std::{fs, path::Path, process::ExitCode};

use ed25519_compact::{KeyPair, PublicKey, Seed, Signature};

const KEY_HEADER: &str = "pixust-sign secret key v1";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["keygen", key] => keygen(Path::new(key)),
        ["pubkey", key] => read_key(Path::new(key)).map(|k| println!("{}", hex(k.pk.as_ref()))),
        ["sign", key, file] => sign(Path::new(key), Path::new(file)),
        ["verify", file] => verify(Path::new(file)),
        _ => Err("usage: pixust-sign keygen <key> | pubkey <key> | sign <key> <file> | verify <file>".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pixust-sign: {e}");
            ExitCode::FAILURE
        }
    }
}

fn keygen(path: &Path) -> Result<(), String> {
    let mut seed = [0u8; Seed::BYTES];
    random(&mut seed)?;
    let pair = KeyPair::from_seed(Seed::new(seed));
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Never over an existing key: that one may be the only copy.
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    std::io::Write::write_all(&mut file, format!("{KEY_HEADER}\n{}\n", hex(&seed)).as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    println!("Secret key written to {}", path.display());
    println!("Back it up offline. Public key (for crates/pixust-win/src/update.rs):");
    println!("{}", hex(pair.pk.as_ref()));
    Ok(())
}

fn read_key(path: &Path) -> Result<KeyPair, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut lines = text.lines();
    if lines.next() != Some(KEY_HEADER) {
        return Err(format!("{} is not a pixust-sign key", path.display()));
    }
    let seed = lines
        .next()
        .and_then(unhex)
        .and_then(|b| <[u8; Seed::BYTES]>::try_from(b).ok())
        .ok_or_else(|| format!("{} is damaged", path.display()))?;
    Ok(KeyPair::from_seed(Seed::new(seed)))
}

fn sign(key: &Path, file: &Path) -> Result<(), String> {
    let pair = read_key(key)?;
    let data = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let sig = pair.sk.sign(&data, None);
    pair.pk.verify(&data, &sig).map_err(|e| e.to_string())?;
    let out = sig_path(file);
    fs::write(&out, format!("{}\n", hex(sig.as_ref()))).map_err(|e| format!("{}: {e}", out.display()))?;
    println!("Signed {} -> {}", file.display(), out.display());
    if hex(pair.pk.as_ref()) != pixust_public_key() {
        eprintln!("warning: this key is not the one built into Pixust; its updater will refuse the signature");
    }
    Ok(())
}

fn verify(file: &Path) -> Result<(), String> {
    let data = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let sig_file = sig_path(file);
    let text = fs::read_to_string(&sig_file).map_err(|e| format!("{}: {e}", sig_file.display()))?;
    let sig = unhex(text.trim()).and_then(|b| Signature::from_slice(&b).ok()).ok_or("not a signature")?;
    let pk = unhex(pixust_public_key()).and_then(|b| PublicKey::from_slice(&b).ok()).ok_or("bad public key")?;
    pk.verify(&data, &sig).map_err(|_| format!("{} does NOT match {}", sig_file.display(), file.display()))?;
    println!("OK: {} is signed with Pixust's key", file.display());
    Ok(())
}

/// The key the updater checks against, read from its source so that the two
/// cannot drift apart.
fn pixust_public_key() -> &'static str {
    let src = include_str!("../../pixust-win/src/update.rs");
    src.split("pub const PUBLIC_KEY: &str = \"").nth(1).and_then(|r| r.split('"').next()).unwrap_or("")
}

fn sig_path(file: &Path) -> std::path::PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(".sig");
    s.into()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

#[cfg(windows)]
fn random(buf: &mut [u8]) -> Result<(), String> {
    use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    let status = unsafe { BCryptGenRandom(None, buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status.is_err() { Err(format!("BCryptGenRandom: {:#x}", status.0)) } else { Ok(()) }
}

#[cfg(not(windows))]
fn random(_: &mut [u8]) -> Result<(), String> {
    Err("keygen needs Windows".into())
}
