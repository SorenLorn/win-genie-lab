//! P1 prototype daemon: hidden message window, shared-memory snapshot intake,
//! worker queue, simple target selection, software genie rendering.
#![allow(non_snake_case)]

use crate::capture;
use crate::render::{self, FrameSource, RenderOptions};
use crate::win;
use lumen_protocol::{
    done_event_name, first_frame_event_name, mapped_event_name, snapshot_section_name,
    uncloak_event_name, uncloaked_event_name, HookEvent, RectI32, SnapshotHeader,
    EVENT_KIND_RESTORE_BEGIN, EVENT_MAGIC, FLAG_WE_CLOAKED, MAX_SNAPSHOT_PIXELS, PROTOCOL_VERSION,
    SNAPSHOT_HEADER_SIZE, SNAPSHOT_MAGIC,
};
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ,
};
use windows_sys::Win32::System::Threading::{
    OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    FindWindowW, GetCursorPos, GetMessageW, LoadIconW, PostMessageW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, TrackPopupMenu, TranslateMessage,
    EVENT_SYSTEM_FOREGROUND, MF_STRING, MSG, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_NULL, WM_RBUTTONUP,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

const DAEMON_CLASS: &str = "LumenDockDaemonWnd";
const DAEMON_TITLE: &str = "LumenDockDaemon";

static HOOK_EVENT_MSG: AtomicU32 = AtomicU32::new(0);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
/// Sender for `(pid, seq)` hook events delivered from the daemon window procedure.
type EventSender = mpsc::Sender<(u32, u32)>;
static EVENT_SENDER: OnceLock<Mutex<Option<EventSender>>> = OnceLock::new();

/// Notification-area icon id for this process.
const TRAY_ICON_UID: u32 = 1;
/// Private window message used as the tray icon callback (`WM_APP + 1`).
const TRAY_CALLBACK_MSG: u32 = 0x8001;
/// Context-menu command id for exiting the daemon.
const TRAY_CMD_EXIT: usize = 1;
/// Resource ID of the application icon embedded from `assets/logo/genie.ico`
/// by `build.rs` (see `crates/daemon/icon.rc`).
const APP_ICON_RESOURCE_ID: usize = 1;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Win32 `MAKEINTRESOURCEW(APP_ICON_RESOURCE_ID)` idiom: a low-word resource
/// ID cast to a string pointer. Clippy's `manual_dangling_ptr` does not apply
/// to Win32 resource identifiers.
#[allow(clippy::manual_dangling_ptr)]
fn app_icon_resource_name() -> *const u16 {
    APP_ICON_RESOURCE_ID as *const u16
}

/// True when the Windows user UI language is Chinese (Simplified or Traditional).
fn system_ui_is_chinese() -> bool {
    let lang = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    (lang & 0x03FF) == 0x04
}

/// Builds the `NOTIFYICONDATAW` for the tray icon (embedded `genie.ico`).
///
/// # Safety
///
/// `hwnd` must be a valid window handle owned by the current process.
unsafe fn tray_notify_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let hinst = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
    let hicon = LoadIconW(hinst, app_icon_resource_name());
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_UID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = TRAY_CALLBACK_MSG;
    nid.hIcon = hicon;
    for (slot, ch) in nid.szTip.iter_mut().zip("Lumen Dock".encode_utf16()) {
        *slot = ch;
    }
    nid
}

/// Adds or refreshes the notification-area icon.
///
/// # Safety
///
/// `hwnd` must be a valid window handle owned by the current process.
unsafe fn tray_add(hwnd: HWND) -> bool {
    let nid = tray_notify_data(hwnd);
    if Shell_NotifyIconW(NIM_ADD, &nid) != 0 {
        return true;
    }
    // If the icon entry still exists (for example a `TaskbarCreated` notification
    // without an actual Explorer restart), refresh it with NIM_MODIFY instead.
    Shell_NotifyIconW(NIM_MODIFY, &nid) != 0
}

/// Removes the notification-area icon (safe to call when absent).
///
/// # Safety
///
/// `hwnd` must be a valid window handle owned by the current process.
unsafe fn tray_remove(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_UID;
    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
}

/// Shows the tray context menu at the cursor; "退出 Lumen Dock" closes `hwnd`.
///
/// # Safety
///
/// `hwnd` must be a valid window handle owned by the current process.
unsafe fn tray_show_menu(hwnd: HWND) {
    let hmenu = CreatePopupMenu();
    if hmenu.is_null() {
        return;
    }
    let label = wide(if system_ui_is_chinese() {
        "退出 Lumen Dock"
    } else {
        "Exit Lumen Dock"
    });
    let _ = AppendMenuW(hmenu, MF_STRING, TRAY_CMD_EXIT, label.as_ptr());
    let mut pt = POINT { x: 0, y: 0 };
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        hmenu,
        TPM_RIGHTBUTTON | TPM_RETURNCMD,
        pt.x,
        pt.y,
        0,
        hwnd,
        std::ptr::null(),
    );
    let _ = DestroyMenu(hmenu);
    let _ = PostMessageW(hwnd, WM_NULL, 0, 0);
    if cmd == TRAY_CMD_EXIT as i32 {
        let _ = PostMessageW(hwnd, WM_CLOSE, 0, 0);
    }
}

struct AutoInjectTask {
    hwnd: isize,
    prewarm: bool,
}

static AUTO_INJECT_TX: OnceLock<Mutex<Option<mpsc::Sender<AutoInjectTask>>>> = OnceLock::new();

fn is_shell_surface_class(class: &str) -> bool {
    matches!(
        class,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "ApplicationManager_DesktopShellWindow"
    )
}

fn send_auto_task(hwnd: isize, prewarm: bool) {
    if hwnd == 0 {
        return;
    }
    if let Some(lock) = AUTO_INJECT_TX.get() {
        if let Ok(guard) = lock.lock() {
            if let Some(tx) = guard.as_ref() {
                let _ = tx.send(AutoInjectTask { hwnd, prewarm });
            }
        }
    }
}

/// # Safety
///
/// Called by the WinEvent dispatcher for foreground-window changes. `hwnd` is
/// supplied by the OS and only forwarded to the auto-inject worker.
unsafe extern "system" fn foreground_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if event == EVENT_SYSTEM_FOREGROUND && !hwnd.is_null() {
        send_auto_task(hwnd as isize, true);
    }
}

