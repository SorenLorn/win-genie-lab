//! Taskbar / display enumeration and small Win32 helpers for E4.

#![allow(non_snake_case)]

use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, APPBARDATA};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowW, GetClassNameW, GetCursorPos, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
};

pub struct MonitorInfo {
    pub primary: bool,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub work_left: i32,
    pub work_top: i32,
    pub work_right: i32,
    pub work_bottom: i32,
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn find_main_taskbar() -> Option<HWND> {
    let cls = wide("Shell_TrayWnd");
    let h = unsafe { FindWindowW(cls.as_ptr(), std::ptr::null()) };
    if h.is_null() {
        None
    } else {
        Some(h)
    }
}

unsafe extern "system" fn enum_secondary_proc(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
    let vec = &mut *(lparam as *mut Vec<HWND>);
    let mut cls = [0u16; 64];
    let n = GetClassNameW(hwnd, cls.as_mut_ptr(), 64);
    if n > 0 {
        let s = String::from_utf16_lossy(&cls[..n as usize]);
        if s == "Shell_SecondaryTrayWnd" {
            vec.push(hwnd);
        }
    }
    1
}

pub fn find_secondary_taskbars() -> Vec<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        EnumWindows(Some(enum_secondary_proc), &mut v as *mut Vec<HWND> as LPARAM);
    }
    v
}

unsafe extern "system" fn enum_monitor_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    data: LPARAM,
) -> windows_sys::core::BOOL {
    let v = &mut *(data as *mut Vec<MonitorInfo>);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(hmon, &mut mi) != 0 {
        v.push(MonitorInfo {
            primary: (mi.dwFlags & 1) != 0, // MONITORINFOF_PRIMARY
            left: mi.rcMonitor.left,
            top: mi.rcMonitor.top,
            right: mi.rcMonitor.right,
            bottom: mi.rcMonitor.bottom,
            work_left: mi.rcWork.left,
            work_top: mi.rcWork.top,
            work_right: mi.rcWork.right,
            work_bottom: mi.rcWork.bottom,
        });
    }
    1
}

pub fn enum_monitors() -> Vec<MonitorInfo> {
    let mut v: Vec<MonitorInfo> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(enum_monitor_proc),
            &mut v as *mut Vec<MonitorInfo> as LPARAM,
        );
    }
    v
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

pub fn get_dpi_for_window(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd) }
}

/// HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarAl
/// (0 = left aligned, 1 = center aligned on Win11).
pub fn get_taskbar_alignment() -> Option<u32> {
    let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
    let value = wide("TaskbarAl");
    let mut data: u32 = 0;
    let mut cb: u32 = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut core::ffi::c_void,
            &mut cb,
        )
    };
    if rc == 0 {
        Some(data)
    } else {
        None
    }
}

/// SHAppBarMessage(ABM_GETSTATE): bit 0 = ABS_AUTOHIDE, bit 1 = ABS_ALWAYSONTOP.
pub fn get_taskbar_state(taskbar: HWND) -> Option<u32> {
    let mut abd: APPBARDATA = unsafe { std::mem::zeroed() };
    abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
    abd.hWnd = taskbar;
    let r = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) };
    Some(r as u32)
}

pub fn get_cursor_pos() -> Option<(i32, i32)> {
    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut pt) != 0 {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
}

pub fn get_window_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
        if n <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

pub fn get_class_name(hwnd: HWND) -> String {
    unsafe {
        let mut cls = [0u16; 128];
        let n = GetClassNameW(hwnd, cls.as_mut_ptr(), 128);
        if n <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&cls[..n as usize])
        }
    }
}

pub fn current_pid() -> u32 {
    unsafe { GetCurrentProcessId() }
}

/// Full image path for a PID (empty string on failure).
pub fn get_process_image_path(pid: u32) -> String {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return String::new();
        }
        let mut buf = vec![0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size);
        let path = if ok != 0 && size > 0 {
            String::from_utf16_lossy(&buf[..size as usize])
        } else {
            String::new()
        };
        CloseHandle(h);
        path
    }
}

/// Basename of the process image, e.g. "Notepad.exe".
pub fn process_basename(full_path: &str) -> String {
    full_path
        .rsplit(|c| c == '\\' || c == '/')
        .next()
        .unwrap_or("")
        .to_string()
}

