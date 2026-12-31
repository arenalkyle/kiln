//! Embeds the product name and version in the Windows executable.

include!("../../packaging/windows/version_info.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed_version_info();
}