/// Best-effort pre-warm of the UIA taskbar target cache for `hwnd`, so the first
/// minimize/restore after a foreground change can animate without a cold-miss skip.
fn prewarm_target(hwnd: isize) {
    let hw = hwnd as usize as HWND;
    if !win::is_window(hw)
        || !win::is_window_visible(hw)
        || win::is_window_iconic(hw)
        || win::is_tool_window(hw)
    {
        return;
    }
    let pid = win::get_window_pid(hw);
    if pid == 0 {
        return;
    }
    let create_time = win::get_process_creation_time(pid).unwrap_or(0);
    if create_time == 0 {
        return;
    }
    let Some(rect) = win::get_extended_frame_rect(hw).or_else(|| win::get_window_rect(hw)) else {
        return;
    };
    if !rect.is_valid() {
        return;
    }
    let Some(tb) = win::find_taskbar_for_rect(rect) else {
        return;
    };
    let Some(tb_rect) = win::get_window_rect(tb) else {
        return;
    };
    if cache_get(hwnd, pid, create_time, tb as isize, tb_rect, now_ms()).is_some() {
        return;
    }
    crate::uia_scheduler::request_lookup(
        hwnd as usize as u64,
        tb as usize as u64,
        tb_rect,
        rect,
        pid,
        create_time,
    );
}

fn spawn_auto_inject_worker(dll: String) -> Option<mpsc::Sender<AutoInjectTask>> {
    let (tx, rx) = mpsc::channel::<AutoInjectTask>();
    std::thread::Builder::new()
        .name("lumen-auto-inject".into())
        .spawn(move || {
            let mut injected: HashMap<u32, u64> = HashMap::new();
            let mut failed_until: HashMap<u32, Instant> = HashMap::new();
            while let Ok(task) = rx.recv() {
                let hw = task.hwnd as usize as HWND;
                if !win::is_window(hw) || is_shell_surface_class(&win::get_window_class(hw)) {
                    continue;
                }
                let pid = win::get_window_pid(hw);
                if pid == 0 || pid == std::process::id() {
                    continue;
                }
                let create_time = win::get_process_creation_time(pid).unwrap_or(0);
                if injected.get(&pid).copied() != Some(create_time) {
                    let now = Instant::now();
                    let cooling = failed_until.get(&pid).is_some_and(|until| *until > now);
                    if !cooling {
                        match win::inject_dll(pid, &dll) {
                            Ok(()) => {
                                injected.insert(pid, create_time);
                                println!("AUTO_INJECTED pid={pid} hwnd=0x{:X}", hw as usize);
                                let _ = std::io::stdout().flush();
                            }
                            Err(e) => {
                                failed_until.insert(pid, now + Duration::from_secs(15));
                                eprintln!("AUTO_INJECT_FAIL pid={pid}: {e}");
                            }
                        }
                    }
                }
                if task.prewarm {
                    prewarm_target(task.hwnd);
                }
            }
        })
        .ok()?;
    Some(tx)
}

