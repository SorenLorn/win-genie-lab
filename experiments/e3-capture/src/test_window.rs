//! E3 test window: a Win32 window that can be controlled for capture experiments.
//! Supports state manipulation: visible, minimized, cloaked, occluded, background.

#![allow(non_snake_case)]

use std::sync::mpsc::{Receiver, Sender};
use std::thread;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, SetBkMode, SetTextColor,
    TextOutW, HBRUSH, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowRect, GetWindowThreadProcessId, LoadCursorW, PostMessageW, PostQuitMessage,
    RegisterClassW, ShowWindow, TranslateMessage, MSG, SW_MINIMIZE, SW_RESTORE, SW_SHOW,
    SW_SHOWNOACTIVATE, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_PAINT, WNDCLASSW, WS_CAPTION,
    WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_VISIBLE,
};
use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

const CLASS_NAME: &str = "E3TestWindowClass";

struct HwndSend(pub HWND);

// HWND values are valid across threads
unsafe impl Send for HwndSend {}

pub struct TestWindowHandle {
    pub hwnd: HWND,
    pub pid: u32,
    pub tx: Sender<TestCommand>,
    pub thread: thread::JoinHandle<()>,
}

pub enum TestCommand {
    Minimize,
    Restore,
    Close,
}

pub fn create_test_window(
    title: &str,
    width: i32,
    height: i32,
    pos_x: i32,
    pos_y: i32,
) -> Option<TestWindowHandle> {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let (tx, rx): (Sender<TestCommand>, Receiver<TestCommand>) = std::sync::mpsc::channel();

    let class_name: Vec<u16> = wide(CLASS_NAME);
    let wnd_class = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        lpszClassName: class_name.as_ptr(),
        hInstance: unsafe { GetModuleHandleW(std::ptr::null()) },
        hIcon: std::ptr::null_mut(),
        hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), windows_sys::Win32::UI::WindowsAndMessaging::IDC_ARROW as _) },
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        style: 0,
        cbClsExtra: 0,
        cbWndExtra: 0,
    };
    unsafe { RegisterClassW(&wnd_class); }

    let title_w: Vec<u16> = wide(title);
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
            unsafe { GetModuleHandleW(std::ptr::null()) },
            std::ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        return None;
    }

    let pid = unsafe { GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) };
    unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE); }
    unsafe { windows_sys::Win32::Graphics::Gdi::UpdateWindow(hwnd); }

    let hwnd_val = hwnd as usize;
    let thread = thread::spawn(move || {
        message_loop(hwnd_val as HWND, rx);
    });

    Some(TestWindowHandle { hwnd, pid, tx, thread })
}

fn message_loop(hwnd: HWND, rx: Receiver<TestCommand>) {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        loop {
            match rx.try_recv() {
                Ok(TestCommand::Minimize) => {
                    ShowWindow(hwnd, SW_MINIMIZE);
                }
                Ok(TestCommand::Restore) => {
                    ShowWindow(hwnd, SW_RESTORE);
                    ShowWindow(hwnd, SW_SHOW);
                }
                Ok(TestCommand::Close) => {
                    PostMessageW(hwnd, WM_CLOSE as u32, 0, 0);
                }
                Err(_) => {}
            }

            let ret = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if ret <= 0 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;

            let bands = 12i32;
            for i in 0..bands {
                let r = 20 + (i * 180 / bands) as u8;
                let g = 60 + (i * 120 / bands) as u8;
                let b = 200 - (i * 140 / bands) as u8;
                let brush: HBRUSH = CreateSolidBrush(rgb(r, g, b));
                let band = RECT {
                    left: 0,
                    top: (i as i32) * h / bands,
                    right: w,
                    bottom: ((i + 1) as i32) * h / bands,
                };
                FillRect(hdc, &band, brush as _);
                DeleteObject(brush as _);
            }

            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, 0xFFFFFFFF);
            TextOutW(hdc, 10, 10, wide("E3 Test Window").as_ptr(), 13);

            EndPaint(hwnd, &mut ps);
        }
        WM_APP_MINIMIZE => {
            ShowWindow(hwnd, SW_MINIMIZE);
        }
        WM_APP_RESTORE => {
            ShowWindow(hwnd, SW_RESTORE);
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
        }
        WM_DESTROY => {
            PostQuitMessage(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// DWM cloak via dwmapi
fn dwm_set_cloak(hwnd: HWND, value: *const core::ffi::c_void, size: u32) {
    type DwmSetWindowAttributeFn =
        unsafe extern "system" fn(HWND, u32, *const core::ffi::c_void, u32) -> i32;

    unsafe {
        let hmod = LoadLibraryW(wide("dwmapi.dll").as_ptr());
        if hmod.is_null() {
            return;
        }
        // GetProcAddress expects *const u8 (ASCII name)
        let name: &[u8] = b"DwmSetWindowAttribute\0";
        let fn_opt = GetProcAddress(hmod, name.as_ptr());
        if fn_opt.is_none() {
            return;
        }
        let func: DwmSetWindowAttributeFn = std::mem::transmute(fn_opt.unwrap());
        // DWMWA_CLOAK = 3
        func(hwnd, 3, value, size);
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

// ---- State control helpers ----

pub fn minimize(handle: &TestWindowHandle) {
    let _ = handle.tx.send(TestCommand::Minimize);
}

pub fn restore(handle: &TestWindowHandle) {
    let _ = handle.tx.send(TestCommand::Restore);
}

pub fn close(handle: &TestWindowHandle) {
    let _ = handle.tx.send(TestCommand::Close);
}

pub fn set_cloaked(hwnd: HWND, cloaked: bool) {
    unsafe {
        let value: u32 = if cloaked { 1 } else { 0 };
        dwm_set_cloak(hwnd, &value as *const u32 as *const _, std::mem::size_of::<u32>() as u32);
    }
}

pub fn is_window_visible(hwnd: HWND) -> bool {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd) != 0 }
}

pub fn is_window_iconic(hwnd: HWND) -> bool {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(hwnd) != 0 }
}

pub fn get_window_rect(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        if windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc) != 0 {
            Some(rc)
        } else {
            None
        }
    }
}

pub fn wait_ms(ms: u32) {
    unsafe { windows_sys::Win32::System::Threading::Sleep(ms); }
}
