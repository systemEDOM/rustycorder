//! Build script: embeds the Windows executable icon resource (`assets/app.ico`).
//!
//! `rune::set_app_icon` only sets the runtime window/taskbar icon; Explorer, shortcuts and the
//! installer read the PE `.rsrc` section instead. Zero extra crates: write a one-line `.rc` and
//! invoke the toolchain's resource compiler — `windres` (MinGW, GNU host) or `rc.exe` (Windows
//! SDK, MSVC host) — then hand the compiled resource to the binary link via
//! `cargo:rustc-link-arg-bins`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon = manifest_dir.join("assets").join("app.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    assert!(
        icon.is_file(),
        "build.rs: icon resource not found at {}",
        icon.display()
    );

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out_dir.join("app.rc");
    let icon_rc = icon.to_string_lossy().replace('\\', "/");
    fs::write(&rc_path, format!("1 ICON \"{icon_rc}\"\n")).expect("write app.rc");

    if let Some(windres) = find_on_path("windres.exe").or_else(|| find_on_path("windres")) {
        let obj = out_dir.join("app.res.o");
        let mut cmd = Command::new(&windres);
        cmd.arg("-O").arg("coff").arg("-o").arg(&obj).arg(&rc_path);
        run(cmd, &windres);
        println!("cargo:rustc-link-arg-bins={}", obj.display());
        return;
    }
    if let Some(rc_exe) = find_rc() {
        let res = out_dir.join("app.res");
        let mut cmd = Command::new(&rc_exe);
        cmd.arg("/nologo").arg("/fo").arg(&res).arg(&rc_path);
        run(cmd, &rc_exe);
        println!("cargo:rustc-link-arg-bins={}", res.display());
        return;
    }
    panic!(
        "build.rs: no Windows resource compiler found. Install MinGW `windres` on PATH (GNU \
         toolchain) or the Windows SDK `rc.exe` (MSVC, Windows Kits 10), so assets/app.ico can be \
         embedded into the executable."
    );
}

fn run(mut cmd: Command, tool: &Path) {
    let output = cmd
        .output()
        .unwrap_or_else(|err| panic!("build.rs: failed to start {}: {err}", tool.display()));
    if !output.status.success() {
        panic!(
            "build.rs: {} failed ({})\nstdout: {}\nstderr: {}",
            tool.display(),
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let paths = env::var_os("PATH")?;
    for dir in env::split_paths(&paths) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// `rc.exe` from PATH, else the newest `%ProgramFiles(x86)%\Windows Kits\10\bin\<ver>\x64\rc.exe`.
fn find_rc() -> Option<PathBuf> {
    if let Some(rc) = find_on_path("rc.exe") {
        return Some(rc);
    }
    let kits = env::var_os("ProgramFiles(x86)")
        .or_else(|| env::var_os("ProgramFiles"))
        .map(PathBuf::from)?
        .join("Windows Kits")
        .join("10")
        .join("bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(&kits)
        .ok()?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_dir())
        .collect();
    // Directory names are SDK versions ("10.0.26100.0"); lexical order matches version order here.
    versions.sort();
    versions.reverse();
    for version in versions {
        for arch in ["x64", "x86"] {
            let candidate = version.join(arch).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
