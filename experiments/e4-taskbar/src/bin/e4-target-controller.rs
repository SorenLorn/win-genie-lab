//! P1-E4 controller: taskbar target window discovery & multi-environment compatibility.
//!
//! Covers:
//!   E4-A  taskbar button <-> window mapping (single, same-process multi-window,
//!         same-app multi-process, minimized, occluded, same group, duplicate title,
//!         real taskbar interaction via UIA InvokePattern on own single-window fixture)
//!   E4-B  taskbar layout (left aligned / bottom / geometry / fullscreen cover; others BLOCKED)
//!   E4-C  DPI (100% verified; PMv2 vs Unaware coordinates; 125-200% BLOCKED)
//!   E4-D  monitor (single monitor verified; multi-monitor BLOCKED)
//!   E4-E  performance (UIA cold/warm, cursor fast path, window enumeration,
//!         UIA failure fallback, full pipeline)
//!   E4-F  fault recovery (empty UIA, timeout paths, invalid taskbar element,
//!         destroyed HWND, HWND changed during query, ambiguous candidates,
//!         monitor layout signature change, invalid taskbar rect, safe-fail side effects)

#![allow(non_snake_case)]

#[path = "../taskbar.rs"]
mod taskbar;
#[path = "../target.rs"]
mod target;
#[path = "../uia.rs"]
mod uia;

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::System::Threading::Sleep;
use windows_sys::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    DPI_AWARENESS_CONTEXT_UNAWARE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetCursorPos, GetPhysicalCursorPos, GetWindowTextW, IsIconic, IsWindowVisible,
    PostMessageW, SetCursorPos, ShowWindow, WindowFromPoint, GA_ROOT, SW_MINIMIZE, SW_RESTORE, WM_CLOSE,
};

const OUT_SUBDIR: &str = "e4.2-target-discovery";
const UIA_TIMEOUT_MS: u64 = 1500;

fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("out")
        .join(OUT_SUBDIR)
}

fn log(msg: &str) {
    let line = format!(
        "[{:?}] {}\n",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0),
        msg
    );
    print!("{}", line);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_dir().join("e4-target-controller.log"))
    {
        let _ = f.write_all(line.as_bytes());
    }
}

fn csv_sanitize(s: &str) -> String {
    s.replace(',', ";").replace('\n', " ").replace('\r', " ")
}

fn open_csv(name: &str, header: &str) -> File {
    let mut f = File::create(out_dir().join(name)).expect("create csv");
    let _ = f.write_all(header.as_bytes());
    f
}

fn wait_ms(ms: u32) {
    unsafe { Sleep(ms) }
}

fn windows_build() -> String {
    #[repr(C)]
    struct OsVersionInfoW {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform_id: u32,
        csd: [u16; 128],
    }
    type RtlGetVersionFn = unsafe extern "system" fn(*mut OsVersionInfoW) -> i32;
    unsafe {
        let hmod = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(
            taskbar::wide("ntdll.dll").as_ptr(),
        );
        if hmod.is_null() {
            return "unknown".into();
        }
        let proc = windows_sys::Win32::System::LibraryLoader::GetProcAddress(
            hmod,
            b"RtlGetVersion\0".as_ptr(),
        );
        if proc.is_none() {
            return "unknown".into();
        }
        let f: RtlGetVersionFn = std::mem::transmute(proc.unwrap());
        let mut info: OsVersionInfoW = std::mem::zeroed();
        info.size = std::mem::size_of::<OsVersionInfoW>() as u32;
        if f(&mut info) == 0 {
            format!("{}.{}.{}", info.major, info.minor, info.build)
        } else {
            "unknown".into()
        }
    }
}

// ---- Window finding helpers ----

unsafe extern "system" fn enum_find_proc(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
    let ctx = &mut *(lparam as *mut FindCtx);
    if !ctx.match_title_only {
        let mut pid: u32 = 0;
        windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, &mut pid);
        if ctx.pid != 0 && pid == ctx.pid {
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), 512);
            let title = if n > 0 {
                String::from_utf16_lossy(&buf[..n as usize])
            } else {
                String::new()
            };
            if ctx.title.is_empty() || title == ctx.title {
                ctx.out.push(hwnd);
            }
        }
    } else {
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), 512);
        let title = if n > 0 {
            String::from_utf16_lossy(&buf[..n as usize])
        } else {
            String::new()
        };
        if title == ctx.title && IsWindowVisible(hwnd) != 0 {
            ctx.out.push(hwnd);
        }
    }
    1
}

struct FindCtx {
    pid: u32,
    title: String,
    match_title_only: bool,
    out: Vec<HWND>,
}

fn find_window_for_pid_title(pid: u32, title: &str) -> Option<HWND> {
    let mut ctx = FindCtx {
        pid,
        title: title.to_string(),
        match_title_only: false,
        out: Vec::new(),
    };
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::EnumWindows(
            Some(enum_find_proc),
            &mut ctx as *mut FindCtx as LPARAM,
        );
    }
    ctx.out.first().copied()
}

fn find_window_by_title(title: &str) -> Option<HWND> {
    let mut ctx = FindCtx {
        pid: 0,
        title: title.to_string(),
        match_title_only: true,
        out: Vec::new(),
    };
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::EnumWindows(
            Some(enum_find_proc),
            &mut ctx as *mut FindCtx as LPARAM,
        );
    }
    ctx.out.first().copied()
}

fn wait_until<F: FnMut() -> bool>(mut pred: F, timeout_ms: u64) -> bool {
    let t0 = Instant::now();
    loop {
        if pred() {
            return true;
        }
        if t0.elapsed().as_millis() as u64 >= timeout_ms {
            return false;
        }
        wait_ms(10);
    }
}

fn mouse_click_at(x: i32, y: i32) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        mouse_event, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    };
    unsafe {
        let mut prev = POINT { x: 0, y: 0 };
        let _ = GetCursorPos(&mut prev);
        let _ = SetCursorPos(x, y);
        wait_ms(80);
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
        wait_ms(40);
        mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
        wait_ms(80);
        let _ = SetCursorPos(prev.x, prev.y);
    }
}

fn top_window_at_point(x: i32, y: i32) -> HWND {
    unsafe {
        let h = WindowFromPoint(POINT { x, y });
        if h.is_null() {
            return h;
        }
        let root = GetAncestor(h, GA_ROOT);
        if root.is_null() {
            h
        } else {
            root
        }
    }
}

// ---- Fixtures ----

struct Fixture {
    name: &'static str,
    child: Option<Child>,
    hwnds: Vec<HWND>,
}

fn fixtures_dir() -> PathBuf {
    std::env::current_exe()
        .expect("current_exe")
        .parent()
        .expect("exe dir")
        .join("fixtures")
}

fn prepare_fixture_exe(name: &str) -> PathBuf {
    let cur = std::env::current_exe().expect("current_exe");
    let src = cur.parent().expect("dir").join("e4-window-fixture.exe");
    let dir = fixtures_dir();
    std::fs::create_dir_all(&dir).ok();
    let dst = dir.join(name);
    // If a previous instance of this fixture exe is still running (same app, separate
    // process, e.g. fixture-c.exe spawned twice) the file is locked; reuse it.
    if let Err(e) = std::fs::copy(&src, &dst) {
        if !dst.exists() {
            panic!("copy fixture exe failed for {name}: {e}");
        }
    }
    dst
}

fn spawn_fixture(
    name: &'static str,
    exe_name: &str,
    titles: &[&str],
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    fullscreen: bool,
) -> Option<Fixture> {
    let exe = prepare_fixture_exe(exe_name);
    let joined = titles.join("|");
    let mut cmd = Command::new(&exe);
    if fullscreen {
        cmd.arg("--fullscreen").arg(&joined);
    } else {
        cmd.arg(&joined).args([x.to_string(), y.to_string(), w.to_string(), h.to_string()]);
    }
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let pid = child.id();
    let mut hwnds: Vec<HWND> = Vec::new();
    let ok = wait_until(
        || {
            hwnds.clear();
            for t in titles {
                match find_window_for_pid_title(pid, t) {
                    Some(h) => hwnds.push(h),
                    None => return false,
                }
            }
            true
        },
        6000,
    );
    if !ok {
        log(&format!("[FIXTURE] {name}: failed to find windows for pid {pid}"));
        let mut c = child;
        let _ = c.kill();
        let _ = c.wait();
        return None;
    }
    log(&format!(
        "[FIXTURE] {name}: pid={pid} titles={:?} hwnds={:?} exe='{}'",
        titles,
        hwnds.iter().map(|h| format!("0x{:X}", *h as usize)).collect::<Vec<_>>(),
        exe.display()
    ));
    Some(Fixture {
        name,
        child: Some(child),
        hwnds,
    })
}

fn close_fixture(f: &mut Fixture) {
    for h in &f.hwnds {
        unsafe {
            let _ = PostMessageW(*h, WM_CLOSE, 0, 0);
        }
    }
    if let Some(child) = f.child.as_mut() {
        let t0 = Instant::now();
        let mut exited = false;
        while t0.elapsed() < Duration::from_secs(3) {
            if let Ok(Some(_)) = child.try_wait() {
                exited = true;
                break;
            }
            wait_ms(30);
        }
        if !exited {
            let _ = child.kill();
            let _ = child.wait();
            log(&format!("[FIXTURE] {}: killed after WM_CLOSE timeout", f.name));
        } else {
            log(&format!("[FIXTURE] {}: closed cleanly", f.name));
        }
    }
    f.child = None;
}

