fn main() {
    #[cfg(windows)]
    embed_windows_resources();
    #[cfg(target_os = "macos")]
    if std::env::var_os("CARGO_FEATURE_GUI").is_some() {
        let bridge = "src/session/macos_display.m";
        println!("cargo:rerun-if-changed={bridge}");
        println!("cargo:rustc-link-lib=framework=CoreFoundation");
        println!("cargo:rustc-link-lib=framework=CoreGraphics");
        println!("cargo:rustc-link-lib=framework=Foundation");
        cc::Build::new()
            .file(bridge)
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("vddswitch_macos_display");
    }
}

#[cfg(windows)]
fn embed_windows_resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    for path in ["VddSwitch.rc", "VddSwitch.manifest", "MiWork.ico"] {
        println!("cargo:rerun-if-changed={path}");
    }
    if std::env::var_os("CARGO_FEATURE_GUI").is_some() {
        embed_resource::compile_for("VddSwitch.rc", ["VddSwitch"], embed_resource::NONE)
            .manifest_required()
            .expect("compile Windows icon and manifest");
    }
}
