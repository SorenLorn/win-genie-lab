//! Process-level tests for the isolated helper (real executable, real pipes).
//! These tests never need a daemon and run quickly.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;
use uia_helper_protocol::{
    ErrorCode, Request, Response, Status, DEFAULT_HELPER_DEADLINE_MS, PROTOCOL_VERSION,
    REQUEST_SIZE, RESPONSE_SIZE,
};

fn helper_exe() -> &'static str {
    env!("CARGO_BIN_EXE_lumen-uia-helper")
}

fn run_helper_with_input(input: &[u8]) -> std::process::Output {
    let mut child = Command::new(helper_exe())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn helper");
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    child.wait_with_output().expect("wait helper")
}

fn dummy_request() -> Request {
    Request::new(
        7,
        1,
        2,
        1234,
        0x1122_3344_5566_7788,
        DEFAULT_HELPER_DEADLINE_MS,
    )
}

#[test]
fn helper_starts_and_exits_normally_with_eof() {
    let out = run_helper_with_input(&[]);
    assert_eq!(out.status.code(), Some(3), "stderr={:?}", out.stderr);
    assert!(out.stdout.is_empty());
}

#[test]
fn helper_protocol_malformed_request_returns_error_and_exits_2() {
    let out = run_helper_with_input(&[0u8; REQUEST_SIZE]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(out.stdout.len(), RESPONSE_SIZE);
    let resp = Response::decode(&out.stdout).expect("decode response");
    assert_eq!(resp.status, Status::InvalidRequest);
    assert_eq!(resp.error_code, ErrorCode::InvalidRequest);
    assert_eq!(resp.request_id, 0);
}

#[test]
fn helper_rejects_truncated_request_and_bad_version() {
    let req = dummy_request();
    let full = req.encode();

    let out = run_helper_with_input(&full[..REQUEST_SIZE - 1]);
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stdout.is_empty());

    let mut bad_version = full;
    bad_version[4..6].copy_from_slice(&1u16.to_le_bytes());
    let out = run_helper_with_input(&bad_version);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(out.stdout.len(), RESPONSE_SIZE);
    let resp = Response::decode(&out.stdout).expect("decode response");
    assert_eq!(resp.status, Status::InvalidRequest);
    assert_eq!(resp.error_code, ErrorCode::InvalidRequest);
    assert_eq!(resp.request_id, 0);
}

#[test]
fn helper_rejects_trailing_and_oversized_input() {
    let req = dummy_request();
    let mut over = req.encode().to_vec();
    over.push(0xAA);
    let out = run_helper_with_input(&over);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(out.stdout.len(), RESPONSE_SIZE);
    let resp = Response::decode(&out.stdout).expect("decode response");
    assert_eq!(resp.status, Status::InvalidRequest);
    assert_eq!(resp.error_code, ErrorCode::InvalidRequest);
    assert_eq!(resp.request_id, 0);

    let oversized = vec![0u8; REQUEST_SIZE + 32];
    let out = run_helper_with_input(&oversized);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(out.stdout.len(), RESPONSE_SIZE);
}

#[test]
fn helper_handles_partial_stdin_writes() {
    let req = dummy_request();
    let full = req.encode();
    let mut child = Command::new(helper_exe())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn helper");
    {
        let mut stdin = child.stdin.take().expect("stdin");
        stdin.write_all(&full[..10]).expect("first chunk");
        stdin.flush().ok();
        std::thread::sleep(Duration::from_millis(20));
        stdin.write_all(&full[10..]).expect("second chunk");
        stdin.flush().ok();
    }
    let out = child.wait_with_output().expect("wait helper");
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(out.stdout.len(), RESPONSE_SIZE);
    let resp = Response::decode(&out.stdout).expect("decode response");
    assert_eq!(resp.status, Status::InvalidRequest);
    assert_eq!(resp.error_code, ErrorCode::TrayInvalid);
    assert_eq!(resp.request_id, req.request_id);
    assert!(resp.validate_for(&req).is_ok());
}

#[test]
fn helper_protocol_valid_frame_invalid_tray_returns_tray_invalid() {
    let req = dummy_request();
    let out = run_helper_with_input(&req.encode());
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(out.stdout.len(), RESPONSE_SIZE);
    let resp = Response::decode(&out.stdout).expect("decode response");
    assert_eq!(resp.status, Status::InvalidRequest);
    assert_eq!(resp.error_code, ErrorCode::TrayInvalid);
    assert_eq!(resp.request_id, req.request_id);
    assert!(resp.validate_for(&req).is_ok());
}

