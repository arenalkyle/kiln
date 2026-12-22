//! Embeds the app icon in the Windows executables; other platforms take it from the package.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icons/kiln.rc");
    println!("cargo:rerun-if-changed=../../assets/icons/kiln.ico");
    #[cfg(windows)]
    embed_resource::compile("../../assets/icons/kiln.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("the Windows resource compiler");
}
