//! P2-C-P0-3 isolated UIA helper.
//!
//! Protocol mode (no arguments): read one fixed 56-byte request from stdin, perform one
//! bounded read-only UIA lookup with before/after target identity validation, write one
//! fixed 136-byte response to stdout, then exit (max_requests = 1; idle stdin wait and
//! overall deadline are bounded). Diagnostic `uia-test` is a lookup-only manual CLI; this
//! binary never invokes UIA patterns or performs clicks/window operations.

mod uia;
mod win;

use lumen_protocol::RectI32;
use std::time::{Duration, Instant};
use uia_helper_protocol::{ErrorCode, Request, Response, Status, Via, REQUEST_SIZE};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::Pipes::PeekNamedPipe;
use windows_sys::Win32::System::Threading::Sleep;
use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;

const HELPER_STDIN_TIMEOUT_MS: u64 = 1500;
const HELPER_PIPE_POLL_MS: u32 = 2;

fn raw_to_hwnd(raw: u64) -> windows_sys::Win32::Foundation::HWND {
    raw as usize as windows_sys::Win32::Foundation::HWND
}

fn hwnd_from_args(
    hwnd_hex: Option<&str>,
    title: Option<&str>,
    class: Option<&str>,
) -> Result<windows_sys::Win32::Foundation::HWND, String> {
    if let Some(h) = hwnd_hex {
        let h = h.trim();
        let val = if let Some(rest) = h.strip_prefix("0x").or_else(|| h.strip_prefix("0X")) {
            usize::from_str_radix(rest, 16)
        } else {
            h.parse::<usize>()
        }
        .map_err(|e| format!("bad hwnd: {e}"))?;
        let hwnd = val as windows_sys::Win32::Foundation::HWND;
        if hwnd.is_null() || !win::is_window(hwnd) {
            return Err("hwnd invalid".into());
        }
        return Ok(hwnd);
    }
    let tw = title.map(win::to_wide);
    let cw = class.map(win::to_wide);
    let h = unsafe {
        FindWindowW(
            cw.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null()),
            tw.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null()),
        )
    };
    if h.is_null() {
        Err("window not found".into())
    } else {
        Ok(h)
    }
}

fn parse_diag_args(args: &[String]) -> (Option<String>, Option<String>, Option<String>) {
    let mut hwnd = None;
    let mut title = None;
    let mut class = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--hwnd" if i + 1 < args.len() => {
                hwnd = Some(args[i + 1].clone());
                i += 2;
            }
            "--title" if i + 1 < args.len() => {
                title = Some(args[i + 1].clone());
                i += 2;
            }
            "--class" if i + 1 < args.len() => {
                class = Some(args[i + 1].clone());
                i += 2;
            }
            _ => i += 1,
        }
    }
    (hwnd, title, class)
}

fn cmd_uia_test(args: &[String]) -> Result<(), String> {
    win::enable_per_monitor_dpi();
    let (hwnd_s, title_s, class_s) = parse_diag_args(args);
    let hwnd = hwnd_from_args(hwnd_s.as_deref(), title_s.as_deref(), class_s.as_deref())?;
    let tray = win::find_taskbar().ok_or_else(|| "taskbar not found".to_string())?;
    let mon = win::primary_monitor_rect(tray);
    println!(
        "TARGET hwnd=0x{:X} class={} title={:?} pid={}",
        hwnd as usize,
        win::get_window_class(hwnd),
        win::get_window_title(hwnd),
        win::get_window_pid(hwnd)
    );
    println!(
        "TASKBAR 0x{:X} rect={:?} monitor={:?}",
        tray as usize,
        win::get_window_rect(tray),
        mon
    );
    let lookup = uia::lookup_taskbar_button(tray, hwnd, mon.right);
    println!(
        "UIA target_x={:?} button_rect={:?} outcome={} via={:?} elapsed_ms={:.2} error={:?} candidates={}",
        lookup.target_x,
        lookup.matched_rect,
        lookup.outcome,
        lookup.via,
        lookup.elapsed_ms,
        lookup.error,
        lookup.candidates.len()
    );
    for c in lookup
        .candidates
        .iter()
        .filter(|c| c.is_app_button)
        .take(20)
    {
        println!(
            "  ctype={} name={:?} auto_id={:?} class={:?} rect={:?} center_x={}",
            c.control_type,
            c.name,
            c.automation_id,
            c.class_name,
            c.rect,
            c.rect.center_x()
        );
    }
    let l2 = uia::lookup_taskbar_button(tray, hwnd, mon.right);
    println!(
        "UIA_WARM target_x={:?} button_rect={:?} outcome={} via={:?} elapsed_ms={:.2}",
        l2.target_x, l2.matched_rect, l2.outcome, l2.via, l2.elapsed_ms
    );
    Ok(())
}