/// # Safety
///
/// Called by the Windows message dispatcher for the daemon's hidden window.
/// `hwnd` is the window handle; `msg`, `wparam` and `lparam` are as provided by
/// the OS and are only forwarded to `DefWindowProcW` or used as event payloads.
unsafe extern "system" fn daemon_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let hook_msg = HOOK_EVENT_MSG.load(Ordering::Relaxed);
    if hook_msg != 0 && msg == hook_msg {
        let seq = wparam as u32;
        let pid = lparam as u32;
        if let Some(lock) = EVENT_SENDER.get() {
            if let Ok(guard) = lock.lock() {
                if let Some(tx) = guard.as_ref() {
                    let _ = tx.send((pid, seq));
                }
            }
        }
        return 0;
    }
    let taskbar_created = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
    if taskbar_created != 0 && msg == taskbar_created {
        // Explorer restarted: re-add the notification-area icon.
        if tray_add(hwnd) {
            println!("TRAY_ICON_REFRESH");
        } else {
            eprintln!("TRAY_ICON_REFRESH_FAIL");
        }
        return 0;
    }
    if msg == TRAY_CALLBACK_MSG {
        if matches!(lparam as u32, WM_RBUTTONUP | WM_CONTEXTMENU) {
            tray_show_menu(hwnd);
        }
        return 0;
    }
    match msg {
        WM_CLOSE => {
            tray_remove(hwnd);
            PostQuitMessage(0);
            0
        }
        WM_DESTROY => {
            tray_remove(hwnd);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub struct DaemonConfig {
    pub inject_explorer: bool,
    pub inject_pids: Vec<u32>,
    pub auto_inject: bool,
    pub hook_dll: Option<String>,
    pub duration_ms: f64,
    pub tiles: usize,
    pub metrics_path: Option<String>,
    pub g1_gate: bool,
}

fn open_snapshot(pid: u32, seq: u32) -> Result<(SnapshotHeader, Vec<u8>, HookEvent), String> {
    let name = snapshot_section_name(pid, seq);
    let wname = wide(&name);
    // Safety: `wname` is a valid NUL-terminated name; the returned mapping handle
    // and view are null-checked and unmapped/closed on every exit path below.
    unsafe {
        let hmap = OpenFileMappingW(FILE_MAP_READ, 0, wname.as_ptr());
        if hmap.is_null() {
            return Err(format!(
                "OpenFileMappingW({name}) failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let view = MapViewOfFile(hmap, FILE_MAP_READ, 0, 0, 0);
        if view.Value.is_null() {
            CloseHandle(hmap);
            return Err(format!(
                "MapViewOfFile({name}) failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let base = view.Value as *const u8;
        let header = std::ptr::read_unaligned(base as *const SnapshotHeader);
        if header.magic != SNAPSHOT_MAGIC || header.version != PROTOCOL_VERSION {
            UnmapViewOfFile(view);
            CloseHandle(hmap);
            return Err(format!(
                "bad snapshot header magic/version: {:#x}/{}",
                header.magic, header.version
            ));
        }
        let mut pixels = Vec::new();
        if header.width > 0 && header.height > 0 {
            let expected_stride = header.width * 4;
            if header.stride < expected_stride {
                UnmapViewOfFile(view);
                CloseHandle(hmap);
                return Err("bad stride".into());
            }
            let pixels_count = header.width as u64 * header.height as u64;
            if pixels_count > MAX_SNAPSHOT_PIXELS {
                UnmapViewOfFile(view);
                CloseHandle(hmap);
                return Err("snapshot too large".into());
            }
            let len = header.stride as usize * header.height as usize;
            pixels = std::slice::from_raw_parts(base.add(SNAPSHOT_HEADER_SIZE), len).to_vec();
        }
        UnmapViewOfFile(view);
        CloseHandle(hmap);
        let ev = HookEvent {
            magic: EVENT_MAGIC,
            version: PROTOCOL_VERSION,
            kind: header.event_kind,
            flags: header.flags,
            source_pid: header.source_pid,
            source_tid: header.source_tid,
            seq: header.seq,
            reserved: 0,
            hwnd: header.hwnd,
            rect: header.rect,
            raw_rect: header.raw_rect,
            cursor_x: header.cursor_x,
            cursor_y: header.cursor_y,
            dpi: header.dpi,
            width: header.width,
            height: header.height,
            stride: header.stride,
        };
        Ok((header, pixels, ev))
    }
}

fn signal_named_event(name: &str) {
    let w = wide(name);
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, w.as_ptr());
        if !h.is_null() {
            SetEvent(h);
            CloseHandle(h);
        }
    }
}

fn open_named_event(name: &str) -> HANDLE {
    let w = wide(name);
    unsafe { OpenEventW(EVENT_MODIFY_STATE | 0x0010_0000, 0, w.as_ptr()) }
}

const UIA_CACHE_TTL_MS: u64 = 60_000;
const UIA_CACHE_MAX: usize = 64;

#[derive(Clone, Copy)]
struct CacheEntry {
    x: i32,
    pid: u32,
    create_time: u64,
    taskbar_hwnd: isize,
    taskbar_rect: RectI32,
    at_ms: u64,
}

/// Grouped cache-entry fields written by the cursor fast path or an async UIA
/// lookup. Keeps the write sites and `cache_insert_locked` parameter list readable.
#[derive(Clone, Copy)]
pub(crate) struct CacheWrite {
    pub(crate) hwnd: isize,
    pub(crate) x: i32,
    pub(crate) pid: u32,
    pub(crate) create_time: u64,
    pub(crate) taskbar_hwnd: isize,
    pub(crate) taskbar_rect: RectI32,
}

/// Shared monotonic clock: must match the scheduler's timestamps so cache TTL and
/// async result ordering (`cache_put_lookup_result`) are comparable.
fn now_ms() -> u64 {
    crate::uia_scheduler::monotonic_now_ms()
}

fn uia_cache() -> &'static Mutex<HashMap<isize, CacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<isize, CacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cache_entry_valid(
    entry: &CacheEntry,
    pid: u32,
    create_time: u64,
    taskbar_hwnd: isize,
    taskbar_rect: RectI32,
    now: u64,
) -> bool {
    entry.pid == pid
        && entry.create_time == create_time
        && entry.taskbar_hwnd == taskbar_hwnd
        && entry.taskbar_rect == taskbar_rect
        && now.saturating_sub(entry.at_ms) <= UIA_CACHE_TTL_MS
}

fn cache_get(
    hwnd: isize,
    pid: u32,
    create_time: u64,
    taskbar_hwnd: isize,
    taskbar_rect: RectI32,
    now: u64,
) -> Option<i32> {
    let mut cache = uia_cache().lock().ok()?;
    let entry = *cache.get(&hwnd)?;
    if !cache_entry_valid(&entry, pid, create_time, taskbar_hwnd, taskbar_rect, now) {
        cache.remove(&hwnd);
        return None;
    }
    Some(entry.x)
}

fn cache_insert_locked(cache: &mut HashMap<isize, CacheEntry>, write: CacheWrite, at_ms: u64) {
    if !cache.contains_key(&write.hwnd) && cache.len() >= UIA_CACHE_MAX {
        if let Some(oldest) = cache.iter().min_by_key(|(_, e)| e.at_ms).map(|(k, _)| *k) {
            cache.remove(&oldest);
        }
    }
    cache.insert(
        write.hwnd,
        CacheEntry {
            x: write.x,
            pid: write.pid,
            create_time: write.create_time,
            taskbar_hwnd: write.taskbar_hwnd,
            taskbar_rect: write.taskbar_rect,
            at_ms,
        },
    );
}

fn cache_put(
    hwnd: isize,
    x: i32,
    pid: u32,
    create_time: u64,
    taskbar_hwnd: isize,
    taskbar_rect: RectI32,
    now: u64,
) {
    if let Ok(mut cache) = uia_cache().lock() {
        cache_insert_locked(
            &mut cache,
            CacheWrite {
                hwnd,
                x,
                pid,
                create_time,
                taskbar_hwnd,
                taskbar_rect,
            },
            now,
        );
    }
}

/// Async helper result insertion used by the UIA supervisor. Never overwrites a cache
/// entry written after the lookup started (e.g. cursor fast path during query).
pub(crate) fn cache_put_lookup_result(
    write: CacheWrite,
    query_started_at_ms: u64,
    completed_at_ms: u64,
) -> bool {
    let Ok(mut cache) = uia_cache().lock() else {
        return false;
    };
    if let Some(existing) = cache.get(&write.hwnd) {
        // Equal timestamps also count as a newer/competing write (e.g. cursor fast path
        // in the same millisecond); never overwrite it with an older async lookup.
        if existing.at_ms >= query_started_at_ms {
            return false;
        }
    }
    cache_insert_locked(&mut cache, write, completed_at_ms);
    true
}

fn target_for(header: &SnapshotHeader) -> Result<(RectI32, i32, i32), String> {
    let tb = win::find_taskbar_for_rect(header.rect).ok_or_else(|| "no taskbar".to_string())?;
    let tb_rect = win::get_window_rect(tb).ok_or_else(|| "no taskbar rect".to_string())?;
    let mon = win::primary_monitor_rect(tb);
    let dpi_scale = (win::get_window_dpi(tb).max(72) as f32) / 96.0;
    let icon_w = (22.0 * dpi_scale).round().max(12.0) as i32;
    let icon_h = (33.0 * dpi_scale).round().max(16.0) as i32;
    let inside_taskbar = header.cursor_x >= tb_rect.left
        && header.cursor_x <= tb_rect.right
        && header.cursor_y >= tb_rect.top
        && header.cursor_y <= tb_rect.bottom;
    let key = header.hwnd as isize;
    let target_hwnd = header.hwnd as usize as HWND;
    let target_pid = win::get_window_pid(target_hwnd);
    let target_create_time = win::get_process_creation_time(target_pid).unwrap_or(0);
    if target_pid == 0 || target_create_time == 0 {
        return Err("target_identity_unavailable".to_string());
    }
    let target_x = if inside_taskbar {
        // Cursor fast path: the click position on the taskbar is the target; remember it.
        cache_put(
            key,
            header.cursor_x,
            target_pid,
            target_create_time,
            tb as isize,
            tb_rect,
            now_ms(),
        );
        header.cursor_x
    } else {
        match cache_get(
            key,
            target_pid,
            target_create_time,
            tb as isize,
            tb_rect,
            now_ms(),
        ) {
            Some(x) => x,
            None => {
                // No reliable target yet: resolve asynchronously via the isolated UIA
                // helper and fail safely. Never guess the taskbar midpoint; handle_event
                // rolls back cloak and transitions and signals `done` via rollback_event.
                crate::uia_scheduler::request_lookup(
                    header.hwnd,
                    tb as usize as u64,
                    tb_rect,
                    header.rect,
                    target_pid,
                    target_create_time,
                );
                return Err("target_unresolved".to_string());
            }
        }
    };
    let tb_cx = tb_rect.center_x();
    let tb_cy = tb_rect.center_y();
    let mon_cx = mon.center_x();
    let mon_cy = mon.center_y();
    let width_is_horizontal = tb_rect.width() >= tb_rect.height();
    let (tx, ty) = if width_is_horizontal {
        if tb_cy >= mon_cy {
            (target_x, tb_rect.top)
        } else {
            (target_x, tb_rect.bottom - icon_h)
        }
    } else if tb_cx >= mon_cx {
        (tb_rect.left, tb_rect.center_y())
    } else {
        (tb_rect.right - icon_w, tb_rect.center_y())
    };
    let target = if width_is_horizontal {
        RectI32::new(tx - icon_w / 2, ty, tx + icon_w / 2, ty + icon_h)
    } else {
        RectI32::new(tx, ty - icon_h / 2, tx + icon_w, ty + icon_h / 2)
    };
    Ok((target, icon_w, icon_h))
}

fn append_metrics(path: &Option<String>, line: &str) {
    if let Some(p) = path {
        let new_file = !std::path::Path::new(p).exists();
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
            if new_file {
                let _ = writeln!(
                    f,
                    "time,seq,kind,hwnd,pid,capture_ms,setup_ms,total_ms,first_frame_ms,frames_req,frames_pres,frames_deg,render_p50,render_p95,render_max,interval_p50,interval_p95,interval_max,dropped,canvas_w,canvas_h,ok,note,steady_n,first_raster_ms,first_submit_ms,first_dwmflush_ms,first_total_ms,steady_raster_p50,steady_raster_p95,steady_raster_max,steady_submit_p50,steady_submit_p95,steady_submit_max,steady_frame_p50,steady_frame_p95,steady_frame_max,steady_int_p50,steady_int_p95,steady_int_max"
                );
            }
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Failure cleanup for an event that will not be rendered: clears DWM cloak via the
/// window-owning Hook (cross-process DWMWA_CLOAK is denied), resets forced transition
/// disabling and signals `done` so the Hook's cleanup thread can release its resources.
fn rollback_event(hwnd: HWND, pid: u32, seq: u32, we_cloaked: bool) {
    if we_cloaked {
        signal_named_event(&uncloak_event_name(pid, seq));
        let ack = open_named_event(&uncloaked_event_name(pid, seq));
        if !ack.is_null() {
            unsafe {
                WaitForSingleObject(ack, 150);
                CloseHandle(ack);
            }
        }
    }
    win::set_transitions_disabled(hwnd, false);
    signal_named_event(&done_event_name(pid, seq));
}

fn handle_event(pid: u32, seq: u32, cfg: &DaemonConfig) {
    let t_event = Instant::now();
    let now_iso = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (mut header, pixels, ev) = match open_snapshot(pid, seq) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[worker] open_snapshot({pid},{seq}) failed: {e}");
            append_metrics(
                &cfg.metrics_path,
                &format!("{now_iso},{seq},0,0,{pid},0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,{e}"),
            );
            return;
        }
    };
    // Signal that the snapshot section has been consumed (Hook can close it).
    signal_named_event(&mapped_event_name(pid, seq));
    let hwnd = header.hwnd as HWND;
    if hwnd.is_null() || !win::is_window(hwnd) {
        eprintln!("[worker] invalid hwnd {:#x} seq={seq}", header.hwnd);
        signal_named_event(&done_event_name(pid, seq));
        append_metrics(
            &cfg.metrics_path,
            &format!(
                "{now_iso},{seq},{},0,{pid},0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,invalid_hwnd",
                header.event_kind
            ),
        );
        return;
    }
    let is_restore = ev.kind == EVENT_KIND_RESTORE_BEGIN;
    let we_cloaked = (ev.flags & FLAG_WE_CLOAKED) != 0;

    let mut capture_ms = 0.0f64;
    let source: FrameSource;
    if is_restore {
        // For restore the Hook has already restored the target while cloaked (or app-cloaked).
        // ShowWindowAsync may still be queued in the target thread; wait briefly for non-iconic.
        let wait_t0 = Instant::now();
        while win::is_window_iconic(hwnd) && wait_t0.elapsed().as_millis() < 300 {
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        if let Some(ext) = win::get_extended_frame_rect(hwnd) {
            header.rect = ext;
        }
        if let Some(raw) = win::get_window_rect(hwnd) {
            header.raw_rect = raw;
        }
        // Capture from daemon thread (target UI thread should be idle/processing restore).
        let tc = Instant::now();
        match capture::capture_window_auto(hwnd) {
            Ok(snap) => {
                capture_ms = tc.elapsed().as_secs_f64() * 1000.0;
                if !snap.success {
                    eprintln!("[worker] restore capture failed (PrintWindow=0) seq={seq}");
                }
                source = FrameSource::from_snapshot(snap);
            }
            Err(e) => {
                eprintln!("[worker] restore capture error: {e}");
                rollback_event(hwnd, pid, seq, we_cloaked);
                append_metrics(&cfg.metrics_path, &format!("{now_iso},{seq},{},0,{pid},0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,capture_fail:{e}", ev.kind));
                return;
            }
        }
    } else {
        let header_rect = header.rect;
        let stride = header.stride;
        let w = header.width;
        let h = header.height;
        source = FrameSource {
            width: w,
            height: h,
            stride,
            pixels,
            rect: header_rect,
        };
    }
    if !source.rect.is_valid() || source.width == 0 || source.height == 0 {
        eprintln!("[worker] empty snapshot for seq={seq}");
        rollback_event(hwnd, pid, seq, we_cloaked);
        append_metrics(
            &cfg.metrics_path,
            &format!(
                "{now_iso},{seq},{},0,{pid},0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,empty_snapshot",
                ev.kind
            ),
        );
        return;
    }
    let (target_rect, _tw, _th) = match target_for(&header) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("[worker] target_for failed: {e}");
            rollback_event(hwnd, pid, seq, we_cloaked);
            append_metrics(&cfg.metrics_path, &format!("{now_iso},{seq},{},0,{pid},{capture_ms:.2},0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,target_fail:{e}", ev.kind));
            return;
        }
    };
    let mon_union = win::monitor_union_for_rect(source.rect);
    let ff_event = open_named_event(&first_frame_event_name(pid, seq));
    let done_event = open_named_event(&done_event_name(pid, seq));
    let uncloak_event = open_named_event(&uncloak_event_name(pid, seq));
    let uncloaked_event = open_named_event(&uncloaked_event_name(pid, seq));

    let opts = RenderOptions {
        hwnd,
        target_rect,
        is_restore,
        we_cloaked,
        duration_ms: cfg.duration_ms,
        tile_count: cfg.tiles,
        dpi_scale: header.dpi.max(72) as f32 / 96.0,
        monitor_union: mon_union,
        restore_transitions: true,
        first_frame_event: if ff_event.is_null() {
            None
        } else {
            Some(ff_event)
        },
        done_event: if done_event.is_null() {
            None
        } else {
            Some(done_event)
        },
        uncloak_event: if uncloak_event.is_null() {
            None
        } else {
            Some(uncloak_event)
        },
        uncloaked_event: if uncloaked_event.is_null() {
            None
        } else {
            Some(uncloaked_event)
        },
    };
    let res = render::render_genie(&source, &opts);
    if !ff_event.is_null() {
        unsafe {
            CloseHandle(ff_event);
        }
    }
    if !done_event.is_null() {
        unsafe {
            CloseHandle(done_event);
        }
    }
    if !uncloak_event.is_null() {
        unsafe {
            CloseHandle(uncloak_event);
        }
    }
    if !uncloaked_event.is_null() {
        unsafe {
            CloseHandle(uncloaked_event);
        }
    }
    let worker_total = t_event.elapsed().as_secs_f64() * 1000.0;
    match res {
        Ok(m) => {
            println!(
                "ANIM seq={seq} kind={} hwnd=0x{:X} pid={pid} target_x={} win={:?} target={:?} worker_total_ms={worker_total:.2} capture_ms={capture_ms:.2} setup_ms={:.2} first_frame_ms={:.2} total_ms={:.2} frames={}/{} deg={} render_p50={:.2} render_p95={:.2} render_max={:.2} int_p50={:.2} int_p95={:.2} int_max={:.2} dropped={} canvas={}x{} steady_n={} first_raster={:.2} first_submit={:.2} first_dwmflush={:.2} first_total={:.2} steady_raster_p50={:.2} steady_raster_p95={:.2} steady_raster_max={:.2} steady_submit_p50={:.2} steady_submit_p95={:.2} steady_submit_max={:.2} steady_frame_p50={:.2} steady_frame_p95={:.2} steady_frame_max={:.2} steady_int_p50={:.2} steady_int_p95={:.2} steady_int_max={:.2}",
                if is_restore { "restore" } else { "minimize" },
                header.hwnd,
                target_rect.center_x(),
                source.rect,
                target_rect,
                m.setup_ms,
                m.first_frame_ms,
                m.total_ms,
                m.frames_presented,
                m.frames_requested,
                m.degenerate_frames,
                m.render_ms_p50,
                m.render_ms_p95,
                m.render_ms_max,
                m.interval_ms_p50,
                m.interval_ms_p95,
                m.interval_ms_max,
                m.dropped_frames,
                m.canvas_w,
                m.canvas_h,
                m.steady_frames,
                m.first_frame_raster_ms,
                m.first_frame_submit_ms,
                m.first_frame_dwmflush_ms,
                m.first_frame_total_ms,
                m.steady_raster_ms_p50,
                m.steady_raster_ms_p95,
                m.steady_raster_ms_max,
                m.steady_submit_ms_p50,
                m.steady_submit_ms_p95,
                m.steady_submit_ms_max,
                m.steady_frame_total_ms_p50,
                m.steady_frame_total_ms_p95,
                m.steady_frame_total_ms_max,
                m.steady_interval_ms_p50,
                m.steady_interval_ms_p95,
                m.steady_interval_ms_max
            );
            append_metrics(
                &cfg.metrics_path,
                &format!(
                    "{now_iso},{seq},{},{},{pid},{capture_ms:.2},{:.2},{:.2},{:.2},{},{},{},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{},{},{},1,worker_total={worker_total:.2},{},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2}",
                    if is_restore { 2 } else { 1 },
                    header.hwnd,
                    m.setup_ms,
                    m.total_ms,
                    m.first_frame_ms,
                    m.frames_requested,
                    m.frames_presented,
                    m.degenerate_frames,
                    m.render_ms_p50,
                    m.render_ms_p95,
                    m.render_ms_max,
                    m.interval_ms_p50,
                    m.interval_ms_p95,
                    m.interval_ms_max,
                    m.dropped_frames,
                    m.canvas_w,
                    m.canvas_h,
                    m.steady_frames,
                    m.first_frame_raster_ms,
                    m.first_frame_submit_ms,
                    m.first_frame_dwmflush_ms,
                    m.first_frame_total_ms,
                    m.steady_raster_ms_p50,
                    m.steady_raster_ms_p95,
                    m.steady_raster_ms_max,
                    m.steady_submit_ms_p50,
                    m.steady_submit_ms_p95,
                    m.steady_submit_ms_max,
                    m.steady_frame_total_ms_p50,
                    m.steady_frame_total_ms_p95,
                    m.steady_frame_total_ms_max,
                    m.steady_interval_ms_p50,
                    m.steady_interval_ms_p95,
                    m.steady_interval_ms_max
                ),
            );
        }
        Err(e) => {
            eprintln!("[worker] render error seq={seq}: {e}");
            rollback_event(hwnd, pid, seq, we_cloaked);
            append_metrics(&cfg.metrics_path, &format!("{now_iso},{seq},{},0,{pid},{capture_ms:.2},0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,render_fail:{e}", ev.kind));
        }
    }
}

pub fn run_daemon(cfg: DaemonConfig) -> Result<(), String> {
    win::enable_per_monitor_dpi();
    let (tx, rx) = mpsc::channel::<(u32, u32)>();
    EVENT_SENDER
        .set(Mutex::new(Some(tx)))
        .map_err(|_| "EVENT_SENDER already set".to_string())?;

    // Spawn worker thread that owns all animations sequentially.
    let cfg_arc = Arc::new(cfg);
    let cfg_worker = Arc::clone(&cfg_arc);
    std::thread::Builder::new()
        .name("lumen-anim-worker".into())
        .spawn(move || {
            while let Ok((pid, seq)) = rx.recv() {
                handle_event(pid, seq, &cfg_worker);
            }
        })
        .map_err(|e| format!("spawn worker failed: {e}"))?;

    let hook_msg = unsafe { RegisterWindowMessageW(wide("LumenDockHookEvent").as_ptr()) };
    HOOK_EVENT_MSG.store(hook_msg, Ordering::Relaxed);

    let class_w = wide(DAEMON_CLASS);
    let title_w = wide(DAEMON_TITLE);
    let hinst =
        unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) };
    // App icon embedded from `assets/logo/genie.ico` by `build.rs` (resource ID 1).
    let hicon = unsafe { LoadIconW(hinst, app_icon_resource_name()) };
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(daemon_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: hicon,
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_w.as_ptr(),
    };
    unsafe {
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_w.as_ptr(),
            title_w.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err(format!(
                "CreateWindowExW daemon failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        println!(
            "DAEMON_READY hwnd=0x{:X} pid={} msg={} hook_msg={}",
            hwnd as usize,
            std::process::id(),
            hook_msg,
            hook_msg
        );
        let _ = std::io::stdout().flush();

        // System tray icon (right-click for Exit); TaskbarCreated restores it
        // after an Explorer restart.
        let taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        TASKBAR_CREATED_MSG.store(taskbar_created, Ordering::Relaxed);
        if tray_add(hwnd) {
            println!("TRAY_ICON_OK");
        } else {
            eprintln!("TRAY_ICON_FAIL");
        }
        let _ = std::io::stdout().flush();

        // Optional injections (after the message window exists so the hook DLL can FindWindow).
        let dll = cfg_arc.hook_dll.clone().unwrap_or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| {
                    p.parent()
                        .map(|d| d.join("lumen_hook.dll").to_string_lossy().to_string())
                })
                .unwrap_or_else(|| "lumen_hook.dll".to_string())
        });
        if cfg_arc.inject_explorer {
            if let Some(pid) = win::find_explorer_pid() {
                match win::inject_dll(pid, &dll) {
                    Ok(()) => println!("INJECTED explorer pid={pid} dll={dll}"),
                    Err(e) => eprintln!("INJECT_FAIL explorer pid={pid}: {e}"),
                }
            } else {
                eprintln!("INJECT_FAIL explorer not found");
            }
        }
        for pid in &cfg_arc.inject_pids {
            match win::inject_dll(*pid, &dll) {
                Ok(()) => println!("INJECTED pid={pid} dll={dll}"),
                Err(e) => eprintln!("INJECT_FAIL pid={pid}: {e}"),
            }
        }

        // Optional automatic injection: inject the Hook DLL into the foreground
        // app (and every app that becomes foreground) plus pre-warm its UIA
        // taskbar target cache. Event-driven via WinEvent; no polling.
        let mut auto_inject_hook: HWINEVENTHOOK = std::ptr::null_mut();
        if cfg_arc.auto_inject {
            if let Some(tx) = spawn_auto_inject_worker(dll.clone()) {
                let _ = AUTO_INJECT_TX.set(Mutex::new(Some(tx)));
                auto_inject_hook = SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    std::ptr::null_mut(),
                    Some(foreground_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                if auto_inject_hook.is_null() {
                    eprintln!("AUTO_INJECT_HOOK_FAIL");
                } else {
                    println!("AUTO_INJECT_READY");
                    let fg = win::get_foreground_window();
                    if !fg.is_null() {
                        send_auto_task(fg as isize, true);
                    }
                }
            } else {
                eprintln!("AUTO_INJECT_WORKER_FAIL");
            }
        }
        let _ = std::io::stdout().flush();

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if !auto_inject_hook.is_null() {
            UnhookWinEvent(auto_inject_hook);
        }
        tray_remove(hwnd);
    }
    crate::uia_scheduler::shutdown();
    Ok(())
}

pub fn cmd_probe() -> Result<(), String> {
    win::enable_per_monitor_dpi();
    let vs = win::virtual_screen_rect();
    println!("virtual_screen={:?}", vs);
    if let Some(tb) = win::find_taskbar() {
        let rc = win::get_window_rect(tb);
        let (pid, tid) = win::get_window_pid_tid(tb);
        println!(
            "taskbar=0x{:X} pid={pid} tid={tid} class={} rect={:?}",
            tb as usize,
            win::get_window_class(tb),
            rc
        );
    } else {
        println!("taskbar=NOT_FOUND");
    }
    for sec in win::find_secondary_taskbars() {
        let rc = win::get_window_rect(sec);
        let (pid, tid) = win::get_window_pid_tid(sec);
        println!(
            "secondary_taskbar=0x{:X} pid={pid} tid={tid} rect={:?}",
            sec as usize, rc
        );
    }
    let (cx, cy) = win::get_cursor_pos();
    println!(
        "cursor=({cx},{cy}) refresh_hz={:.2}",
        win::composition_refresh_hz()
    );
    if !win::get_foreground_window().is_null() {
        let fg = win::get_foreground_window();
        let (pid, tid) = win::get_window_pid_tid(fg);
        println!(
            "foreground=0x{:X} pid={pid} tid={tid} class={} title={:?} rect={:?} dpi={}",
            fg as usize,
            win::get_window_class(fg),
            win::get_window_title(fg),
            win::get_window_rect(fg),
            win::get_window_dpi(fg)
        );
    }
    if let Some(pid) = win::find_explorer_pid() {
        println!("explorer_pid={pid} path={:?}", win::process_image_path(pid));
    }
    // OS version via RtlGetVersion. Safety: `ntdll` and the resolved `RtlGetVersion`
    // pointer are validated before the transmuted call; the `OsVer` buffer is
    // zero-initialized and sized by the struct definition.
    unsafe {
        let ntdll =
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(wide("ntdll.dll").as_ptr());
        if !ntdll.is_null() {
            if let Some(p) = windows_sys::Win32::System::LibraryLoader::GetProcAddress(
                ntdll,
                c"RtlGetVersion".as_ptr() as *const u8,
            ) {
                #[repr(C)]
                struct OsVer {
                    size: u32,
                    major: u32,
                    minor: u32,
                    build: u32,
                    platform: u32,
                    csd: [u16; 128],
                }
                let mut v: OsVer = std::mem::zeroed();
                v.size = std::mem::size_of::<OsVer>() as u32;
                let f: unsafe extern "system" fn(*mut OsVer) -> i32 = std::mem::transmute(p);
                let st = f(&mut v);
                println!(
                    "os_version major={} minor={} build={} status={st}",
                    v.major, v.minor, v.build
                );
            }
        }
    }
    Ok(())
}

pub fn cmd_inject(
    pid: Option<u32>,
    explorer: bool,
    foreground: bool,
    dll: &str,
) -> Result<(), String> {
    if explorer {
        let p = win::find_explorer_pid().ok_or_else(|| "explorer not found".to_string())?;
        win::inject_dll(p, dll)?;
        println!("INJECTED explorer pid={p}");
    }
    if foreground {
        let fg = win::get_foreground_window();
        let p = win::get_window_pid(fg);
        win::inject_dll(p, dll)?;
        println!("INJECTED foreground pid={p} hwnd=0x{:X}", fg as usize);
    }
    if let Some(p) = pid {
        win::inject_dll(p, dll)?;
        println!("INJECTED pid={p}");
    }
    Ok(())
}

fn hwnd_from_args(
    hwnd_hex: Option<&str>,
    title: Option<&str>,
    class: Option<&str>,
) -> Result<HWND, String> {
    if let Some(h) = hwnd_hex {
        let h = h.trim();
        let val = if let Some(rest) = h.strip_prefix("0x").or_else(|| h.strip_prefix("0X")) {
            usize::from_str_radix(rest, 16)
        } else {
            h.parse::<usize>()
        }
        .map_err(|e| format!("bad hwnd: {e}"))?;
        let hwnd = val as HWND;
        if hwnd.is_null() || !win::is_window(hwnd) {
            return Err("hwnd invalid".into());
        }
        return Ok(hwnd);
    }
    let tw = title.map(wide);
    let cw = class.map(wide);
    let h = unsafe {
        FindWindowW(
            cw.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null()),
            tw.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null()),
        )
    };
    if h.is_null() {
        Err("window not found".into())
    } else {
        Ok(h)
    }
}

