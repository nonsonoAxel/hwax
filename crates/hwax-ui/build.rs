fn main() {
    println!("cargo:rerun-if-changed=../../assets/hwax.ico");
    println!("cargo:rerun-if-changed=hwax.rc");
    let v = std::env::var("CARGO_PKG_VERSION").unwrap();
    let macros = [format!("HWAX_VER={},0", v.replace('.', ",")), format!("HWAX_VER_STR=\"{v}\"")];
    embed_resource::compile("hwax.rc", &macros).manifest_required().unwrap();
}
