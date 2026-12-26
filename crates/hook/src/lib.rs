//! P1 minimal hook DLL: intercepts minimize/restore before the native transition,
//! captures a snapshot (minimize) or cloaks (restore), and notifies lumendockd via
//! shared memory + a registered window message. No rendering/UIA/heavy COM in-process.
#![allow(non_snake_case, dead_code)]

use lumen_protocol::{
    done_event_name, first_frame_event_name, mapped_event_name, snapshot_section_name,
    uncloak_event_name, uncloaked_event_name, RectI32, SnapshotHeader, EVENT_KIND_MINIMIZE_BEGIN,
    EVENT_KIND_RESTORE_BEGIN, FLAG_GATE_FIRST_FRAME, FLAG_WE_CLOAKED, MAX_SNAPSHOT_PIXELS,
    PROTOCOL_VERSION, SNAPSHOT_HEADER_SIZE, SNAPSHOT_MAGIC,
};
use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAK, DWMWA_CLOAKED,
    DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_TRANSITIONS_FORCEDISABLED,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BI_RGB, DIB_RGB_COLORS,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::System::LibraryLoader::{
    DisableThreadLibraryCalls, GetModuleHandleW, GetProcAddress,
};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ, FILE_MAP_WRITE,
    PAGE_READWRITE,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateThread, GetCurrentProcessId, GetCurrentThreadId, OpenEventW, OpenProcess,
    SetEvent, Sleep, WaitForMultipleObjects, WaitForSingleObject,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetAncestor, GetClassNameW, GetCursorPos, GetWindowLongPtrW, GetWindowPlacement,
    GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, PostMessageW,
    RegisterWindowMessageW, GA_ROOT, GWL_EXSTYLE, GWL_STYLE, PW_RENDERFULLCONTENT, SC_MINIMIZE,
    SC_RESTORE, SW_MINIMIZE, SW_RESTORE, SW_SHOWMINIMIZED, SW_SHOWMINNOACTIVE, SW_SHOWNORMAL,
    WINDOWPLACEMENT, WM_SYSCOMMAND, WS_CHILD, WS_EX_TOOLWINDOW,
};

/// Win32 `BOOL` return type (`i32`), used by hook callbacks and `DllMain`.
type Bool = i32;

const SYNCHRONIZE: u32 = 0x0010_0000;
const EVENT_MODIFY_STATE: u32 = 0x0002;
const DLL_PROCESS_ATTACH: u32 = 1;
// No first-frame gate on the hook thread any more: `first_frame` is still created and signalled
// by the daemon, but the hook neither produces nor waits for it before `orig()`.
// How long the cleanup thread keeps the section alive waiting for the daemon's `mapped`
// acknowledgement. A timeout is not proof that the daemon never opened the section; it only
// ends our own wait (see `cleanup_impl`).
const MAPPED_WAIT_MS: u32 = 2000;
const DONE_WAIT_MS: u32 = 5000;

type ShowWindowFn = unsafe extern "system" fn(HWND, i32) -> Bool;
type SetWindowPlacementFn = unsafe extern "system" fn(HWND, *const WINDOWPLACEMENT) -> Bool;
type DefWindowProcWFn = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
type CloseWindowFn = unsafe extern "system" fn(HWND) -> Bool;

static SHOW_WINDOW_ORIG: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static SHOW_WINDOW_ASYNC_ORIG: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static SET_WINDOW_PLACEMENT_ORIG: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static DEF_WINDOW_PROC_ORIG: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static CLOSE_WINDOW_ORIG: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

static INITIALIZED: AtomicBool = AtomicBool::new(false);
static DISABLED: AtomicBool = AtomicBool::new(false);
static DAEMON_HWND: AtomicIsize = AtomicIsize::new(0);
static DAEMON_PROC: AtomicIsize = AtomicIsize::new(0);
static HOOK_MSG: AtomicU32 = AtomicU32::new(0);
static SEQ: AtomicU32 = AtomicU32::new(1);

thread_local! {
    static IN_HOOK: Cell<bool> = const { Cell::new(false) };
}

fn in_flight() -> &'static Mutex<HashSet<isize>> {
    static SET: OnceLock<Mutex<HashSet<isize>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Temporarily evaluates the calling thread in per-monitor-aware-v2 physical coordinates.
/// Without this, hooks injected into DPI-unaware processes see virtualized rectangles that do
/// not match the daemon's physical-pixel canvas on scaled displays (e.g. 125%).
struct DpiAwareGuard(DPI_AWARENESS_CONTEXT);
impl DpiAwareGuard {
    /// # Safety
    ///
    /// No caller preconditions. The returned guard must be dropped to restore the
    /// previous DPI awareness context for the calling thread.
    unsafe fn enter() -> Self {
        let prev = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        Self(prev)
    }
}
impl Drop for DpiAwareGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
}

/// # Safety
///
/// `hwnd` must be a valid window handle; `attr` must be a valid `DWMWA_*` window
/// attribute constant accepted by `DwmSetWindowAttribute`.
unsafe fn set_attr_u32(hwnd: HWND, attr: i32, value: u32) {
    let v = value;
    let _ = DwmSetWindowAttribute(
        hwnd,
        attr as u32,
        &v as *const u32 as *const c_void,
        std::mem::size_of::<u32>() as u32,
    );
}