/// Lowercase name without ".exe" extension, e.g. "notepad".
pub fn process_stem(basename: &str) -> String {
    let lower = basename.to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

unsafe extern "system" fn enum_pid_proc(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
    let ctx = &mut *(lparam as *mut (u32, Vec<HWND>));
    let target_pid = ctx.0;
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == target_pid && IsWindowVisible(hwnd) != 0 && GetWindowTextLengthW(hwnd) > 0 {
        ctx.1.push(hwnd);
    }
    1
}

/// Visible top-level windows with a non-empty title that belong to `pid`.
pub fn find_visible_windows_for_pid(pid: u32) -> Vec<HWND> {
    let mut ctx: (u32, Vec<HWND>) = (pid, Vec::new());
    unsafe {
        EnumWindows(
            Some(enum_pid_proc),
            &mut ctx as *mut (u32, Vec<HWND>) as LPARAM,
        );
    }
    ctx.1
}

pub fn is_window(hwnd: HWND) -> bool {
    unsafe { IsWindow(hwnd) != 0 }
}

/// DWM reported cloak state: DWMWA_CLOAKED (14) -> Some(cloaked).
pub fn get_cloaked(hwnd: HWND) -> Option<bool> {
    type DwmGetWindowAttributeFn =
        unsafe extern "system" fn(HWND, u32, *mut core::ffi::c_void, u32) -> i32;
    unsafe {
        let hmod = LoadLibraryW(wide("dwmapi.dll").as_ptr());
        if hmod.is_null() {
            return None;
        }
        let proc = GetProcAddress(hmod, b"DwmGetWindowAttribute\0".as_ptr())?;
        let func: DwmGetWindowAttributeFn = std::mem::transmute(proc);
        let mut v: u32 = 0;
        let hr = func(
            hwnd,
            14, // DWMWA_CLOAKED
            &mut v as *mut u32 as *mut core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
        if hr >= 0 {
            Some(v != 0)
        } else {
            None
        }
    }
}

/// Full image path of the process that owns `hwnd` (empty string on failure).
pub fn get_process_image_path_from_hwnd(hwnd: HWND) -> String {
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    if pid == 0 {
        return String::new();
    }
    get_process_image_path(pid)
}

unsafe extern "system" fn enum_exe_proc(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
    let ctx = &mut *(lparam as *mut (String, Vec<HWND>));
    if IsWindowVisible(hwnd) != 0 && GetWindowTextLengthW(hwnd) > 0 {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != 0 {
            let path = get_process_image_path(pid);
            let base = process_basename(&path).to_lowercase();
            if base == ctx.0 {
                ctx.1.push(hwnd);
            }
        }
    }
    1
}

/// Visible top-level windows with a non-empty title whose process image basename
/// matches `exe_basename_lower` (e.g. "notepad.exe").
pub fn find_visible_windows_by_exe(exe_basename_lower: &str) -> Vec<HWND> {
    let mut ctx: (String, Vec<HWND>) = (exe_basename_lower.to_lowercase(), Vec::new());
    unsafe {
        EnumWindows(
            Some(enum_exe_proc),
            &mut ctx as *mut (String, Vec<HWND>) as LPARAM,
        );
    }
    ctx.1
}

/// Cursor fast path: if the event-time cursor point lies inside the taskbar rect,
/// the target X is the cursor X. Returns None when the cursor is outside.
pub fn fast_path_target(cursor: (i32, i32), taskbar_rect: &RECT) -> Option<i32> {
    if cursor.0 >= taskbar_rect.left
        && cursor.0 < taskbar_rect.right
        && cursor.1 >= taskbar_rect.top
        && cursor.1 < taskbar_rect.bottom
    {
        Some(cursor.0)
    } else {
        None
    }
}

/// Bounded LRU-ish cache with layout signature + TTL (for localization caching tests).
pub struct LocCache {
    entries: std::collections::HashMap<isize, CacheEntry>,
    pub layout_signature: String,
    pub ttl_ms: u64,
    pub max_entries: usize,
}

pub struct CacheEntry {
    pub x: i32,
    pub inserted_ms: u64,
    pub layout: String,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl LocCache {
    pub fn new(layout_signature: &str, ttl_ms: u64, max_entries: usize) -> Self {
        Self {
            entries: std::collections::HashMap::new(),
            layout_signature: layout_signature.to_string(),
            ttl_ms,
            max_entries,
        }
    }

    pub fn insert(&mut self, hwnd: isize, x: i32) {
        if self.entries.len() >= self.max_entries {
            // simple eviction: drop the oldest entry
            if let Some((&oldest_key, _)) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.inserted_ms)
                .map(|(k, v)| (k, v))
            {
                self.entries.remove(&oldest_key);
            }
        }
        self.entries.insert(
            hwnd,
            CacheEntry {
                x,
                inserted_ms: now_ms(),
                layout: self.layout_signature.clone(),
            },
        );
    }

    /// Returns Some(x) on a valid hit, None on miss / layout change / TTL expiry.
    pub fn lookup(&self, hwnd: isize) -> Option<i32> {
        let e = self.entries.get(&hwnd)?;
        if e.layout != self.layout_signature {
            return None;
        }
        if now_ms().saturating_sub(e.inserted_ms) > self.ttl_ms {
            return None;
        }
        Some(e.x)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}
