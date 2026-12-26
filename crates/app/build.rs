//! Gives `pond.exe` its icon and version details. On a Mac both belong to the app's bundle.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    #[cfg(windows)]
    windows::embed();
}

#[cfg(windows)]
mod windows {
    use std::path::PathBuf;
    use std::{env, fs};

    /// Without a manifest: GPUI links its own into every program that uses it, and a second one
    /// fails the link.
    pub fn embed() {
        let var = |name: &str| env::var(name).expect("cargo sets it for build scripts");
        let icon = PathBuf::from(var("CARGO_MANIFEST_DIR")).join("assets/pond.ico");
        println!("cargo::rerun-if-changed={}", icon.display());
        let version = var("CARGO_PKG_VERSION");
        let numbers = ["MAJOR", "MINOR", "PATCH"]
            .map(|part| var(&format!("CARGO_PKG_VERSION_{part}")))
            .join(",");
        // Icon 1 is the one GPUI gives its windows. 1033 and 1200 are US English in UTF-16.
        let script = format!(
            r#"#pragma code_page(65001)
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Pond"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "pond"
      VALUE "OriginalFilename", "Pond.exe"
      VALUE "ProductName", "Pond"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
            icon = icon.display().to_string().replace('\\', "/"),
        );
        let rc = PathBuf::from(var("OUT_DIR")).join("pond.rc");
        fs::write(&rc, script).expect("write the resource script");
        embed_resource::compile_for(&rc, ["pond"], embed_resource::NONE)
            .manifest_required()
            .expect("compile the icon and the version details");
    }
}