/// # Safety
///
/// `hwnd` must be a valid window handle owned by the current process. An invalid
/// handle makes the underlying calls fail, which is handled by the return value.
unsafe fn get_ext_rect(hwnd: HWND) -> Option<RectI32> {
    let mut rc: RECT = std::mem::zeroed();
    let hr = DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS as u32,
        &mut rc as *mut RECT as *mut c_void,
        std::mem::size_of::<RECT>() as u32,
    );
    if hr == 0 && rc.right > rc.left && rc.bottom > rc.top {
        return Some(RectI32::new(rc.left, rc.top, rc.right, rc.bottom));
    }
    let mut rc2: RECT = std::mem::zeroed();
    if GetWindowRect(hwnd, &mut rc2) != 0 && rc2.right > rc2.left && rc2.bottom > rc2.top {
        Some(RectI32::new(rc2.left, rc2.top, rc2.right, rc2.bottom))
    } else {
        None
    }
}

/// # Safety
///
/// `hwnd` must be a valid window handle owned by the current process. An invalid
/// handle makes the underlying call fail, which is handled by the return value.
unsafe fn get_raw_rect(hwnd: HWND) -> Option<RectI32> {
    let mut rc: RECT = std::mem::zeroed();
    if GetWindowRect(hwnd, &mut rc) != 0 && rc.right > rc.left && rc.bottom > rc.top {
        Some(RectI32::new(rc.left, rc.top, rc.right, rc.bottom))
    } else {
        None
    }
}

/// # Safety
///
/// `hwnd` must be a valid window handle owned by the current process. An invalid
/// handle makes the underlying call fail, which is handled by the return value.
unsafe fn is_cloaked(hwnd: HWND) -> Option<u32> {
    let mut v: u32 = 0;
    let hr = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED as u32,
        &mut v as *mut u32 as *mut c_void,
        std::mem::size_of::<u32>() as u32,
    );
    if hr == 0 {
        Some(v)
    } else {
        None
    }
}

/// # Safety
///
/// No caller preconditions: the function performs only string comparisons.
unsafe fn blocked_class(cls: &str) -> bool {
    if cls.is_empty() {
        return true;
    }
    const BLOCKED: &[&str] = &[
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "Progman",
        "WorkerW",
        "LumenDockDaemonWnd",
        "ApplicationFrameWindow",
        "tooltips_class32",
        "SysListView32",
        "TrayNotifyWnd",
        "TrayShowDesktopButtonWClass",
        "Windows.UI.Core.CoreWindow",
        "Xaml_WindowedPopupClass",
        "Popup",
        "Overlay",
        "ToolTip",
        "TaskManagerWindow",
    ];
    BLOCKED.iter().any(|b| cls.eq_ignore_ascii_case(b)) || cls.starts_with("Shell_")
}

/// # Safety
///
/// `hwnd` must be a valid window handle or null; invalid handles are rejected by
/// the internal `IsWindow` check before any attribute is read.
unsafe fn window_eligible(hwnd: HWND, for_restore: bool) -> bool {
    if hwnd.is_null() || IsWindow(hwnd) == 0 {
        return false;
    }
    if GetAncestor(hwnd, GA_ROOT) != hwnd {
        return false;
    }
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    if (style & WS_CHILD as isize) != 0 {
        return false;
    }
    let exstyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    if (exstyle & WS_EX_TOOLWINDOW as isize) != 0 {
        return false;
    }
    let mut cls_buf = [0u16; 128];
    let n = GetClassNameW(hwnd, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
    if n <= 0 {
        return false;
    }
    let cls = String::from_utf16_lossy(&cls_buf[..n as usize]);
    if blocked_class(&cls) {
        return false;
    }
    let iconic = IsIconic(hwnd) != 0;
    let visible = IsWindowVisible(hwnd) != 0;
    if for_restore {
        if !iconic {
            return false;
        }
    } else if !visible || iconic {
        return false;
    }
    // Size check: use normal placement when minimized.
    let w_h = if iconic {
        let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
        wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        if GetWindowPlacement(hwnd, &mut wp) != 0 {
            (
                wp.rcNormalPosition.right - wp.rcNormalPosition.left,
                wp.rcNormalPosition.bottom - wp.rcNormalPosition.top,
            )
        } else {
            (0, 0)
        }
    } else {
        match get_ext_rect(hwnd) {
            Some(r) => (r.width(), r.height()),
            None => (0, 0),
        }
    };
    !(w_h.0 < 40 || w_h.1 < 40)
}

fn create_event(name: &str) -> HANDLE {
    let w = wide(name);
    unsafe { CreateEventW(std::ptr::null(), 1, 0, w.as_ptr()) }
}
fn open_event(name: &str) -> HANDLE {
    let w = wide(name);
    unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, w.as_ptr()) }
}

/// Closes every non-null handle in `handles` exactly once. Used by the partial-creation failure
/// paths so no event or section outlives a failed `begin_animation`.
/// # Safety
///
/// Each element of `handles` must be a valid handle owned by the caller or null.
/// Every non-null handle is closed exactly once.
unsafe fn close_handles(handles: &[HANDLE]) {
    for h in handles {
        if !h.is_null() {
            CloseHandle(*h);
        }
    }
}

/// A named file mapping created by the hook and consumed by the daemon.
///
/// Ownership is explicit: `create` returns a mapped view; `into_handle` unmaps the
/// view and transfers the section handle to the cleanup path; `close` unmaps and
/// closes both. There is intentionally no `Drop` implementation.
struct SharedSection {
    handle: HANDLE,
    view: windows_sys::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS,
    ptr: *mut u8,
    size: usize,
}