#[cfg(windows)]
fn find_taskbar() -> Option<u64> {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    let class: Vec<u16> = "Shell_TrayWnd"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hwnd = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
    if hwnd.is_null() {
        None
    } else {
        Some(hwnd as usize as u64)
    }
}

#[cfg(windows)]
fn tray_identity(hwnd: u64) -> Option<(u32, u64)> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HWND};
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let h = hwnd as usize as HWND;
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, &mut pid);
    }
    if pid == 0 {
        return None;
    }
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return None;
        }
        let mut creation = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut exit = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut kernel = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut user = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let ok = GetProcessTimes(p, &mut creation, &mut exit, &mut kernel, &mut user);
        CloseHandle(p);
        if ok == 0 {
            return None;
        }
        let ct = ((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64;
        if ct == 0 {
            None
        } else {
            Some((pid, ct))
        }
    }
}

#[cfg(windows)]
#[test]
fn helper_protocol_real_desktop_roundtrip_and_exit() {
    let Some(tray) = find_taskbar() else {
        eprintln!("SKIP: no Shell_TrayWnd in this desktop session");
        return;
    };
    let Some((tray_pid, tray_ct)) = tray_identity(tray) else {
        eprintln!("SKIP: cannot read taskbar process identity");
        return;
    };
    let req = Request::new(
        11,
        tray,
        tray,
        tray_pid,
        tray_ct,
        DEFAULT_HELPER_DEADLINE_MS,
    );
    let out = run_helper_with_input(&req.encode());
    let code = out.status.code();
    assert!(
        matches!(code, Some(0) | Some(3)),
        "unexpected helper exit: {code:?} stderr={:?}",
        out.stderr
    );
    assert_eq!(
        out.stdout.len(),
        RESPONSE_SIZE,
        "response must be exactly {RESPONSE_SIZE} bytes"
    );
    let resp = Response::decode(&out.stdout).expect("decode response");
    assert_eq!(resp.request_id, req.request_id);
    assert_eq!(PROTOCOL_VERSION, 2);
    assert!(
        resp.validate_for(&req).is_ok(),
        "response contract failed: {resp:?}"
    );
    if code == Some(0) {
        assert!(matches!(
            resp.status,
            Status::Unique | Status::Ambiguous | Status::Unresolved
        ));
    }
}

#[cfg(windows)]
#[test]
fn helper_rejects_pid_mismatch_and_creation_time_mismatch() {
    let Some(tray) = find_taskbar() else {
        eprintln!("SKIP: no Shell_TrayWnd in this desktop session");
        return;
    };
    let Some((tray_pid, tray_ct)) = tray_identity(tray) else {
        eprintln!("SKIP: cannot read taskbar process identity");
        return;
    };

    // Wrong PID must never resolve Unique.
    let wrong_pid_req = Request::new(
        12,
        tray,
        tray,
        tray_pid.wrapping_add(1).max(1),
        tray_ct,
        DEFAULT_HELPER_DEADLINE_MS,
    );
    let out = run_helper_with_input(&wrong_pid_req.encode());
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout.len(), RESPONSE_SIZE);
    let resp = Response::decode(&out.stdout).expect("decode response");
    assert_eq!(resp.status, Status::Unresolved);
    assert_eq!(resp.error_code, ErrorCode::TargetChangedDuringQuery);
    assert_eq!(resp.target_x, 0);
    assert!(resp.validate_for(&wrong_pid_req).is_ok());

    // Same PID with wrong process creation time (simulated PID reuse) must be rejected.
    let wrong_ct_req = Request::new(
        13,
        tray,
        tray,
        tray_pid,
        tray_ct.wrapping_add(1),
        DEFAULT_HELPER_DEADLINE_MS,
    );
    let out = run_helper_with_input(&wrong_ct_req.encode());
    assert_eq!(out.status.code(), Some(0));
    let resp = Response::decode(&out.stdout).expect("decode response");
    assert_eq!(resp.status, Status::Unresolved);
    assert_eq!(resp.error_code, ErrorCode::TargetChangedDuringQuery);
    assert_eq!(resp.target_x, 0);
    assert!(resp.validate_for(&wrong_ct_req).is_ok());
}
