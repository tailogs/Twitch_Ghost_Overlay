use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").ok().as_deref() != Some("windows") {
        return;
    }
    let manifest_dir = match env::var("CARGO_MANIFEST_DIR") {
        Ok(v) => PathBuf::from(v),
        Err(_) => return,
    };
    let out_dir = match env::var("OUT_DIR") {
        Ok(v) => PathBuf::from(v),
        Err(_) => return,
    };
    let icon_path = manifest_dir.join("..").join("icon.ico");
    if !icon_path.exists() {
        println!("cargo:warning=icon.ico not found, exe resources will not be embedded");
        return;
    }
    let rc_path = out_dir.join("app.rc");
    let res_path = out_dir.join("app.res");
    let icon = icon_path.display().to_string().replace('\\', "\\\\");
    let rc_content = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION 2,1,3,0
PRODUCTVERSION 2,1,3,0
FILEOS 0x40004
FILETYPE 0x1
FILEFLAGSMASK 0x3f
FILESUBTYPE 0x0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Tailogs"
      VALUE "FileDescription", "Twitch Ghost Overlay (Python Launcher)"
      VALUE "FileVersion", "2.1.3.0"
      VALUE "InternalName", "TwitchGhostOverlay"
      VALUE "OriginalFilename", "TwitchGhostOverlay.exe"
      VALUE "ProductName", "Twitch Ghost Overlay"
      VALUE "ProductVersion", "2.1.3"
      VALUE "LegalCopyright", "Tailogs, 2026"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#
    );
    if fs::write(&rc_path, rc_content).is_err() {
        println!("cargo:warning=failed to write app.rc");
        return;
    }
    let windres_candidates = [
        "windres".to_string(),
        "x86_64-w64-mingw32-windres".to_string(),
        r"C:\msys64\ucrt64\bin\windres.exe".to_string(),
    ];
    for windres in windres_candidates {
        if let Ok(status) = Command::new(&windres)
            .arg("-I")
            .arg(&manifest_dir.join(".."))
            .arg("-O")
            .arg("coff")
            .arg(&rc_path)
            .arg(&res_path)
            .status()
        {
            if status.success() && res_path.exists() {
                println!("cargo:rustc-link-arg={}", res_path.display());
                return;
            }
        }
    }
    println!("cargo:warning=windres not available, exe resources were not embedded");
}