impl SharedSection {
    /// Creates the named section (header + pixel area) and keeps the view mapped so pixels can be
    /// written straight into shared memory (single copy, no intermediate pixel Vec).
    /// # Safety
    ///
    /// No caller preconditions: the total size is validated with `checked_add`, and
    /// all Windows calls are null-checked before use.
    unsafe fn create(
        pid: u32,
        seq: u32,
        header: &SnapshotHeader,
        pixel_bytes: usize,
    ) -> Option<Self> {
        let name = snapshot_section_name(pid, seq);
        let wname = wide(&name);
        let size = SNAPSHOT_HEADER_SIZE.checked_add(pixel_bytes)?;
        let h = CreateFileMappingW(
            -1isize as HANDLE,
            std::ptr::null(),
            PAGE_READWRITE,
            (size >> 32) as u32,
            (size & 0xFFFF_FFFF) as u32,
            wname.as_ptr(),
        );
        if h.is_null() {
            return None;
        }
        let view = MapViewOfFile(h, FILE_MAP_WRITE | FILE_MAP_READ, 0, 0, size);
        if view.Value.is_null() {
            CloseHandle(h);
            return None;
        }
        let ptr = view.Value as *mut u8;
        std::ptr::write_unaligned(ptr as *mut SnapshotHeader, *header);
        Some(Self {
            handle: h,
            view,
            ptr,
            size,
        })
    }
    /// # Safety
    ///
    /// `self` must be a `SharedSection` produced by `create` with a non-null view.
    unsafe fn pixels_ptr(&self) -> *mut u8 {
        self.ptr.add(SNAPSHOT_HEADER_SIZE)
    }
    /// # Safety
    ///
    /// `self.size` must be at least `SNAPSHOT_HEADER_SIZE` (enforced by `saturating_sub`).
    unsafe fn pixel_len(&self) -> usize {
        self.size.saturating_sub(SNAPSHOT_HEADER_SIZE)
    }
    /// Unmaps the view but hands the section handle to the caller; the mapping object must stay
    /// alive until the daemon has opened and consumed it, so the handle is closed later by the
    /// cleanup thread, never on the hook's critical path.
    /// # Safety
    ///
    /// Consumes `self`. The caller takes ownership of the returned section handle and
    /// must close it after the daemon has opened and consumed the section.
    unsafe fn into_handle(mut self) -> HANDLE {
        if !self.ptr.is_null() {
            UnmapViewOfFile(self.view);
            self.view.Value = std::ptr::null_mut();
            self.ptr = std::ptr::null_mut();
        }
        self.handle
    }
    /// # Safety
    ///
    /// Consumes `self`; unmaps the view and closes the handle. Must be called at most
    /// once for a given section.
    unsafe fn close(mut self) {
        if !self.ptr.is_null() {
            UnmapViewOfFile(self.view);
            self.view.Value = std::ptr::null_mut();
            self.ptr = std::ptr::null_mut();
        }
        if !self.handle.is_null() {
            CloseHandle(self.handle);
        }
    }
}

/// Captures the window straight into `dst` (BGRA, top-down, `ext`-sized) so the frame never
/// bounces through an intermediate `Vec`. Returns whether the alpha channel had to be forced
/// opaque. Fails on any size/geometry/buffer mismatch.
///
/// # Safety
///
/// `hwnd` must be a valid window handle. `dst` must point to a buffer of at least
/// `dst_len` bytes; the function validates all sizes/geometry before writing and fails
/// (returning `None`) on any mismatch, so no out-of-bounds access occurs on valid input.
unsafe fn capture_into(
    hwnd: HWND,
    ext: RectI32,
    raw: RectI32,
    dst: *mut u8,
    dst_len: usize,
) -> Option<bool> {
    let w = ext.width();
    let h = ext.height();
    let raw_w = raw.width();
    let raw_h = raw.height();
    if w <= 0 || h <= 0 || raw_w <= 0 || raw_h <= 0 || dst.is_null() {
        return None;
    }
    if (w as i64) * (h as i64) > MAX_SNAPSHOT_PIXELS as i64
        || (raw_w as i64) * (raw_h as i64) > MAX_SNAPSHOT_PIXELS as i64
    {
        return None;
    }
    let need = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if dst_len < need {
        return None;
    }
    let screen_dc = GetDC(std::ptr::null_mut());
    if screen_dc.is_null() {
        return None;
    }
    let mem_dc = CreateCompatibleDC(screen_dc);
    if mem_dc.is_null() {
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        return None;
    }
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize =
        std::mem::size_of::<windows_sys::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = raw_w;
    bmi.bmiHeader.biHeight = -raw_h;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut c_void = std::ptr::null_mut();
    let hbmp = CreateDIBSection(
        screen_dc,
        &bmi,
        DIB_RGB_COLORS,
        &mut bits,
        std::ptr::null_mut(),
        0,
    );
    if hbmp.is_null() || bits.is_null() {
        if !hbmp.is_null() {
            DeleteObject(hbmp as _);
        }
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        return None;
    }
    let old = SelectObject(mem_dc, hbmp as _);
    let _ok = PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT as _);
    GdiFlush();

    let src_stride = (raw_w as usize) * 4;
    let src = bits as *const u8;
    let dst_bytes = std::slice::from_raw_parts_mut(dst, need);
    let offset_x = ext.left - raw.left;
    let offset_y = ext.top - raw.top;
    let mut forced = false;

    if offset_x == 0 && offset_y == 0 && raw_w == w && raw_h == h {
        // Fast path: one bulk copy, then a single alpha pass (+ at most one fix-up pass).
        std::ptr::copy_nonoverlapping(src, dst, need);
        let mut zero_alpha = 0usize;
        let mut i = 3usize;
        while i < need {
            if dst_bytes[i] == 0 {
                zero_alpha += 1;
            }
            i += 4;
        }
        if zero_alpha > 0 {
            if zero_alpha * 2 > (w as usize) * (h as usize) {
                forced = true;
                let mut j = 3usize;
                while j < need {
                    if dst_bytes[j] == 0 {
                        dst_bytes[j] = 0xFF;
                    }
                    j += 4;
                }
            } else {
                // Same semantics as before: non-forced transparent pixels stay zeroed.
                let mut j = 0usize;
                while j < need {
                    if dst_bytes[j + 3] == 0 {
                        dst_bytes[j] = 0;
                        dst_bytes[j + 1] = 0;
                        dst_bytes[j + 2] = 0;
                    }
                    j += 4;
                }
            }
        }
    } else {
        // Inset (border/shadow) path: out-of-bounds pixels stay transparent, in-bounds pixels are
        // copied and, when alpha is mostly zero, forced opaque exactly as before.
        dst_bytes.fill(0);
        let mut in_bounds = 0usize;
        let mut zero_alpha = 0usize;
        for y in 0..h {
            let sy = y + offset_y;
            if sy < 0 || sy >= raw_h {
                continue;
            }
            for x in 0..w {
                let sx = x + offset_x;
                if sx < 0 || sx >= raw_w {
                    continue;
                }
                let si = (sy as usize) * src_stride + (sx as usize) * 4;
                let di = ((y as usize) * (w as usize) + x as usize) * 4;
                let p = u32::from_le_bytes([
                    *src.add(si),
                    *src.add(si + 1),
                    *src.add(si + 2),
                    *src.add(si + 3),
                ]);
                in_bounds += 1;
                if (p >> 24) & 0xff == 0 {
                    zero_alpha += 1;
                } else {
                    dst_bytes[di..di + 4].copy_from_slice(&p.to_le_bytes());
                }
            }
        }
        if in_bounds > 0 && zero_alpha * 2 > in_bounds {
            forced = true;
            for y in 0..h {
                let sy = y + offset_y;
                if sy < 0 || sy >= raw_h {
                    continue;
                }
                for x in 0..w {
                    let sx = x + offset_x;
                    if sx < 0 || sx >= raw_w {
                        continue;
                    }
                    let si = (sy as usize) * src_stride + (sx as usize) * 4;
                    let di = ((y as usize) * (w as usize) + x as usize) * 4;
                    let p = u32::from_le_bytes([
                        *src.add(si),
                        *src.add(si + 1),
                        *src.add(si + 2),
                        *src.add(si + 3),
                    ]);
                    if ((p >> 24) & 0xff) == 0 {
                        let opaque = 0xFF00_0000u32 | (p & 0x00FF_FFFF);
                        dst_bytes[di..di + 4].copy_from_slice(&opaque.to_le_bytes());
                    }
                }
            }
        }
    }

    SelectObject(mem_dc, old);
    DeleteObject(hbmp as _);
    DeleteDC(mem_dc);
    ReleaseDC(std::ptr::null_mut(), screen_dc);
    Some(forced)
}

