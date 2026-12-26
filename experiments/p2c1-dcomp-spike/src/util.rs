//! Shared helpers for the P2-C1 spike: monotonic timing, process metrics, GPU memory,
//! screen capture, deterministic test image/canvas, and small stats helpers.
#![allow(non_snake_case)]

use lumen_protocol::RectI32;
use std::ffi::c_void;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND};
use windows::Win32::Graphics::DirectComposition::IDCompositionDevice;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, IDXGIAdapter, IDXGIAdapter3, IDXGIFactory4, DXGI_CREATE_FACTORY_FLAGS,
    DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
    DXGI_QUERY_VIDEO_MEMORY_INFO,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HDC, SRCCOPY,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::Threading::{
    CreateWaitableTimerExW, GetCurrentProcess, GetGuiResources, GetProcessHandleCount,
    GetProcessTimes, SetWaitableTimer, WaitForSingleObject, GR_GDIOBJECTS, GR_USEROBJECTS,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, THREADENTRY32, TH32CS_SNAPTHREAD,
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn pcwstr(s: &[u16]) -> PCWSTR {
    PCWSTR(s.as_ptr())
}

pub fn qpc_freq() -> i64 {
    let mut f = 0i64;
    unsafe {
        let _ = QueryPerformanceFrequency(&mut f);
    }
    if f <= 0 {
        10_000_000
    } else {
        f
    }
}

pub fn qpc_now() -> i64 {
    let mut t = 0i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut t);
    }
    t
}

pub fn ticks_to_ms(ticks: i64, freq: i64) -> f64 {
    ticks as f64 * 1000.0 / freq as f64
}

pub fn ms_since(start: i64, freq: i64) -> f64 {
    ticks_to_ms(qpc_now() - start, freq)
}

pub fn unix_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Stable FNV-1a hash for proving CPU/DComp consume the same input image.
pub fn image_hash(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", h)
}

