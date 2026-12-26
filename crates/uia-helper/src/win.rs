//! Minimal Win32 window/monitor helpers for the isolated UIA helper.
//! No injection, rendering or daemon state lives here.
#![allow(dead_code)]

use lumen_protocol::RectI32;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetClassNameW, GetSystemMetrics, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsWindow, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

pub type Hwnd = HWND;

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn enable_per_monitor_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn rect_from_win(rc: RECT) -> RectI32 {
    RectI32::new(rc.left, rc.top, rc.right, rc.bottom)
}

pub fn win_from_rect(r: RectI32) -> RECT {
    RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

pub fn get_window_rect(hwnd: HWND) -> Option<RectI32> {
    if hwnd.is_null() {
        return None;
    }
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(hwnd, &mut rc) } != 0 {
        Some(rect_from_win(rc))
    } else {
        None
    }
}

pub fn is_window(hwnd: HWND) -> bool {
    unsafe { IsWindow(hwnd) != 0 }
}

pub fn get_window_class(hwnd: HWND) -> String {
    let mut buf = vec![0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

pub fn get_window_title(hwnd: HWND) -> String {
    let mut buf = vec![0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

pub fn get_window_pid_tid(hwnd: HWND) -> (u32, u32) {
    let mut pid = 0u32;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    (pid, tid)
}

pub fn get_window_pid(hwnd: HWND) -> u32 {
    get_window_pid_tid(hwnd).0
}

/// Process creation time as a non-zero 64-bit FILETIME value. Used to bind a
/// window's PID to one process instance so PID reuse cannot impersonate a target.
pub fn get_process_creation_time(pid: u32) -> Option<u64> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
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
        let ok = GetProcessTimes(h, &mut creation, &mut exit, &mut kernel, &mut user);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let t = ((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64;
        (t != 0).then_some(t)
    }
}

pub fn virtual_screen_rect() -> RectI32 {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        RectI32::new(x, y, x + w.max(1), y + h.max(1))
    }
}

pub fn primary_monitor_rect(hwnd: HWND) -> RectI32 {
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    monitor_rect(hmon).unwrap_or_else(virtual_screen_rect)
}

pub fn monitor_rect(hmon: HMONITOR) -> Option<RectI32> {
    if hmon.is_null() {
        return None;
    }
    let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(hmon, &mut mi) } != 0 {
        Some(rect_from_win(mi.rcMonitor))
    } else {
        None
    }
}

pub fn find_taskbar() -> Option<HWND> {
    let class = to_wide("Shell_TrayWnd");
    let h = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
    if h.is_null() {
        None
    } else {
        Some(h)
    }
}

pub fn find_secondary_taskbars() -> Vec<HWND> {
    let mut out = Vec::new();
    let class = to_wide("Shell_SecondaryTrayWnd");
    let mut cur = std::ptr::null_mut();
    loop {
        let h =
            unsafe { FindWindowExW(std::ptr::null_mut(), cur, class.as_ptr(), std::ptr::null()) };
        if h.is_null() {
            break;
        }
        out.push(h);
        cur = h;
    }
    out
}

pub fn process_image_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok != 0 {
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        } else {
            None
        }
    }
}