struct DoneHandles {
    done: HANDLE,
    uncloak: HANDLE,
    uncloaked: HANDLE,
    mapped: HANDLE,
    first_frame: HANDLE,
    section: HANDLE,
}

struct CleanupData {
    hwnd: isize,
    is_restore: bool,
    we_cloaked: bool,
    done_event: HANDLE,
    uncloak_event: HANDLE,
    uncloaked_event: HANDLE,
    mapped_event: HANDLE,
    first_frame_event: HANDLE,
    section_handle: HANDLE,
    daemon_proc: HANDLE,
}

/// Waits for `ev` while also watching the daemon process. Returns true only if `ev` was signaled.
///
/// # Safety
///
/// `ev` may be null (rejected immediately); `proc` may be null (single-wait path).
/// Both must be valid handles when non-null.
unsafe fn wait_event_or_daemon(ev: HANDLE, proc: HANDLE, timeout: u32) -> bool {
    if ev.is_null() {
        return false;
    }
    if !proc.is_null() {
        let handles = [ev, proc];
        WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout) == 0
    } else {
        WaitForSingleObject(ev, timeout) == 0
    }
}

/// Releases everything `begin_animation` handed over. Runs off the hook thread (`wait == true`);
/// the only `wait == false` caller is a failed `CreateThread`, where the hook thread must not
/// block and the window state is rolled back locally right away.
///
/// Section handle ownership: the daemon signals `mapped` only after it has opened, mapped and
/// copied the section, so on that signal our handle is no longer needed. Closing our own handle
/// can never invalidate a view the daemon already holds (the section object stays alive while any
/// handle or view references it). A bounded wait that times out is therefore not proof that the
/// daemon never opened the section — worst case the daemon's later `OpenFileMappingW` fails and
/// the animation is dropped; it can never produce a torn read.
///
/// # Safety
///
/// `param` must be a pointer produced by `Box::into_raw` for a `CleanupData`. The
/// function takes ownership of the box and frees it; the caller must not use or free
/// it afterwards.
unsafe fn cleanup_impl(param: *mut c_void, wait: bool) -> u32 {
    let data = Box::from_raw(param as *mut CleanupData);
    let hwnd = data.hwnd as HWND;
    let mut daemon_alive = wait;

    if wait {
        if data.is_restore && data.we_cloaked {
            // Restore: the uncloak handshake comes first. The daemon has already opened the
            // section, captured and presented frame 0 before it asks for the uncloak.
            if wait_event_or_daemon(data.uncloak_event, data.daemon_proc, DONE_WAIT_MS) {
                // DWM cloak must be cleared by the window-owning process (cross-process set returns E_ACCESSDENIED).
                if IsWindow(hwnd) != 0 {
                    set_attr_u32(hwnd, DWMWA_CLOAK, 0);
                }
                if !data.uncloaked_event.is_null() {
                    SetEvent(data.uncloaked_event);
                }
            } else {
                daemon_alive = false;
            }
        } else if !data.mapped_event.is_null() {
            // Minimize (and app-cloaked restore): hold the section until the daemon acknowledges
            // that it consumed it. Bounded: the wait only limits how long we keep our handle.
            let _ = wait_event_or_daemon(data.mapped_event, data.daemon_proc, MAPPED_WAIT_MS);
        }
    }

    close_handles(&[
        data.section_handle,
        data.mapped_event,
        data.uncloak_event,
        data.uncloaked_event,
    ]);

    if wait
        && daemon_alive
        && !wait_event_or_daemon(data.done_event, data.daemon_proc, DONE_WAIT_MS)
    {
        daemon_alive = false;
    }

    if IsWindow(hwnd) != 0 {
        if !daemon_alive && data.we_cloaked {
            set_attr_u32(hwnd, DWMWA_CLOAK, 0);
        }
        set_attr_u32(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 0);
    }
    // Closed last: the daemon may still use the first-frame / done events until the animation ends.
    close_handles(&[data.first_frame_event, data.done_event]);
    if let Ok(mut set) = in_flight().lock() {
        set.remove(&data.hwnd);
    }
    drop(data);
    0
}