fn read_stdin_exact(buf: &mut [u8], timeout: Duration) -> Result<(), String> {
    // Safety: the stdin handle is validated before use; `buf` is a valid slice
    // and `ReadFile` writes at most `want` bytes into `buf[got..]`.
    let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err("no stdin handle".into());
    }
    let deadline = Instant::now() + timeout;
    let mut got = 0usize;
    while got < buf.len() {
        let mut avail: u32 = 0;
        let peek = unsafe {
            PeekNamedPipe(
                handle,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut avail,
                std::ptr::null_mut(),
            )
        };
        if peek == 0 {
            return Err("stdin pipe closed or broken before request".into());
        }
        if avail == 0 {
            if Instant::now() >= deadline {
                return Err("stdin read timeout (idle exit)".into());
            }
            unsafe {
                Sleep(HELPER_PIPE_POLL_MS);
            }
            continue;
        }
        let want = (buf.len() - got).min(avail as usize);
        let mut read = 0u32;
        let ok = unsafe {
            ReadFile(
                handle,
                buf[got..].as_mut_ptr(),
                want as u32,
                &mut read,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || read == 0 {
            return Err("unexpected EOF while reading request".into());
        }
        got += read as usize;
    }
    Ok(())
}

fn stdin_has_trailing_bytes() -> bool {
    // Safety: the stdin handle is validated before the `PeekNamedPipe` call.
    let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return false;
    }
    let mut avail: u32 = 0;
    let peek = unsafe {
        PeekNamedPipe(
            handle,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut avail,
            std::ptr::null_mut(),
        )
    };
    peek != 0 && avail > 0
}

