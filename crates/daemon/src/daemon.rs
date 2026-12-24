//! P1 prototype daemon: hidden message window, shared-memory snapshot intake,
//! worker queue, simple target selection, software genie rendering.
#![allow(non_snake_case)]

use crate::capture;
use crate::render::{self, FrameSource, RenderOptions};
use crate::win;
use lumen_protocol::{
    done_event_name, first_frame_event_name, mapped_event_name, snapshot_section_name,
    uncloak_event_name, uncloaked_event_name,
    HookEvent, RectI32, SnapshotHeader, EVENT_KIND_MINIMIZE_BEGIN, EVENT_KIND_RESTORE_BEGIN,
    EVENT_MAGIC, FLAG_WE_CLOAKED, MAX_SNAPSHOT_PIXELS, PROTOCOL_VERSION, SNAPSHOT_HEADER_SIZE,
    SNAPSHOT_MAGIC,
};
use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Instant;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ,
};
use windows_sys::Win32::System::Threading::{
    OpenEventW, SetEvent, EVENT_MODIFY_STATE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW, GetMessageW, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, TranslateMessage, MSG, WNDCLASSW,
    WM_CLOSE, WM_DESTROY, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

const DAEMON_CLASS: &str = "LumenDockDaemonWnd";
const DAEMON_TITLE: &str = "LumenDockDaemon";

static HOOK_EVENT_MSG: AtomicU32 = AtomicU32::new(0);
static EVENT_SENDER: OnceLock<Mutex<Option<mpsc::Sender<(u32, u32)>>>> = OnceLock::new();

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn daemon_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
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
    match msg {
        WM_CLOSE => {
            PostQuitMessage(0);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub struct DaemonConfig {
    pub inject_explorer: bool,
    pub inject_pids: Vec<u32>,
    pub hook_dll: Option<String>,
    pub duration_ms: f64,
    pub tiles: usize,
    pub metrics_path: Option<String>,
    pub g1_gate: bool,
}

fn open_snapshot(pid: u32, seq: u32) -> Result<(SnapshotHeader, Vec<u8>, HookEvent), String> {
    let name = snapshot_section_name(pid, seq);
    let wname = wide(&name);
    unsafe {
        let hmap = OpenFileMappingW(FILE_MAP_READ, 0, wname.as_ptr());
        if hmap.is_null() {
            return Err(format!("OpenFileMappingW({name}) failed: {}", std::io::Error::last_os_error()));
        }
        let view = MapViewOfFile(hmap, FILE_MAP_READ, 0, 0, 0);
        if view.Value.is_null() {
            CloseHandle(hmap);
            return Err(format!("MapViewOfFile({name}) failed: {}", std::io::Error::last_os_error()));
        }
        let base = view.Value as *const u8;
        let header = std::ptr::read_unaligned(base as *const SnapshotHeader);
        if header.magic != SNAPSHOT_MAGIC || header.version != PROTOCOL_VERSION {
            UnmapViewOfFile(view);
            CloseHandle(hmap);
            return Err(format!("bad snapshot header magic/version: {:#x}/{}", header.magic, header.version));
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
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE | 0x0010_0000, 0, w.as_ptr());
        h
    }
}

fn uia_cache() -> &'static Mutex<HashMap<isize, i32>> {
    static CACHE: OnceLock<Mutex<HashMap<isize, i32>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn uia_inflight() -> &'static Mutex<HashSet<isize>> {
    static SET: OnceLock<Mutex<HashSet<isize>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

fn spawn_uia_lookup(hwnd_raw: u64, tray_raw: isize, mon_right: i32) {
    let key = hwnd_raw as isize;
    if let Ok(mut set) = uia_inflight().lock() {
        if !set.insert(key) { return; }
    }
    std::thread::spawn(move || {
        let hwnd = hwnd_raw as HWND;
        let tray = tray_raw as HWND;
        let res = crate::uia::lookup_taskbar_button(tray, hwnd, mon_right);
        if let Some(x) = res.target_x {
            if let Ok(mut cache) = uia_cache().lock() {
                cache.insert(key, x);
            }
            println!("UIA_RESOLVED hwnd=0x{:X} target_x={} elapsed_ms={:.2}", hwnd_raw, x, res.elapsed_ms);
        } else {
            println!("UIA_EMPTY hwnd=0x{:X} elapsed_ms={:.2} err={:?}", hwnd_raw, res.elapsed_ms, res.error);
        }
        if let Ok(mut set) = uia_inflight().lock() { set.remove(&key); }
    });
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
    let target_x = if inside_taskbar {
        if let Ok(mut cache) = uia_cache().lock() {
            cache.insert(header.hwnd as isize, header.cursor_x);
        }
        header.cursor_x
    } else {
        let cached = uia_cache().lock().ok().and_then(|c| c.get(&(header.hwnd as isize)).copied());
        match cached {
            Some(x) => x,
            None => {
                // Fast fallback target; refine asynchronously via UIA cache for next animation.
                spawn_uia_lookup(header.hwnd, tb as isize, mon.right);
                tb_rect.center_x()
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
                    "time,seq,kind,hwnd,pid,capture_ms,setup_ms,total_ms,first_frame_ms,frames_req,frames_pres,frames_deg,render_p50,render_p95,render_max,interval_p50,interval_p95,interval_max,dropped,canvas_w,canvas_h,ok,note"
                );
            }
            let _ = writeln!(f, "{line}");
        }
    }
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
            append_metrics(&cfg.metrics_path, &format!("{now_iso},{seq},0,0,{pid},0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,{e}"));
            return;
        }
    };
    // Signal that the snapshot section has been consumed (Hook can close it).
    signal_named_event(&mapped_event_name(pid, seq));
    let hwnd = header.hwnd as HWND;
    if hwnd.is_null() || !win::is_window(hwnd) {
        eprintln!("[worker] invalid hwnd {:#x} seq={seq}", header.hwnd);
        signal_named_event(&done_event_name(pid, seq));
        append_metrics(&cfg.metrics_path, &format!("{now_iso},{seq},{},0,{pid},0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,invalid_hwnd", header.event_kind));
        return;
    }
    let is_restore = ev.kind == EVENT_KIND_RESTORE_BEGIN;
    let we_cloaked = (ev.flags & FLAG_WE_CLOAKED) != 0;

    let mut capture_ms = 0.0f64;
    let mut source: FrameSource;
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
                source = FrameSource::from_snapshot(&snap);
            }
            Err(e) => {
                eprintln!("[worker] restore capture error: {e}");
                if we_cloaked {
                    win::set_cloak(hwnd, false);
                }
                win::set_transitions_disabled(hwnd, false);
                signal_named_event(&done_event_name(pid, seq));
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
        if we_cloaked {
            win::set_cloak(hwnd, false);
        }
        win::set_transitions_disabled(hwnd, false);
        signal_named_event(&done_event_name(pid, seq));
        append_metrics(&cfg.metrics_path, &format!("{now_iso},{seq},{},0,{pid},0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,empty_snapshot", ev.kind));
        return;
    }
    let (target_rect, _tw, _th) = match target_for(&header) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("[worker] target_for failed: {e}");
            if we_cloaked {
                win::set_cloak(hwnd, false);
            }
            win::set_transitions_disabled(hwnd, false);
            signal_named_event(&done_event_name(pid, seq));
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
        first_frame_event: if ff_event.is_null() { None } else { Some(ff_event) },
        done_event: if done_event.is_null() { None } else { Some(done_event) },
        uncloak_event: if uncloak_event.is_null() { None } else { Some(uncloak_event) },
        uncloaked_event: if uncloaked_event.is_null() { None } else { Some(uncloaked_event) },
    };
    let res = render::render_genie(&source, &opts);
    if !ff_event.is_null() { unsafe { CloseHandle(ff_event); } }
    if !done_event.is_null() { unsafe { CloseHandle(done_event); } }
    if !uncloak_event.is_null() { unsafe { CloseHandle(uncloak_event); } }
    if !uncloaked_event.is_null() { unsafe { CloseHandle(uncloaked_event); } }
    let worker_total = t_event.elapsed().as_secs_f64() * 1000.0;
    match res {
        Ok(m) => {
            println!(
                "ANIM seq={seq} kind={} hwnd=0x{:X} pid={pid} target_x={} win={:?} target={:?} worker_total_ms={worker_total:.2} capture_ms={capture_ms:.2} setup_ms={:.2} first_frame_ms={:.2} total_ms={:.2} frames={}/{} deg={} render_p50={:.2} render_p95={:.2} render_max={:.2} int_p50={:.2} int_p95={:.2} int_max={:.2} dropped={} canvas={}x{}",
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
                m.canvas_h
            );
            append_metrics(
                &cfg.metrics_path,
                &format!(
                    "{now_iso},{seq},{},{},{pid},{capture_ms:.2},{:.2},{:.2},{:.2},{},{},{},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{},{},{},1,worker_total={worker_total:.2}",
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
                    m.canvas_h
                ),
            );
        }
        Err(e) => {
            eprintln!("[worker] render error seq={seq}: {e}");
            if we_cloaked {
                win::set_cloak(hwnd, false);
            }
            win::set_transitions_disabled(hwnd, false);
            signal_named_event(&done_event_name(pid, seq));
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
    let hinst = unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(daemon_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: std::ptr::null_mut(),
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
            return Err(format!("CreateWindowExW daemon failed: {}", std::io::Error::last_os_error()));
        }
        println!(
            "DAEMON_READY hwnd=0x{:X} pid={} msg={} hook_msg={}",
            hwnd as usize,
            std::process::id(),
            hook_msg,
            hook_msg
        );
        let _ = std::io::stdout().flush();

        // Optional injections (after the message window exists so the hook DLL can FindWindow).
        let dll = cfg_arc.hook_dll.clone().unwrap_or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("lumen_hook.dll").to_string_lossy().to_string()))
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
        let _ = std::io::stdout().flush();

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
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
        println!("secondary_taskbar=0x{:X} pid={pid} tid={tid} rect={:?}", sec as usize, rc);
    }
    let (cx, cy) = win::get_cursor_pos();
    println!("cursor=({cx},{cy}) refresh_hz={:.2}", win::composition_refresh_hz());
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
    // OS version via RtlGetVersion
    unsafe {
        let ntdll = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(wide("ntdll.dll").as_ptr());
        if !ntdll.is_null() {
            if let Some(p) = windows_sys::Win32::System::LibraryLoader::GetProcAddress(ntdll, b"RtlGetVersion\0".as_ptr() as *const u8) {
                #[repr(C)]
                struct OsVer { size: u32, major: u32, minor: u32, build: u32, platform: u32, csd: [u16; 128] }
                let mut v: OsVer = std::mem::zeroed();
                v.size = std::mem::size_of::<OsVer>() as u32;
                let f: unsafe extern "system" fn(*mut OsVer) -> i32 = std::mem::transmute(p);
                let st = f(&mut v);
                println!("os_version major={} minor={} build={} status={st}", v.major, v.minor, v.build);
            }
        }
    }
    Ok(())
}