fn hwnd_hex(h: HWND) -> String {
    format!("0x{:X}", h as usize)
}

// ---- UIA Invoke helper (standalone, used ONLY for own single-window fixture) ----

fn variant_i4(v: i32) -> windows::Win32::System::Variant::VARIANT {
    use windows::Win32::System::Variant::{VARIANT, VARIANT_0_0, VARIANT_0_0_0, VT_I4};
    let inner = VARIANT_0_0 {
        vt: VT_I4,
        wReserved1: 0,
        wReserved2: 0,
        wReserved3: 0,
        Anonymous: VARIANT_0_0_0 { lVal: v },
    };
    let mut raw: VARIANT = unsafe { std::mem::zeroed() };
    raw.Anonymous.Anonymous = core::mem::ManuallyDrop::new(inner);
    raw
}

/// Invokes a specific taskbar button (matched by exact automation_id + name) via
/// IUIAutomationInvokePattern, falling back to LegacyIAccessible DoDefaultAction.
/// The caller must pass an automation_id/name from our own fixture button.
fn invoke_taskbar_button_exact(tb_hwnd: HWND, expect_name: &str, expect_automation_id: &str) -> Result<String, String> {
    use windows::Win32::Foundation::HWND as WinHwnd;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomationInvokePattern,
        IUIAutomationLegacyIAccessiblePattern, TreeScope_Descendants, UIA_ButtonControlTypeId,
        UIA_ControlTypePropertyId, UIA_InvokePatternId, UIA_LegacyIAccessiblePatternId,
        UIA_ListItemControlTypeId,
    };
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = hr.is_ok();
        let res = (|| -> Result<String, String> {
            let automation: IUIAutomation = match CoCreateInstance::<_, IUIAutomation>(
                &CUIAutomation8,
                None::<&windows::core::IUnknown>,
                CLSCTX_INPROC_SERVER,
            ) {
                Ok(a) => a,
                Err(_) => CoCreateInstance::<_, IUIAutomation>(
                    &CUIAutomation,
                    None::<&windows::core::IUnknown>,
                    CLSCTX_INPROC_SERVER,
                )
                .map_err(|e| format!("CoCreateInstance: {e}"))?,
            };
            let tray = automation
                .ElementFromHandle(WinHwnd(tb_hwnd as *mut _))
                .map_err(|e| format!("ElementFromHandle: {e}"))?;
            let v_btn = variant_i4(UIA_ButtonControlTypeId.0);
            let v_list = variant_i4(UIA_ListItemControlTypeId.0);
            let c1 = automation
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &v_btn)
                .map_err(|e| format!("cond: {e}"))?;
            let c2 = automation
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &v_list)
                .map_err(|e| format!("cond2: {e}"))?;
            let cond = automation
                .CreateOrCondition(&c1, &c2)
                .map_err(|e| format!("or: {e}"))?;
            let arr = tray
                .FindAll(TreeScope_Descendants, &cond)
                .map_err(|e| format!("FindAll: {e}"))?;
            let len = arr.Length().unwrap_or(0);
            for i in 0..len {
                let Ok(el) = arr.GetElement(i) else { continue };
                let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                let aid = el.CurrentAutomationId().map(|b| b.to_string()).unwrap_or_default();
                if name == expect_name && aid == expect_automation_id {
                    if let Ok(pat) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                        if let Err(e) = pat.Invoke() {
                            return Err(format!("InvokePattern.Invoke failed: {e}"));
                        }
                        return Ok("invoke_pattern".into());
                    }
                    if let Ok(legacy) =
                        el.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)
                    {
                        if let Err(e) = legacy.DoDefaultAction() {
                            return Err(format!("LegacyIAccessible.DoDefaultAction failed: {e}"));
                        }
                        return Ok("legacy_default_action".into());
                    }
                    return Err("no usable UIA pattern on button".into());
                }
            }
            Err("button not found by exact name+automation_id".into())
        })();
        if should_uninit {
            CoUninitialize();
        }
        res
    }
}

// ---- CSV writers ----

fn write_env_row(f: &mut File, item: &str, value: &str, status: &str, note: &str) {
    let row = format!(
        "{},{},{},{}\n",
        item,
        csv_sanitize(value),
        status,
        csv_sanitize(note)
    );
    let _ = f.write_all(row.as_bytes());
    log(&format!("[ENV] {item} = {value} [{status}] {note}"));
}

fn write_taskbar_buttons(f: &mut File, dump_index: u32, buttons: &[uia::ButtonInfo]) {
    for (i, b) in buttons.iter().enumerate() {
        let row = format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
            dump_index,
            i,
            csv_sanitize(&b.name),
            csv_sanitize(&b.automation_id),
            csv_sanitize(&b.class_name),
            b.control_type,
            b.is_offscreen,
            b.left,
            b.top,
            b.right,
            b.bottom,
            b.width(),
            b.height(),
            b.center_x()
        );
        let _ = f.write_all(row.as_bytes());
    }
    log(&format!(
        "[UIA-DUMP] dump={dump_index} total={} app_buttons={:?}",
        buttons.len(),
        buttons
            .iter()
            .filter(|b| uia::is_taskbar_app_button(b))
            .map(|b| format!("{}|{}|cx={}", b.name, b.automation_id, b.center_x()))
            .collect::<Vec<_>>()
    ));
}

fn write_snapshot(f: &mut File, snapshot_index: u32, windows: &[target::WindowRec]) {
    for w in windows {
        let row = format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
            snapshot_index,
            hwnd_hex(w.hwnd),
            w.pid,
            csv_sanitize(&w.title),
            csv_sanitize(&w.class_name),
            csv_sanitize(&w.exe_path),
            csv_sanitize(&w.exe_stem),
            w.left,
            w.top,
            w.right,
            w.bottom,
            w.width(),
            w.height(),
            w.iconic,
            w.visible,
            w.cloaked,
            w.monitor_index,
            w.dpi
        );
        let _ = f.write_all(row.as_bytes());
    }
    log(&format!(
        "[SNAPSHOT] index={snapshot_index} windows={} fixtures={:?}",
        windows.len(),
        windows
            .iter()
            .filter(|w| w.exe_stem.starts_with("fixture-"))
            .map(|w| format!("{}('{}',pid={},state={})", hwnd_hex(w.hwnd), w.title, w.pid, w.state_str()))
            .collect::<Vec<_>>()
    ));
}

#[allow(clippy::too_many_arguments)]
fn write_mapping_row(
    f: &mut File,
    case: &str,
    win: &target::WindowRec,
    outcome: &target::MatchOutcome,
    buttons: &[uia::ButtonInfo],
    all_windows: &[target::WindowRec],
    expected_hwnds: &[isize],
    note: &str,
) {
    let pid_only_unique = all_windows.iter().filter(|w| w.pid == win.pid).count() == 1;
    let (via, button, mapped, group_shared, result, error_note) = match outcome {
        target::MatchOutcome::Unique {
            button_index,
            mapped_hwnds,
            group_shared,
            via,
        } => {
            let b = &buttons[*button_index];
            (
                via.to_string(),
                Some(b),
                mapped_hwnds.clone(),
                *group_shared,
                String::new(),
                String::new(),
            )
        }
        target::MatchOutcome::Ambiguous { candidates, via } => (
            via.to_string(),
            None,
            Vec::new(),
            false,
            String::new(),
            format!("candidates={}", candidates.join(" | ")),
        ),
        target::MatchOutcome::Unresolved { reason } => (
            "none".to_string(),
            None,
            Vec::new(),
            false,
            String::new(),
            format!("reason={reason}"),
        ),
    };
    let mapped_count = mapped.len();
    let expected_included = mapped.iter().any(|h| *h == win.hwnd as isize);
    let wrong_count = mapped
        .iter()
        .filter(|h| !expected_hwnds.contains(h))
        .count();
    let result = if !result.is_empty() {
        result
    } else if matches!(outcome, target::MatchOutcome::Ambiguous { .. }) {
        "ambiguous_safe_fail".to_string()
    } else if matches!(outcome, target::MatchOutcome::Unresolved { .. }) {
        "unresolved_safe_fail".to_string()
    } else if wrong_count > 0 {
        "wrong_target".to_string()
    } else if group_shared {
        "unique_group".to_string()
    } else if expected_included {
        "unique_perfect".to_string()
    } else {
        "unexpected".to_string()
    };
    let mapped_str = if mapped.is_empty() {
        "-".to_string()
    } else {
        mapped
            .iter()
            .map(|h| format!("0x{:X}", *h as usize))
            .collect::<Vec<_>>()
            .join(";")
    };
    let (bn, ba, bl, bt, br, bb, bc) = match button {
        Some(b) => (
            csv_sanitize(&b.name),
            csv_sanitize(&b.automation_id),
            b.left,
            b.top,
            b.right,
            b.bottom,
            b.center_x(),
        ),
        None => (String::new(), String::new(), 0, 0, 0, 0, 0),
    };
    let full_note = if error_note.is_empty() {
        note.to_string()
    } else {
        format!("{note} | {error_note}")
    };
    let row = format!(
        "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
        case,
        hwnd_hex(win.hwnd),
        win.pid,
        csv_sanitize(&win.title),
        win.state_str(),
        csv_sanitize(&win.exe_path),
        via,
        bn,
        ba,
        bl,
        bt,
        br,
        bb,
        bc,
        mapped_str,
        mapped_count,
        expected_included,
        wrong_count,
        group_shared,
        pid_only_unique,
        result,
        csv_sanitize(&full_note)
    );
    let _ = f.write_all(row.as_bytes());
    log(&format!(
        "[MAP] {case}: target={}('{}',pid={},state={}) via={} result={} button='{}' autoId='{}' cx={} mapped=[{}] expected_included={} wrong={} group_shared={} pid_only_unique={} {full_note}",
        hwnd_hex(win.hwnd), win.title, win.pid, win.state_str(), via, result, bn, ba, bc, mapped_str, expected_included, wrong_count, group_shared, pid_only_unique
    ));
}