/// # Safety
///
/// Called as a thread start routine via `CreateThread`. `param` is the `*mut CleanupData`
/// produced by `Box::into_raw` in `start_cleanup`; ownership transfers to this thread.
unsafe extern "system" fn cleanup_thread(param: *mut c_void) -> u32 {
    cleanup_impl(param, true)
}

/// # Safety
///
/// `hwnd` must be a valid window handle. `handles` must contain valid handles (or
/// null) owned by the caller; ownership of the section handle transfers to the
/// cleanup thread.
unsafe fn start_cleanup(hwnd: HWND, is_restore: bool, we_cloaked: bool, handles: DoneHandles) {
    let data = Box::new(CleanupData {
        hwnd: hwnd as isize,
        is_restore,
        we_cloaked,
        done_event: handles.done,
        uncloak_event: handles.uncloak,
        uncloaked_event: handles.uncloaked,
        mapped_event: handles.mapped,
        first_frame_event: handles.first_frame,
        section_handle: handles.section,
        daemon_proc: DAEMON_PROC.load(Ordering::SeqCst) as HANDLE,
    });
    let ptr = Box::into_raw(data) as *mut c_void;
    let th = CreateThread(
        std::ptr::null(),
        0,
        Some(cleanup_thread),
        ptr,
        0,
        std::ptr::null_mut(),
    );
    if th.is_null() {
        // No thread: release here instead of blocking the hook thread on any wait.
        cleanup_impl(ptr, false);
    } else {
        CloseHandle(th);
    }
}

/// Sends a minimize/restore event to the daemon.
///
/// The snapshot (minimize) is written straight into the shared section and the daemon is
/// notified with `PostMessageW`; the hook thread returns right afterwards and never waits for the
/// mapping acknowledgement or for the first frame. Every handle created here is handed to the
/// caller through `DoneHandles`, or closed here if anything fails.
///
/// # Safety
///
/// `hwnd` must be a valid window handle.
unsafe fn begin_animation(
    hwnd: HWND,
    is_restore: bool,
    we_cloaked: bool,
    gate_first_frame: bool,
) -> Option<DoneHandles> {
    let daemon_hwnd = DAEMON_HWND.load(Ordering::SeqCst) as HWND;
    let msg = HOOK_MSG.load(Ordering::Relaxed);
    if daemon_hwnd.is_null() || msg == 0 {
        return None;
    }
    let pid = GetCurrentProcessId();
    let tid = GetCurrentThreadId();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let ext = get_ext_rect(hwnd)?;
    let raw = get_raw_rect(hwnd).unwrap_or(ext);
    let (mut cx, mut cy) = (0i32, 0i32);
    let mut pt: windows_sys::Win32::Foundation::POINT = std::mem::zeroed();
    if GetCursorPos(&mut pt) != 0 {
        cx = pt.x;
        cy = pt.y;
    }
    let dpi = {
        let d = GetDpiForWindow(hwnd);
        if d == 0 {
            96
        } else {
            d
        }
    };

    let mut header = SnapshotHeader {
        magic: SNAPSHOT_MAGIC,
        version: PROTOCOL_VERSION,
        hwnd: hwnd as usize as u64,
        rect: ext,
        raw_rect: raw,
        cursor_x: cx,
        cursor_y: cy,
        dpi,
        source_pid: pid,
        source_tid: tid,
        seq,
        event_kind: if is_restore {
            EVENT_KIND_RESTORE_BEGIN
        } else {
            EVENT_KIND_MINIMIZE_BEGIN
        },
        flags: (if gate_first_frame {
            FLAG_GATE_FIRST_FRAME
        } else {
            0
        }) | (if we_cloaked { FLAG_WE_CLOAKED } else { 0 }),
        ..Default::default()
    };

    // Size the pixel area before creating the section so the capture can write straight into it.
    let pixel_bytes: usize = if is_restore {
        0
    } else {
        let (w, h) = (ext.width(), ext.height());
        if w <= 0 || h <= 0 || (w as i64) * (h as i64) > MAX_SNAPSHOT_PIXELS as i64 {
            return None;
        }
        let bytes = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        header.width = w as u32;
        header.height = h as u32;
        header.stride = header.width * 4;
        bytes
    };

    let mapped_ev = create_event(&mapped_event_name(pid, seq));
    let ff_ev = create_event(&first_frame_event_name(pid, seq));
    let done_ev = create_event(&done_event_name(pid, seq));
    let uncloak_ev = create_event(&uncloak_event_name(pid, seq));
    let uncloaked_ev = create_event(&uncloaked_event_name(pid, seq));
    let events = [mapped_ev, ff_ev, done_ev, uncloak_ev, uncloaked_ev];
    if events.iter().any(|h| h.is_null()) {
        close_handles(&events);
        return None;
    }

    let section = match SharedSection::create(pid, seq, &header, pixel_bytes) {
        Some(s) => s,
        None => {
            close_handles(&events);
            return None;
        }
    };

    if !is_restore {
        // DIB pixels go straight into shared memory: no intermediate frame buffer, one copy.
        if capture_into(hwnd, ext, raw, section.pixels_ptr(), section.pixel_len()).is_none() {
            section.close();
            close_handles(&events);
            return None;
        }
    }

    if PostMessageW(daemon_hwnd, msg, seq as WPARAM, pid as LPARAM) == 0 {
        section.close();
        close_handles(&events);
        return None;
    }

    Some(DoneHandles {
        done: done_ev,
        uncloak: uncloak_ev,
        uncloaked: uncloaked_ev,
        mapped: mapped_ev,
        first_frame: ff_ev,
        section: section.into_handle(),
    })
}

