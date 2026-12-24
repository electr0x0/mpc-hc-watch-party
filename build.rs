fn main() {
    println!("cargo:rerun-if-changed=src/app.ico");
    embed_resource::compile("app.rc", embed_resource::NONE).manifest_optional().unwrap();
}
