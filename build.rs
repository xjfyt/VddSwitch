fn main() {
    #[cfg(windows)]
    embed_windows_resources();
}

#[cfg(windows)]
fn embed_windows_resources() {
    for path in ["VddSwitch.rc", "VddSwitch.manifest", "MiWork.ico"] {
        println!("cargo:rerun-if-changed={path}");
    }
    if std::env::var_os("CARGO_FEATURE_GUI").is_some() {
        embed_resource::compile_for("VddSwitch.rc", ["VddSwitch"], embed_resource::NONE)
            .manifest_required()
            .expect("compile Windows icon and manifest");
    }
}
