//! Tiny test window for P2-C-P0-2 experiments (not part of the product build).
//! Usage: spike-window.exe --title <title> [--tool]
#![allow(non_snake_case)]

use std::io::Write;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, PostQuitMessage,
    RegisterClassW, ShowWindow, TranslateMessage, MSG, SW_SHOWNOACTIVATE, WM_CLOSE, WM_DESTROY,
    WNDCLASSW, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU, WS_VISIBLE,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut title = "Lumen Spike Window".to_string();
    let mut tool = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--title" => {
                i += 1;
                if let Some(t) = args.get(i) {
                    title = t.clone();
                }
            }
            "--tool" => tool = true,
            _ => {}
        }
        i += 1;
    }
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class_name = wide("LumenSpikeWindowClass");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&wc);
        let title_w = wide(&title);
        let exstyle = if tool { WS_EX_TOOLWINDOW } else { WS_EX_APPWINDOW };
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_VISIBLE;
        let hwnd = CreateWindowExW(
            exstyle,
            class_name.as_ptr(),
            title_w.as_ptr(),
            style,
            120,
            120,
            640,
            420,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            eprintln!("CreateWindowExW failed: {}", std::io::Error::last_os_error());
            std::process::exit(1);
        }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        println!(
            "READY hwnd=0x{:X} pid={} title={:?} tool={}",
            hwnd as usize,
            std::process::id(),
            title,
            tool
        );
        let _ = std::io::stdout().flush();
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
