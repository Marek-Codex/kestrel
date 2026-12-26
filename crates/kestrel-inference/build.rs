use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let csrc = manifest_dir.join("csrc");
    let src = csrc.join("kestrel_ort.c");
    let hdr = csrc.join("onnxruntime_c_api.h");
    println!("cargo:rerun-if-changed={}", src.display());
    println!("cargo:rerun-if-changed={}", hdr.display());

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let obj = out_dir.join("kestrel_ort.obj");
    let lib = out_dir.join("kestrel_ort.lib");

    // Compile via MSVC cl.exe (available inside VsDevCmd or discovered via vswhere.exe).
    let status = Command::new("cl.exe")
        .args(["/nologo", "/c", "/O2", "/MD", "/W3"])
        .arg(format!("/I{}", csrc.display()))
        .arg(format!("/Fo{}", obj.display()))
        .arg(&src)
        .status();

    let ran_direct_cl = matches!(status, Ok(s) if s.success());
    let ok = if ran_direct_cl {
        true
    } else {
        compile_via_vswhere(&csrc, &src, &obj, &lib)
    };

    if !ok {
        panic!("Failed to compile csrc/kestrel_ort.c with MSVC cl.exe/lib.exe");
    }

    if ran_direct_cl {
        let lib_status = Command::new("lib.exe")
            .args(["/nologo"])
            .arg(format!("/OUT:{}", lib.display()))
            .arg(&obj)
            .status()
            .expect("lib.exe not found");
        if !lib_status.success() {
            panic!("lib.exe failed to archive kestrel_ort.lib");
        }
    }

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=kestrel_ort");
}

fn compile_via_vswhere(
    csrc: &std::path::Path,
    src: &std::path::Path,
    obj: &std::path::Path,
    lib: &std::path::Path,
) -> bool {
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
        "\"\"{dev_cmd}\" -arch=amd64 -host_arch=amd64 >nul && cl.exe /nologo /c /O2 /MD /W3 /I\"{}\" /Fo\"{}\" \"{}\" && lib.exe /nologo /OUT:\"{}\" \"{}\"\"",
        csrc.display(),
        obj.display(),
        src.display(),
        lib.display(),
        obj.display()
    );
    Command::new("cmd")
        .args(["/C", &cmd])
        .status()
        .is_ok_and(|s| s.success())
}
