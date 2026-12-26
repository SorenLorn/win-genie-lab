//! Hidden launcher for the Lumen Dock daemon.
//!
//! Built as a Windows GUI-subsystem binary so shortcuts, the installer's
//! post-install step and the autostart entry never show a console window.
//! It spawns `lumendockd.exe` next to this executable with `CREATE_NO_WINDOW`
//! and stdio redirected to NUL. With no arguments it starts
//! `daemon --inject-explorer --auto-inject`; any arguments are forwarded to
//! `lumendockd.exe`.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    let daemon = dir.join("lumendockd.exe");
    if !daemon.is_file() {
        return;
    }

    let mut cmd = Command::new(&daemon);
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        cmd.arg("daemon")
            .arg("--inject-explorer")
            .arg("--auto-inject");
    } else {
        cmd.args(args);
    }
    cmd.current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let _ = cmd.spawn();
}

#[cfg(not(windows))]
fn main() {}