pub fn cmd_inject(pid: Option<u32>, explorer: bool, foreground: bool, dll: &str) -> Result<(), String> {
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

fn hwnd_from_args(hwnd_hex: Option<&str>, title: Option<&str>, class: Option<&str>) -> Result<HWND, String> {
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

pub fn cmd_uia_test(hwnd_hex: Option<&str>, title: Option<&str>, class: Option<&str>) -> Result<(), String> {
    win::enable_per_monitor_dpi();
    let hwnd = hwnd_from_args(hwnd_hex, title, class)?;
    let tray = win::find_taskbar().ok_or_else(|| "taskbar not found".to_string())?;
    let mon = win::primary_monitor_rect(tray);
    println!("TARGET hwnd=0x{:X} class={} title={:?} pid={}", hwnd as usize, win::get_window_class(hwnd), win::get_window_title(hwnd), win::get_window_pid(hwnd));
    println!("TASKBAR 0x{:X} rect={:?} monitor={:?}", tray as usize, win::get_window_rect(tray), mon);
    let lookup = crate::uia::lookup_taskbar_button(tray, hwnd, mon.right);
    println!("UIA target_x={:?} elapsed_ms={:.2} error={:?} candidates={}", lookup.target_x, lookup.elapsed_ms, lookup.error, lookup.candidates.len());
    for c in lookup.candidates.iter().take(15) {
        println!("  score={} type={} name={:?} rect={:?}", c.score, c.control_type, c.name, c.rect);
    }
    // Also test twice to measure warm latency.
    let l2 = crate::uia::lookup_taskbar_button(tray, hwnd, mon.right);
    println!("UIA_WARM target_x={:?} elapsed_ms={:.2}", l2.target_x, l2.elapsed_ms);
    Ok(())
}

pub fn cmd_uia_invoke(hwnd_hex: Option<&str>, title: Option<&str>, class: Option<&str>) -> Result<(), String> {
    win::enable_per_monitor_dpi();
    let hwnd = hwnd_from_args(hwnd_hex, title, class)?;
    let tray = win::find_taskbar().ok_or_else(|| "taskbar not found".to_string())?;
    let mon = win::primary_monitor_rect(tray);
    println!("INVOKE_TARGET hwnd=0x{:X} class={} title={:?}", hwnd as usize, win::get_window_class(hwnd), win::get_window_title(hwnd));
    let r = crate::uia::invoke_taskbar_button(tray, hwnd, mon.right);
    println!("UIA_INVOKE target_x={:?} rect={:?} name={:?} elapsed_ms={:.2} invoke_error={:?}", r.target_x, r.rect, r.name, r.elapsed_ms, r.error);
    Ok(())
}

pub fn cmd_capture_test(hwnd_hex: Option<&str>, title: Option<&str>, class: Option<&str>, iters: usize, out: Option<&str>) -> Result<(), String> {
    win::enable_per_monitor_dpi();
    let hwnd = hwnd_from_args(hwnd_hex, title, class)?;
    println!("TARGET hwnd=0x{:X} class={} title={:?} rect={:?} ext={:?}", hwnd as usize, win::get_window_class(hwnd), win::get_window_title(hwnd), win::get_window_rect(hwnd), win::get_extended_frame_rect(hwnd));
    let mut times = Vec::new();
    let mut ok_count = 0usize;
    let mut last = None;
    for i in 0..iters {
        match capture::capture_window_auto(hwnd) {
            Ok(s) => {
                let ok = s.success;
                if ok { ok_count += 1; }
                times.push(s.capture_ms);
                if i == 0 || out.is_some() {
                    println!("CAPTURE iter={i} ok={} {}x{} forced_opaque={} ms={:.2}", s.success, s.width, s.height, s.alpha_forced_opaque, s.capture_ms);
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
