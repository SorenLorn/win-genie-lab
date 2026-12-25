//! E3 test window: a Win32 window created and message-pumped on ONE dedicated thread.
//!
//! Threading model (P1-E3.1 fix):
//! - CreateWindowExW, the message loop, ShowWindow and DestroyWindow all run on the
//!   SAME dedicated UI thread.
//! - The controller delivers commands via PostMessageW(WM_APP_*), which wakes the
//!   message loop (GetMessageW is no longer blocked on an unrelated thread).
//! - Every minimize / restore / close operation waits for the OS-reported window
//!   state (IsIconic / IsWindow / IsWindowVisible) to actually change, or times out.
//!   "PostMessage succeeded" alone is never reported as success.

#![allow(non_snake_case)]

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetDC, GetPixel,
    ReleaseDC, SetBkMode, SetTextColor, TextOutW, UpdateWindow, HBRUSH, HDC, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, LoadCursorW,
    PostMessageW, PostQuitMessage, RegisterClassW, ShowWindow, TranslateMessage, MSG, SW_MINIMIZE,
    SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, WM_APP, WM_CLOSE, WM_DESTROY, WM_PAINT, WM_PRINT,
    WM_PRINTCLIENT, WNDCLASSW, WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_VISIBLE,
};
use windows_sys::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

pub const BAND_COUNT: i32 = 12;
pub const WM_APP_MINIMIZE: u32 = WM_APP + 1;
pub const WM_APP_RESTORE: u32 = WM_APP + 2;
pub const WM_APP_CLOSE: u32 = WM_APP + 3;

const CLASS_NAME: &str = "E3TestWindowClass";
const OP_TIMEOUT_MS: u64 = 3000;

/// Deterministic band color for band `i` (0..BAND_COUNT).
/// Used both by the window's WM_PAINT and by the capture content verification.
pub fn band_color(i: i32) -> (u8, u8, u8) {
    let r = 20 + (i * 180 / BAND_COUNT) as u8;
    let g = 60 + (i * 120 / BAND_COUNT) as u8;
    let b = 200 - (i * 140 / BAND_COUNT) as u8;
    (r, g, b)
}

pub struct TestWindow {
    pub hwnd: HWND,
    pub pid: u32,
    pub tid: u32,
    thread: Option<thread::JoinHandle<()>>,
}

/// Result of a command that must be confirmed by real OS window state.
#[derive(Clone, Debug)]
pub struct OpOutcome {
    pub name: &'static str,
    pub issued: bool,
    pub confirmed: bool,
    pub elapsed_ms: f64,
    pub detail: String,
}

struct ReadyInfo {
    hwnd: usize,
    tid: u32,
    pid: u32,
}

fn elapsed_ms(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64() * 1000.0
}

fn wait_until<F: Fn() -> bool>(pred: F, timeout_ms: u64) -> (bool, f64) {
    let t0 = Instant::now();
    loop {
        if pred() {
            return (true, elapsed_ms(t0));
        }
        if t0.elapsed().as_millis() as u64 >= timeout_ms {
            return (false, elapsed_ms(t0));
        }
        thread::sleep(Duration::from_millis(2));
    }
}

/// Spawns the dedicated UI thread that creates the window and pumps its messages.
/// Returns once the window has been created (synchronised via channel) and shown.
pub fn create_test_window(
    title: &str,
    width: i32,
    height: i32,
    pos_x: i32,
    pos_y: i32,
) -> Option<TestWindow> {
    let (ready_tx, ready_rx) = mpsc::channel::<Result<ReadyInfo, String>>();
    let title_owned = title.to_string();

    let thread = thread::spawn(move || {
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }

        let class_name: Vec<u16> = wide(CLASS_NAME);
        let title_w: Vec<u16> = wide(&title_owned);
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };

        let wnd_class = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: class_name.as_ptr(),
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: unsafe {
                LoadCursorW(
                    std::ptr::null_mut(),
                    windows_sys::Win32::UI::WindowsAndMessaging::IDC_ARROW as _,
                )
            },
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            style: 0,
            cbClsExtra: 0,
            cbWndExtra: 0,
        };
        // RegisterClassW fails with ERROR_CLASS_ALREADY_EXISTS for the 2nd window of
        // the same class; that is fine because the class is already registered.
        let _ = unsafe { RegisterClassW(&wnd_class) };

        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                title_w.as_ptr(),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE | WS_MINIMIZEBOX,
                pos_x,
                pos_y,
                width,
                height,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            let _ = ready_tx.send(Err("CreateWindowExW returned NULL".into()));
            return;
        }

        let tid = unsafe { GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) };
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }

        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            UpdateWindow(hwnd);
        }

        let _ = ready_tx.send(Ok(ReadyInfo {
            hwnd: hwnd as usize,
            tid,
            pid,
        }));

        // Message loop on the SAME thread that owns the window.
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            loop {
                let ret = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                if ret <= 0 {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    });

    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(info)) => {
            // Give the window thread a moment to enter its message loop and paint.
            thread::sleep(Duration::from_millis(120));
            let _ = info.tid;
            Some(TestWindow {
                hwnd: info.hwnd as HWND,
                pid: info.pid,
                tid: info.tid,
                thread: Some(thread),
            })
        }
        Ok(Err(e)) => {
            eprintln!("create_test_window failed: {e}");
            None
        }
        Err(e) => {
            eprintln!("create_test_window: UI thread did not report ready: {e}");
            None
        }
    }
}

