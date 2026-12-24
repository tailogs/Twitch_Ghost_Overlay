use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    // Embed icon and version metadata into the Windows executable.
    println!("cargo:rerun-if-changed=icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").ok().as_deref() != Some("windows") {
        return;
    }

    let manifest_dir = match env::var("CARGO_MANIFEST_DIR") {
        Ok(value) => PathBuf::from(value),
        Err(_) => return,
    };
    let out_dir = match env::var("OUT_DIR") {
        Ok(value) => PathBuf::from(value),
        Err(_) => return,
    };
    let icon_path = manifest_dir.join("icon.ico");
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
FILEVERSION 2,1,2,0
PRODUCTVERSION 2,1,2,0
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
      VALUE "FileDescription", "Twitch Ghost Overlay"
      VALUE "FileVersion", "2.1.8.0"
      VALUE "InternalName", "twitch-ghost-overlay"
      VALUE "OriginalFilename", "TwitchGhostOverlay.exe"
      VALUE "ProductName", "Twitch Ghost Overlay"
      VALUE "ProductVersion", "2.1.8"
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

    // Try common windres locations/names for MinGW toolchains.
    let windres_candidates = [
        "windres".to_string(),
        "x86_64-w64-mingw32-windres".to_string(),
        r"C:\msys64\ucrt64\bin\windres.exe".to_string(),
    ];
    let mut compiled = false;
    for windres in windres_candidates {
        let status = Command::new(&windres)
            .arg("-I")
            .arg(&manifest_dir)
            .arg("-O")
            .arg("coff")
            .arg(&rc_path)
            .arg(&res_path)
            .status();
        match status {
            Ok(status) if status.success() && res_path.exists() => {
                // Link the compiled resource into the final executable.
                println!("cargo:rustc-link-arg={}", res_path.display());
                compiled = true;
                break;
            }
            _ => continue,
        }
    }

    if !compiled {
        println!("cargo:warning=windres not available, exe resources were not embedded");
    }
}
