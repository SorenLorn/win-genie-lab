//! Build script for `lumendockd`: embeds `assets/logo/genie.ico` as the
//! Windows application icon resource (ID 1) without extra dependencies.
//!
//! Uses the Windows SDK resource compiler (`rc.exe`) and passes the compiled
//! `.res` file directly to the MSVC linker.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn rc_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rc) = env::var("RC") {
        if !rc.is_empty() {
            out.push(PathBuf::from(rc));
        }
    }
    if let Ok(path) = env::var("PATH") {
        for dir in env::split_paths(&path) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                out.push(candidate);
            }
        }
    }
    for root_var in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Ok(root) = env::var(root_var) else {
            continue;
        };
        let bin = Path::new(&root).join("Windows Kits").join("10").join("bin");
        if !bin.is_dir() {
            continue;
        }
        if let Ok(entries) = fs::read_dir(&bin) {
            let mut versions: Vec<PathBuf> = entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect();
            versions.sort();
            versions.reverse();
            for version in versions {
                let candidate = version.join("x64").join("rc.exe");
                if candidate.is_file() {
                    out.push(candidate);
                }
            }
        }
        let direct = bin.join("x64").join("rc.exe");
        if direct.is_file() {
            out.push(direct);
        }
    }
    out
}

fn main() {
    println!("cargo:rerun-if-changed=icon.rc");
    println!("cargo:rerun-if-changed=../../assets/logo/genie.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"));
    let res = out_dir.join("lumendockd_icon.res");

    let rc = rc_candidates()
        .into_iter()
        .find(|path| path.is_file())
        .expect("rc.exe not found; install the Windows SDK or set the RC environment variable");

    let status = Command::new(&rc)
        .current_dir(&manifest_dir)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res)
        .arg("icon.rc")
        .status()
        .unwrap_or_else(|err| panic!("failed to run {}: {err}", rc.display()));
    if !status.success() {
        panic!("rc.exe failed to compile icon.rc ({status})");
    }

    // MSVC link.exe accepts compiled .res files as linker inputs.
    println!("cargo:rustc-link-arg-bins={}", res.display());
}