unsafe fn draw_content(hwnd: HWND, hdc: HDC) {
    let mut rc: RECT = std::mem::zeroed();
    if GetClientRect(hwnd, &mut rc) == 0 {
        return;
    }
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    if w <= 0 || h <= 0 {
        return;
    }
    for i in 0..BAND_COUNT {
        let (r, g, b) = band_color(i);
        let brush: HBRUSH = CreateSolidBrush(rgb(r, g, b));
        let band = RECT {
            left: 0,
            top: i * h / BAND_COUNT,
            right: w,
            bottom: (i + 1) * h / BAND_COUNT,
        };
        FillRect(hdc, &band, brush);
        DeleteObject(brush as _);
    }
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, 0x00FFFFFF);
    let text = wide("E3 Test Window");
    TextOutW(hdc, 10, 10, text.as_ptr(), (text.len() - 1) as i32);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            draw_content(hwnd, hdc);
            EndPaint(hwnd, &mut ps);
            0
        }
        WM_PRINTCLIENT => {
            draw_content(hwnd, wparam as HDC);
            0
        }
        WM_PRINT => {
            // lparam bit 0x4 = PRF_CLIENT
            if (lparam & 0x4) != 0 {
                draw_content(hwnd, wparam as HDC);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_APP_MINIMIZE => {
            ShowWindow(hwnd, SW_MINIMIZE);
            0
        }
        WM_APP_RESTORE => {
            ShowWindow(hwnd, SW_RESTORE);
            ShowWindow(hwnd, SW_SHOW);
            0
        }
        WM_APP_CLOSE => {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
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

// ---- State queries (cross-thread safe) ----

pub fn is_window(hwnd: HWND) -> bool {
    unsafe { IsWindow(hwnd) != 0 }
}

pub fn is_iconic(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd) != 0 }
}

pub fn is_visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd) != 0 }
}

pub fn get_window_rect(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut rc) != 0 {
            Some(rc)
        } else {
            None
        }
    }
}

pub fn get_client_rect(hwnd: HWND) -> Option<(i32, i32)> {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        if GetClientRect(hwnd, &mut rc) != 0 {
            Some((rc.right - rc.left, rc.bottom - rc.top))
        } else {
            None
        }
    }
}

