fn main() {
    println!("cargo:rerun-if-changed=dasher.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=assets/dasher.ico");
    embed_resource::compile("dasher.rc", embed_resource::NONE)
        .manifest_required()
        .expect("kaynak dosyası derlenemedi");
}
