// Included by the build scripts of `app`, `cli` and `hook`: puts the product name and version in
// the Windows executables. SignPath signs only files that carry both (docs/SIGNING.md).

/// Compiles a version resource into every executable of the crate being built.
#[cfg(windows)]
fn embed_version_info() {
    println!("cargo:rerun-if-changed=../../packaging/windows/version_info.rs");
    let var = |name: &str| std::env::var(name).expect("set by cargo");
    let version = var("CARGO_PKG_VERSION");
    let numbers = ["MAJOR", "MINOR", "PATCH"].map(|part| var(&format!("CARGO_PKG_VERSION_{part}")));
    let numbers = numbers.join(",");
    let resource = format!(
        r#"1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Kiln"
      VALUE "FileDescription", "Kiln"
      VALUE "FileVersion", "{version}"
      VALUE "ProductName", "Kiln"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let path = std::path::Path::new(&var("OUT_DIR")).join("version_info.rc");
    std::fs::write(&path, resource).expect("write the version resource");
    embed_resource::compile(&path, embed_resource::NONE)
        .manifest_optional()
        .expect("the Windows resource compiler");
}

#[cfg(not(windows))]
fn embed_version_info() {}