/// # Safety
///
/// `hwnd` must be a valid window handle.
unsafe fn do_minimize_before_original(hwnd: HWND) -> Option<DoneHandles> {
    if DAEMON_HWND.load(Ordering::SeqCst) == 0 {
        return None;
    }
    if !window_eligible(hwnd, false) {
        return None;
    }
    {
        let mut set = in_flight().lock().ok()?;
        if !set.insert(hwnd as isize) {
            return None;
        }
    }
    set_attr_u32(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 1);
    let handles = match begin_animation(hwnd, false, false, true) {
        Some(h) => h,
        None => {
            if IsWindow(hwnd) != 0 {
                set_attr_u32(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 0);
            }
            if let Ok(mut set) = in_flight().lock() {
                set.remove(&(hwnd as isize));
            }
            return None;
        }
    };
    // The hook thread stops here: `orig` runs next, cleanup owns every handle from now on.
    Some(handles)
}

/// # Safety
///
/// `hwnd` must be a valid window handle.
unsafe fn do_restore_before_original(hwnd: HWND) -> Option<bool> {
    if DAEMON_HWND.load(Ordering::SeqCst) == 0 {
        return None;
    }
    if !window_eligible(hwnd, true) {
        return None;
    }
    {
        let mut set = in_flight().lock().ok()?;
        if !set.insert(hwnd as isize) {
            return None;
        }
    }
    set_attr_u32(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 1);
    let already_cloaked = is_cloaked(hwnd).map(|v| v & 1 != 0).unwrap_or(false);
    let mut we_cloaked = false;
    if !already_cloaked {
        set_attr_u32(hwnd, DWMWA_CLOAK, 1);
        we_cloaked = true;
    }
    Some(we_cloaked)
}

/// # Safety
///
/// `hwnd` must be a valid window handle.
unsafe fn finish_restore_event(hwnd: HWND, we_cloaked: bool) -> Option<DoneHandles> {
    let handles = match begin_animation(hwnd, true, we_cloaked, false) {
        Some(h) => h,
        None => {
            if IsWindow(hwnd) != 0 {
                if we_cloaked {
                    set_attr_u32(hwnd, DWMWA_CLOAK, 0);
                }
                set_attr_u32(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 0);
            }
            if let Ok(mut set) = in_flight().lock() {
                set.remove(&(hwnd as isize));
            }
            return None;
        }
    };
    Some(handles)
}

/// # Safety
///
/// `hwnd` must be a valid window handle.
unsafe fn abort_restore_before_original(hwnd: HWND, we_cloaked: bool) {
    if IsWindow(hwnd) != 0 {
        if we_cloaked {
            set_attr_u32(hwnd, DWMWA_CLOAK, 0);
        }
        set_attr_u32(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 0);
    }
    if let Ok(mut set) = in_flight().lock() {
        set.remove(&(hwnd as isize));
    }
}

// ---------------------------------------------------------------------------
// Hooks
// ---------------------------------------------------------------------------

/// # Safety
///
/// Called by the Windows message dispatcher through the MinHook detour. `hwnd` must
/// be a valid window handle; `cmd` is a `SW_*` show command as passed by the OS.
unsafe extern "system" fn show_window_hook(hwnd: HWND, cmd: i32) -> Bool {
    let orig: ShowWindowFn = std::mem::transmute(SHOW_WINDOW_ORIG.load(Ordering::SeqCst));
    if !INITIALIZED.load(Ordering::SeqCst)
        || DISABLED.load(Ordering::SeqCst)
        || IN_HOOK.with(|c| c.get())
    {
        return orig(hwnd, cmd);
    }
    IN_HOOK.with(|c| c.set(true));
    let _dpi = DpiAwareGuard::enter();
    let mut cleanup: Option<DoneHandles> = None;
    if cmd == SW_MINIMIZE || cmd == SW_SHOWMINIMIZED || cmd == SW_SHOWMINNOACTIVE {
        if let Some(handles) = do_minimize_before_original(hwnd) {
            cleanup = Some(handles);
        }
    } else if (cmd == SW_RESTORE || cmd == SW_SHOWNORMAL) && IsIconic(hwnd) != 0 {
        if let Some(we_cloaked) = do_restore_before_original(hwnd) {
            let res = orig(hwnd, cmd);
            if let Some(handles) = finish_restore_event(hwnd, we_cloaked) {
                start_cleanup(hwnd, true, we_cloaked, handles);
            }
            IN_HOOK.with(|c| c.set(false));
            return res;
        }
    }
    let res = orig(hwnd, cmd);
    if let Some(handles) = cleanup {
        start_cleanup(hwnd, false, false, handles);
    }
    IN_HOOK.with(|c| c.set(false));
    res
}

