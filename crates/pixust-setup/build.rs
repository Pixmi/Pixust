//! Compresses the two programs into the installer. `scripts/package.ps1`
//! builds them first and passes their folder in `PIXUST_PAYLOAD`; without it
//! (a plain workspace build) the installer is empty and says so when run.

use std::{env, fs, io::Write, path::Path};

fn main() {
    println!("cargo:rerun-if-env-changed=PIXUST_PAYLOAD");
    println!("cargo:rerun-if-changed=setup.rc");
    println!("cargo:rerun-if-changed=setup.manifest");
    println!("cargo:rerun-if-changed=../../assets/brand/pixust.ico");
    let out = env::var("OUT_DIR").unwrap();
    for name in ["pixust.exe", "pixust-daemon.exe"] {
        let data = match env::var("PIXUST_PAYLOAD") {
            Ok(dir) => {
                let path = Path::new(&dir).join(name);
                println!("cargo:rerun-if-changed={}", path.display());
                fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
            }
            Err(_) => Vec::new(),
        };
        let file = fs::File::create(Path::new(&out).join(format!("{name}.z"))).unwrap();
        let mut z = flate2::write::ZlibEncoder::new(file, flate2::Compression::best());
        z.write_all(&data).unwrap();
        z.finish().unwrap();
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("setup.rc", embed_resource::NONE).manifest_required().unwrap();
    }
}
