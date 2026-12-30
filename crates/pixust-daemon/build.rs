fn main() {
    println!("cargo:rerun-if-changed=pixust.rc");
    println!("cargo:rerun-if-changed=../../assets/brand/pixust.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let version = env!("CARGO_PKG_VERSION");
        let macros = [
            format!("VERSION_NUMBERS={},0", version.replace('.', ",")),
            format!("VERSION_TEXT=\"{version}\""),
        ];
        embed_resource::compile("pixust.rc", macros).manifest_optional().unwrap();
    }
}
