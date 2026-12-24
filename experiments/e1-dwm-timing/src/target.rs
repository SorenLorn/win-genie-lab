//! E1 Target process: creates a standard Win32 test window and exposes a named
//! pipe server so the Controller can drive minimize/restore and inspect DWM state.
//! Standalone experiment code (not part of the product workspace).

mod common;

use common::*;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, SetTextColor, TextOutW,
    HBRUSH, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{CreateThread, Sleep};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetWindowRect,
    IsIconic, IsWindowVisible, PostQuitMessage, RegisterClassW, ShowWindow, TranslateMessage,
    WM_CLOSE, WM_DESTROY, WM_PAINT, MSG, WNDCLASSW, SW_MINIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE,
    WS_CAPTION, WS_EX_APPWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
    WS_VISIBLE,
};

const CLASS_NAME: &str = "E1TargetWnd";
const WINDOW_TITLE: &str = "E1 Target";
const LOG_PATH: &str = r"G:\Github-Warehouse\Lumen Dock\experiments\e1-dwm-timing\out\target.log";

static RUNNING: AtomicBool = AtomicBool::new(true);
// Watchdog-protected state: set when the controller commands cloak/transitions-off,
// cleared automatically if the IPC pipe dies (controller/Target crash, IPC break).
static WE_CLOAKED: AtomicBool = AtomicBool::new(false);
static WE_TRANS_OFF: AtomicBool = AtomicBool::new(false);
static PIPE_DEAD: AtomicBool = AtomicBool::new(false);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut rc);
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            let bands = 12i32;
            for i in 0..bands {
                let r = 20 + (i * 180 / bands) as u8;
                let g = 60 + (i * 120 / bands) as u8;
                let b = 200 - (i * 140 / bands) as u8;
                let brush: HBRUSH = CreateSolidBrush(rgb(r, g, b));
                let band = RECT { left: 0, top: h * i / bands, right: w, bottom: h * (i + 1) / bands };
                FillRect(hdc, &band, brush);
                DeleteObject(brush as _);
            }
            SetTextColor(hdc, rgb(255, 255, 255));
            let text = wide(&format!("E1 Target  hwnd=0x{:X}", hwnd as usize));
            TextOutW(hdc, 24, 24, text.as_ptr(), (text.len() - 1) as i32);
            EndPaint(hwnd, &ps);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// State encoding: arg bit0 = iconic, bit1 = visible.
fn state_msg(hwnd: HWND) -> Msg {
    let mut m = Msg::new(CMD_STATE);
    unsafe {
        let iconic = IsIconic(hwnd) != 0;
        let visible = IsWindowVisible(hwnd) != 0;
        m.arg = ((iconic as i8) & 1) | (((visible as i8) & 1) << 1);
        m.rect = get_ext_rect(hwnd).unwrap_or([0, 0, 0, 0]);
        let d = GetDpiForWindow(hwnd);
        m.dpi = if d == 0 { 96 } else { d };
        m.cloaked = get_cloaked(hwnd).unwrap_or(0xFFFF_FFFF);
    }
    m
}

fn handle_command(pipe: HANDLE, hwnd: HWND, m: Msg) {
    match m.cmd {
        CMD_HELLO | CMD_GET_STATE => {
            let _ = write_msg(pipe, &state_msg(hwnd));
        }
        CMD_MINIMIZE => {
            unsafe { set_transitions(hwnd, true); }
            WE_TRANS_OFF.store(true, Ordering::SeqCst);
            let t0 = qpc_now();
            unsafe { ShowWindow(hwnd, SW_MINIMIZE); }
            log(LOG_PATH, &format!("[target] MINIMIZE ShowWindow took {:.3}ms", qpc_ms(t0)));
            let _ = write_msg(pipe, &state_msg(hwnd));
        }
        CMD_RESTORE => {
            unsafe { set_transitions(hwnd, true); }
            WE_TRANS_OFF.store(true, Ordering::SeqCst);
            let t0 = qpc_now();
            unsafe { ShowWindow(hwnd, SW_RESTORE); }
            log(LOG_PATH, &format!("[target] RESTORE ShowWindow took {:.3}ms", qpc_ms(t0)));
            let _ = write_msg(pipe, &state_msg(hwnd));
        }
        CMD_SET_TRANS => {
            let disable = m.arg != 0;
            let hr = unsafe { set_transitions(hwnd, disable) };
            log(LOG_PATH, &format!("[target] SET_TRANS disable={} hr={:#010x}", disable, hr));
            WE_TRANS_OFF.store(disable, Ordering::SeqCst);
            let _ = write_msg(pipe, &state_msg(hwnd));
        }
        CMD_SET_CLOAK => {
            let cloak = m.arg != 0;
            let hr = unsafe { set_cloak(hwnd, cloak) };
            log(LOG_PATH, &format!("[target] SET_CLOAK cloak={} hr={:#010x}", cloak, hr));
            WE_CLOAKED.store(cloak, Ordering::SeqCst);
            let _ = write_msg(pipe, &state_msg(hwnd));
        }
        CMD_SLEEP => {
            let ms = m.arg.max(0) as u32;
            unsafe { Sleep(ms); }
            let _ = write_msg(pipe, &state_msg(hwnd));
        }
        CMD_CLOSE => {
            log(LOG_PATH, "[target] CLOSE received");
            RUNNING.store(false, Ordering::Relaxed);
            unsafe { PostQuitMessage(0); }
            let _ = write_msg(pipe, &Msg::new(CMD_STATE));
        }
        _ => {
            let _ = write_msg(pipe, &state_msg(hwnd));
        }
    }
}

