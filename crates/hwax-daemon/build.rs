fn main() {
    println!("cargo:rerun-if-changed=hwax-daemon.rc");
    let v = std::env::var("CARGO_PKG_VERSION").unwrap();
    let macros = [format!("HWAX_VER={},0", v.replace('.', ",")), format!("HWAX_VER_STR=\"{v}\"")];
    embed_resource::compile("hwax-daemon.rc", &macros).manifest_required().unwrap();
}
