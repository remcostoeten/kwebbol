fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    prepare_for_windows();
}

#[cfg(windows)]
fn prepare_for_windows() {
    const STACK_BYTES: u32 = 8 * 1024 * 1024;
    println!("cargo:rerun-if-changed=packaging/windows");
    println!("cargo:rustc-link-arg-bins=/stack:{STACK_BYTES}");
    embed_resource::compile("packaging/windows/kwebbol.rc", embed_resource::ParamsIncludeDirs(["packaging/windows"]))
        .manifest_required()
        .expect("the app icon is embedded");
}
