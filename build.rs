fn main() {
    println!("cargo:rerun-if-changed=assets/tree.ico");
    println!("cargo:rerun-if-changed=assets/tree.rc");
    embed_resource::compile("assets/tree.rc", embed_resource::NONE)
        .manifest_required()
        .expect("compile Tree icon");
}
