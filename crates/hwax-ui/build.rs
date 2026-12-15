fn main() {
    println!("cargo:rerun-if-changed=../../assets/hwax.ico");
    embed_resource::compile("hwax.rc", embed_resource::NONE).manifest_required().unwrap();
}