pub struct HiResTimer(HANDLE);
impl HiResTimer {
    pub fn new() -> Option<Self> {
        let h = unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                0x0010_0000 | 0x0002, // SYNCHRONIZE | TIMER_MODIFY_STATE
            )
        };
        match h {
            Ok(h) => Some(Self(h)),
            Err(_) => None,
        }
    }
    pub fn sleep_ms(&self, ms: f64) {
        if ms <= 0.05 {
            std::thread::yield_now();
            return;
        }
        let due: i64 = -((ms * 10_000.0) as i64);
        unsafe {
            let _ = SetWaitableTimer(self.0, &due, 0, None, None, false);
            let _ = WaitForSingleObject(self.0, 100);
        }
    }
}
impl Drop for HiResTimer {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ProcMetrics {
    pub ws_mb: f64,
    pub private_mb: f64,
    /// PROCESS_MEMORY_COUNTERS_EX2.PrivateWorkingSetSize (the Task Manager "Memory" metric);
    /// None when the OS/API did not populate EX2 fields.
    pub private_ws_mb: Option<f64>,
    pub shared_commit_mb: Option<f64>,
    pub handles: u32,
    pub gdi_objects: u32,
    pub user_objects: u32,
    pub threads: Option<u32>,
    pub cpu_s: f64,
}

fn filetime_sec(ft: FILETIME) -> f64 {
    (((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64) as f64 / 1e7
}

pub fn thread_count() -> Option<u32> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).ok()?;
        let pid = std::process::id();
        let mut entry = THREADENTRY32 {
            dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut n = 0u32;
        if Thread32First(snap, &mut entry).is_ok() {
            loop {
                if entry.th32OwnerProcessID == pid {
                    n += 1;
                }
                if Thread32Next(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        Some(n)
    }
}

pub fn proc_metrics() -> ProcMetrics {
    unsafe {
        let p = GetCurrentProcess();
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX2::default();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let ok = GetProcessMemoryInfo(
            p,
            &mut pmc as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        )
        .is_ok();
        let ex2_valid = ok && pmc.PrivateWorkingSetSize > 0;
        let mut hc = 0u32;
        let _ = GetProcessHandleCount(p, &mut hc);
        let gdi = GetGuiResources(p, GR_GDIOBJECTS);
        let user = GetGuiResources(p, GR_USEROBJECTS);
        let mut c = FILETIME::default();
        let mut e = FILETIME::default();
        let mut k = FILETIME::default();
        let mut u = FILETIME::default();
        let _ = GetProcessTimes(p, &mut c, &mut e, &mut k, &mut u);
        ProcMetrics {
            ws_mb: pmc.WorkingSetSize as f64 / 1048576.0,
            private_mb: pmc.PrivateUsage as f64 / 1048576.0,
            private_ws_mb: ex2_valid.then(|| pmc.PrivateWorkingSetSize as f64 / 1048576.0),
            shared_commit_mb: ok.then(|| pmc.SharedCommitUsage as f64 / 1048576.0),
            handles: hc,
            gdi_objects: gdi,
            user_objects: user,
            threads: thread_count(),
            cpu_s: filetime_sec(k) + filetime_sec(u),
        }
    }
}

/// Process-local DXGI video memory usage (bytes), queried through the adapter that owns the
/// D3D11 device when available (so hybrid-GPU systems sample the correct adapter).
pub struct GpuMemProbe {
    adapter3: Option<IDXGIAdapter3>,
    pub adapter_name: String,
    pub adapter_luid: String,
}

fn adapter_identity(adapter: &IDXGIAdapter) -> (String, String) {
    match unsafe { adapter.GetDesc() } {
        Ok(desc) => {
            let n = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..n]);
            let luid = format!(
                "luid_0x{:08x}_0x{:08x}",
                desc.AdapterLuid.HighPart as u32,
                desc.AdapterLuid.LowPart
            );
            (name, luid)
        }
        Err(_) => ("unknown".to_string(), "unknown".to_string()),
    }
}

impl GpuMemProbe {
    pub fn new() -> Self {
        unsafe {
            let mut adapter_name = "unknown".to_string();
            let mut adapter_luid = "unknown".to_string();
            let res = (|| -> windows::core::Result<IDXGIAdapter3> {
                let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
                let a1 = factory.EnumAdapters1(0)?;
                let a: IDXGIAdapter = a1.cast()?;
                let (n, l) = adapter_identity(&a);
                adapter_name = n;
                adapter_luid = l;
                a.cast::<IDXGIAdapter3>()
            })();
            Self {
                adapter3: res.ok(),
                adapter_name,
                adapter_luid,
            }
        }
    }

    /// Build a probe from the exact DXGI adapter used by the D3D11 device.
    pub fn from_adapter(adapter: &IDXGIAdapter) -> Self {
        let (adapter_name, adapter_luid) = adapter_identity(adapter);
        Self {
            adapter3: adapter.cast::<IDXGIAdapter3>().ok(),
            adapter_name,
            adapter_luid,
        }
    }
    pub fn query(&self) -> Option<(u64, u64)> {
        let a = self.adapter3.as_ref()?;
        unsafe {
            let mut local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            let mut non_local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            let ok1 = a
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut local)
                .is_ok();
            let ok2 = a
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut non_local)
                .is_ok();
            if ok1 || ok2 {
                Some((local.CurrentUsage, non_local.CurrentUsage))
            } else {
                None
            }
        }
    }
    pub fn query_mb(&self) -> (f64, f64) {
        match self.query() {
            Some((l, n)) => (l as f64 / 1048576.0, n as f64 / 1048576.0),
            None => (-1.0, -1.0),
        }
    }
}