fn write_stdout_all(bytes: &[u8]) -> Result<(), String> {
    // Safety: the stdout handle is validated before use; `WriteFile` writes at
    // most `bytes.len() - written` bytes from `bytes[written..]`.
    let handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err("no stdout handle".into());
    }
    let mut written = 0usize;
    while written < bytes.len() {
        let mut n = 0u32;
        let ok = unsafe {
            WriteFile(
                handle,
                bytes[written..].as_ptr(),
                (bytes.len() - written) as u32,
                &mut n,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || n == 0 {
            return Err("write stdout failed".into());
        }
        written += n as usize;
    }
    Ok(())
}

fn force_unresolved(resp: &mut Response, error_code: ErrorCode) {
    resp.status = Status::Unresolved;
    resp.via = Via::None;
    resp.target_x = 0;
    resp.button_rect = RectI32::default();
    resp.error_code = error_code;
}

fn build_layout_error_response(
    req: &Request,
    status: Status,
    error_code: ErrorCode,
    tray_rect: RectI32,
    monitor_rect: RectI32,
    tray_pid: u32,
    elapsed_ms: u32,
) -> Response {
    Response {
        request_id: req.request_id,
        status,
        via: Via::None,
        target_x: 0,
        monitor_right: monitor_rect.right,
        tray_hwnd: req.tray_hwnd,
        tray_rect,
        app_hwnd: req.app_hwnd,
        app_pid: 0,
        tray_pid,
        helper_pid: std::process::id(),
        elapsed_ms,
        candidate_count: 0,
        app_button_count: 0,
        error_code,
        app_create_time: 0,
        button_rect: RectI32::default(),
        monitor_rect,
    }
}

fn run_protocol() -> i32 {
    let process_start = Instant::now();
    win::enable_per_monitor_dpi();

    // One-shot lifecycle: exactly one request per process, bounded stdin idle wait.
    let mut req_bytes = [0u8; REQUEST_SIZE];
    if let Err(e) = read_stdin_exact(
        &mut req_bytes,
        Duration::from_millis(HELPER_STDIN_TIMEOUT_MS),
    ) {
        eprintln!("LUMEN_UIA_HELPER protocol input error: {e}");
        return 3;
    }
    if stdin_has_trailing_bytes() {
        eprintln!("LUMEN_UIA_HELPER invalid request: trailing bytes after fixed frame");
        let resp = Response::malformed_request(ErrorCode::InvalidRequest);
        let _ = write_stdout_all(&resp.encode());
        return 2;
    }
    let req = match Request::decode(&req_bytes) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("LUMEN_UIA_HELPER invalid request: {e}");
            let resp = Response::malformed_request(ErrorCode::InvalidRequest);
            let _ = write_stdout_all(&resp.encode());
            return 2;
        }
    };

    let tray = raw_to_hwnd(req.tray_hwnd);
    let app = raw_to_hwnd(req.app_hwnd);
    let tray_class = win::get_window_class(tray);
    let tray_is_tray = win::is_window(tray)
        && (tray_class == "Shell_TrayWnd" || tray_class == "Shell_SecondaryTrayWnd");
    let tray_rect = win::get_window_rect(tray);
    let tray_pid = win::get_window_pid(tray);
    let tray_create_time = win::get_process_creation_time(tray_pid);
    let monitor_rect = win::primary_monitor_rect(tray);
    let tray_ok = tray_is_tray
        && tray_rect.is_some()
        && tray_pid != 0
        && tray_create_time.is_some()
        && monitor_rect.is_valid();
    let Some(tray_rect) = tray_rect.filter(|_| tray_ok) else {
        let resp = Response::error_for(&req, Status::InvalidRequest, ErrorCode::TrayInvalid);
        let _ = write_stdout_all(&resp.encode());
        return 2;
    };
    let tray_create_time = tray_create_time.unwrap_or(0);

    let deadline = process_start + Duration::from_millis(req.deadline_ms as u64);
    let mut status = Status::Unresolved;
    let mut via = Via::None;
    let mut target_x = 0i32;
    let mut error_code: ErrorCode;
    let mut matched_rect = RectI32::default();
    let mut candidate_count = 0u32;
    let mut app_button_count = 0u32;

    match uia::verify_target_identity(app, req.target_pid, req.target_create_time) {
        Err(code) => {
            error_code = code;
        }
        Ok(()) if Instant::now() >= deadline => {
            error_code = ErrorCode::DeadlineExceeded;
        }
        Ok(()) => {
            let lookup = uia::lookup_protocol(
                tray,
                app,
                tray_rect,
                monitor_rect,
                req.target_pid,
                req.target_create_time,
                deadline,
            );
            status = lookup.status;
            via = lookup.via;
            target_x = lookup.target_x.unwrap_or(0);
            error_code = lookup.error_code;
            matched_rect = lookup.matched_rect.unwrap_or_default();
            candidate_count = lookup.candidates.len().min(u32::MAX as usize) as u32;
            app_button_count = lookup.app_button_count;
        }
    }

    // The query must not outlive its soft budget and still produce a cacheable target.
    if Instant::now() >= deadline && status == Status::Unique {
        status = Status::Unresolved;
        via = Via::None;
        target_x = 0;
        matched_rect = RectI32::default();
        error_code = ErrorCode::DeadlineExceeded;
    }

    // Reject a result if the taskbar or target window identity changed during lookup.
    let tray_after_ok = win::is_window(tray)
        && win::get_window_class(tray) == tray_class
        && win::get_window_rect(tray) == Some(tray_rect)
        && win::get_window_pid(tray) == tray_pid
        && win::get_process_creation_time(tray_pid) == Some(tray_create_time)
        && win::primary_monitor_rect(tray) == monitor_rect;
    if matches!(status, Status::Unique | Status::Ambiguous) {
        let app_after_ok =
            uia::verify_target_identity(app, req.target_pid, req.target_create_time).is_ok();
        if !tray_after_ok || !app_after_ok {
            status = Status::Unresolved;
            via = Via::None;
            target_x = 0;
            matched_rect = RectI32::default();
            error_code = ErrorCode::TargetChangedDuringQuery;
        }
    }
    if status != Status::Unique {
        target_x = 0;
        matched_rect = RectI32::default();
    }
    if !matches!(status, Status::Unique | Status::Ambiguous) {
        via = Via::None;
    }
    let identity_valid = matches!(status, Status::Unique | Status::Ambiguous);
    let elapsed_ms = process_start.elapsed().as_millis().min(u32::MAX as u128) as u32;

    let mut resp = Response {
        request_id: req.request_id,
        status,
        via,
        target_x,
        monitor_right: monitor_rect.right,
        tray_hwnd: req.tray_hwnd,
        tray_rect,
        app_hwnd: req.app_hwnd,
        app_pid: if identity_valid { req.target_pid } else { 0 },
        tray_pid,
        helper_pid: std::process::id(),
        elapsed_ms,
        candidate_count,
        app_button_count,
        error_code,
        app_create_time: if identity_valid {
            req.target_create_time
        } else {
            0
        },
        button_rect: if status == Status::Unique {
            matched_rect
        } else {
            RectI32::default()
        },
        monitor_rect,
    };
    if resp.validate_for(&req).is_err() {
        resp = build_layout_error_response(
            &req,
            Status::HelperError,
            ErrorCode::InternalError,
            tray_rect,
            monitor_rect,
            tray_pid,
            elapsed_ms,
        );
        if resp.validate_for(&req).is_err() {
            force_unresolved(&mut resp, ErrorCode::WindowInfoUnavailable);
        }
    }
    let exit_code = match resp.status {
        Status::Unique | Status::Ambiguous | Status::Unresolved => 0,
        Status::HelperError => 3,
        Status::InvalidRequest => 2,
    };
    if let Err(e) = write_stdout_all(&resp.encode()) {
        eprintln!("LUMEN_UIA_HELPER write response error: {e}");
        return 4;
    }
    exit_code
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let first = args.get(1).map(String::as_str);
    let result: Result<(), String> = match first {
        Some("uia-test") => {
            let code = match cmd_uia_test(&args) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("ERROR: {e}");
                    1
                }
            };
            std::process::exit(code);
        }
        None | Some("--helper") => {
            let code = run_protocol();
            std::process::exit(code);
        }
        Some(other) => Err(format!("unknown helper mode: {other}")),
    };
    if let Err(e) = result {
        eprintln!("ERROR: {e}");
        std::process::exit(1);
    }
}
