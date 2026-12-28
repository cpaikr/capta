fn main() {
    println!("cargo:rerun-if-changed=capta.rc");
    println!("cargo:rerun-if-changed=../../assets/capta.ico");
    embed_resource::compile_for("capta.rc", ["capta"], embed_resource::NONE)
        .manifest_required()
        .expect("could not embed the capta.exe icon");
}