/// Captures a screen rectangle as top-down BGRA bytes (composed desktop via BitBlt from screen DC).
pub fn capture_screen_rect(left: i32, top: i32, w: i32, h: i32) -> Result<Vec<u8>, String> {
    if w <= 0 || h <= 0 {
        return Err("invalid capture rect".into());
    }
    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.0.is_null() {
            return Err("GetDC(NULL) failed".into());
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.0.is_null() {
            ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleDC failed".into());
        }
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = 0; // BI_RGB
        let mut bits: *mut c_void = std::ptr::null_mut();
        let hbmp = match CreateDIBSection(
            Some(screen_dc),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        ) {
            Ok(h) => h,
            Err(e) => {
                DeleteDC(mem_dc);
                ReleaseDC(None, screen_dc);
                return Err(format!("CreateDIBSection failed: {e}"));
            }
        };
        let old = SelectObject(mem_dc, hbmp.into());
        let blt = BitBlt(mem_dc, 0, 0, w, h, Some(screen_dc), left, top, SRCCOPY);
        let out = if blt.is_ok() && !bits.is_null() {
            let slice = std::slice::from_raw_parts(bits as *const u8, (w as usize) * (h as usize) * 4);
            Ok(slice.to_vec())
        } else {
            Err(format!("BitBlt failed: {:?}", blt))
        };
        SelectObject(mem_dc, old);
        let _ = DeleteObject(hbmp.into());
        DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);
        out
    }
}

pub fn bgra_at(pixels: &[u8], w: i32, x: i32, y: i32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

/// Deterministic test image (premultiplied BGRA): opaque gradient center + transparent border.
pub fn make_test_image(w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
    let mx = w / 10;
    let my = h / 10;
    for y in 0..h {
        for x in 0..w {
            if x >= mx && x < w - mx && y >= my && y < h - my {
                let i = ((y as usize) * (w as usize) + x as usize) * 4;
                let b = (x * 255 / w.max(1)) as u8;
                let g = (y * 255 / h.max(1)) as u8;
                let r = ((x + y) * 255 / (w + h).max(1)) as u8;
                out[i] = b;
                out[i + 1] = g;
                out[i + 2] = r;
                out[i + 3] = 0xFF;
            }
        }
    }
    out
}

/// Same canvas rule as crates/daemon/src/render.rs::compute_canvas (copied for the experiment).
pub fn compute_canvas(win_rect: RectI32, target: RectI32, mon_union: RectI32) -> Option<RectI32> {
    let w = lumen_geometry::GeometryF::from_rect(win_rect);
    let i = lumen_geometry::GeometryF::from_rect(target);
    let sway = ((w.x - i.x).abs().max((w.x + w.width - i.x - i.width).abs())) / 7.0;
    let pad_x = (sway.ceil() as i32) + 2;
    let mut left = win_rect.left.min(target.left) - pad_x;
    let mut right = win_rect.right.max(target.right) + pad_x;
    let mut top = win_rect.top.min(target.top);
    let mut bottom = win_rect.bottom.max(target.bottom);
    left = left.max(mon_union.left);
    right = right.min(mon_union.right);
    top = top.max(mon_union.top);
    bottom = bottom.min(mon_union.bottom);
    left = left.min(win_rect.left).min(target.left);
    right = right.max(win_rect.right).max(target.right);
    top = top.min(win_rect.top).min(target.top);
    bottom = bottom.max(win_rect.bottom).max(target.bottom);
    if right - left < 2 || bottom - top < 2 {
        return None;
    }
    let r = RectI32::new(left, top, right, bottom);
    if (r.width() as i64) * (r.height() as i64) > lumen_protocol::MAX_SNAPSHOT_PIXELS as i64 {
        return None;
    }
    Some(r)
}

pub fn percentile_sorted(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let idx = ((v.len() - 1) as f64 * p).round() as usize;
    v[idx.min(v.len() - 1)]
}

pub fn summarize(v: &mut Vec<f64>) -> (f64, f64, f64) {
    if v.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    (
        percentile_sorted(v, 0.50),
        percentile_sorted(v, 0.95),
        v[v.len() - 1],
    )
}

pub fn fmt_stats(v: &mut Vec<f64>) -> String {
    let (p50, p95, max) = summarize(v);
    format!("{{\"p50\":{:.3},\"p95\":{:.3},\"max\":{:.3},\"n\":{}}}", p50, p95, max, v.len())
}

pub fn hwnd_from_raw(raw: isize) -> HWND {
    HWND(raw as *mut c_void)
}

pub fn hwnd_raw(h: HWND) -> isize {
    h.0 as isize
}

#[allow(dead_code)]
pub fn _keep_imports(_: Option<IDCompositionDevice>) {}