/// Screen coordinates of the client area origin (top-left of client rect).
pub fn client_to_screen(hwnd: HWND) -> Option<(i32, i32)> {
    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        if ClientToScreen(hwnd, &mut pt) != 0 {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
}

// ---- Commands ----

impl TestWindow {
    pub fn minimize(&self) -> OpOutcome {
        let t0 = Instant::now();
        let issued = unsafe { PostMessageW(self.hwnd, WM_APP_MINIMIZE, 0, 0) } != 0;
        if !issued {
            return OpOutcome {
                name: "minimize",
                issued: false,
                confirmed: false,
                elapsed_ms: elapsed_ms(t0),
                detail: "PostMessageW failed".into(),
            };
        }
        let (confirmed, _) = wait_until(|| is_iconic(self.hwnd), OP_TIMEOUT_MS);
        OpOutcome {
            name: "minimize",
            issued,
            confirmed,
            elapsed_ms: elapsed_ms(t0),
            detail: format!("IsIconic={}", is_iconic(self.hwnd)),
        }
    }

    pub fn restore(&self) -> OpOutcome {
        let t0 = Instant::now();
        let issued = unsafe { PostMessageW(self.hwnd, WM_APP_RESTORE, 0, 0) } != 0;
        if !issued {
            return OpOutcome {
                name: "restore",
                issued: false,
                confirmed: false,
                elapsed_ms: elapsed_ms(t0),
                detail: "PostMessageW failed".into(),
            };
        }
        let (confirmed, _) =
            wait_until(|| !is_iconic(self.hwnd) && is_visible(self.hwnd), OP_TIMEOUT_MS);
        OpOutcome {
            name: "restore",
            issued,
            confirmed,
            elapsed_ms: elapsed_ms(t0),
            detail: format!(
                "IsIconic={} IsWindowVisible={}",
                is_iconic(self.hwnd),
                is_visible(self.hwnd)
            ),
        }
    }

    pub fn close(&mut self) -> OpOutcome {
        let t0 = Instant::now();
        let issued = unsafe { PostMessageW(self.hwnd, WM_APP_CLOSE, 0, 0) } != 0;
        if !issued {
            return OpOutcome {
                name: "close",
                issued: false,
                confirmed: false,
                elapsed_ms: elapsed_ms(t0),
                detail: "PostMessageW failed".into(),
            };
        }
        let (confirmed, _) = wait_until(|| !is_window(self.hwnd), OP_TIMEOUT_MS);
        if confirmed {
            if let Some(h) = self.thread.take() {
                let _ = h.join();
            }
        }
        OpOutcome {
            name: "close",
            issued,
            confirmed,
            elapsed_ms: elapsed_ms(t0),
            detail: format!("IsWindow={}", is_window(self.hwnd)),
        }
    }
}

// ---- DWM cloak via dwmapi.dll with verification ----

fn dwm_set_cloak_raw(hwnd: HWND, value: u32) -> Option<i32> {
    type DwmSetWindowAttributeFn =
        unsafe extern "system" fn(HWND, u32, *const core::ffi::c_void, u32) -> i32;
    unsafe {
        let hmod = LoadLibraryW(wide("dwmapi.dll").as_ptr());
        if hmod.is_null() {
            return None;
        }
        let name: &[u8] = b"DwmSetWindowAttribute\0";
        let proc = GetProcAddress(hmod, name.as_ptr())?;
        let func: DwmSetWindowAttributeFn = std::mem::transmute(proc);
        // DWMWA_CLOAK = 3
        Some(func(
            hwnd,
            3,
            &value as *const u32 as *const core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        ))
    }
}

fn dwm_get_u32_attr(hwnd: HWND, attr: u32) -> Result<u32, i32> {
    type DwmGetWindowAttributeFn =
        unsafe extern "system" fn(HWND, u32, *mut core::ffi::c_void, u32) -> i32;
    unsafe {
        let hmod = LoadLibraryW(wide("dwmapi.dll").as_ptr());
        if hmod.is_null() {
            return Err(-1);
        }
        let name: &[u8] = b"DwmGetWindowAttribute\0";
        let proc = match GetProcAddress(hmod, name.as_ptr()) {
            Some(p) => p,
            None => return Err(-2),
        };
        let func: DwmGetWindowAttributeFn = std::mem::transmute(proc);
        let mut value: u32 = 0;
        let hr = func(
            hwnd,
            attr,
            &mut value as *mut u32 as *mut core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
        if hr >= 0 {
            Ok(value)
        } else {
            Err(hr)
        }
    }
}

/// Sets DWMWA_CLOAK (3) and verifies with the DWM-reported DWMWA_CLOAKED (14)
/// (DWM_CLOAKED_APP = 1 when set by the application via DWMWA_CLOAK).
pub fn set_cloaked(hwnd: HWND, cloaked: bool) -> Result<bool, String> {
    let want: u32 = if cloaked { 1 } else { 0 };
    let set_hr = dwm_set_cloak_raw(hwnd, want)
        .ok_or("dwmapi.dll / DwmSetWindowAttribute unavailable")?;
    if set_hr < 0 {
        return Err(format!(
            "DwmSetWindowAttribute(DWMWA_CLOAK={want}) failed HRESULT=0x{:08X}",
            set_hr as u32
        ));
    }
    match dwm_get_u32_attr(hwnd, 14) {
        Ok(v) => Ok(v != 0),
        Err(hr_cloaked) => match dwm_get_u32_attr(hwnd, 3) {
            Ok(v) => Ok(v != 0),
            Err(hr_cloak) => Err(format!(
                "DwmGetWindowAttribute readback failed: DWMWA_CLOAKED(14)=0x{:08X} DWMWA_CLOAK(3)=0x{:08X}",
                hr_cloaked as u32, hr_cloak as u32
            )),
        },
    }
}

/// DWM-reported cloak state: tries DWMWA_CLOAKED (14), falls back to DWMWA_CLOAK (3).
pub fn get_cloaked(hwnd: HWND) -> Option<bool> {
    if let Ok(v) = dwm_get_u32_attr(hwnd, 14) {
        return Some(v != 0);
    }
    dwm_get_u32_attr(hwnd, 3).ok().map(|v| v != 0)
}

/// Raw DWMWA_CLOAKED value (1=APP, 2=SHELL, 4=INHERITED) for diagnostics.
pub fn get_cloaked_raw(hwnd: HWND) -> Option<u32> {
    dwm_get_u32_attr(hwnd, 14).ok()
}

/// DWMWA_EXTENDED_FRAME_BOUNDS (9): the visible frame bounds used by WGC.
pub fn get_extended_frame_bounds(hwnd: HWND) -> Option<(i32, i32, i32, i32)> {
    type DwmGetWindowAttributeRectFn =
        unsafe extern "system" fn(HWND, u32, *mut core::ffi::c_void, u32) -> i32;
    unsafe {
        let hmod = LoadLibraryW(wide("dwmapi.dll").as_ptr());
        if hmod.is_null() {
            return None;
        }
        let proc = GetProcAddress(hmod, b"DwmGetWindowAttribute\0".as_ptr())?;
        let func: DwmGetWindowAttributeRectFn = std::mem::transmute(proc);
        let mut rc: RECT = std::mem::zeroed();
        let hr = func(
            hwnd,
            9, // DWMWA_EXTENDED_FRAME_BOUNDS
            &mut rc as *mut RECT as *mut core::ffi::c_void,
            std::mem::size_of::<RECT>() as u32,
        );
        if hr >= 0 {
            Some((rc.left, rc.top, rc.right, rc.bottom))
        } else {
            None
        }
    }
}

/// Independent visual check: sample screen pixels inside the window's client area
/// and count how many match the expected band color for that row. Used to confirm
/// whether a window is actually visible on screen (e.g. whether DWM cloak took effect).
pub fn screen_band_probe(hwnd: HWND) -> (u32, u32) {
    let (cw, ch) = match get_client_rect(hwnd) {
        Some(v) => v,
        None => return (0, 0),
    };
    let (cx, cy) = match client_to_screen(hwnd) {
        Some(v) => v,
        None => return (0, 0),
    };
    if cw <= 0 || ch <= 0 {
        return (0, 0);
    }
    let hdc = unsafe { GetDC(std::ptr::null_mut()) };
    if hdc.is_null() {
        return (0, 0);
    }
    let mut total = 0u32;
    let mut matched = 0u32;
    for yi in 0..5 {
        for xi in 0..5 {
            let x = cx + cw * xi / 5 + cw / 10;
            let y = cy + ch * yi / 5 + ch / 10;
            total += 1;
            let color = unsafe { GetPixel(hdc, x, y) };
            if color == u32::MAX {
                continue; // CLR_INVALID
            }
            let r = (color & 0xFF) as i32;
            let g = ((color >> 8) & 0xFF) as i32;
            let b = ((color >> 16) & 0xFF) as i32;
            let y_rel = y - cy;
            let band = ((y_rel * BAND_COUNT) / ch).clamp(0, BAND_COUNT - 1);
            let (er, eg, eb) = band_color(band);
            if (r - er as i32).abs() <= 10
                && (g - eg as i32).abs() <= 10
                && (b - eb as i32).abs() <= 10
            {
                matched += 1;
            }
        }
    }
    unsafe {
        ReleaseDC(std::ptr::null_mut(), hdc);
    }
    (matched, total)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

pub fn wait_ms(ms: u32) {
    unsafe {
        windows_sys::Win32::System::Threading::Sleep(ms);
    }
}
