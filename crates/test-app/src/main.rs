//! P1 test window for Lumen Dock experiments.
//! Standard Win32 window with caption/system menu so normal minimize/restore paths work.
#![allow(non_snake_case)]

use std::env;
use std::io::Write;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect, SetBkMode,
    SetTextColor, TextOutW, UpdateWindow, HBRUSH, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowRect, LoadCursorW, PostQuitMessage, RegisterClassW, ShowWindow, TranslateMessage,
    IDC_ARROW, MSG, SW_MINIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE, WM_DESTROY, WM_ERASEBKGND,
    WM_KEYDOWN, WM_PAINT, WNDCLASSW, WS_CAPTION, WS_EX_APPWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU, WS_VISIBLE,
};

const CLASS_NAME: &str = "LumenTestWindowClass";
const WINDOW_TITLE: &str = "Lumen Test App";

const WM_APP_MINIMIZE: u32 = 0x8001;
const WM_APP_RESTORE: u32 = 0x8002;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// # Safety
///
/// Called by the Windows message dispatcher for the test window. `hwnd` is the
/// window handle; `msg`, `wparam` and `lparam` are as provided by the OS.
unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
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
                    top: h * i / bands,
                    right: w,
                    bottom: h * (i + 1) / bands,
                };
                FillRect(hdc, &band, brush);
                DeleteObject(brush);
            }
            // checker stripes near edges to make warping easy to see
            for x in (0..w).step_by(64) {
                let brush = CreateSolidBrush(rgb(250, 220, 40));
                let r = RECT {
                    left: x,
                    top: 0,
                    right: x + 8,
                    bottom: 24,
                };
                FillRect(hdc, &r, brush);
                DeleteObject(brush);
            }
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, rgb(255, 255, 255));
            let text = wide(&format!(
                "Lumen Test App  hwnd=0x{:X}  {}x{}",
                hwnd as usize, w, h
            ));
            TextOutW(hdc, 24, 24, text.as_ptr(), (text.len() - 1) as i32);
            EndPaint(hwnd, &ps);
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_KEYDOWN => {
            match wparam as u32 {
                77 => {
                    // 'M'
                    ShowWindow(hwnd, SW_MINIMIZE);
                }
                82 => {
                    // 'R'
                    ShowWindow(hwnd, SW_RESTORE);
                }
                _ => {}
            }
            return 0;
        }
        WM_APP_MINIMIZE => {
            ShowWindow(hwnd, SW_MINIMIZE);
            return 0;
        }
        WM_APP_RESTORE => {
            ShowWindow(hwnd, SW_RESTORE);
            return 0;
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn main() {
    let title = env::args()
        .skip(1)
        .find(|a| !a.starts_with("--"))
        .unwrap_or_else(|| WINDOW_TITLE.to_string());
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class_w = wide(CLASS_NAME);
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_w.as_ptr(),
        };
        RegisterClassW(&wc);
        let title_w = wide(&title);
        let style =
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_VISIBLE;
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            class_w.as_ptr(),
            title_w.as_ptr(),
            style,
            100,
            100,
            980,
            680,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            eprintln!(
                "CreateWindowExW failed: {}",
                std::io::Error::last_os_error()
            );
            std::process::exit(1);
        }
        let mut rc: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut rc);
        println!(
            "READY hwnd=0x{:X} pid={} title={:?} rect={},{},{},{}",
            hwnd as usize,
            std::process::id(),
            title,
            rc.left,
            rc.top,
            rc.right,
            rc.bottom
        );
        // Also allow later lookup without parsing stdout.
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
        InvalidateRect(hwnd, std::ptr::null(), 1);
        let _ = std::io::stdout().flush();

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = DestroyWindow; // keep import intentionally available for future test paths
    }
}
