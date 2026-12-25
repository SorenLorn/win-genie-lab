//! E4 fixture: a small window-process used by e4-target-controller.
//!
//! Usage:
//!   e4-window-fixture.exe "Title1|Title2" [x y w h]
//!   e4-window-fixture.exe --fullscreen "Fullscreen Title"
//!
//! Creates one top-level Win32 window per title (laid out horizontally starting
//! at x,y with width w, height h and a 20px gap), or a borderless top-most
//! fullscreen window with --fullscreen. Runs a message loop on a single thread
//! and exits once all its windows are closed.

#![allow(non_snake_case)]

use std::io::Write;
use std::sync::atomic::{AtomicI32, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, SetBkMode, SetTextColor,
    TextOutW, UpdateWindow, HBRUSH, HDC, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetSystemMetrics,
    GetWindowTextW, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, ShowWindow,
    TranslateMessage, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, WM_CLOSE, WM_DESTROY, WM_PAINT,
    WNDCLASSW, WS_CAPTION, WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_POPUP,
    WS_SYSMENU, WS_VISIBLE,
};

const CLASS_NAME: &str = "E4FixtureWindowClass";
static OPEN_WINDOWS: AtomicI32 = AtomicI32::new(0);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

unsafe fn draw_content(hwnd: HWND, hdc: HDC) {
    let mut rc: RECT = std::mem::zeroed();
    windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
    let brush: HBRUSH = CreateSolidBrush(rgb(48, 104, 168));
    FillRect(hdc, &rc, brush);
    DeleteObject(brush as _);
    let mut title: [u16; 128] = [0; 128];
    let len = GetWindowTextW(hwnd, title.as_mut_ptr(), 128);
    if len > 0 {
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, 0x00FFFFFF);
        TextOutW(hdc, 16, 16, title.as_ptr(), len);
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
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            if OPEN_WINDOWS.fetch_sub(1, Ordering::SeqCst) <= 1 {
                PostQuitMessage(0);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let fullscreen = args.iter().any(|a| a == "--fullscreen");
    let positional: Vec<String> = args.into_iter().filter(|a| a != "--fullscreen").collect();
    if positional.is_empty() {
        eprintln!("usage: e4-window-fixture.exe [--fullscreen] \"Title1|Title2\" [x y w h]");
        std::process::exit(2);
    }
    let titles: Vec<String> = positional[0].split('|').map(|s| s.to_string()).collect();

    let nums: Vec<i32> = positional[1..]
        .iter()
        .filter_map(|s| s.parse::<i32>().ok())
        .collect();
    let (x0, y0, w, h) = if fullscreen {
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        (0, 0, sw, sh)
    } else if nums.len() >= 4 {
        (nums[0], nums[1], nums[2], nums[3])
    } else {
        (80, 80, 420, 260)
    };

    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let class_name: Vec<u16> = wide(CLASS_NAME);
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

    let mut hwnds: Vec<usize> = Vec::new();
    for (i, title) in titles.iter().enumerate() {
        let title_w = wide(title);
        let (x, y) = if fullscreen {
            (0, 0)
        } else {
            (x0 + (i as i32) * (w + 20), y0)
        };
        let (style, exstyle) = if fullscreen {
            (WS_POPUP | WS_VISIBLE, WS_EX_TOPMOST)
        } else {
            (
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE | WS_MINIMIZEBOX | WS_MAXIMIZEBOX,
                0,
            )
        };
        let hwnd = unsafe {
            CreateWindowExW(
                exstyle,
                class_name.as_ptr(),
                title_w.as_ptr(),
                style,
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
            eprintln!("CreateWindowExW failed for title '{}'", title);
            continue;
        }
        OPEN_WINDOWS.fetch_add(1, Ordering::SeqCst);
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
        }
        hwnds.push(hwnd as usize);
    }

    if hwnds.is_empty() {
        eprintln!("no windows created");
        std::process::exit(1);
    }

    println!(
        "READY {}",
        hwnds
            .iter()
            .map(|h| format!("0x{:X}", h))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let _ = std::io::stdout().flush();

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
    let _ = PostMessageW;
}
