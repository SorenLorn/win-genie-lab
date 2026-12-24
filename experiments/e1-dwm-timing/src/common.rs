//! Shared helpers for the E1 DWM timing experiment: IPC protocol, QPC timing,
//! DWM attribute helpers, and small logging utilities. Standalone experiment code
//! (not part of the product workspace).
#![allow(non_snake_case)]

use std::io::Write;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows_sys::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DwmFlush, DWMWA_CLOAK, DWMWA_CLOAKED,
    DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_TRANSITIONS_FORCEDISABLED,
};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

pub type BOOL = i32;

// ---- IPC protocol -----------------------------------------------------------

pub const CMD_HELLO: u8 = 0x01;
pub const CMD_MINIMIZE: u8 = 0x02;
pub const CMD_RESTORE: u8 = 0x03;
pub const CMD_GET_STATE: u8 = 0x04;
pub const CMD_STATE: u8 = 0x05;
pub const CMD_SET_TRANS: u8 = 0x06;
pub const CMD_SET_CLOAK: u8 = 0x07;
pub const CMD_CLOSE: u8 = 0x08;
pub const CMD_SLEEP: u8 = 0x09;

/// Fixed-size IPC message. Every message on the pipe is exactly this size so
/// reads/writes are trivially framed (byte-stream pipe, fixed records).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Msg {
    pub cmd: u8,
    pub arg: i8,
    pub rect: [i32; 4],
    pub dpi: u32,
    pub cloaked: u32,
}

impl Msg {
    pub const SIZE: usize = std::mem::size_of::<Msg>();
    pub fn new(cmd: u8) -> Self {
        Self { cmd, arg: 0, rect: [0, 0, 0, 0], dpi: 0, cloaked: 0 }
    }
}

pub fn read_msg(handle: HANDLE) -> Option<Msg> {
    let mut raw = [0u8; Msg::SIZE];
    let mut read = 0u32;
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::ReadFile(
            handle,
            raw.as_mut_ptr() as *mut _,
            Msg::SIZE as u32,
            &mut read,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || read as usize != Msg::SIZE {
        return None;
    }
    let mut m: Msg = unsafe { std::ptr::read_unaligned(raw.as_ptr() as *const Msg) };
    Some(m)
}

pub fn write_msg(handle: HANDLE, m: &Msg) -> bool {
    let mut raw = [0u8; Msg::SIZE];
    unsafe {
        std::ptr::write_unaligned(raw.as_mut_ptr() as *mut Msg, *m);
    }
    let mut written = 0u32;
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::WriteFile(
            handle,
            raw.as_ptr() as *const _,
            Msg::SIZE as u32,
            &mut written,
            std::ptr::null_mut(),
        )
    };
    ok != 0 && written as usize == Msg::SIZE
}

// ---- QPC timing -------------------------------------------------------------

static QPC_FREQ: OnceLock<i64> = OnceLock::new();
static QPC_BASE: OnceLock<i64> = OnceLock::new();

pub fn qpc_freq() -> i64 {
    *QPC_FREQ.get_or_init(|| {
        let mut f = 0i64;
        unsafe { QueryPerformanceFrequency(&mut f); }
        if f <= 0 { 1_000_000 } else { f }
    })
}

pub fn qpc_now() -> i64 {
    let mut t = 0i64;
    unsafe { QueryPerformanceCounter(&mut t); }
    t
}

pub fn qpc_ms(start: i64) -> f64 {
    (qpc_now() - start) as f64 * 1000.0 / qpc_freq() as f64
}

pub fn qpc_ms_between(a: i64, b: i64) -> f64 {
    (b - a) as f64 * 1000.0 / qpc_freq() as f64
}

pub fn now_ms() -> f64 {
    qpc_ms(qpc_now())
}

// ---- DWM helpers ------------------------------------------------------------

pub unsafe fn set_transitions(hwnd: HWND, disable: bool) -> i32 {
    let v: i32 = if disable { 1 } else { 0 };
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_TRANSITIONS_FORCEDISABLED as u32,
        &v as *const i32 as *const _,
        std::mem::size_of::<i32>() as u32,
    )
}

pub unsafe fn set_cloak(hwnd: HWND, cloak: bool) -> i32 {
    let v: i32 = if cloak { 1 } else { 0 };
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_CLOAK as u32,
        &v as *const i32 as *const _,
        std::mem::size_of::<i32>() as u32,
    )
}

pub unsafe fn get_cloaked(hwnd: HWND) -> Option<u32> {
    let mut v: u32 = 0;
    let hr = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED as u32,
        &mut v as *mut u32 as *mut _,
        std::mem::size_of::<u32>() as u32,
    );
    if hr == 0 { Some(v) } else { None }
}

pub unsafe fn get_ext_rect(hwnd: HWND) -> Option<[i32; 4]> {
    let mut rc: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
    let hr = DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS as u32,
        &mut rc as *mut _ as *mut _,
        std::mem::size_of::<windows_sys::Win32::Foundation::RECT>() as u32,
    );
    if hr == 0 && rc.right > rc.left && rc.bottom > rc.top {
        Some([rc.left, rc.top, rc.right, rc.bottom])
    } else {
        None
    }
}

pub fn dwm_flush() {
    unsafe { let _ = DwmFlush(); }
}

// ---- Logging ---------------------------------------------------------------

pub fn log(path: &str, line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}", line);
    }
}

pub fn logf(path: &str, format: &str, args: &[std::fmt::Arguments]) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = write!(f, "{}", format.to_string());
        for a in args {
            let _ = write!(f, "{}", a);
        }
        let _ = writeln!(f);
    }
}

// ---- Named pipe constants (not all exported by windows-sys) ------------------

pub const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;

pub fn pipe_name(pid: u32) -> String {
    format!(r"\\.\pipe\E1Target_{pid}")
}

pub fn close_handle_safe(h: HANDLE) {
    if !h.is_null() {
        unsafe { CloseHandle(h); }
    }
}

// unused but kept for symmetry
#[allow(dead_code)]
pub fn atomic_base() -> &'static AtomicI64 {
    static B: OnceLock<AtomicI64> = OnceLock::new();
    B.get_or_init(|| AtomicI64::new(0))
}

#[allow(dead_code)]
pub fn store_base(v: i64) {
    atomic_base().store(v, Ordering::Relaxed);
}