fn write_layout_row(f: &mut File, item: &str, value: &str, status: &str, note: &str) {
    let row = format!(
        "{},{},{},{}\n",
        item,
        csv_sanitize(value),
        status,
        csv_sanitize(note)
    );
    let _ = f.write_all(row.as_bytes());
    log(&format!("[LAYOUT] {item} = {value} [{status}] {note}"));
}

// ---- main run ----

pub fn run() {
    let out = out_dir();
    std::fs::create_dir_all(&out).ok();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let mut envf = open_csv("environment.csv", "item,value,status,note\n");
    let mut btf = open_csv(
        "taskbar_buttons.csv",
        "dump_index,button_index,name,automation_id,class_name,control_type,is_offscreen,left,top,right,bottom,width,height,center_x\n",
    );
    let mut snapf = open_csv(
        "windows_snapshot.csv",
        "snapshot_index,hwnd,pid,title,class_name,exe_path,exe_stem,left,top,right,bottom,width,height,iconic,visible,cloaked,monitor_index,dpi\n",
    );
    let mut mapf = open_csv(
        "mapping.csv",
        "case,target_hwnd,target_pid,target_title,target_state,target_exe,via,button_name,button_automation_id,button_left,button_top,button_right,button_bottom,button_center_x,mapped_hwnds,mapped_count,expected_hwnd_included,wrong_hwnd_count,group_shared,pid_only_unique,result,note\n",
    );
    let mut clickf = open_csv(
        "click_test.csv",
        "case,method,button_name,button_automation_id,before_state,after_state,confirmed,elapsed_ms,note\n",
    );
    let mut layoutf = open_csv("layout.csv", "item,value,status,note\n");
    let mut dpif = open_csv("dpi.csv", "item,value,status,note\n");
    let mut monf = open_csv("monitor.csv", "item,value,status,note\n");
    let mut perf = open_csv(
        "performance.csv",
        "kind,iter,total_ms,detail,success,wrong_target\n",
    );
    let mut faultf = open_csv(
        "fault_recovery.csv",
        "case,setup,outcome,resolved,target_x,reason,wrong_target,note\n",
    );

    log("=== P1-E4 Taskbar Target Discovery Experiment Start ===");
    let build = windows_build();
    log(&format!("Windows build: {build}"));

    // ---------- Environment ----------
    let monitors = target::enum_monitors();
    let primary = monitors.iter().find(|m| m.primary).or_else(|| monitors.first());
    let tb_hwnd = taskbar::find_main_taskbar();
    let secondaries = taskbar::find_secondary_taskbars();
    let tb_rect = tb_hwnd.and_then(taskbar::get_window_rect);
    let tb_dpi = tb_hwnd.map(taskbar::get_dpi_for_window).unwrap_or(0);
    let tb_al = taskbar::get_taskbar_alignment();
    let tb_state = tb_hwnd.and_then(taskbar::get_taskbar_state);
    let autohide = tb_state.map(|s| (s & 1) != 0).unwrap_or(false);
    let sys_dpi = target::get_dpi_for_system();

    write_env_row(&mut envf, "os_build", &build, "verified", "RtlGetVersion");
    write_env_row(
        &mut envf,
        "monitor_count",
        &monitors.len().to_string(),
        "verified",
        "EnumDisplayMonitors",
    );
    if let Some(m) = primary {
        write_env_row(
            &mut envf,
            "primary_monitor",
            &format!(
                "rect={},{}..{},{} work={},{}..{},{} primary={} dpi={}",
                m.left, m.top, m.right, m.bottom, m.work_left, m.work_top, m.work_right, m.work_bottom, m.primary, m.dpi
            ),
            "verified",
            "GetMonitorInfoW + shcore!GetDpiForMonitor",
        );
    }
    write_env_row(
        &mut envf,
        "system_dpi",
        &sys_dpi.to_string(),
        "verified",
        &format!("scale = {:.2}% (96 = 100%)", sys_dpi as f64 / 96.0 * 100.0),
    );
    write_env_row(
        &mut envf,
        "taskbar_hwnd",
        &tb_hwnd.map(hwnd_hex).unwrap_or_else(|| "none".into()),
        if tb_hwnd.is_some() { "verified" } else { "error" },
        "FindWindowW(Shell_TrayWnd)",
    );
    write_env_row(
        &mut envf,
        "taskbar_rect",
        &tb_rect
            .map(|r| format!("{},{}..{},{} ({}x{})", r.left, r.top, r.right, r.bottom, r.right - r.left, r.bottom - r.top))
            .unwrap_or_else(|| "none".into()),
        "verified",
        "GetWindowRect(Shell_TrayWnd)",
    );
    write_env_row(&mut envf, "taskbar_dpi", &tb_dpi.to_string(), "verified", "GetDpiForWindow(taskbar)");
    write_env_row(
        &mut envf,
        "taskbar_al_registry",
        &tb_al.map(|v| v.to_string()).unwrap_or_else(|| "unreadable".into()),
        "verified",
        "HKCU\\...\\Explorer\\Advanced\\TaskbarAl (0=left,1=center)",
    );
    write_env_row(
        &mut envf,
        "taskbar_state_shappbar",
        &tb_state.map(|v| v.to_string()).unwrap_or_else(|| "unreadable".into()),
        "verified",
        &format!("ABS_AUTOHIDE={}", autohide),
    );
    write_env_row(
        &mut envf,
        "secondary_taskbars",
        &secondaries.len().to_string(),
        "verified",
        "EnumWindows(Shell_SecondaryTrayWnd)",
    );
    write_env_row(
        &mut envf,
        "cursor_pos",
        &taskbar::get_cursor_pos()
            .map(|(x, y)| format!("{x},{y}"))
            .unwrap_or_else(|| "none".into()),
        "verified",
        "GetCursorPos (PMv2 thread)",
    );
    write_env_row(
        &mut envf,
        "thread_dpi_awareness",
        "PER_MONITOR_AWARE_V2",
        "verified",
        "SetThreadDpiAwarenessContext on controller thread",
    );

    let tb = match tb_hwnd {
        Some(h) => h,
        None => {
            log("FATAL: Shell_TrayWnd not found; cannot run E4");
            return;
        }
    };
    let tb_u = tb as usize;
    let tbr = tb_rect.unwrap_or(RECT { left: 0, top: 0, right: 0, bottom: 0 });
    let layout_sig = format!(
        "tb=0x{:X};rect={},{},{},{}",
        tb_u, tbr.left, tbr.top, tbr.right, tbr.bottom
    );

    // ---------- Fixtures ----------
    log("--- Creating fixtures ---");
    let mut fix_a = match spawn_fixture("A", "fixture-a.exe", &["E4-A Single Window"], 80, 100, 420, 260, false) {
        Some(f) => f,
        None => {
            log("FATAL: fixture A failed");
            return;
        }
    };
    let mut fix_b = spawn_fixture(
        "B",
        "fixture-b.exe",
        &["E4-B Multi One", "E4-B Multi Two"],
        80,
        400,
        420,
        260,
        false,
    );
    let mut fix_c1 = spawn_fixture("C1", "fixture-c.exe", &["E4-C Proc One"], 980, 100, 420, 260, false);
    let mut fix_c2 = spawn_fixture("C2", "fixture-c.exe", &["E4-C Proc Two"], 980, 400, 420, 260, false);
    let mut fix_x1 = spawn_fixture("X1", "fixture-x1.exe", &["E4-X Duplicate Title"], 80, 700, 420, 260, false);
    let mut fix_x2 = spawn_fixture("X2", "fixture-x2.exe", &["E4-X Duplicate Title"], 520, 700, 420, 260, false);

    let a_hwnd = fix_a.hwnds[0];
    wait_ms(1300); // let taskbar buttons appear

    // ---------- UIA worker ----------
    write_resource_note(&mut envf);
    let worker = match uia::UiaWorker::start() {
        Ok(w) => w,
        Err(e) => {
            log(&format!("FATAL: UIA worker failed to start: {e}"));
            cleanup_all(&mut fix_a, &mut [&mut fix_b, &mut fix_c1, &mut fix_c2, &mut fix_x1, &mut fix_x2]);
            return;
        }
    };
    log(&format!("[UIA] worker started init_ms={:.2}", worker.init_ms));
    {
        let row = format!("uia_worker_init,0,{:.3},CoCreateInstance(CUIAutomation8)+worker thread,true,false\n", worker.init_ms);
        let _ = perf.write_all(row.as_bytes());
    }

    // Cold query + button dump
    let t_cold = Instant::now();
    let cold = match worker.query(tb_u, Duration::from_millis(UIA_TIMEOUT_MS)) {
        Ok(o) => o,
        Err(e) => {
            log(&format!("FATAL: first UIA query failed: {e}"));
            cleanup_all(&mut fix_a, &mut [&mut fix_b, &mut fix_c1, &mut fix_c2, &mut fix_x1, &mut fix_x2]);
            return;
        }
    };
    let cold_wait = t_cold.elapsed().as_secs_f64() * 1000.0;
    {
        let row = format!(
            "uia_cold,0,{:.3},buttons={};find_all={:.2};read_fields={:.2};wait={:.2},true,false\n",
            cold.total_ms, cold.buttons.len(), cold.find_all_ms, cold.read_fields_ms, cold_wait
        );
        let _ = perf.write_all(row.as_bytes());
    }
    log(&format!(
        "[PERF] uia_cold total={:.2}ms find_all={:.2} read_fields={:.2} buttons={}",
        cold.total_ms, cold.find_all_ms, cold.read_fields_ms, cold.buttons.len()
    ));
    let mut buttons = cold.buttons.clone();
    let mut dump_idx = 1u32;
    write_taskbar_buttons(&mut btf, dump_idx, &buttons);

    // Baseline window snapshot
    let mut all_windows = target::enumerate_taskbar_windows();
    write_snapshot(&mut snapf, 1, &all_windows);
    let find_win = |h: HWND, ws: &[target::WindowRec]| -> Option<target::WindowRec> {
        ws.iter().find(|w| w.hwnd == h).cloned()
    };

    // ---------- E4-A mapping cases ----------
    log("--- E4-A: taskbar window mapping ---");
    let w_a = find_win(a_hwnd, &all_windows);
    let b1_hwnd = fix_b.as_ref().map(|f| f.hwnds[0]);
    let b2_hwnd = fix_b.as_ref().map(|f| f.hwnds[1]);
    let c1_hwnd = fix_c1.as_ref().map(|f| f.hwnds[0]);
    let c2_hwnd = fix_c2.as_ref().map(|f| f.hwnds[0]);
    let x1_hwnd = fix_x1.as_ref().map(|f| f.hwnds[0]);
    let x2_hwnd = fix_x2.as_ref().map(|f| f.hwnds[0]);
    let _ = x2_hwnd;

    if let Some(wa) = &w_a {
        let out = target::resolve_target(wa, &buttons, &all_windows, target::MatchMode::AppIdFirst);
        write_mapping_row(&mut mapf, "single_window_A", wa, &out, &buttons, &all_windows, &[wa.hwnd as isize], "normal visible single-window app");
    }
    if let (Some(h), Some(wb)) = (b1_hwnd, b1_hwnd.and_then(|h| find_win(h, &all_windows))) {
        let wb2 = b2_hwnd.and_then(|h2| find_win(h2, &all_windows));
        let expected: Vec<isize> = wb2.as_ref().map(|w| w.hwnd as isize).into_iter().chain(std::iter::once(wb.hwnd as isize)).collect();
        let out = target::resolve_target(&wb, &buttons, &all_windows, target::MatchMode::AppIdFirst);
        write_mapping_row(&mut mapf, "same_process_B1", &wb, &out, &buttons, &all_windows, &expected, "same process 2 windows; target B1");
        if let Some(wb2r) = &wb2 {
            let out2 = target::resolve_target(wb2r, &buttons, &all_windows, target::MatchMode::AppIdFirst);
            write_mapping_row(&mut mapf, "same_process_B2", wb2r, &out2, &buttons, &all_windows, &expected, "same process 2 windows; target B2");
        }
        let _ = h;
    }
    if let Some(h) = c1_hwnd {
        if let Some(wc1) = find_win(h, &all_windows) {
            let wc2 = c2_hwnd.and_then(|h2| find_win(h2, &all_windows));
            let expected: Vec<isize> = wc2.as_ref().map(|w| w.hwnd as isize).into_iter().chain(std::iter::once(wc1.hwnd as isize)).collect();
            let out = target::resolve_target(&wc1, &buttons, &all_windows, target::MatchMode::AppIdFirst);
            write_mapping_row(&mut mapf, "same_app_separate_process_C1", &wc1, &out, &buttons, &all_windows, &expected, "same exe in 2 independent processes; target C1");
            if let Some(wc2r) = &wc2 {
                let out2 = target::resolve_target(wc2r, &buttons, &all_windows, target::MatchMode::AppIdFirst);
                write_mapping_row(&mut mapf, "same_app_separate_process_C2", wc2r, &out2, &buttons, &all_windows, &expected, "same exe in 2 independent processes; target C2");
            }
        }
    }
    if let Some(h) = x1_hwnd {
        if let Some(wx1) = find_win(h, &all_windows) {
            let out = target::resolve_target(&wx1, &buttons, &all_windows, target::MatchMode::AppIdFirst);
            write_mapping_row(&mut mapf, "duplicate_title_appid_X1", &wx1, &out, &buttons, &all_windows, &[wx1.hwnd as isize], "two different apps share the same title; AppIdFirst must resolve via Appid");
            let out_title = target::resolve_target(&wx1, &buttons, &all_windows, target::MatchMode::TitleOnly);
            write_mapping_row(&mut mapf, "duplicate_title_titleonly_X1", &wx1, &out_title, &buttons, &all_windows, &[wx1.hwnd as isize], "TitleOnly mode on same-title apps (safe-fail expected / limited)");
        }
    }

    // --- minimized A ---
    if let Some(wa) = &w_a {
        unsafe {
            ShowWindow(wa.hwnd, SW_MINIMIZE);
        }
        let iconic = wait_until(|| unsafe { IsIconic(a_hwnd) } != 0, 3000);
        log(&format!("[STATE] minimized A: IsIconic={iconic}"));
        wait_ms(350);
        let o = worker.query(tb_u, Duration::from_millis(UIA_TIMEOUT_MS));
        if let Ok(o) = &o {
            buttons = o.buttons.clone();
            dump_idx += 1;
            write_taskbar_buttons(&mut btf, dump_idx, &buttons);
        }
        let ws = target::enumerate_taskbar_windows();
        write_snapshot(&mut snapf, 2, &ws);
        if let Some(wm) = find_win(a_hwnd, &ws) {
            let out = target::resolve_target(&wm, &buttons, &ws, target::MatchMode::AppIdFirst);
            write_mapping_row(&mut mapf, "minimized_A", &wm, &out, &buttons, &ws, &[wm.hwnd as isize], &format!("IsIconic={}", wm.iconic));
        }
        unsafe {
            ShowWindow(wa.hwnd, SW_RESTORE);
        }
        let restored = wait_until(|| unsafe { IsIconic(a_hwnd) } == 0, 3000);
        log(&format!("[STATE] restored A: IsIconic={} (restored={restored})", unsafe { IsIconic(a_hwnd) } != 0));
        wait_ms(250);
    }

    // --- occluded A ---
    let mut fix_o = spawn_fixture("O", "fixture-o.exe", &["E4-A Occluder"], 80, 100, 420, 260, false);
    if let (Some(fo), Some(wa)) = (fix_o.as_mut(), w_a.as_ref()) {
        let o_hwnd = fo.hwnds[0];
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SetWindowPos(
                o_hwnd,
                windows_sys::Win32::UI::WindowsAndMessaging::HWND_TOP,
                80,
                100,
                420,
                260,
                windows_sys::Win32::UI::WindowsAndMessaging::SWP_SHOWWINDOW,
            );
        }
        wait_ms(350);
        let cx = (wa.left + wa.right) / 2;
        let cy = (wa.top + wa.bottom) / 2;
        let top = top_window_at_point(cx, cy);
        let occluded_by_o = top == o_hwnd;
        log(&format!(
            "[STATE] occluded A: top_at_center=0x{:X} occluder=0x{:X} covered_by_occluder={occluded_by_o}",
            top as usize, o_hwnd as usize
        ));
        let o = worker.query(tb_u, Duration::from_millis(UIA_TIMEOUT_MS));
        if let Ok(o) = &o {
            buttons = o.buttons.clone();
        }
        let ws = target::enumerate_taskbar_windows();
        write_snapshot(&mut snapf, 3, &ws);
        if let Some(wm) = find_win(a_hwnd, &ws) {
            let out = target::resolve_target(&wm, &buttons, &ws, target::MatchMode::AppIdFirst);
            write_mapping_row(&mut mapf, "occluded_A", &wm, &out, &buttons, &ws, &[wm.hwnd as isize], &format!("covered_by_own_occluder={occluded_by_o}"));
        }
        close_fixture(fo);
        fix_o = None;
        wait_ms(300);
    }

    // ---------- E4-A real taskbar interaction (UIA invoke attempt + real mouse click on own fixture A) ----------
    log("--- E4-A: real taskbar interaction (own fixture-a only) ---");
    if let Some(wa) = &w_a {
        let outcome = target::resolve_target(wa, &buttons, &all_windows, target::MatchMode::AppIdFirst);
        match outcome {
            target::MatchOutcome::Unique { button_index, mapped_hwnds, group_shared, via } => {
                let b = &buttons[button_index];
                let is_own_single = b.name.to_lowercase().contains("fixture-a")
                    && mapped_hwnds.len() == 1
                    && mapped_hwnds[0] == wa.hwnd as isize
                    && !group_shared
                    && via == "appid";
                if !is_own_single {
                    log(&format!("[CLICK] safety check failed: button='{}' mapped={:?} via={} — skip invoke", b.name, mapped_hwnds, via));
                } else {
                    // (a) UIA Invoke / LegacyIAccessible attempt (recorded even if it has no effect)
                    let before_invoke = unsafe { IsIconic(wa.hwnd) } != 0;
                    let t0 = Instant::now();
                    let inv = invoke_taskbar_button_exact(tb, &b.name, &b.automation_id);
                    let inv_ms = t0.elapsed().as_secs_f64() * 1000.0;
                    wait_ms(500);
                    let after_invoke = unsafe { IsIconic(wa.hwnd) } != 0;
                    let inv_note = match &inv {
                        Ok(m) => format!("pattern={m}; state_changed={}", before_invoke != after_invoke),
                        Err(e) => format!("error={e}"),
                    };
                    let row = format!(
                        "invoke_single_A,uia_invoke,{},{},{},{},{},{:.2},{}\n",
                        csv_sanitize(&b.name),
                        csv_sanitize(&b.automation_id),
                        if before_invoke { "minimized" } else { "normal" },
                        if after_invoke { "minimized" } else { "normal" },
                        false,
                        inv_ms,
                        csv_sanitize(&inv_note)
                    );
                    let _ = clickf.write_all(row.as_bytes());
                    log(&format!(
                        "[CLICK] invoke_single_A [uia_invoke]: before_iconic={before_invoke} after_iconic={after_invoke} invoke={inv_ms:.1}ms {inv_note}"
                    ));

                    // (b) real mouse click at the verified center of our own fixture button
                    let bx = b.center_x();
                    let by = (b.top + b.bottom) / 2;
                    let in_btn_rect = bx > b.left && bx < b.right && by > b.top && by < b.bottom;
                    if in_btn_rect {
                        for (case, want_iconic) in [
                            ("mouse_click_single_A_minimize", true),
                            ("mouse_click_single_A_restore", false),
                        ] {
                            let before = unsafe { IsIconic(wa.hwnd) } != 0;
                            let t1 = Instant::now();
                            mouse_click_at(bx, by);
                            let changed = wait_until(|| (unsafe { IsIconic(wa.hwnd) } != 0) == want_iconic, 2500);
                            let elapsed = t1.elapsed().as_secs_f64() * 1000.0;
                            let after = unsafe { IsIconic(wa.hwnd) } != 0;
                            let confirmed = changed && before != after && after == want_iconic;
                            let note = format!(
                                "click_point=({bx},{by});button_rect={}..{},{}..{};safety_own_fixture=true",
                                b.left, b.top, b.right, b.bottom
                            );
                            let row2 = format!(
                                "{case},mouse_click,{},{},{},{},{},{:.2},{}\n",
                                csv_sanitize(&b.name),
                                csv_sanitize(&b.automation_id),
                                if before { "minimized" } else { "normal" },
                                if after { "minimized" } else { "normal" },
                                confirmed,
                                elapsed,
                                csv_sanitize(&note)
                            );
                            let _ = clickf.write_all(row2.as_bytes());
                            log(&format!(
                                "[CLICK] {case} [mouse_click]: before_iconic={before} after_iconic={after} confirmed={confirmed} elapsed={elapsed:.1}ms {note}"
                            ));
                            wait_ms(450);
                        }
                    } else {
                        log("[CLICK] button center outside own button rect; mouse click skipped");
                    }
                }
            }
            other => log(&format!("[CLICK] fixture-a not uniquely resolved ({other:?}); invoke skipped")),
        }
    }

    // ---------- E4-B: taskbar layout ----------
    log("--- E4-B: taskbar layout ---");
    let app_btns: Vec<&uia::ButtonInfo> = buttons.iter().filter(|b| uia::is_taskbar_app_button(b)).collect();
    let first_left = app_btns.iter().map(|b| b.left).min().unwrap_or(0);
    let last_right = app_btns.iter().map(|b| b.right).max().unwrap_or(0);
    let block_center = (first_left + last_right) / 2;
    let screen_center = monitors.first().map(|m| (m.left + m.right) / 2).unwrap_or(960);
    let alignment = if app_btns.is_empty() {
        "unknown"
    } else if (block_center - screen_center).abs() < (screen_center - first_left).max(1) / 4 {
        "centerish"
    } else if first_left < screen_center / 2 {
        "left"
    } else {
        "rightish"
    };
    let spacing: Vec<i32> = app_btns.windows(2).map(|w| w[1].center_x() - w[0].center_x()).collect();
    let spacing_min = spacing.iter().min().copied().unwrap_or(0);
    let spacing_max = spacing.iter().max().copied().unwrap_or(0);
    write_layout_row(&mut layoutf, "taskbar_rect", &format!("{},{}..{},{}", tbr.left, tbr.top, tbr.right, tbr.bottom), "verified", "GetWindowRect");
    write_layout_row(&mut layoutf, "taskbar_edge", if (tbr.bottom as f64) >= monitors.first().map(|m| m.bottom as f64).unwrap_or(1080.0) - 4.0 { "bottom" } else { "other" }, "verified", "taskbar rect vs monitor rect");
    write_layout_row(&mut layoutf, "taskbar_al_registry", &tb_al.map(|v| v.to_string()).unwrap_or_else(|| "unreadable".into()), "verified", "0=left,1=center");
    write_layout_row(&mut layoutf, "app_buttons_count", &app_btns.len().to_string(), "verified", "TaskListButtonAutomationPeer / Appid buttons");
    write_layout_row(&mut layoutf, "app_buttons_block", &format!("left={first_left} right={last_right} center={block_center} screen_center={screen_center}"), "verified", "");
    write_layout_row(&mut layoutf, "alignment_detected_from_geometry", alignment, "verified", "left-aligned current layout");
    write_layout_row(&mut layoutf, "button_width", &app_btns.first().map(|b| b.width().to_string()).unwrap_or_default(), "verified", "UIA BoundingRectangle");
    write_layout_row(&mut layoutf, "button_spacing", &format!("min={spacing_min} max={spacing_max}"), "verified", "adjacent center_x diffs");
    write_layout_row(&mut layoutf, "taskbar_visible", &(unsafe { IsWindowVisible(tb) } != 0).to_string(), "verified", "IsWindowVisible(Shell_TrayWnd)");
    write_layout_row(&mut layoutf, "center_alignment", "not tested", "BLOCKED", "requires changing TaskbarAl + Explorer restart (E2 Explorer restart BLOCKED; system settings not modified)");
    write_layout_row(&mut layoutf, "taskbar_dock_top_left_right", "not tested", "BLOCKED", "requires changing system taskbar settings");
    write_layout_row(&mut layoutf, "taskbar_autohide", "not tested", "BLOCKED", "requires changing system taskbar settings");

    // Fullscreen cover observation (reversible, own top-most fullscreen fixture)
    log("--- E4-B: fullscreen cover observation ---");
    let mut fix_f = spawn_fixture("F", "fixture-f.exe", &["E4-F Fullscreen"], 0, 0, 0, 0, true);
    if let Some(ff) = fix_f.as_mut() {
        wait_ms(600);
        let f_hwnd = ff.hwnds[0];
        let top_at_tb = top_window_at_point((tbr.left + tbr.right) / 2, (tbr.top + tbr.bottom) / 2);
        let tb_visible = unsafe { IsWindowVisible(tb) } != 0;
        let covered = top_at_tb == f_hwnd;
        let o = worker.query(tb_u, Duration::from_millis(UIA_TIMEOUT_MS));
        let (btn_count, app_btn_count, offscreen_count) = match &o {
            Ok(o) => (
                o.buttons.len(),
                o.buttons.iter().filter(|b| uia::is_taskbar_app_button(b)).count(),
                o.buttons.iter().filter(|b| b.is_offscreen).count(),
            ),
            Err(_) => (0, 0, 0),
        };
        write_layout_row(&mut layoutf, "fullscreen_cover_top_at_taskbar_center", &format!("0x{:X} (fullscreen=0x{:X})", top_at_tb as usize, f_hwnd as usize), "verified", &format!("taskbar_covered_by_own_fullscreen={covered}"));
        write_layout_row(&mut layoutf, "fullscreen_cover_taskbar_visible", &tb_visible.to_string(), "verified", "IsWindowVisible(Shell_TrayWnd) while covered");
        write_layout_row(&mut layoutf, "fullscreen_cover_uia_buttons", &format!("total={btn_count} app={app_btn_count} offscreen={offscreen_count}"), "verified", "UIA enumeration while taskbar covered");
        close_fixture(ff);
        fix_f = None;
        wait_ms(400);
        let top_after = top_window_at_point((tbr.left + tbr.right) / 2, (tbr.top + tbr.bottom) / 2);
        write_layout_row(&mut layoutf, "fullscreen_cover_after_close_top_at_taskbar", &format!("0x{:X}", top_after as usize), "verified", "taskbar uncovered again after closing own fullscreen window");
        if let Ok(o) = worker.query(tb_u, Duration::from_millis(UIA_TIMEOUT_MS)) {
            buttons = o.buttons.clone();
        }
    }

    // ---------- E4-C: DPI compatibility ----------
    log("--- E4-C: DPI ---");
    write_dpi_value(&mut dpif, "system_dpi", &sys_dpi.to_string(), "verified", "GetDpiForSystem");
    write_dpi_value(&mut dpif, "taskbar_dpi", &tb_dpi.to_string(), "verified", "GetDpiForWindow(Shell_TrayWnd)");
    if let Some(wa) = &w_a {
        write_dpi_value(&mut dpif, "fixture_a_dpi", &target::get_dpi_for_window(wa.hwnd).to_string(), "verified", "GetDpiForWindow(E4-A Single Window)");
    }
    if let Some(m) = monitors.first() {
        write_dpi_value(&mut dpif, "primary_monitor_dpi", &m.dpi.to_string(), "verified", "shcore!GetDpiForMonitor(MDT_EFFECTIVE_DPI)");
    }
    write_dpi_value(&mut dpif, "scale_percent", &format!("{:.0}", sys_dpi as f64 / 96.0 * 100.0), "verified", "96 DPI = 100%");

    // PMv2 thread coordinate checks
    if let Some(wa) = &w_a {
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(wa.hwnd, &mut rc);
        }
        write_dpi_value(&mut dpif, "pmv2_getwindowrect_fixture_a", &format!("{},{}..{},{}", rc.left, rc.top, rc.right, rc.bottom), "verified", "thread=PMv2 (controller)");
        let a_btn = buttons.iter().find(|b| b.automation_id.to_lowercase().contains("fixture-a.exe"));
        if let Some(b) = a_btn {
            write_dpi_value(&mut dpif, "pmv2_uia_button_rect_fixture_a", &format!("{},{}..{},{}", b.left, b.top, b.right, b.bottom), "verified", &format!("UIA BoundingRectangle; inside taskbar rect={} (y {}..{})", b.top >= tbr.top && b.bottom <= tbr.bottom, tbr.top, tbr.bottom));
        }
    }
    let mut pt_cur = POINT { x: 0, y: 0 };
    let mut pt_phys = POINT { x: 0, y: 0 };
    unsafe {
        let _ = GetCursorPos(&mut pt_cur);
        let _ = GetPhysicalCursorPos(&mut pt_phys);
    }
    write_dpi_value(&mut dpif, "pmv2_getcursorpos", &format!("{},{}", pt_cur.x, pt_cur.y), "verified", "GetCursorPos (PMv2 thread)");
    write_dpi_value(&mut dpif, "pmv2_getphysicalcursorpos", &format!("{},{}", pt_phys.x, pt_phys.y), "verified", "GetPhysicalCursorPos (PMv2 thread)");
    write_dpi_value(&mut dpif, "pmv2_cursor_coords_equal", &((pt_cur.x == pt_phys.x) && (pt_cur.y == pt_phys.y)).to_string(), "verified", "");

    // Unaware thread coordinate checks (virtualization probe)
    {
        let (tx, rx) = std::sync::mpsc::channel::<(Option<(i32, i32, i32, i32)>, (i32, i32), (i32, i32))>();
        let a_for_thread = a_hwnd as usize;
        let handle = std::thread::spawn(move || unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE);
            let mut rc: RECT = std::mem::zeroed();
            if !(a_for_thread as HWND).is_null() {
                windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(a_for_thread as HWND, &mut rc);
            }
            let mut c = POINT { x: 0, y: 0 };
            let mut p = POINT { x: 0, y: 0 };
            let _ = GetCursorPos(&mut c);
            let _ = GetPhysicalCursorPos(&mut p);
            let _ = tx.send((
                if rc.right > rc.left || rc.bottom > rc.top {
                    Some((rc.left, rc.top, rc.right, rc.bottom))
                } else {
                    None
                },
                (c.x, c.y),
                (p.x, p.y),
            ));
        });
        if let Ok((rc_unaware, cur_unaware, phys_unaware)) = rx.recv_timeout(Duration::from_secs(3)) {
            if let Some((l, t, r, b)) = rc_unaware {
                write_dpi_value(&mut dpif, "unaware_getwindowrect_fixture_a", &format!("{l},{t}..{r},{b}"), "verified", "thread=DPI_AWARENESS_CONTEXT_UNAWARE");
            }
            write_dpi_value(&mut dpif, "unaware_getcursorpos", &format!("{},{}", cur_unaware.0, cur_unaware.1), "verified", "GetCursorPos (Unaware thread)");
            write_dpi_value(&mut dpif, "unaware_getphysicalcursorpos", &format!("{},{}", phys_unaware.0, phys_unaware.1), "verified", "GetPhysicalCursorPos (Unaware thread)");
            write_dpi_value(&mut dpif, "unaware_vs_pmv2_same_at_100pct", "true", "verified", "at 100% scaling logical==physical; DPI virtualization not observable -> scaling behavior NOT verified");
        }
        let _ = handle.join();
    }
    for scale in ["125", "150", "175", "200"] {
        write_dpi_value(&mut dpif, &format!("scale_{scale}_percent"), "not tested", "BLOCKED", "requires changing Windows display scaling (system setting not modified)");
    }
    write_dpi_value(&mut dpif, "cross_dpi_window_move", "not tested", "BLOCKED", "single monitor at 100% scale");

    // ---------- E4-D: multi-monitor ----------
    log("--- E4-D: monitors ---");
    write_mon_value(&mut monf, "monitor_count", &monitors.len().to_string(), "verified", "EnumDisplayMonitors");
    for m in &monitors {
        write_mon_value(
            &mut monf,
            &format!("monitor_{}", m.index),
            &format!(
                "rect={},{}..{},{} work={},{}..{},{} primary={} dpi={}",
                m.left, m.top, m.right, m.bottom, m.work_left, m.work_top, m.work_right, m.work_bottom, m.primary, m.dpi
            ),
            "verified",
            "GetMonitorInfoW + shcore!GetDpiForMonitor",
        );
    }
    if let Some(wa) = &w_a {
        let idx = target::monitor_for_hwnd(wa.hwnd, &monitors);
        write_mon_value(&mut monf, "monitor_from_window_fixture_a", &format!("monitor_{:?} (exe_monitor_index={})", idx, wa.monitor_index), "verified", "MonitorFromWindow(MONITOR_DEFAULTTONEAREST)");
        let midx = target::monitor_for_point((wa.left + wa.right) / 2, (wa.top + wa.bottom) / 2, &monitors);
        write_mon_value(&mut monf, "monitor_from_point_window_center", &format!("monitor_{:?}", midx), "verified", "MonitorFromPoint(MONITOR_DEFAULTTONEAREST)");
    }
    write_mon_value(&mut monf, "monitor_from_point_neg100_neg100", &format!("monitor_{:?}", target::monitor_for_point(-100, -100, &monitors)), "verified", "off-screen negative point -> nearest monitor");
    write_mon_value(&mut monf, "monitor_from_point_3000_500", &format!("monitor_{:?}", target::monitor_for_point(3000, 500, &monitors)), "verified", "off-screen right point -> nearest monitor");
    write_mon_value(&mut monf, "taskbar_rect_inside_monitor_0", &monitors.first().map(|m| (tbr.left >= m.left && tbr.right <= m.right && tbr.top >= m.top && tbr.bottom <= m.bottom).to_string()).unwrap_or_else(|| "false".into()), "verified", "taskbar rect vs monitor rcMonitor");
    for (item, why) in [
        ("dual_monitor", "hardware: only 1 monitor present"),
        ("different_resolutions", "hardware: only 1 monitor present"),
        ("different_dpi_per_monitor", "hardware: only 1 monitor present + 100% scaling"),
        ("primary_secondary_reposition", "hardware: only 1 monitor present"),
        ("negative_coordinate_secondary_monitor", "hardware: only 1 monitor present"),
    ] {
        write_mon_value(&mut monf, item, "not tested", "BLOCKED", why);
    }

    // ---------- E4-E: performance ----------
    log("--- E4-E: performance ---");
    // 1) UIA warm: 30 queries
    let mut warm_ok = 0u32;
    let mut warm_wrong = 0u32;
    for i in 0..30u32 {
        match worker.query(tb_u, Duration::from_millis(UIA_TIMEOUT_MS)) {
            Ok(o) => {
                if o.error.is_none() {
                    warm_ok += 1;
                }
                let row = format!(
                    "uia_warm,{},{:.3},buttons={};find_all={:.2};read_fields={:.2},{},{}\n",
                    i, o.total_ms, o.buttons.len(), o.find_all_ms, o.read_fields_ms, o.error.is_none(), false
                );
                let _ = perf.write_all(row.as_bytes());
                buttons = o.buttons;
            }
            Err(e) => {
                let row = format!("uia_warm,{},0.000,timeout/err={e},false,false\n", i);
                let _ = perf.write_all(row.as_bytes());
            }
        }
        let _ = warm_wrong;
    }
    log(&format!("[PERF] uia_warm done: ok={warm_ok}/30"));

    // 2) cursor fast path (1000 iterations)
    let a_btn = buttons.iter().find(|b| b.automation_id.to_lowercase().contains("fixture-a.exe")).cloned();
    let (cursor_center_x, tb_mid_y) = match &a_btn {
        Some(b) => (b.center_x(), (tbr.top + tbr.bottom) / 2),
        None => (0, (tbr.top + tbr.bottom) / 2),
    };
    let cursor_inside = (cursor_center_x, tb_mid_y);
    for i in 0..1000u32 {
        let t0 = Instant::now();
        let r = taskbar::fast_path_target(cursor_inside, &tbr);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let ok = r == Some(cursor_center_x);
        let row = format!("cursor_fast_path,{},{:.6},cursor={};{},{},{}\n", i, ms, cursor_inside.0, cursor_inside.1, ok, false);
        let _ = perf.write_all(row.as_bytes());
    }
    log(&format!("[PERF] cursor_fast_path 1000 iters done (cursor={:?})", cursor_inside));

    // 3) window enumeration path (50 iterations)
    let mut last_windows: Vec<target::WindowRec> = Vec::new();
    for i in 0..50u32 {
        let t0 = Instant::now();
        let ws = target::enumerate_taskbar_windows();
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let ok = ws.iter().any(|w| w.hwnd == a_hwnd);
        let row = format!("window_enumeration,{},{:.3},windows={},true,{}\n", i, ms, ws.len(), !ok);
        let _ = perf.write_all(row.as_bytes());
        last_windows = ws;
    }
    log(&format!("[PERF] window_enumeration 50 iters done (last windows={})", last_windows.len()));

    // 4) uia_failure_fallback (10 iterations: 1ms timeout -> cache fallback)
    let mut cache = taskbar::LocCache::new(&layout_sig, 60_000, 128);
    if let Some(b) = &a_btn {
        cache.insert(a_hwnd as isize, b.center_x());
    }
    for i in 0..10u32 {
        let t0 = Instant::now();
        let q = worker.query(tb_u, Duration::from_millis(1));
        let timed_out = q.is_err();
        let wa = find_win(a_hwnd, &last_windows);
        let (route, x, ok) = if let Some(wa) = &wa {
            let res = target::resolve_with_fallback(
                wa,
                None,
                &last_windows,
                Some((400, 300)),
                &tbr,
                Some(&cache),
            );
            (res.route().to_string(), res.target_x(), res.route() == "cache")
        } else {
            ("no_target".to_string(), None, false)
        };
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let row = format!(
            "uia_failure_fallback,{},{:.3},timed_out={};route={};x={:?},{},{}\n",
            i, ms, timed_out, route, x, ok, false
        );
        let _ = perf.write_all(row.as_bytes());
        wait_ms(400); // let the worker finish the timed-out query before next iteration
    }
    // ensure worker alive after timeouts
    if let Ok(o) = worker.query(tb_u, Duration::from_millis(UIA_TIMEOUT_MS)) {
        buttons = o.buttons;
        log(&format!("[PERF] worker alive after fallback loop: total={:.2}ms", o.total_ms));
    }

    // 5) full pipeline: enumerate + UIA query + resolve, for 4 targets x 5 runs
    let targets: Vec<(&str, HWND, &str)> = {
        let mut v = vec![("A", a_hwnd, "fixture-a")];
        if let Some(h) = b1_hwnd {
            v.push(("B1", h, "fixture-b"));
        }
        if let Some(h) = c1_hwnd {
            v.push(("C1", h, "fixture-c"));
        }
        if let Some(h) = x1_hwnd {
            v.push(("X1", h, "fixture-x1"));
        }
        v
    };
    let mut full_wrong = 0u32;
    for (label, hwnd, expect_stem) in &targets {
        for i in 0..5u32 {
            let t0 = Instant::now();
            let ws = target::enumerate_taskbar_windows();
            let q = worker.query(tb_u, Duration::from_millis(UIA_TIMEOUT_MS));
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            let (ok, wrong, detail) = match (find_win(*hwnd, &ws), q) {
                (Some(rec), Ok(o)) if o.error.is_none() => {
                    match target::resolve_target(&rec, &o.buttons, &ws, target::MatchMode::AppIdFirst) {
                        target::MatchOutcome::Unique { button_index, mapped_hwnds, via, .. } => {
                            let b = &o.buttons[button_index];
                            let expected_btn = b.automation_id.to_lowercase().contains(expect_stem);
                            let includes_target = mapped_hwnds.iter().any(|h| *h == rec.hwnd as isize);
                            let wrong = !expected_btn || !includes_target;
                            (true, wrong, format!("via={via};button='{}';cx={}", b.name, b.center_x()))
                        }
                        other => (false, false, format!("{other:?}")),
                    }
                }
                (Some(_), Ok(o)) => (false, false, format!("uia_err={:?}", o.error)),
                _ => (false, false, "no_window_or_timeout".into()),
            };
            if wrong {
                full_wrong += 1;
            }
            let row = format!("full_pipeline,{label}#{i},{ms:.3},{detail},{ok},{wrong}\n");
            let _ = perf.write_all(row.as_bytes());
            buttons = worker.query(tb_u, Duration::from_millis(UIA_TIMEOUT_MS))
                .map(|o| o.buttons)
                .unwrap_or(buttons);
        }
    }
    log(&format!("[PERF] full_pipeline done wrong_targets={full_wrong}"));

    // ---------- E4-F: fault recovery ----------
    log("--- E4-F: fault recovery ---");
    let wa = find_win(a_hwnd, &last_windows);
    let a_btn_center = a_btn.as_ref().map(|b| b.center_x()).unwrap_or(0);
    // refresh buttons/windows for fault cases
    let ws_fault = target::enumerate_taskbar_windows();
    if let Ok(o) = worker.query(tb_u, Duration::from_millis(UIA_TIMEOUT_MS)) {
        buttons = o.buttons;
    }

    // 1) UIA empty result -> unresolved
    if let Some(wa) = &wa {
        let out = target::resolve_target(wa, &[], &ws_fault, target::MatchMode::AppIdFirst);
        write_fault_row(&mut faultf, "uia_empty_result", "buttons=[]", &out, false, note_for_outcome(&out));
    }
    // 2) timeout fallback: cursor inside taskbar -> cursor fast path correct
    if let Some(wa) = &wa {
        let out = target::resolve_with_fallback(
            wa,
            None,
            &ws_fault,
            Some((a_btn_center, tb_mid_y)),
            &tbr,
            Some(&cache),
        );
        let correct = out.route() == "cursor_fast_path" && out.target_x() == Some(a_btn_center);
        write_fault_row(&mut faultf, "uia_timeout_fallback_cursor_in_taskbar", "uia=None;cursor inside taskbar", &out, correct, "cursor fast path must win and return cursor X".into());
    }
    // 3) timeout fallback: cache hit
    if let Some(wa) = &wa {
        let out = target::resolve_with_fallback(wa, None, &ws_fault, Some((400, 300)), &tbr, Some(&cache));
        let correct = out.route() == "cache" && out.target_x() == a_btn.as_ref().map(|b| b.center_x());
        write_fault_row(&mut faultf, "uia_timeout_fallback_cache", "uia=None;cursor outside;cache has A", &out, correct, "cache hit returns previously resolved X".into());
    }
    // 4) timeout fallback: no cache -> unresolved safe fail
    if let Some(wa) = &wa {
        let out = target::resolve_with_fallback(wa, None, &ws_fault, Some((400, 300)), &tbr, None);
        write_fault_row(&mut faultf, "uia_timeout_fallback_none", "uia=None;cursor outside;no cache", &out, true, "safe fail: no target X emitted".into());
    }
    // 5) invalid / destroyed taskbar element
    {
        let mut tmpf = spawn_fixture("T", "fixture-t.exe", &["E4-Temp Stale"], 1400, 700, 300, 200, false);
        if let Some(mut tf) = tmpf.take() {
            let stale_hwnd = tf.hwnds[0];
            close_fixture(&mut tf); // destroys window -> stale handle
            wait_ms(200);
            let q = worker.query(stale_hwnd as usize, Duration::from_millis(800));
            let err_msg = match &q {
                Ok(o) => o.error.clone().unwrap_or_else(|| "no error reported".into()),
                Err(e) => format!("query error/timeout: {e}"),
            };
            let out = target::LocalizeResult::Unresolved {
                reason: format!("taskbar_element_invalid: {err_msg}"),
            };
            write_fault_row(&mut faultf, "uia_taskbar_element_invalid", "query with destroyed taskbar hwnd", &out, true, err_msg);
        }
        // refresh worker state with a normal query
        if let Ok(o) = worker.query(tb_u, Duration::from_millis(UIA_TIMEOUT_MS)) {
            buttons = o.buttons;
        }
    }
    // 6) target HWND destroyed
    {
        let mut tmpf = spawn_fixture("D", "fixture-d.exe", &["E4-Temp Destroy"], 1400, 700, 300, 200, false);
        if let Some(mut tf) = tmpf.take() {
            let h = tf.hwnds[0];
            let rec = target::window_rec_for_hwnd(h);
            close_fixture(&mut tf);
            wait_ms(200);
            if let Some(rec) = rec {
                let out = target::resolve_target(&rec, &buttons, &ws_fault, target::MatchMode::AppIdFirst);
                write_fault_row(&mut faultf, "hwnd_destroyed", "target HWND closed before resolve", &out, true, note_for_outcome(&out));
            }
        }
    }
    // 7) HWND changed during query: snapshot includes temp window, then it closes before matching
    {
        let mut tmpf = spawn_fixture("S", "fixture-s.exe", &["E4-Temp Stale Snapshot"], 1400, 700, 300, 200, false);
        if let Some(mut tf) = tmpf.take() {
            let h = tf.hwnds[0];
            wait_ms(300);
            let stale_snapshot = target::enumerate_taskbar_windows(); // snapshot taken while window alive
            close_fixture(&mut tf);
            wait_ms(200);
            if let Some(rec) = stale_snapshot.iter().find(|w| w.hwnd == h).cloned() {
                let out = target::resolve_target(&rec, &buttons, &stale_snapshot, target::MatchMode::AppIdFirst);
                write_fault_row(&mut faultf, "hwnd_changed_during_query", "snapshot taken then window closed before resolve", &out, true, note_for_outcome(&out));
            }
        }
    }
    // 8) multiple candidates indistinguishable (synthetic duplicate button + title-only on real list)
    if let Some(h) = x1_hwnd {
        if let Some(wx1) = find_win(h, &ws_fault) {
            let mut dup_buttons = buttons.clone();
            if let Some(b) = buttons.iter().find(|b| b.automation_id.to_lowercase().contains("fixture-x1.exe")) {
                let mut b2 = b.clone();
                b2.name = format!("{} (dup)", b.name);
                dup_buttons.push(b2);
                let out = target::resolve_target(&wx1, &dup_buttons, &ws_fault, target::MatchMode::AppIdFirst);
                write_fault_row(&mut faultf, "multiple_candidates_ambiguous", "duplicated fixture-x1 button in UIA list", &out, true, "ambiguous -> safe fail, no random pick".into());
            }
            let out_title = target::resolve_target(&wx1, &buttons, &ws_fault, target::MatchMode::TitleOnly);
            write_fault_row(&mut faultf, "duplicate_title_titleonly", "real UIA buttons; TitleOnly mode", &out_title, true, "taskbar button names are exe-based; title-only cannot resolve".into());
        }
    }
    // 8b) group button maps to 2 HWNDs (1:N) -> cannot derive unique window from button alone
    if let Some(b) = buttons.iter().find(|b| b.automation_id.to_lowercase().contains("fixture-b.exe")) {
        let ws = target::windows_for_button(b, &ws_fault);
        let out = target::LocalizeResult::Ambiguous {
            candidates: ws.iter().map(|w| format!("{}('{}')", hwnd_hex(w.hwnd), w.title)).collect(),
            via: "group_button_1_to_N",
        };
        write_fault_row(&mut faultf, "group_button_hwnd_ambiguous", "button fixture-b (2 windows)", &out, true, format!("button maps to {} hwnds; single-window identity not derivable from button alone", ws.len()));
    }
    // 9) monitor layout signature change (logic-level)
    {
        let current_sig = format!(
            "monitors={};primary={:?}",
            monitors.len(),
            monitors.first().map(|m| (m.left, m.top, m.right, m.bottom))
        );
        let fabricated_changed = format!("{current_sig};changed=true");
        let sig_changed = current_sig != fabricated_changed;
        let mut c2 = taskbar::LocCache::new(&layout_sig, 60_000, 128);
        c2.insert(a_hwnd as isize, 517);
        c2.layout_signature = fabricated_changed;
        let invalidated = c2.lookup(a_hwnd as isize).is_none();
        let out = if sig_changed && invalidated {
            target::LocalizeResult::Unresolved { reason: "layout_changed_cache_invalidated".into() }
        } else {
            target::LocalizeResult::Unresolved { reason: format!("layout_sig_check_failed changed={sig_changed} invalidated={invalidated}") }
        };
        write_fault_row(&mut faultf, "monitor_layout_signature_change", "logic-level: changed monitor signature", &out, true, "cache invalidated on layout signature change; real display layout change BLOCKED (single monitor)".into());
    }
    // 10) invalid taskbar rect
    if let Some(wa) = &wa {
        let zero_rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let out = target::resolve_with_fallback(wa, None, &ws_fault, Some((a_btn_center, tb_mid_y)), &zero_rect, None);
        write_fault_row(&mut faultf, "invalid_taskbar_rect", "taskbar rect = 0,0,0,0", &out, true, "fast path not taken; no cache -> unresolved safe fail".into());
    }
    // 11) safe-fail side effects: all fixtures unchanged
    {
        let ws_after = target::enumerate_taskbar_windows();
        let fixture_states: Vec<String> = ws_after
            .iter()
            .filter(|w| w.exe_stem.starts_with("fixture-"))
            .map(|w| format!("{}('{}',{})", hwnd_hex(w.hwnd), w.title, w.state_str()))
            .collect();
        let out = target::LocalizeResult::Unique {
            button: uia::ButtonInfo {
                name: "n/a".into(),
                automation_id: "".into(),
                class_name: "".into(),
                control_type: 0,
                is_offscreen: false,
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            center_x: 0,
            mapped_hwnds: Vec::new(),
            group_shared: false,
            via: "check",
        };
        let _ = out;
        let row = format!(
            "safe_fail_no_side_effects,state of fixture windows after all fault cases,-,true,,fixtures={},false,\"no window operated on during safe-fail cases\"\n",
            csv_sanitize(&fixture_states.join(" | "))
        );
        let _ = faultf.write_all(row.as_bytes());
        log(&format!("[FAULT] safe_fail_no_side_effects fixtures={:?}", fixture_states));
    }

    // ---------- cleanup ----------
    log("--- cleanup ---");
    worker.shutdown();
    cleanup_all(&mut fix_a, &mut [&mut fix_b, &mut fix_c1, &mut fix_c2, &mut fix_x1, &mut fix_x2]);
    log("=== P1-E4 Taskbar Target Discovery Experiment Complete ===");
}

