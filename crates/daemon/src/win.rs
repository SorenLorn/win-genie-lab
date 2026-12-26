//! Small Win32 helper layer for the P1 prototype (windows-sys raw FFI).
#![allow(dead_code)]

use lumen_protocol::RectI32;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DwmFlush, DwmGetCompositionTimingInfo, DwmGetWindowAttribute, DwmSetWindowAttribute,
    DWMWA_CLOAK, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_TRANSITIONS_FORCEDISABLED,
    DWM_TIMING_INFO,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromRect, MonitorFromWindow, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, PAGE_READWRITE,
};
use windows_sys::Win32::System::Threading::{
    CreateRemoteThread, GetCurrentProcess, GetCurrentProcessId, GetProcessTimes, OpenProcess,
    QueryFullProcessImageNameW, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetClassNameW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, GWL_EXSTYLE,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WS_EX_TOOLWINDOW,
};

pub type Hwnd = HWND;
pub type Handle = HANDLE;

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

pub fn get_extended_frame_rect(hwnd: HWND) -> Option<RectI32> {
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            &mut rc as *mut RECT as *mut core::ffi::c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if hr == 0 && rc.right > rc.left && rc.bottom > rc.top {
        return Some(rect_from_win(rc));
    }
    get_window_rect(hwnd)
}

pub fn is_window_visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd) != 0 }
}

pub fn is_window_iconic(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd) != 0 }
}

pub fn is_window(hwnd: HWND) -> bool {
    unsafe { IsWindow(hwnd) != 0 }
}

pub fn window_exstyle(hwnd: HWND) -> isize {
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) }
}

pub fn is_tool_window(hwnd: HWND) -> bool {
    (window_exstyle(hwnd) & WS_EX_TOOLWINDOW as isize) != 0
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
        let mut creation: FILETIME = std::mem::zeroed();
        let mut exit: FILETIME = std::mem::zeroed();
        let mut kernel: FILETIME = std::mem::zeroed();
        let mut user: FILETIME = std::mem::zeroed();
        let ok = GetProcessTimes(h, &mut creation, &mut exit, &mut kernel, &mut user);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let t = ((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64;
        (t != 0).then_some(t)
    }
}

pub fn get_window_dpi(hwnd: HWND) -> u32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        96
    } else {
        dpi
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

pub fn union_rect(a: RectI32, b: RectI32) -> RectI32 {
    RectI32::new(
        a.left.min(b.left),
        a.top.min(b.top),
        a.right.max(b.right),
        a.bottom.max(b.bottom),
    )
}

pub fn monitor_union_for_rect(rect: RectI32) -> RectI32 {
    let r = win_from_rect(rect);
    let hmon = unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) };
    let mon = monitor_rect(hmon).unwrap_or_else(virtual_screen_rect);
    union_rect(mon, virtual_screen_rect())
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

pub fn find_taskbar_for_rect(rect: RectI32) -> Option<HWND> {
    let r = win_from_rect(rect);
    let hmon = unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) };
    if let Some(main) = find_taskbar() {
        let main_mon = unsafe { MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST) };
        if main_mon == hmon {
            return Some(main);
        }
        for sec in find_secondary_taskbars() {
            let sec_mon = unsafe { MonitorFromWindow(sec, MONITOR_DEFAULTTONEAREST) };
            if sec_mon == hmon {
                return Some(sec);
            }
        }
        Some(main)
    } else {
        None
    }
}

pub fn set_transitions_disabled(hwnd: HWND, disable: bool) -> bool {
    let v: i32 = if disable { 1 } else { 0 };
    let hr = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            &v as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        )
    };
    hr == 0
}

pub fn set_cloak(hwnd: HWND, cloak: bool) -> bool {
    let v: i32 = if cloak { 1 } else { 0 };
    let hr = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK as u32,
            &v as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        )
    };
    hr == 0
}

pub fn get_cloaked(hwnd: HWND) -> Option<u32> {
    let mut v: u32 = 0;
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            &mut v as *mut u32 as *mut core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    if hr == 0 {
        Some(v)
    } else {
        None
    }
}