fn run_helper_diag(
    mode: &str,
    hwnd_hex: Option<&str>,
    title: Option<&str>,
    class: Option<&str>,
) -> Result<(), String> {
    let helper = crate::uia_scheduler::helper_executable_path()?;
    let mut cmd = std::process::Command::new(&helper);
    cmd.arg(mode);
    if let Some(h) = hwnd_hex {
        cmd.arg("--hwnd").arg(h);
    }
    if let Some(t) = title {
        cmd.arg("--title").arg(t);
    }
    if let Some(c) = class {
        cmd.arg("--class").arg(c);
    }
    let status = cmd
        .status()
        .map_err(|e| format!("spawn UIA helper ({mode}) failed: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("UIA helper ({mode}) exited with {status}"))
    }
}

pub fn cmd_uia_test(
    hwnd_hex: Option<&str>,
    title: Option<&str>,
    class: Option<&str>,
) -> Result<(), String> {
    run_helper_diag("uia-test", hwnd_hex, title, class)
}

pub fn cmd_capture_test(
    hwnd_hex: Option<&str>,
    title: Option<&str>,
    class: Option<&str>,
    iters: usize,
    out: Option<&str>,
) -> Result<(), String> {
    win::enable_per_monitor_dpi();
    let hwnd = hwnd_from_args(hwnd_hex, title, class)?;
    println!(
        "TARGET hwnd=0x{:X} class={} title={:?} rect={:?} ext={:?}",
        hwnd as usize,
        win::get_window_class(hwnd),
        win::get_window_title(hwnd),
        win::get_window_rect(hwnd),
        win::get_extended_frame_rect(hwnd)
    );
    let mut times = Vec::new();
    let mut ok_count = 0usize;
    let mut last = None;
    for i in 0..iters {
        match capture::capture_window_auto(hwnd) {
            Ok(s) => {
                let ok = s.success;
                if ok {
                    ok_count += 1;
                }
                times.push(s.capture_ms);
                if i == 0 || out.is_some() {
                    println!(
                        "CAPTURE iter={i} ok={} {}x{} forced_opaque={} ms={:.2}",
                        s.success, s.width, s.height, s.alpha_forced_opaque, s.capture_ms
                    );
                }
                last = Some(s);
            }
            Err(e) => {
                println!("CAPTURE iter={i} ERR={e}");
            }
        }
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if !times.is_empty() {
        let avg = times.iter().sum::<f64>() / times.len() as f64;
        let p95 = times[((times.len() - 1) as f64 * 0.95).round() as usize];
        let max = *times.last().unwrap();
        println!("CAPTURE_SUMMARY iters={iters} ok={ok_count} avg_ms={avg:.2} p50_ms={:.2} p95_ms={p95:.2} max_ms={max:.2}", times[times.len()/2]);
    }
    if let (Some(s), Some(path)) = (last, out) {
        capture::save_bmp(&s, path).map_err(|e| format!("save_bmp: {e}"))?;
        println!("SAVED {path} {}x{}", s.width, s.height);
    }
    Ok(())
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    const PID: u32 = 1234;
    const CT: u64 = 0x1122_3344_5566_7788;

    #[test]
    fn cache_entry_valid_checks_layout_pid_identity_and_ttl() {
        let rect = RectI32::new(0, 1032, 1920, 1080);
        let e = CacheEntry {
            x: 693,
            pid: PID,
            create_time: CT,
            taskbar_hwnd: 0x100,
            taskbar_rect: rect,
            at_ms: 1_000,
        };
        // Valid at insertion and at the TTL boundary.
        assert!(cache_entry_valid(&e, PID, CT, 0x100, rect, 1_000));
        assert!(cache_entry_valid(
            &e,
            PID,
            CT,
            0x100,
            rect,
            1_000 + UIA_CACHE_TTL_MS
        ));
        // Expired one ms after TTL.
        assert!(!cache_entry_valid(
            &e,
            PID,
            CT,
            0x100,
            rect,
            1_000 + UIA_CACHE_TTL_MS + 1
        ));
        // Taskbar HWND changed (e.g. Explorer restarted).
        assert!(!cache_entry_valid(&e, PID, CT, 0x200, rect, 1_000));
        // Taskbar rect changed (resolution / alignment / docking change).
        let moved = RectI32::new(0, 1000, 1920, 1048);
        assert!(!cache_entry_valid(&e, PID, CT, 0x100, moved, 1_000));
        // Target PID or process creation time changed (HWND reused / app restarted).
        assert!(!cache_entry_valid(&e, PID + 1, CT, 0x100, rect, 1_000));
        assert!(!cache_entry_valid(&e, PID, CT + 1, 0x100, rect, 1_000));
    }

    #[test]
    fn cache_put_is_bounded_and_cache_get_invalidates() {
        let base = 0x7fff_ff00isize;
        let layout_hwnd = 0x7ffe_0001isize;
        let rect = RectI32::new(0, 1032, 1920, 1080);
        for i in 0..(UIA_CACHE_MAX + 10) {
            cache_put(
                base + i as isize,
                i as i32,
                PID,
                CT,
                layout_hwnd,
                rect,
                1_000 + i as u64,
            );
        }
        let len = uia_cache().lock().unwrap().len();
        assert!(len <= UIA_CACHE_MAX, "cache grew past bound: {len}");
        let newest = base + (UIA_CACHE_MAX + 9) as isize;
        assert_eq!(
            cache_get(newest, PID, CT, layout_hwnd, rect, 2_000),
            Some((UIA_CACHE_MAX + 9) as i32)
        );
        // Oldest entry was evicted.
        assert_eq!(cache_get(base, PID, CT, layout_hwnd, rect, 2_000), None);

        // Layout changes invalidate (and drop) the entry.
        assert_eq!(cache_get(newest, PID, CT, 0x7ffe_0002, rect, 2_000), None);
        // Reinsert; TTL expiry invalidates.
        cache_put(newest, 693, PID, CT, layout_hwnd, rect, 5_000);
        assert_eq!(
            cache_get(
                newest,
                PID,
                CT,
                layout_hwnd,
                rect,
                5_000 + UIA_CACHE_TTL_MS + 1
            ),
            None
        );
        // Reinsert; taskbar rect mismatch invalidates.
        cache_put(newest, 693, PID, CT, layout_hwnd, rect, 9_000);
        let moved = RectI32::new(0, 1000, 1920, 1048);
        assert_eq!(cache_get(newest, PID, CT, layout_hwnd, moved, 9_000), None);
        // Reinsert; PID / creation time mismatch invalidates.
        cache_put(newest, 693, PID, CT, layout_hwnd, rect, 10_000);
        assert_eq!(
            cache_get(newest, PID + 1, CT, layout_hwnd, rect, 10_000),
            None
        );
        cache_put(newest, 693, PID, CT, layout_hwnd, rect, 11_000);
        assert_eq!(
            cache_get(newest, PID, CT + 1, layout_hwnd, rect, 11_000),
            None
        );

        // Cleanup dummy keys.
        if let Ok(mut c) = uia_cache().lock() {
            for i in 0..(UIA_CACHE_MAX + 10) {
                c.remove(&(base + i as isize));
            }
        }
    }

    #[test]
    fn cache_put_lookup_result_does_not_overwrite_newer_entry() {
        let hwnd = 0x7ffd_1234isize;
        let layout_hwnd = 0x7ffd_0001isize;
        let rect = RectI32::new(0, 1032, 1920, 1080);
        let write = |x: i32| CacheWrite {
            hwnd,
            x,
            pid: PID,
            create_time: CT,
            taskbar_hwnd: layout_hwnd,
            taskbar_rect: rect,
        };
        // Pre-existing cache entry written after the query started must win.
        cache_put(hwnd, 500, PID, CT, layout_hwnd, rect, 2_000);
        assert!(!cache_put_lookup_result(write(600), 1_500, 2_500));
        assert_eq!(
            cache_get(hwnd, PID, CT, layout_hwnd, rect, 2_600),
            Some(500)
        );

        // Entry written at the same millisecond as the request start also wins.
        cache_put(hwnd, 550, PID, CT, layout_hwnd, rect, 2_000);
        assert!(!cache_put_lookup_result(write(600), 2_000, 2_500));
        assert_eq!(
            cache_get(hwnd, PID, CT, layout_hwnd, rect, 2_600),
            Some(550)
        );

        // Entry written while the request was queued (after enqueue, before dequeue)
        // must not be overwritten by the older lookup.
        cache_put(hwnd, 580, PID, CT, layout_hwnd, rect, 2_200);
        assert!(!cache_put_lookup_result(write(600), 2_000, 2_500));
        assert_eq!(
            cache_get(hwnd, PID, CT, layout_hwnd, rect, 2_600),
            Some(580)
        );

        // Entry older than the request enqueue can be replaced by the fresh result.
        cache_put(hwnd, 500, PID, CT, layout_hwnd, rect, 1_900);
        assert!(cache_put_lookup_result(write(700), 3_000, 3_500));
        assert_eq!(
            cache_get(hwnd, PID, CT, layout_hwnd, rect, 3_600),
            Some(700)
        );
        if let Ok(mut c) = uia_cache().lock() {
            c.remove(&hwnd);
        }
    }
}
