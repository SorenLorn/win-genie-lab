//! E4 test window: a Win32 top-level window created and message-pumped on ONE
//! dedicated thread (same verified model as E3.1). It appears on the taskbar so
//! taskbar localization (UIA / cursor fast path) can be exercised against it.

#![allow(non_snake_case)]

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, UpdateWindow, HBRUSH, HDC,
    PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, IsWindow,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, ShowWindow, TranslateMessage, MSG,
    SW_SHOWNOACTIVATE, WM_APP, WM_CLOSE, WM_DESTROY, WM_PAINT, WNDCLASSW, WS_CAPTION,
    WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_VISIBLE,
};

const CLASS_NAME: &str = "E4TaskbarTestWindow";
pub const WM_APP_CLOSE: u32 = WM_APP + 1;

pub struct TestWindow {
    pub hwnd: HWND,
    pub pid: u32,
    thread: Option<thread::JoinHandle<()>>,
}

struct ReadyInfo {
    hwnd: usize,
    pid: u32,
}

pub fn create_test_window(
    title: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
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
        let _ = unsafe { RegisterClassW(&wnd_class) };

        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                title_w.as_ptr(),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE | WS_MINIMIZEBOX | WS_MAXIMIZEBOX,
                x,
                y,
                w,
                h,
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

        let mut pid: u32 = 0;
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, &mut pid);
        }

        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            UpdateWindow(hwnd);
        }

        let _ = ready_tx.send(Ok(ReadyInfo {
            hwnd: hwnd as usize,
            pid,
        }));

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
            thread::sleep(Duration::from_millis(80));
            Some(TestWindow {
                hwnd: info.hwnd as HWND,
                pid: info.pid,
                thread: Some(thread),
            })
        }
        Ok(Err(e)) => {
            eprintln!("create_test_window failed: {e}");
            None
        }
        Err(e) => {
            eprintln!("create_test_window: UI thread not ready: {e}");
            None
        }
    }
}

unsafe fn draw_content(hwnd: HWND, hdc: HDC) {
    let mut rc: RECT = std::mem::zeroed();
    if windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc) == 0 {
        return;
    }
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    let brush: HBRUSH = CreateSolidBrush(rgb(32, 96, 160));
    FillRect(hdc, &rc, brush);
    DeleteObject(brush as _);
    let _ = (w, h);
    let mut title: [u16; 64] = [0; 64];
    let len = windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW(
        hwnd,
        title.as_mut_ptr(),
        64,
    );
    if len > 0 {
        windows_sys::Win32::Graphics::Gdi::SetBkMode(
            hdc,
            windows_sys::Win32::Graphics::Gdi::TRANSPARENT as i32,
        );
        windows_sys::Win32::Graphics::Gdi::SetTextColor(hdc, 0x00FFFFFF);
        windows_sys::Win32::Graphics::Gdi::TextOutW(hdc, 16, 16, title.as_ptr(), len);
    }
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

impl TestWindow {
    /// Closes the window and waits for the OS to confirm IsWindow=false (3s timeout).
    pub fn close(&mut self) -> bool {
        let issued = unsafe { PostMessageW(self.hwnd, WM_APP_CLOSE, 0, 0) } != 0;
        if !issued {
            return false;
        }
        let t0 = Instant::now();
        let mut confirmed = false;
        while t0.elapsed() < Duration::from_millis(3000) {
            if unsafe { IsWindow(self.hwnd) } == 0 {
                confirmed = true;
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        if confirmed {
            if let Some(h) = self.thread.take() {
                let _ = h.join();
            }
        }
        confirmed
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}