pub fn dwm_flush() {
    unsafe {
        let _ = DwmFlush();
    }
}

pub fn composition_refresh_hz() -> f64 {
    let mut ti: DWM_TIMING_INFO = unsafe { std::mem::zeroed() };
    ti.cbSize = std::mem::size_of::<DWM_TIMING_INFO>() as u32;
    let hr = unsafe { DwmGetCompositionTimingInfo(std::ptr::null_mut(), &mut ti) };
    if hr == 0 && ti.rateRefresh.uiDenominator != 0 {
        let hz = ti.rateRefresh.uiNumerator as f64 / ti.rateRefresh.uiDenominator as f64;
        if (30.0..=480.0).contains(&hz) {
            return hz;
        }
    }
    60.0
}

pub fn get_cursor_pos() -> (i32, i32) {
    let mut pt = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    unsafe {
        let _ = windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

pub fn get_foreground_window() -> HWND {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }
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

pub fn find_explorer_pid() -> Option<u32> {
    find_taskbar().map(get_window_pid).filter(|p| *p != 0)
}

pub fn inject_dll(pid: u32, dll_path: &str) -> Result<(), String> {
    if pid == 0 || pid == unsafe { GetCurrentProcessId() } {
        return Err("invalid pid or self".into());
    }
    let wide = to_wide(dll_path);
    let dll_bytes = wide.len() * 2;
    // Safety: `pid` is validated above; every handle returned by OpenProcess,
    // VirtualAllocEx and CreateRemoteThread is null-checked and closed on the
    // failure paths; the remote buffer holds the DLL path written by WriteProcessMemory.
    unsafe {
        let hproc = OpenProcess(
            windows_sys::Win32::System::Threading::PROCESS_CREATE_THREAD
                | windows_sys::Win32::System::Threading::PROCESS_VM_OPERATION
                | windows_sys::Win32::System::Threading::PROCESS_VM_WRITE
                | windows_sys::Win32::System::Threading::PROCESS_VM_READ
                | windows_sys::Win32::System::Threading::PROCESS_QUERY_INFORMATION,
            0,
            pid,
        );
        if hproc.is_null() {
            return Err(format!(
                "OpenProcess({pid}) failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let remote = VirtualAllocEx(
            hproc,
            std::ptr::null(),
            dll_bytes,
            MEM_COMMIT,
            PAGE_READWRITE,
        );
        if remote.is_null() {
            CloseHandle(hproc);
            return Err(format!(
                "VirtualAllocEx failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let mut written = 0usize;
        let ok = WriteProcessMemory(
            hproc,
            remote,
            wide.as_ptr() as *const core::ffi::c_void,
            dll_bytes,
            &mut written,
        );
        if ok == 0 {
            VirtualFreeEx(hproc, remote, 0, MEM_RELEASE);
            CloseHandle(hproc);
            return Err(format!(
                "WriteProcessMemory failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let k32 = GetModuleHandleW(to_wide("kernel32.dll").as_ptr());
        let load_lib = GetProcAddress(k32, c"LoadLibraryW".as_ptr() as *const u8);
        let Some(load_lib) = load_lib else {
            VirtualFreeEx(hproc, remote, 0, MEM_RELEASE);
            CloseHandle(hproc);
            return Err("GetProcAddress(LoadLibraryW) failed".into());
        };
        let start: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32 =
            std::mem::transmute(load_lib);
        let thread = CreateRemoteThread(
            hproc,
            std::ptr::null(),
            0,
            Some(start),
            remote,
            0,
            std::ptr::null_mut(),
        );
        if thread.is_null() {
            VirtualFreeEx(hproc, remote, 0, MEM_RELEASE);
            CloseHandle(hproc);
            return Err(format!(
                "CreateRemoteThread failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        WaitForSingleObject(thread, 5000);
        CloseHandle(thread);
        VirtualFreeEx(hproc, remote, 0, MEM_RELEASE);
        CloseHandle(hproc);
        Ok(())
    }
}

pub fn self_handle() -> HANDLE {
    unsafe { GetCurrentProcess() }
}