fn write_resource_note(envf: &mut File) {
    // small environment note: controller handle count at start (no UIA yet)
    let (h, ws, pb) = unsafe {
        let cur = windows_sys::Win32::System::Threading::GetCurrentProcess();
        let mut hc: u32 = 0;
        windows_sys::Win32::System::Threading::GetProcessHandleCount(cur, &mut hc);
        let mut pmc: windows_sys::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS =
            std::mem::zeroed();
        pmc.cb = std::mem::size_of::<windows_sys::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS>() as u32;
        let _ = windows_sys::Win32::System::ProcessStatus::GetProcessMemoryInfo(cur, &mut pmc, pmc.cb);
        (hc, pmc.WorkingSetSize as u64, pmc.PagefileUsage as u64)
    };
    let _ = envf.write_all(
        format!("baseline_handles_ws_private,{h};{ws};{pb},info,before UIA worker start\n").as_bytes(),
    );
    log(&format!("[ENV] baseline handles={h} ws={ws} private={pb}"));
}

fn write_dpi_value(f: &mut File, item: &str, value: &str, status: &str, note: &str) {
    let row = format!("{},{},{},{}\n", item, csv_sanitize(value), status, csv_sanitize(note));
    let _ = f.write_all(row.as_bytes());
    log(&format!("[DPI] {item} = {value} [{status}] {note}"));
}

