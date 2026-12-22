//! Builds RustSuite's icon and version resource into the Windows program. Elsewhere it does nothing.

use std::path::Path;

fn main() {
    let ico = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../icon/rustsuite.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    println!("cargo:rerun-if-env-changed=RUSTSUITE_VERSION");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Resource scripts take forward slashes in any compiler, and a path with no escapes.
    let rc = Path::new(&std::env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("rustsuite.rc");
    let ico = ico.display().to_string().replace('\\', "/");
    // The numbers are the crate version, as a timestamp does not fit their 16 bits; the texts are the build's name, as in the title.
    let num = [env!("CARGO_PKG_VERSION_MAJOR"), env!("CARGO_PKG_VERSION_MINOR"), env!("CARGO_PKG_VERSION_PATCH"), "0"].join(",");
    let shown = std::env::var("RUSTSUITE_VERSION").unwrap_or_else(|_| "dev".into());
    // FILEOS and FILETYPE are VOS_NT_WINDOWS32 and VFT_APP, by number, so no header is needed.
    let resources = format!(
        r#"1 ICON "{ico}"
1 VERSIONINFO
FILEVERSION {num}
PRODUCTVERSION {num}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "RustSuite"
      VALUE "FileVersion", "{shown}"
      VALUE "InternalName", "rustsuite"
      VALUE "OriginalFilename", "RustSuite.exe"
      VALUE "ProductName", "RustSuite"
      VALUE "ProductVersion", "{shown}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    std::fs::write(&rc, resources).expect("the resource script is written");
    // Cosmetic, so a machine with no resource compiler still builds the program.
    embed_resource::compile(&rc, embed_resource::NONE).manifest_optional().expect("the resources compile");
}