/// # Safety
///
/// Called by the Windows message dispatcher through the MinHook detour. `hwnd` must
/// be a valid window handle; `cmd` is a `SW_*` show command as passed by the OS.
unsafe extern "system" fn show_window_async_hook(hwnd: HWND, cmd: i32) -> Bool {
    let orig: ShowWindowFn = std::mem::transmute(SHOW_WINDOW_ASYNC_ORIG.load(Ordering::SeqCst));
    if !INITIALIZED.load(Ordering::SeqCst)
        || DISABLED.load(Ordering::SeqCst)
        || IN_HOOK.with(|c| c.get())
    {
        return orig(hwnd, cmd);
    }
    IN_HOOK.with(|c| c.set(true));
    let _dpi = DpiAwareGuard::enter();
    let mut cleanup: Option<DoneHandles> = None;
    if cmd == SW_MINIMIZE || cmd == SW_SHOWMINIMIZED || cmd == SW_SHOWMINNOACTIVE {
        // Also called cross-process (e.g. Explorer/taskbar). capture_into uses PrintWindow,
        // which works across processes while the target window is still visible.
        if let Some(handles) = do_minimize_before_original(hwnd) {
            cleanup = Some(handles);
        }
    } else if (cmd == SW_RESTORE || cmd == SW_SHOWNORMAL) && IsIconic(hwnd) != 0 {
        if let Some(we_cloaked) = do_restore_before_original(hwnd) {
            let res = orig(hwnd, cmd);
            if let Some(handles) = finish_restore_event(hwnd, we_cloaked) {
                start_cleanup(hwnd, true, we_cloaked, handles);
            }
            IN_HOOK.with(|c| c.set(false));
            return res;
        }
    }
    let res = orig(hwnd, cmd);
    if let Some(handles) = cleanup {
        start_cleanup(hwnd, false, false, handles);
    }
    IN_HOOK.with(|c| c.set(false));
    res
}

/// # Safety
///
/// Called by the Windows message dispatcher through the MinHook detour. `hwnd` must
/// be a valid window handle; `lp` may be null and is rejected internally.
unsafe extern "system" fn set_window_placement_hook(
    hwnd: HWND,
    lp: *const WINDOWPLACEMENT,
) -> Bool {
    let orig: SetWindowPlacementFn =
        std::mem::transmute(SET_WINDOW_PLACEMENT_ORIG.load(Ordering::SeqCst));
    if !INITIALIZED.load(Ordering::SeqCst)
        || DISABLED.load(Ordering::SeqCst)
        || IN_HOOK.with(|c| c.get())
        || lp.is_null()
    {
        return orig(hwnd, lp);
    }
    IN_HOOK.with(|c| c.set(true));
    let _dpi = DpiAwareGuard::enter();
    let cmd = (*lp).showCmd;
    if cmd == SW_MINIMIZE as u32
        || cmd == SW_SHOWMINIMIZED as u32
        || cmd == SW_SHOWMINNOACTIVE as u32
    {
        if let Some(handles) = do_minimize_before_original(hwnd) {
            let res = orig(hwnd, lp);
            start_cleanup(hwnd, false, false, handles);
            IN_HOOK.with(|c| c.set(false));
            return res;
        }
    } else if (cmd == SW_RESTORE as u32 || cmd == SW_SHOWNORMAL as u32) && IsIconic(hwnd) != 0 {
        if let Some(we_cloaked) = do_restore_before_original(hwnd) {
            let res = orig(hwnd, lp);
            if let Some(handles) = finish_restore_event(hwnd, we_cloaked) {
                start_cleanup(hwnd, true, we_cloaked, handles);
            }
            IN_HOOK.with(|c| c.set(false));
            return res;
        }
    }
    let res = orig(hwnd, lp);
    IN_HOOK.with(|c| c.set(false));
    res
}

/// # Safety
///
/// Called by the Windows message dispatcher through the MinHook detour. `hwnd` must
/// be a valid window handle.
unsafe extern "system" fn close_window_hook(hwnd: HWND) -> Bool {
    let orig: CloseWindowFn = std::mem::transmute(CLOSE_WINDOW_ORIG.load(Ordering::SeqCst));
    if !INITIALIZED.load(Ordering::SeqCst)
        || DISABLED.load(Ordering::SeqCst)
        || IN_HOOK.with(|c| c.get())
    {
        return orig(hwnd);
    }
    IN_HOOK.with(|c| c.set(true));
    let _dpi = DpiAwareGuard::enter();
    let mut cleanup: Option<DoneHandles> = None;
    if let Some(handles) = do_minimize_before_original(hwnd) {
        cleanup = Some(handles);
    }
    let res = orig(hwnd);
    if let Some(handles) = cleanup {
        start_cleanup(hwnd, false, false, handles);
    }
    IN_HOOK.with(|c| c.set(false));
    res
}

/// # Safety
///
/// Called by the Windows message dispatcher through the MinHook detour. `hwnd` must
/// be a valid window handle; `msg`, `wparam` and `lparam` are as provided by the OS.
unsafe extern "system" fn def_window_proc_hook(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let orig: DefWindowProcWFn = std::mem::transmute(DEF_WINDOW_PROC_ORIG.load(Ordering::SeqCst));
    if !INITIALIZED.load(Ordering::SeqCst)
        || DISABLED.load(Ordering::SeqCst)
        || IN_HOOK.with(|c| c.get())
    {
        return orig(hwnd, msg, wparam, lparam);
    }
    if msg == WM_SYSCOMMAND {
        let sc = (wparam & 0xFFF0) as u32;
        if sc == SC_MINIMIZE {
            IN_HOOK.with(|c| c.set(true));
            let _dpi = DpiAwareGuard::enter();
            let mut cleanup: Option<DoneHandles> = None;
            if let Some(handles) = do_minimize_before_original(hwnd) {
                cleanup = Some(handles);
            }
            let res = orig(hwnd, msg, wparam, lparam);
            if let Some(handles) = cleanup {
                start_cleanup(hwnd, false, false, handles);
            }
            IN_HOOK.with(|c| c.set(false));
            return res;
        } else if sc == SC_RESTORE && IsIconic(hwnd) != 0 {
            IN_HOOK.with(|c| c.set(true));
            let _dpi = DpiAwareGuard::enter();
            if let Some(we_cloaked) = do_restore_before_original(hwnd) {
                let res = orig(hwnd, msg, wparam, lparam);
                if let Some(handles) = finish_restore_event(hwnd, we_cloaked) {
                    start_cleanup(hwnd, true, we_cloaked, handles);
                }
                IN_HOOK.with(|c| c.set(false));
                return res;
            }
            IN_HOOK.with(|c| c.set(false));
        }
    }
    orig(hwnd, msg, wparam, lparam)
}

