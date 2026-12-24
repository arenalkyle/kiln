//! Embeds the app icon in the Windows executables; other platforms take it from the package.

/// At `if …`: Windows gives the main thread 1 MiB, which drawing the cards panel overflows in a
/// debug build; this is the 8 MiB that Linux and macOS give.
fn main() {
    println!("cargo:rerun-if-changed=../../assets/icons/kiln.rc");
    println!("cargo:rerun-if-changed=../../assets/icons/kiln.ico");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
    #[cfg(windows)]
    embed_resource::compile("../../assets/icons/kiln.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("the Windows resource compiler");
}
