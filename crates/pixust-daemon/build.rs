fn main() {
    println!("cargo:rerun-if-changed=pixust.rc");
    println!("cargo:rerun-if-changed=../../assets/brand/pixust.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("pixust.rc", embed_resource::NONE).manifest_optional().unwrap();
    }
}