// ---------------------------------------------------------------------------
// Initialization
// ---------------------------------------------------------------------------

/// # Safety
///
/// No caller preconditions; performs internal DLL initialization only.
unsafe fn install_hooks() -> bool {
    let user32 = GetModuleHandleW(wide("user32.dll").as_ptr());
    if user32.is_null() {
        return false;
    }
    let mut hooks: Vec<(&str, *mut c_void, *mut c_void, *mut AtomicPtr<c_void>)> = Vec::new();
    // GetProcAddress returns FARPROC; names need NUL-terminated bytes.
    let get = |name: &str| -> Option<*mut c_void> {
        let cname = format!("{name}\0");
        let p = GetProcAddress(user32, cname.as_ptr());
        p.map(|f| f as *const () as *mut c_void)
    };
    let sw = get("ShowWindow");
    let swa = get("ShowWindowAsync");
    let swp = get("SetWindowPlacement");
    let dwp = get("DefWindowProcW");
    let cw = get("CloseWindow");
    let mut ok = true;
    macro_rules! hook_one {
        ($addr:expr, $detour:expr, $orig:ident) => {
            if let Some(a) = $addr {
                match minhook::MinHook::create_hook(a, $detour as *const () as *mut c_void) {
                    Ok(orig) => {
                        $orig.store(orig as *mut c_void, Ordering::SeqCst);
                    }
                    Err(_) => {
                        ok = false;
                    }
                }
            }
        };
    }
    hook_one!(sw, show_window_hook, SHOW_WINDOW_ORIG);
    hook_one!(swa, show_window_async_hook, SHOW_WINDOW_ASYNC_ORIG);
    hook_one!(swp, set_window_placement_hook, SET_WINDOW_PLACEMENT_ORIG);
    hook_one!(dwp, def_window_proc_hook, DEF_WINDOW_PROC_ORIG);
    hook_one!(cw, close_window_hook, CLOSE_WINDOW_ORIG);
    let _ = &mut hooks;
    if minhook::MinHook::enable_all_hooks().is_err() {
        ok = false;
    }
    ok
}

/// # Safety
///
/// Called as a thread start routine via `CreateThread`; `_param` is ignored.
unsafe extern "system" fn init_thread(_param: *mut c_void) -> u32 {
    // Give the loader a moment to finish DllMain/loader lock.
    Sleep(30);
    let class_w = wide("LumenDockDaemonWnd");
    let title_w = wide("LumenDockDaemon");
    let msg = RegisterWindowMessageW(wide("LumenDockHookEvent").as_ptr());
    if msg == 0 {
        return 0;
    }
    let mut hooks_installed = false;
    // Keep running: reconnect if the daemon restarts (re-injecting an already-loaded DLL does not
    // call DllMain again, so this loop is the only way to bind the hook to a new daemon window).
    loop {
        let daemon = FindWindowW(class_w.as_ptr(), title_w.as_ptr());
        if daemon.is_null() {
            // Daemon is gone: let all hooks fast-path to the original until a new daemon appears.
            DAEMON_HWND.store(0, Ordering::SeqCst);
            Sleep(300);
            continue;
        }
        let current = DAEMON_HWND.load(Ordering::SeqCst);
        if current != daemon as isize {
            let mut pid = 0u32;
            let _ = GetWindowThreadProcessId(daemon, &mut pid);
            let proc = if pid != 0 {
                OpenProcess(SYNCHRONIZE, 0, pid)
            } else {
                std::ptr::null_mut()
            };
            if proc.is_null() {
                Sleep(300);
                continue;
            }
            if current != 0 {
                // New daemon: named section/event sequences restart from 1.
                SEQ.store(1, Ordering::Relaxed);
            }
            // Note: the previous DAEMON_PROC handle is not closed because in-flight cleanup
            // threads may still be waiting on it; a stale handle is reclaimed at process exit.
            DAEMON_PROC.store(proc as isize, Ordering::SeqCst);
            HOOK_MSG.store(msg, Ordering::SeqCst);
            DAEMON_HWND.store(daemon as isize, Ordering::SeqCst);
        }
        if !hooks_installed {
            let ok = install_hooks();
            INITIALIZED.store(ok, Ordering::SeqCst);
            hooks_installed = ok;
        }
        Sleep(300);
    }
}

/// # Safety
///
/// Called by the Windows loader with the module instance handle, reason, and reserved pointer.
/// The function only passes `hinst` to `DisableThreadLibraryCalls` and spawns the init thread.
#[no_mangle]
pub unsafe extern "system" fn DllMain(
    hinst: *mut c_void,
    reason: u32,
    _reserved: *mut c_void,
) -> Bool {
    if reason == DLL_PROCESS_ATTACH {
        DisableThreadLibraryCalls(hinst);
        let _ = CreateThread(
            std::ptr::null(),
            0,
            Some(init_thread),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
        );
    }
    1
}
