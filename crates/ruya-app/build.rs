//! Links an 8 MiB main-thread stack and, for Windows targets, the icon and the version resource
//! (from the crate version). The application manifest comes from GPUI (`windows-manifest`:
//! Windows 10/11, per-monitor DPI v2, asInvoker, Common Controls 6), which covers C#'s.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=res");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    // An 8 MiB main-thread stack: GPUI lays out and paints on it, and debug builds use deep frames.
    println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    // The static CRT (`.cargo/config.toml`) from xwin has objects without PDBs: no debug info to miss.
    println!("cargo:rustc-link-arg-bins=/IGNORE:4099");
    if let Err(e) = resources() {
        println!("cargo:warning=Ruya.exe is built without its icon and version resource: {e}");
    }
}

fn resources() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?).join("res");
    let out = PathBuf::from(std::env::var("OUT_DIR").map_err(|e| e.to_string())?);
    let version = std::env::var("CARGO_PKG_VERSION").map_err(|e| e.to_string())?;
    let nums: Vec<u16> = version.split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).collect();
    let [major, minor, patch] = [nums.first(), nums.get(1), nums.get(2)].map(|n| n.copied().unwrap_or(0));
    let path = |p: PathBuf| p.to_string_lossy().replace('\\', "/");
    // Numeric ids instead of windows.h: icon 1 is the app's (Explorer, the taskbar, the tray).
    let rc = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Ruya"
      VALUE "FileDescription", "Ruya"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "Ruya"
      VALUE "OriginalFilename", "Ruya.exe"
      VALUE "ProductName", "Ruya"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = path(dir.join("ruya.ico")),
    );
    let rc_path = out.join("ruya.rc");
    let res_path = out.join("ruya.res");
    std::fs::write(&rc_path, rc).map_err(|e| e.to_string())?;
    let compiler = std::env::var("RUYA_RC").unwrap_or_else(|_| "llvm-rc".into());
    let status = Command::new(&compiler)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .map_err(|e| format!("{compiler} not found ({e}); set RUYA_RC to a resource compiler"))?;
    if !status.success() {
        return Err(format!("{compiler} failed ({status})"));
    }
    println!("cargo:rustc-link-arg-bins={}", res_path.display());
    Ok(())
}
