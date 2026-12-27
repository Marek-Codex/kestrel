use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=icons/app.rc");
    println!("cargo:rerun-if-changed=icons/icon.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"));
    let icons_dir = manifest_dir.join("icons");
    let rc_path = icons_dir.join("app.rc");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR not set"));

    match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("gnu") => {
            let out_obj = out_dir.join("kestrel_icon.o");
            let status = Command::new("windres")
                .current_dir(&icons_dir)
                .args([
                    "-i",
                    rc_path.to_str().expect("utf-8 rc_path"),
                    "-o",
                    out_obj.to_str().expect("utf-8 out_obj"),
                    "-O",
                    "coff",
                ])
                .status()
                .expect("failed to run windres to compile kestrel icon resource");
            assert!(status.success(), "windres failed to compile kestrel_icon.o");
            let normalized = out_obj.to_string_lossy().replace('\\', "/");
            println!("cargo:rustc-link-arg-bins={normalized}");
        }
        Ok("msvc") => {
            let out_res = out_dir.join("kestrel_icon.res");
            let ok = Command::new("rc.exe")
                .current_dir(&icons_dir)
                .arg("/nologo")
                .arg(format!("/fo{}", out_res.to_string_lossy()))
                .arg(&rc_path)
                .status()
                .is_ok_and(|s| s.success())
                || compile_rc_via_vswhere(&icons_dir, &rc_path, &out_res);
            assert!(ok, "rc.exe failed to compile kestrel_icon.res");
            let normalized = out_res.to_string_lossy().replace('\\', "/");
            println!("cargo:rustc-link-arg-bins={normalized}");
        }
        _ => {}
    }
}

fn compile_rc_via_vswhere(icons_dir: &Path, rc_path: &Path, out_res: &Path) -> bool {
    let vswhere = r"C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe";
    let Ok(out) = Command::new(vswhere)
        .args([
            "-latest",
            "-products",
            "*",
            "-requires",
            "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
            "-property",
            "installationPath",
        ])
        .output()
    else {
        return false;
    };
    let vs_path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if vs_path.is_empty() {
        return false;
    }
    let dev_cmd = format!(r"{vs_path}\Common7\Tools\VsDevCmd.bat");
    let cmd = format!(
        "\"\"{dev_cmd}\" -arch=amd64 -host_arch=amd64 >nul && cd /d \"{}\" && rc.exe /nologo /fo\"{}\" \"{}\"\"",
        icons_dir.display(),
        out_res.display(),
        rc_path.display(),
    );
    Command::new("cmd")
        .args(["/C", &cmd])
        .status()
        .is_ok_and(|s| s.success())
}