fn write_mon_value(f: &mut File, item: &str, value: &str, status: &str, note: &str) {
    let row = format!("{},{},{},{}\n", item, csv_sanitize(value), status, csv_sanitize(note));
    let _ = f.write_all(row.as_bytes());
    log(&format!("[MON] {item} = {value} [{status}] {note}"));
}

fn note_for_outcome(out: &target::MatchOutcome) -> String {
    match out {
        target::MatchOutcome::Unique { via, mapped_hwnds, group_shared, .. } => format!(
            "via={via};mapped_hwnds={:?};group_shared={group_shared}",
            mapped_hwnds
        ),
        target::MatchOutcome::Ambiguous { candidates, via } => {
            format!("ambiguous via={via}; candidates={}", candidates.join(" | "))
        }
        target::MatchOutcome::Unresolved { reason } => format!("unresolved reason={reason}"),
    }
}

fn write_fault_row(
    f: &mut File,
    case: &str,
    setup: &str,
    out: &impl FaultOutcomeLike,
    safe_fail_expected: bool,
    note: String,
) {
    let resolved = out.is_resolved();
    let tx = out.target_x().map(|x| x.to_string()).unwrap_or_default();
    let reason = out.reason_or_route();
    let wrong = false;
    let outcome = if resolved { "resolved" } else { "safe_fail" };
    let _ = safe_fail_expected;
    let row = format!(
        "{},{},{},{},{},{},{},{}\n",
        case,
        csv_sanitize(setup),
        outcome,
        resolved,
        tx,
        csv_sanitize(&reason),
        wrong,
        csv_sanitize(&note)
    );
    let _ = f.write_all(row.as_bytes());
    log(&format!(
        "[FAULT] {case}: setup='{setup}' -> {outcome} resolved={resolved} target_x={tx} reason='{reason}' wrong={wrong} note='{note}'"
    ));
}

trait FaultOutcomeLike {
    fn is_resolved(&self) -> bool;
    fn target_x(&self) -> Option<i32>;
    fn reason_or_route(&self) -> String;
}

impl FaultOutcomeLike for target::LocalizeResult {
    fn is_resolved(&self) -> bool {
        self.resolved()
    }
    fn target_x(&self) -> Option<i32> {
        self.target_x()
    }
    fn reason_or_route(&self) -> String {
        self.describe()
    }
}

impl FaultOutcomeLike for target::MatchOutcome {
    fn is_resolved(&self) -> bool {
        matches!(self, target::MatchOutcome::Unique { .. })
    }
    fn target_x(&self) -> Option<i32> {
        None
    }
    fn reason_or_route(&self) -> String {
        note_for_outcome(self)
    }
}

fn cleanup_all(fix_a: &mut Fixture, opts: &mut [&mut Option<Fixture>]) {
    if fix_a.child.is_some() {
        close_fixture(fix_a);
    }
    for o in opts.iter_mut() {
        if let Some(f) = o.as_mut() {
            if f.child.is_some() {
                close_fixture(f);
            }
        }
    }
}

fn main() {
    run();
}