unsafe extern "system" fn pipe_thread(_param: *mut std::ffi::c_void) -> u32 {
    let pipe = *(_param as *const HANDLE);
    let hwnd = *(_param.add(std::mem::size_of::<HANDLE>()) as *const HWND);
    log(LOG_PATH, &format!("[target] pipe thread start handle={pipe:?}"));
    while RUNNING.load(Ordering::Relaxed) {
        if ConnectNamedPipe(pipe, std::ptr::null_mut()) == 0 {
            let err = std::io::Error::last_os_error();
            log(LOG_PATH, &format!("[target] ConnectNamedPipe failed: {err}"));
            break;
        }
        log(LOG_PATH, "[target] client connected");
        let mut connected = true;
        while connected && RUNNING.load(Ordering::Relaxed) {
            let Some(m) = read_msg(pipe) else {
                log(LOG_PATH, "[target] read failed / client disconnected");
                PIPE_DEAD.store(true, Ordering::SeqCst);
                connected = false;
                break;
            };
            let t0 = qpc_now();
            handle_command(pipe, hwnd, m);
            log(LOG_PATH, &format!(
                "[target] cmd={:02X} arg={} handled in {:.3}ms",
                m.cmd, m.arg, qpc_ms(t0)
            ));
        }
        DisconnectNamedPipe(pipe);
    }
    log(LOG_PATH, "[target] pipe thread exit");
    0
}

/// Watchdog: if the IPC pipe dies while we hold cloak/transitions-off, clear them
/// so a crashed Controller cannot leave the window hidden or transitions disabled.
unsafe extern "system" fn watchdog_thread(_param: *mut std::ffi::c_void) -> u32 {
    let hwnd = *(_param as *const HWND);
    log(LOG_PATH, "[target] watchdog thread start");
    while RUNNING.load(Ordering::Relaxed) {
        Sleep(200);
        if PIPE_DEAD.load(Ordering::SeqCst) {
            if WE_CLOAKED.load(Ordering::SeqCst) {
                let hr = set_cloak(hwnd, false);
                WE_CLOAKED.store(false, Ordering::SeqCst);
                log(LOG_PATH, &format!("[target] WATCHDOG uncloak hr={:#010x}", hr));
            }
            if WE_TRANS_OFF.load(Ordering::SeqCst) {
                let hr = set_transitions(hwnd, false);
                WE_TRANS_OFF.store(false, Ordering::SeqCst);
                log(LOG_PATH, &format!("[target] WATCHDOG transitions-on hr={:#010x}", hr));
            }
        }
    }
    log(LOG_PATH, "[target] watchdog thread exit");
    0
}

fn main() {
    std::fs::create_dir_all(r"G:\Github-Warehouse\Lumen Dock\experiments\e1-dwm-timing\out").ok();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    log(LOG_PATH, &format!("[target] start pid={} qpc_freq={}", std::process::id(), qpc_freq()));

    let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
    let class_w = wide(CLASS_NAME);
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_w.as_ptr(),
    };
    unsafe { RegisterClassW(&wc); }

    let title_w = wide(WINDOW_TITLE);
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_VISIBLE;
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            class_w.as_ptr(),
            title_w.as_ptr(),
            style,
            120,
            120,
            980,
            680,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        eprintln!("CreateWindowExW failed: {}", std::io::Error::last_os_error());
        std::process::exit(1);
    }

    let pid = std::process::id();
    let pipe_name = pipe_name(pid);
    let wname = wide(&pipe_name);
    let pipe = unsafe {
        CreateNamedPipeW(
            wname.as_ptr(),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            PIPE_UNLIMITED_INSTANCES,
            Msg::SIZE as u32,
            Msg::SIZE as u32,
            0,
            std::ptr::null(),
        )
    };
    if pipe.is_null() {
        eprintln!("CreateNamedPipeW failed: {}", std::io::Error::last_os_error());
        std::process::exit(1);
    }
    log(LOG_PATH, &format!("[target] window=0x{:X} pid={} pipe={}", hwnd as usize, std::process::id(), pipe_name));

    // Pass pipe + hwnd to the pipe thread via a small box.
    let mut boxed: Box<[HANDLE; 2]> = Box::new([pipe, hwnd as HANDLE]);
    let th = unsafe {
        CreateThread(
            std::ptr::null(),
            0,
            Some(pipe_thread),
            Box::into_raw(boxed) as *mut _,
            0,
            std::ptr::null_mut(),
        )
    };
    if th.is_null() {
        eprintln!("CreateThread failed: {}", std::io::Error::last_os_error());
    } else {
        unsafe { CloseHandle(th); }
    }

    // Watchdog thread gets the hwnd only.
    let mut wh: Box<HWND> = Box::new(hwnd);
    let wt = unsafe {
        CreateThread(
            std::ptr::null(),
            0,
            Some(watchdog_thread),
            Box::into_raw(wh) as *mut _,
            0,
            std::ptr::null_mut(),
        )
    };
    if wt.is_null() {
        eprintln!("CreateThread watchdog failed: {}", std::io::Error::last_os_error());
    } else {
        unsafe { CloseHandle(wt); }
    }

    unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE); }
    println!("READY hwnd=0x{:X} pid={pid} pipe={pipe_name}", hwnd as usize);
    let _ = std::io::stdout().flush();

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    RUNNING.store(false, Ordering::Relaxed);
    unsafe { CloseHandle(pipe); }
    log(LOG_PATH, "[target] exit");
}
