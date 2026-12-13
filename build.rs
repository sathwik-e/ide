//! Windows builds get QStar's icon (shown by Explorer, the taskbar and
//! QStar's windows; GPUI loads icon 1) and version details embedded in
//! QStar.exe. Nothing to do for other systems.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/windows/QStar.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("set by cargo"));
    let icon = manifest.join("assets").join("windows").join("QStar.ico");
    let version = std::env::var("CARGO_PKG_VERSION").expect("set by cargo");
    let mut numbers: Vec<u16> = version.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    numbers.resize(4, 0);
    let numeric = numbers.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
    let rc_string = |s: &str| s.replace('\\', "\\\\").replace('"', "\"\"");
    let rc = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "QStar"
      VALUE "FileDescription", "QStar"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "QStar"
      VALUE "OriginalFilename", "QStar.exe"
      VALUE "ProductName", "QStar"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = rc_string(&icon.to_string_lossy()),
    );
    let rc_path = out.join("qstar.rc");
    std::fs::write(&rc_path, rc).expect("write qstar.rc");
    embed_resource::compile(&rc_path, embed_resource::NONE).manifest_optional().expect("compile QStar's Windows resources");
}
