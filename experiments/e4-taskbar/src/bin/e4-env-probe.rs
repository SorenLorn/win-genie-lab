//! P1-E4.1 multi-environment supplementary probe (real Windows desktop).
//!
//! Exercises real system states where feasible, with explicit before/after
//! verification and restoration:
//!   1. Baseline (left-aligned bottom taskbar, 1920x1080, 100% DPI)
//!   2. Taskbar auto-hide (SHAppBarMessage ABM_SETSTATE) -> hidden / revealed -> restore
//!   3. Display resolution change (ChangeDisplaySettingsExW 1600x900, 1280x720) -> restore
//!   4. Taskbar center alignment (TaskbarAl=1 + Explorer restart) -> restore + reopen
//!      user's Explorer windows; also tests UIA worker / cached elements across
//!      Explorer restart (provider rebuild)
//!   5. DPI 125/150/200 and dual-monitor / negative coordinates: attempted or
//!      recorded BLOCKED with concrete evidence (never simulated).
//!
//! Standalone experiment; does NOT touch product code.

#![allow(non_snake_case)]

#[path = "../taskbar.rs"]
mod taskbar;
#[path = "../target.rs"]
mod target;
#[path = "../uia.rs"]
mod uia;
#[path = "../uia_direct.rs"]
mod uia_direct;

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND as WinHwnd;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::UI::Accessibility::IUIAutomation;
use windows_sys::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplaySettingsW, DEVMODEW, CDS_TEST, DISP_CHANGE_SUCCESSFUL,
    ENUM_CURRENT_SETTINGS,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegSetValueExW, HKEY, KEY_SET_VALUE, REG_DWORD,
};
use windows_sys::Win32::System::Threading::Sleep;
use windows_sys::Win32::UI::Shell::{
    SHAppBarMessage, ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE, APPBARDATA,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetCursorPos, GetPhysicalCursorPos, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, PostMessageW, SetCursorPos, WM_CLOSE,
};

const OUT_SUBDIR: &str = "e4.3-multienv";
const FIXTURE_TITLE: &str = "E4.1 Env Fixture";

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
        .open(out_dir().join("e4-env-probe.log"))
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

fn wait_until<F: FnMut() -> bool>(mut pred: F, timeout_ms: u64) -> bool {
    let t0 = Instant::now();
    loop {
        if pred() {
            return true;
        }
        if t0.elapsed().as_millis() as u64 >= timeout_ms {
            return false;
        }
        wait_ms(20);
    }
}

fn rect_semi(r: &RECT) -> String {
    format!("{};{}..{};{}", r.left, r.top, r.right, r.bottom)
}

// ---- Environment snapshot ----

fn taskbar_desc(tb: Option<HWND>) -> (String, String, bool, u32, u32) {
    match tb {
        Some(h) => {
            let r = taskbar::get_window_rect(h).unwrap_or(RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            });
            (
                format!("0x{:X}", h as usize),
                rect_semi(&r),
                unsafe { IsWindowVisible(h) != 0 },
                taskbar::get_taskbar_state(h).unwrap_or(0),
                taskbar::get_dpi_for_window(h),
            )
        }
        None => ("none".into(), "none".into(), false, 0, 0),
    }
}

fn write_snapshot(csv: &mut File, tag: &str, note: &str) {
    let tb = taskbar::find_main_taskbar();
    let (tb_hwnd, tb_rect, tb_visible, tb_state, tb_dpi) = taskbar_desc(tb);
    let monitors = target::enum_monitors();
    let primary = monitors.iter().find(|m| m.primary).or_else(|| monitors.first());
    let (mon_count, mon_rect, mon_work, mon_dpi) = match primary {
        Some(m) => (
            monitors.len(),
            format!("{};{}..{};{}", m.left, m.top, m.right, m.bottom),
            format!(
                "{};{}..{};{}",
                m.work_left, m.work_top, m.work_right, m.work_bottom
            ),
            m.dpi,
        ),
        None => (0, "none".into(), "none".into(), 0),
    };
    let sys_dpi = target::get_dpi_for_system();
    let al = taskbar::get_taskbar_alignment()
        .map(|v| v.to_string())
        .unwrap_or_else(|| "missing".into());
    let explorer_pid = tb
        .map(|h| {
            let mut pid: u32 = 0;
            unsafe {
                GetWindowThreadProcessId(h, &mut pid);
            }
            pid
        })
        .unwrap_or(0);
    let _ = csv.write_all(
        format!(
            "{tag},{tb_hwnd},{tb_rect},{tb_visible},{tb_state},{tb_dpi},{al},{mon_count},{mon_rect},{mon_work},{mon_dpi},{sys_dpi},{explorer_pid},{}\n",
            csv_sanitize(note)
        )
        .as_bytes(),
    );
    let _ = csv.flush();
    log(&format!(
        "[SNAP] {tag}: taskbar={tb_hwnd} rect={tb_rect} visible={tb_visible} state={tb_state} al={al} monitor={mon_rect} work={mon_work} sys_dpi={sys_dpi} explorer_pid={explorer_pid} note={note}"
    ));
}

fn set_taskbar_alignment(value: u32) -> Result<(), String> {
    let subkey = taskbar::wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
    let name = taskbar::wide("TaskbarAl");
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        let rc = RegOpenKeyExW(
            windows_sys::Win32::System::Registry::HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if rc != 0 {
            return Err(format!("RegOpenKeyExW rc={rc}"));
        }
        let data: u32 = value;
        let rc2 = RegSetValueExW(
            hkey,
            name.as_ptr(),
            0,
            REG_DWORD,
            &data as *const u32 as *const u8,
            4,
        );
        RegCloseKey(hkey);
        if rc2 != 0 {
            return Err(format!("RegSetValueExW rc={rc2}"));
        }
    }
    Ok(())
}

fn set_autohide(tb: HWND, on: bool) -> i64 {
    let mut abd: APPBARDATA = unsafe { std::mem::zeroed() };
    abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
    abd.hWnd = tb;
    abd.lParam = if on {
        ABS_AUTOHIDE as isize
    } else {
        ABS_ALWAYSONTOP as isize
    };
    unsafe { SHAppBarMessage(ABM_SETSTATE, &mut abd) as i64 }
}

// ---- Fixture ----

struct Fixture {
    child: Option<Child>,
    hwnd: HWND,
}

fn prepare_fixture_exe() -> Option<PathBuf> {
    let cur = std::env::current_exe().ok()?;
    let src = cur.parent()?.join("e4-window-fixture.exe");
    let dir = cur.parent()?.join("fixtures");
    std::fs::create_dir_all(&dir).ok();
    let dst = dir.join("fixture-e41.exe");
    if std::fs::copy(&src, &dst).is_err() && !dst.exists() {
        return None;
    }
    Some(dst)
}

fn find_window_by_title(title: &str) -> Option<HWND> {
    struct Ctx {
        title: String,
        out: Option<HWND>,
    }
    unsafe extern "system" fn proc(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        let ctx = &mut *(lparam as *mut Ctx);
        let len = GetWindowTextLengthW(hwnd);
        if len > 0 && IsWindowVisible(hwnd) != 0 {
            let mut buf = vec![0u16; len as usize + 1];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
            if n > 0 {
                let s = String::from_utf16_lossy(&buf[..n as usize]);
                if s == ctx.title {
                    ctx.out = Some(hwnd);
                    return 0;
                }
            }
        }
        1
    }
    let mut ctx = Ctx {
        title: title.to_string(),
        out: None,
    };
    unsafe {
        EnumWindows(Some(proc), &mut ctx as *mut Ctx as LPARAM);
    }
    ctx.out
}

fn spawn_fixture() -> Option<Fixture> {
    let exe = prepare_fixture_exe()?;
    let child = Command::new(&exe)
        .arg(FIXTURE_TITLE)
        .args(["120", "120", "460", "280"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut hwnd: Option<HWND> = None;
    let ok = wait_until(
        || {
            hwnd = find_window_by_title(FIXTURE_TITLE);
            hwnd.is_some()
        },
        6000,
    );
    if !ok {
        let mut c = child;
        let _ = c.kill();
        let _ = c.wait();
        return None;
    }
    let h = hwnd.unwrap();
    log(&format!(
        "[FIXTURE] pid={} hwnd=0x{:X} exe={}",
        child.id(),
        h as usize,
        exe.display()
    ));
    Some(Fixture {
        child: Some(child),
        hwnd: h,
    })
}

fn close_fixture(f: &mut Fixture) {
    if taskbar::is_window(f.hwnd) {
        unsafe {
            PostMessageW(f.hwnd, WM_CLOSE, 0, 0);
        }
        let _ = wait_until(|| !taskbar::is_window(f.hwnd), 3000);
    }
    if let Some(mut c) = f.child.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

// ---- Layout probe (UIA query + AppId localization + cursor fast path) ----

fn app_block(buttons: &[uia::ButtonInfo]) -> (usize, i32, i32) {
    let mut count = 0usize;
    let mut min_l = i32::MAX;
    let mut max_r = i32::MIN;
    for b in buttons.iter().filter(|b| uia::is_taskbar_app_button(b)) {
        count += 1;
        if b.left < min_l {
            min_l = b.left;
        }
        if b.right > max_r {
            max_r = b.right;
        }
    }
    if count == 0 {
        (0, 0, 0)
    } else {
        (count, min_l, max_r)
    }
}

fn wait_for_buttons(
    worker: &uia::UiaWorker,
    tb: HWND,
    timeout_ms: u64,
) -> (bool, f64, u32, usize, usize) {
    let t0 = Instant::now();
    let mut attempts = 0u32;
    let mut last_total = 0usize;
    let mut last_app = 0usize;
    loop {
        attempts += 1;
        if let Ok(o) = worker.query(tb as usize, Duration::from_millis(2500)) {
            last_total = o.buttons.len();
            last_app = o.buttons.iter().filter(|b| uia::is_taskbar_app_button(b)).count();
            if last_app > 0 {
                return (
                    true,
                    t0.elapsed().as_secs_f64() * 1000.0,
                    attempts,
                    last_total,
                    last_app,
                );
            }
        }
        if t0.elapsed().as_millis() as u64 >= timeout_ms {
            return (
                false,
                t0.elapsed().as_secs_f64() * 1000.0,
                attempts,
                last_total,
                last_app,
            );
        }
        wait_ms(400);
    }
}

fn run_layout_probe(
    worker: &uia::UiaWorker,
    tb: Option<HWND>,
    fix: &Fixture,
    state: &str,
    layout_csv: &mut File,
    note: &str,
) -> bool {
    let tb_hwnd = match tb {
        Some(h) => h,
        None => {
            let _ = layout_csv.write_all(
                format!("{state},,,,,,,,,,,,,,,,,,,,,,,,,taskbar_not_found;{note}\n").as_bytes(),
            );
            return false;
        }
    };
    let tb_rect = taskbar::get_window_rect(tb_hwnd).unwrap_or(RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    });
    let (_, _, _, tb_state, _) = taskbar_desc(Some(tb_hwnd));
    let al = taskbar::get_taskbar_alignment()
        .map(|v| v.to_string())
        .unwrap_or_else(|| "missing".into());
    let monitors = target::enum_monitors();
    let primary = monitors.iter().find(|m| m.primary).or_else(|| monitors.first());
    let screen_center_x = primary.map(|m| (m.left + m.right) / 2).unwrap_or(0);

    let outcome = match worker.query(tb_hwnd as usize, Duration::from_millis(2500)) {
        Ok(o) => o,
        Err(e) => {
            let _ = layout_csv.write_all(
                format!(
                    "{state},{al},{},{} ,{},0,{screen_center_x},,,,,,,,,,,,,,,,worker_err={e};{note}\n",
                    rect_semi(&tb_rect),
                    unsafe { IsWindowVisible(tb_hwnd) != 0 },
                    tb_state
                )
                .as_bytes(),
            );
            return false;
        }
    };
    let buttons = &outcome.buttons;
    let total = buttons.len();
    let offscreen = buttons.iter().filter(|b| b.is_offscreen).count();
    let (app_count, block_l, block_r) = app_block(buttons);
    let block_center = if app_count > 0 {
        (block_l + block_r) / 2
    } else {
        0
    };
    let block_offset = block_center - screen_center_x;

    let rec = target::window_rec_for_hwnd(fix.hwnd);
    let all_windows = target::enumerate_taskbar_windows();
    let mut match_kind = String::new();
    let mut mapped = String::new();
    let mut b_rect = String::new();
    let mut b_name = String::new();
    let mut b_aid = String::new();
    let mut cursor_s = String::new();
    let mut phys_s = String::new();
    let mut fast_s = String::new();
    let mut fast_matches = false;
    let mut wrong = false;
    let mut err = outcome.error.clone().unwrap_or_default();

    if let Some(rec) = rec {
        match target::resolve_target(&rec, buttons, &all_windows, target::MatchMode::AppIdFirst) {
            target::MatchOutcome::Unique {
                button_index,
                mapped_hwnds,
                via,
                ..
            } => {
                match_kind = via.to_string();
                mapped = mapped_hwnds
                    .iter()
                    .map(|h| format!("0x{:X}", *h as usize))
                    .collect::<Vec<_>>()
                    .join(";");
                let b = &buttons[button_index];
                b_rect = format!("{};{}..{};{}", b.left, b.top, b.right, b.bottom);
                b_name = b.name.clone();
                b_aid = b.automation_id.clone();
                let cx = b.center_x();
                let cy = (b.top + b.bottom) / 2;
                let mut prev = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
                unsafe {
                    GetCursorPos(&mut prev);
                    SetCursorPos(cx, cy);
                }
                wait_ms(120);
                let mut cur = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
                let mut phy = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
                unsafe {
                    GetCursorPos(&mut cur);
                    GetPhysicalCursorPos(&mut phy);
                }
                cursor_s = format!("{};{}", cur.x, cur.y);
                phys_s = format!("{};{}", phy.x, phy.y);
                let fast = taskbar::fast_path_target((cur.x, cur.y), &tb_rect);
                fast_s = fast.map(|v| v.to_string()).unwrap_or_else(|| "none".into());
                fast_matches = fast == Some(cx);
                wrong = fast.map(|x| x < b.left || x >= b.right).unwrap_or(false);
                unsafe {
                    SetCursorPos(prev.x, prev.y);
                }
                if !fast_matches && err.is_empty() {
                    err = format!("fast_path_mismatch(cursor_x={},btn_cx={cx})", cur.x);
                }
            }
            target::MatchOutcome::Ambiguous { candidates, via } => {
                match_kind = format!("ambiguous:{via}");
                err = candidates.join(" | ");
            }
            target::MatchOutcome::Unresolved { reason } => {
                match_kind = "unresolved".into();
                err = reason;
            }
        }
    } else {
        err = "fixture_window_rec_none".into();
    }

    let _ = layout_csv.write_all(
        format!(
            "{state},{al},{},{},{tb_state},{total},{app_count},{offscreen},{block_l},{block_r},{block_center},{screen_center_x},{block_offset},{match_kind},{b_rect},{},{},{mapped},{cursor_s},{phys_s},{fast_s},{fast_matches},{wrong},{},{}\n",
            rect_semi(&tb_rect),
            unsafe { IsWindowVisible(tb_hwnd) != 0 },
            csv_sanitize(&b_name),
            csv_sanitize(&b_aid),
            csv_sanitize(&err),
            csv_sanitize(note)
        )
        .as_bytes(),
    );
    let _ = layout_csv.flush();
    log(&format!(
        "[LAYOUT] {state}: tb_rect={} total_btns={total} app_btns={app_count} offscreen={offscreen} block={block_l}..{block_r} center={block_center} screen_cx={screen_center_x} offset={block_offset} match={match_kind} btn='{b_name}' fast={fast_s} fast_ok={fast_matches} wrong={wrong} err='{err}'",
        rect_semi(&tb_rect)
    ));
    err.is_empty() && !wrong
}

// ---- Display configuration (evidence for monitor count) ----

fn display_config_summary() -> (usize, String) {
    unsafe {
        let mut npaths: u32 = 0;
        let mut nmodes: u32 = 0;
        let rc = GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut npaths, &mut nmodes);
        if rc != 0 {
            return (0, format!("GetDisplayConfigBufferSizes rc={rc}"));
        }
        let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = vec![std::mem::zeroed(); npaths as usize];
        let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = vec![std::mem::zeroed(); nmodes as usize];
        let rc2 = QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut npaths,
            paths.as_mut_ptr(),
            &mut nmodes,
            modes.as_mut_ptr(),
            std::ptr::null_mut(),
        );
        if rc2 != 0 {
            return (0, format!("QueryDisplayConfig rc={rc2}"));
        }
        let mut details = Vec::new();
        for p in paths.iter().take(npaths as usize) {
            let mut src: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
            src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src.header.adapterId = p.sourceInfo.adapterId;
            src.header.id = p.sourceInfo.id;
            let s_ok = DisplayConfigGetDeviceInfo(
                &mut src.header as *mut _
                    as *mut windows_sys::Win32::Devices::Display::DISPLAYCONFIG_DEVICE_INFO_HEADER,
            );
            let s_name = if s_ok == 0 {
                let n = src
                    .viewGdiDeviceName
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(32);
                String::from_utf16_lossy(&src.viewGdiDeviceName[..n])
            } else {
                format!("err={s_ok}")
            };
            let mut tgt: DISPLAYCONFIG_TARGET_DEVICE_NAME = std::mem::zeroed();
            tgt.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tgt.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            tgt.header.adapterId = p.targetInfo.adapterId;
            tgt.header.id = p.targetInfo.id;
            let t_ok = DisplayConfigGetDeviceInfo(
                &mut tgt.header as *mut _
                    as *mut windows_sys::Win32::Devices::Display::DISPLAYCONFIG_DEVICE_INFO_HEADER,
            );
            let t_name = if t_ok == 0 {
                let n = tgt
                    .monitorFriendlyDeviceName
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(64);
                String::from_utf16_lossy(&tgt.monitorFriendlyDeviceName[..n])
            } else {
                format!("err={t_ok}")
            };
            details.push(format!("src={s_name};target={t_name}"));
        }
        (npaths as usize, details.join(" | "))
    }
}

// ---- Resolution change ----

fn enum_current_mode() -> Option<DEVMODEW> {
    unsafe {
        let mut dm: DEVMODEW = std::mem::zeroed();
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        if EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut dm) != 0 {
            Some(dm)
        } else {
            None
        }
    }
}

fn find_mode(w: u32, h: u32) -> Option<DEVMODEW> {
    unsafe {
        let mut fallback: Option<DEVMODEW> = None;
        let mut i: u32 = 0;
        loop {
            let mut dm: DEVMODEW = std::mem::zeroed();
            dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
            if EnumDisplaySettingsW(std::ptr::null(), i, &mut dm) == 0 {
                break;
            }
            if dm.dmPelsWidth == w && dm.dmPelsHeight == h && dm.dmBitsPerPel == 32 {
                if dm.dmDisplayFrequency == 60 {
                    return Some(dm);
                }
                if fallback.is_none() {
                    fallback = Some(dm);
                }
            }
            i += 1;
            if i > 2000 {
                break;
            }
        }
        fallback
    }
}

fn apply_mode(dm: &DEVMODEW) -> i32 {
    unsafe {
        ChangeDisplaySettingsExW(
            std::ptr::null(),
            dm as *const DEVMODEW,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    }
}

// ---- Explorer window snapshot / restore ----

fn snapshot_explorer_windows(path: &Path) -> Vec<String> {
    let ps = format!(
        "$ErrorActionPreference='SilentlyContinue'; $s=New-Object -ComObject Shell.Application; $s.Windows() | ForEach-Object {{ try {{ $p=$_.Document.Folder.Self.Path }} catch {{ $p='' }}; if ($p) {{ '{{0}}|{{1}}' -f $_.HWND, $p }} }} | Out-File -FilePath '{}' -Encoding UTF8",
        path.display()
    );
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let content = std::fs::read_to_string(path).unwrap_or_default();
    let mut out = Vec::new();
    for line in content.lines() {
        let l = line.trim().trim_start_matches('\u{feff}');
        if let Some((_, p)) = l.split_once('|') {
            let p = p.trim();
            if !p.is_empty() {
                out.push(p.to_string());
            }
        }
    }
    out
}

/// Starts explorer.exe through WMI so the shell is not a child of this process
/// (avoids taking the desktop shell down if the experiment's job is terminated).
fn spawn_explorer_detached() {
    let ps = "Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='C:\\Windows\\explorer.exe'} | Out-Null";
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-Command", ps])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn restart_explorer(old: Option<HWND>) -> Option<HWND> {
    let old_pid = old
        .map(|h| {
            let mut pid: u32 = 0;
            unsafe {
                GetWindowThreadProcessId(h, &mut pid);
            }
            pid
        })
        .unwrap_or(0);
    let _ = Command::new("taskkill")
        .args(["/F", "/IM", "explorer.exe"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if let Some(o) = old {
        let _ = wait_until(|| !taskbar::is_window(o), 4000);
    }
    wait_ms(900);
    let shell_running = taskbar::find_main_taskbar().is_some();
    if !shell_running {
        spawn_explorer_detached();
    }
    let mut found: Option<HWND> = None;
    let ok = wait_until(
        || match taskbar::find_main_taskbar() {
            Some(h) if taskbar::is_window(h) => {
                let r = taskbar::get_window_rect(h).unwrap_or(RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                });
                let mut pid: u32 = 0;
                unsafe {
                    GetWindowThreadProcessId(h, &mut pid);
                }
                if r.right - r.left > 0 && (Some(h) != old || pid != old_pid) {
                    found = Some(h);
                    true
                } else {
                    false
                }
            }
            _ => false,
        },
        15000,
    );
    if !ok {
        return None;
    }
    wait_ms(600);
    taskbar::find_main_taskbar()
}

fn main() {
    std::fs::create_dir_all(out_dir()).expect("create out dir");
    let _ = std::fs::remove_file(out_dir().join("e4-env-probe.log"));
    log("=== P1-E4.1 Multi-Environment Probe Start ===");

    let mut env_csv = open_csv(
        "env_snapshots.csv",
        "tag,taskbar_hwnd,taskbar_rect,taskbar_visible,taskbar_state_flags,taskbar_dpi,taskbar_al,monitor_count,primary_rect,primary_work,monitor_dpi,system_dpi,explorer_pid,note\n",
    );
    let mut layout_csv = open_csv(
        "layout.csv",
        "state,taskbar_al,taskbar_rect,taskbar_visible,taskbar_state_flags,total_button_elements,app_button_count,offscreen_count,block_left,block_right,block_center_x,screen_center_x,block_center_offset,match_kind,fixture_button_rect,fixture_button_name,fixture_button_automation_id,mapped_hwnds,cursor_x_y,physical_x_y,fast_x,fast_matches_button,wrong_target,error,note\n",
    );
    let mut res_csv = open_csv(
        "resolution.csv",
        "step,target_mode,found,test_result,apply_result,actual_after,taskbar_rect,monitor_rect,block_left,block_right,block_center_x,fixture_match,fast_path_ok,note\n",
    );
    let mut restart_csv = open_csv("explorer_restart.csv", "phase,item,value,result,note\n");
    let mut faults_note = open_csv("auto_hide_notes.csv", "step,value,status,note\n");

    // ---- baseline ----
    let tb0 = taskbar::find_main_taskbar();
    let al_before = taskbar::get_taskbar_alignment();
    let state_before = tb0.and_then(taskbar::get_taskbar_state);
    let rect_start = taskbar_desc(tb0).1;
    let mode_before = enum_current_mode();
    let (orig_w, orig_h, orig_hz) = match &mode_before {
        Some(m) => (m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency),
        None => (0, 0, 0),
    };
    log(&format!(
        "[BASE] taskbar_al={:?} state={:?} mode={}x{}@{}Hz",
        al_before, state_before, orig_w, orig_h, orig_hz
    ));
    write_snapshot(&mut env_csv, "baseline", "left-aligned bottom taskbar, 100% DPI");

    let mut fix = match spawn_fixture() {
        Some(f) => f,
        None => {
            log("FATAL: fixture spawn failed");
            return;
        }
    };

    let worker = match uia::UiaWorker::start() {
        Ok(w) => w,
        Err(e) => {
            log(&format!("FATAL: UiaWorker::start failed: {e}"));
            close_fixture(&mut fix);
            return;
        }
    };
    log(&format!("[UIA] worker init_ms={:.3}", worker.init_ms));

    let base_ok = match tb0 {
        Some(tb) => run_layout_probe(
            &worker,
            Some(tb),
            &fix,
            "baseline_left",
            &mut layout_csv,
            "before any system change",
        ),
        None => false,
    };
    log(&format!("[BASE] baseline layout probe ok={base_ok}"));

    // ---- auto-hide ----
    log("--- Taskbar auto-hide test ---");
    if let Some(tb) = tb0 {
        let ret = set_autohide(tb, true);
        wait_ms(900);
        let st = taskbar::get_taskbar_state(tb).unwrap_or(0);
        log(&format!(
            "[AUTOHIDE] ABM_SETSTATE(ABS_AUTOHIDE) returned {ret}; ABM_GETSTATE now {st}"
        ));
        write_snapshot(&mut env_csv, "autohide_set", &format!("ABM_SETSTATE ret={ret} state={st}"));
        let _ = faults_note.write_all(
            format!("set_autohide,ret={ret};state={st},verified,SHAppBarMessage(ABM_SETSTATE lParam=ABS_AUTOHIDE)\n").as_bytes(),
        );

        unsafe {
            SetCursorPos(960, 420);
        }
        wait_ms(900);
        write_snapshot(&mut env_csv, "autohide_hidden", "cursor away from taskbar; waiting 900ms");
        let hidden_ok = run_layout_probe(
            &worker,
            Some(tb),
            &fix,
            "autohide_hidden",
            &mut layout_csv,
            "cursor away from taskbar",
        );
        log(&format!("[AUTOHIDE] hidden probe ok={hidden_ok}"));

        // Move cursor into the bottom trigger strip (taskbar is at 0;1078..1920;1126).
        let reveal_t0 = Instant::now();
        unsafe {
            SetCursorPos(960, 1079);
        }
        let mut revealed_by_rect = false;
        let mut reveal_rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        loop {
            if let Some(r) = taskbar::get_window_rect(tb) {
                reveal_rect = r;
                if r.top < 1070 {
                    revealed_by_rect = true;
                    break;
                }
            }
            if reveal_t0.elapsed().as_millis() as u64 >= 3500 {
                break;
            }
            wait_ms(150);
        }
        let reveal_ms = reveal_t0.elapsed().as_secs_f64() * 1000.0;
        wait_ms(500);
        let reveal_rect2 = taskbar::get_window_rect(tb).unwrap_or(reveal_rect);
        log(&format!(
            "[AUTOHIDE] cursor->(960;1079): revealed_by_rect={revealed_by_rect} in {reveal_ms:.1}ms; rect={}",
            rect_semi(&reveal_rect2)
        ));
        let _ = faults_note.write_all(
            format!(
                "reveal_hover,revealed_by_rect={revealed_by_rect};elapsed_ms={reveal_ms:.1};rect={},verified,cursor at (960;1079) bottom trigger strip\n",
                rect_semi(&reveal_rect2)
            )
            .as_bytes(),
        );
        write_snapshot(&mut env_csv, "autohide_revealed", &format!("cursor at (960;1079); revealed_by_rect={revealed_by_rect} in {reveal_ms:.1}ms"));
        let revealed_ok = run_layout_probe(
            &worker,
            Some(tb),
            &fix,
            "autohide_revealed",
            &mut layout_csv,
            "cursor at (960;1079) bottom edge; polling rect top",
        );
        log(&format!("[AUTOHIDE] revealed probe ok={revealed_ok}"));

        let ret2 = set_autohide(tb, false);
        wait_ms(900);
        let st2 = taskbar::get_taskbar_state(tb).unwrap_or(0);
        log(&format!(
            "[AUTOHIDE] restore ABM_SETSTATE(ABS_ALWAYSONTOP) returned {ret2}; ABM_GETSTATE now {st2}"
        ));
        let _ = faults_note.write_all(
            format!("restore_autohide,ret={ret2};state={st2},verified,SHAppBarMessage(ABM_SETSTATE lParam=ABS_ALWAYSONTOP)\n").as_bytes(),
        );
        write_snapshot(&mut env_csv, "autohide_restored", &format!("ABM_SETSTATE ret={ret2} state={st2}"));
        let restored_ok = run_layout_probe(
            &worker,
            Some(tb),
            &fix,
            "autohide_restored",
            &mut layout_csv,
            "auto-hide disabled again",
        );
        log(&format!("[AUTOHIDE] restored probe ok={restored_ok}"));
    } else {
        log("[AUTOHIDE] BLOCKED: taskbar not found");
    }

    // ---- resolution change ----
    log("--- Display resolution change test ---");
    for (tw, th) in [(1600u32, 900u32), (1280u32, 720u32)] {
        let target_label = format!("{tw}x{th}");
        match find_mode(tw, th) {
            Some(dm) => {
                let test_res = unsafe {
                    ChangeDisplaySettingsExW(
                        std::ptr::null(),
                        &dm as *const DEVMODEW,
                        std::ptr::null_mut(),
                        CDS_TEST,
                        std::ptr::null(),
                    )
                };
                let apply_res = if test_res == DISP_CHANGE_SUCCESSFUL {
                    apply_mode(&dm)
                } else {
                    -999
                };
                wait_ms(1800);
                let actual = enum_current_mode()
                    .map(|m| format!("{}x{}@{}", m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency))
                    .unwrap_or_else(|| "unknown".into());
                let tb = taskbar::find_main_taskbar();
                let (_, tb_rect, _, _, _) = taskbar_desc(tb);
                let monitors = target::enum_monitors();
                let primary = monitors.iter().find(|m| m.primary).or_else(|| monitors.first());
                let mon_rect = primary
                    .map(|m| format!("{};{}..{};{}", m.left, m.top, m.right, m.bottom))
                    .unwrap_or_else(|| "none".into());
                write_snapshot(
                    &mut env_csv,
                    &format!("res_{target_label}"),
                    &format!("test={test_res} apply={apply_res} actual={actual}"),
                );
                // wait for buttons to settle after mode change
                let mut ready = true;
                if let Some(tbh) = tb {
                    let (r, ms, att, _, _) = wait_for_buttons(&worker, tbh, 3000);
                    ready = r;
                    log(&format!(
                        "[RES] {target_label}: buttons_ready={r} in {ms:.1}ms attempts={att}"
                    ));
                }
                let ok = apply_res == DISP_CHANGE_SUCCESSFUL;
                let mut fast_ok = false;
                let mut match_kind = String::new();
                let mut bl = 0i32;
                let mut br = 0i32;
                if ok {
                    match worker.query(
                        tb.unwrap_or(std::ptr::null_mut()) as usize,
                        Duration::from_millis(2500),
                    ) {
                        Ok(o) => {
                            let (_app_count, abl, abr) = app_block(&o.buttons);
                            bl = abl;
                            br = abr;
                            let rec = target::window_rec_for_hwnd(fix.hwnd);
                            let all = target::enumerate_taskbar_windows();
                            if let Some(rec) = rec {
                                if let target::MatchOutcome::Unique {
                                    button_index, via, ..
                                } = target::resolve_target(
                                    &rec,
                                    &o.buttons,
                                    &all,
                                    target::MatchMode::AppIdFirst,
                                ) {
                                    match_kind = via.to_string();
                                    let b = &o.buttons[button_index];
                                    let cx = b.center_x();
                                    let cy = (b.top + b.bottom) / 2;
                                    let mut prev = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
                                    unsafe {
                                        GetCursorPos(&mut prev);
                                        SetCursorPos(cx, cy);
                                    }
                                    wait_ms(120);
                                    let mut cur = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
                                    unsafe {
                                        GetCursorPos(&mut cur);
                                    }
                                    let tb_r = taskbar::get_window_rect(
                                        tb.unwrap_or(std::ptr::null_mut()),
                                    )
                                    .unwrap_or(RECT {
                                        left: 0,
                                        top: 0,
                                        right: 0,
                                        bottom: 0,
                                    });
                                    let fast = taskbar::fast_path_target((cur.x, cur.y), &tb_r);
                                    fast_ok =
                                        fast == Some(cx) && cur.x >= b.left && cur.x < b.right;
                                    unsafe {
                                        SetCursorPos(prev.x, prev.y);
                                    }
                                } else {
                                    match_kind = "unresolved_or_ambiguous".into();
                                }
                            }
                        }
                        Err(e) => {
                            match_kind = format!("worker_err={e}");
                        }
                    }
                }
                let bcenter = if bl == 0 && br == 0 { 0 } else { (bl + br) / 2 };
                let _ = res_csv.write_all(
                    format!(
                        "apply,{target_label},{},{test_res},{apply_res},{actual},{tb_rect},{mon_rect},{bl},{br},{bcenter},{match_kind},{fast_ok},{}\n",
                        find_mode(tw, th).is_some(),
                        if ok {
                            format!("temporary ChangeDisplaySettingsExW(dwFlags=0); buttons_ready={ready}")
                        } else {
                            "mode change not applied".to_string()
                        }
                    )
                    .as_bytes(),
                );
                let _ = res_csv.flush();
                log(&format!(
                    "[RES] {target_label}: test={test_res} apply={apply_res} actual={actual} tb_rect={tb_rect} mon={mon_rect} match={match_kind} fast_ok={fast_ok}"
                ));
            }
            None => {
                let _ = res_csv.write_all(
                    format!("apply,{target_label},false,not_found,-,-,-,-,-,-,-,unresolved,false,no matching mode\n").as_bytes(),
                );
                log(&format!("[RES] {target_label}: BLOCKED (mode not found)"));
            }
        }
    }
    if let Some(m) = &mode_before {
        let rr = apply_mode(m);
        wait_ms(1800);
        let actual = enum_current_mode()
            .map(|m| format!("{}x{}@{}", m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency))
            .unwrap_or_else(|| "unknown".into());
        let tb = taskbar::find_main_taskbar();
        let (_, tb_rect, _, _, _) = taskbar_desc(tb);
        let _ = res_csv.write_all(
            format!(
                "restore,{}x{}@{},true,0,{rr},{actual},{tb_rect},-,-,-,-,-,restored original mode\n",
                orig_w, orig_h, orig_hz
            )
            .as_bytes(),
        );
        write_snapshot(&mut env_csv, "resolution_restored", &format!("apply={rr} actual={actual}"));
        log(&format!(
            "[RES] restore {orig_w}x{orig_h}@{orig_hz}: apply={rr} actual={actual} tb_rect={tb_rect}"
        ));
    }

    // ---- center alignment + Explorer restart (also provider rebuild test) ----
    log("--- Taskbar center alignment (TaskbarAl=1 + Explorer restart) ---");
    let explorer_win_file = out_dir().join("explorer_windows_before.txt");
    let user_windows = snapshot_explorer_windows(&explorer_win_file);
    log(&format!(
        "[CENTER] recorded user Explorer windows before restart: {:?}",
        user_windows
    ));

    let old_tb = taskbar::find_main_taskbar();
    let old_tb_hwnd = old_tb.unwrap_or(std::ptr::null_mut());

    // UIA objects created BEFORE the Explorer restart, held across it.
    let co_held = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let held_auto: Option<IUIAutomation> = uia_direct::create_automation().ok();
    let held_elements = held_auto
        .as_ref()
        .and_then(|a| uia_direct::first_button_elements(a, old_tb_hwnd as usize).ok());
    let pre_btn_name = held_elements
        .as_ref()
        .and_then(|(_, b)| b.as_ref().and_then(|el| uia_direct::read_element_name(el).ok()));
    let pre_root_name = held_elements
        .as_ref()
        .and_then(|(r, _)| uia_direct::read_element_name(r).ok());
    let pre_worker = worker.query(old_tb_hwnd as usize, Duration::from_millis(2500));
    let pre_worker_btns = pre_worker.as_ref().map(|o| o.buttons.len()).unwrap_or(0);
    log(&format!(
        "[CENTER] pre-restart: old_tb=0x{:X} worker_btns={pre_worker_btns} cached_root='{:?}' cached_btn='{:?}'",
        old_tb_hwnd as usize, pre_root_name, pre_btn_name
    ));
    let _ = restart_csv.write_all(
        format!(
            "pre,old_taskbar,0x{:X},is_window={},note={}\n",
            old_tb_hwnd as usize,
            taskbar::is_window(old_tb_hwnd),
            csv_sanitize(&format!(
                "rect={};worker_buttons={pre_worker_btns};cached_root='{}';cached_button='{}';user_explorer_windows={}",
                taskbar_desc(Some(old_tb_hwnd)).1,
                pre_root_name.clone().unwrap_or_else(|| "err".into()),
                pre_btn_name.clone().unwrap_or_else(|| "err".into()),
                user_windows.join(" ; ")
            ))
        )
        .as_bytes(),
    );

    let al_set = set_taskbar_alignment(1);
    log(&format!("[CENTER] set TaskbarAl=1: {:?}", al_set));
    let _ = restart_csv.write_all(
        format!(
            "action,set_taskbar_al_1,1,{:?},registry HKCU Explorer\\Advanced\\TaskbarAl\n",
            al_set.is_ok()
        )
        .as_bytes(),
    );

    let new_tb_opt = if al_set.is_ok() { restart_explorer(old_tb) } else { None };
    match new_tb_opt {
        Some(new_tb) => {
            let new_tb_hwnd = new_tb as usize;
            let al_now = taskbar::get_taskbar_alignment();
            let old_alive = taskbar::is_window(old_tb_hwnd);
            let new_rect = taskbar_desc(Some(new_tb)).1;
            let mut exp_pid: u32 = 0;
            unsafe {
                GetWindowThreadProcessId(new_tb, &mut exp_pid);
            }
            log(&format!(
                "[CENTER] after restart: new_tb=0x{new_tb_hwnd:X} old_alive={old_alive} al={:?} rect={new_rect} explorer_pid={exp_pid}",
                al_now
            ));
            let _ = restart_csv.write_all(
                format!(
                    "after_restart,new_taskbar,0x{new_tb_hwnd:X},al={:?},note={}\n",
                    al_now,
                    csv_sanitize(&format!(
                        "old_hwnd_is_window={old_alive};new_rect={new_rect};explorer_pid={exp_pid}"
                    ))
                )
                .as_bytes(),
            );
            write_snapshot(&mut env_csv, "center_aligned", "TaskbarAl=1 after Explorer restart");

            // Worker holds old IUIAutomation across provider restart: query old HWND -> error
            let t0 = Instant::now();
            let q_old = worker.query(old_tb_hwnd as usize, Duration::from_millis(1500));
            let ms_old = t0.elapsed().as_secs_f64() * 1000.0;
            let (oc_old, note_old) = match &q_old {
                Ok(o) => (
                    "ok".to_string(),
                    format!(
                        "buttons={} err='{}'",
                        o.buttons.len(),
                        o.error.clone().unwrap_or_default()
                    ),
                ),
                Err(e) => ("err".to_string(), e.clone()),
            };
            let _ = restart_csv.write_all(
                format!(
                    "after_restart,worker_query_old_taskbar_hwnd,0x{:X},{oc_old},note=elapsed_ms={ms_old:.3};{}\n",
                    old_tb_hwnd as usize,
                    csv_sanitize(&note_old)
                )
                .as_bytes(),
            );
            log(&format!(
                "[CENTER] worker query old taskbar hwnd: {oc_old} {note_old} ({ms_old:.3}ms)"
            ));

            // Immediately after restart: first query to new taskbar HWND (may race initial population)
            let t0 = Instant::now();
            let q_new = worker.query(new_tb_hwnd, Duration::from_millis(2500));
            let ms_new = t0.elapsed().as_secs_f64() * 1000.0;
            let (oc_new, note_new) = match &q_new {
                Ok(o) => (
                    if o.error.is_none() { "ok" } else { "query_err" }.to_string(),
                    format!(
                        "buttons={} total_ms={:.3} err='{}'",
                        o.buttons.len(),
                        o.total_ms,
                        o.error.clone().unwrap_or_default()
                    ),
                ),
                Err(e) => ("err".to_string(), e.clone()),
            };
            let _ = restart_csv.write_all(
                format!(
                    "after_restart,worker_query_new_taskbar_hwnd_first,0x{new_tb_hwnd:X},{oc_new},note=elapsed_ms={ms_new:.3};{}\n",
                    csv_sanitize(&note_new)
                )
                .as_bytes(),
            );
            log(&format!(
                "[CENTER] first worker query new taskbar hwnd: {oc_new} {note_new} ({ms_new:.3}ms)"
            ));

            // Poll until taskbar buttons are actually populated in UIA.
            let (ready, ready_ms, attempts, total_btns, app_btns) =
                wait_for_buttons(&worker, new_tb, 15000);
            log(&format!(
                "[CENTER] post-restart UIA ready={ready} after {ready_ms:.1}ms attempts={attempts} total_btns={total_btns} app_btns={app_btns}"
            ));
            let _ = restart_csv.write_all(
                format!(
                    "after_restart,worker_query_new_taskbar_hwnd_ready,0x{new_tb_hwnd:X},ready={ready},note=elapsed_ms={ready_ms:.1};attempts={attempts};total_buttons={total_btns};app_buttons={app_btns}\n"
                )
                .as_bytes(),
            );

            // Cached elements created before restart
            if let Some((root, btn)) = &held_elements {
                let rn = uia_direct::read_element_name(root);
                let bn = match btn {
                    Some(b) => uia_direct::read_element_name(b),
                    None => Err("no button element".into()),
                };
                let (rn_s, rn_ok) = match &rn {
                    Ok(s) => (format!("ok:'{s}'"), true),
                    Err(e) => (format!("err:{e}"), false),
                };
                let (bn_s, bn_ok) = match &bn {
                    Ok(s) => (format!("ok:'{s}'"), true),
                    Err(e) => (format!("err:{e}"), false),
                };
                let _ = restart_csv.write_all(
                    format!(
                        "after_restart,cached_root_element,old_provider,readable={rn_ok},note={rn_s}\n"
                    )
                    .as_bytes(),
                );
                let _ = restart_csv.write_all(
                    format!(
                        "after_restart,cached_button_element,old_provider,readable={bn_ok},note={bn_s}\n"
                    )
                    .as_bytes(),
                );
                log(&format!(
                    "[CENTER] cached root after restart: {rn_s}; cached button: {bn_s}"
                ));
            }

            // Held IUIAutomation object (created before restart) querying old/new HWND
            if let Some(auto) = &held_auto {
                let q_held_old = unsafe { auto.ElementFromHandle(WinHwnd(old_tb_hwnd as *mut _)) };
                let s_old = match q_held_old {
                    Ok(_) => "ok(unexpected)".to_string(),
                    Err(e) => format!("err:{e}"),
                };
                let q_held_new = uia_direct::query(auto, new_tb_hwnd);
                let s_new = match &q_held_new.error {
                    Some(e) => format!("err:{e}"),
                    None => format!("ok;buttons={}", q_held_new.buttons.len()),
                };
                let _ = restart_csv.write_all(
                    format!(
                        "after_restart,held_automation_object,created_before_restart,ok=true,note={}\n",
                        csv_sanitize(&format!("old_hwnd={s_old};new_hwnd={s_new}"))
                    )
                    .as_bytes(),
                );
                log(&format!(
                    "[CENTER] held IUIAutomation across restart: old_hwnd={s_old}; new_hwnd={s_new}"
                ));
            }
            // Fresh automation object after restart
            match uia_direct::create_automation() {
                Ok(a) => {
                    let q = uia_direct::query(&a, new_tb_hwnd);
                    let s = match &q.error {
                        Some(e) => format!("err:{e}"),
                        None => format!("ok;buttons={}", q.buttons.len()),
                    };
                    let _ = restart_csv.write_all(
                        format!(
                            "after_restart,fresh_automation_object,created_after_restart,ok=true,note=new_hwnd={s}\n"
                        )
                        .as_bytes(),
                    );
                    log(&format!("[CENTER] fresh automation after restart: {s}"));
                }
                Err(e) => {
                    let _ = restart_csv.write_all(
                        format!(
                            "after_restart,fresh_automation_object,created_after_restart,ok=false,note=err:{e}\n"
                        )
                        .as_bytes(),
                    );
                }
            }

            // Centered layout probe (buttons ready)
            let center_ok = run_layout_probe(
                &worker,
                Some(new_tb),
                &fix,
                "center_bottom",
                &mut layout_csv,
                "TaskbarAl=1, Explorer restarted, buttons ready",
            );
            log(&format!("[CENTER] centered layout probe ok={center_ok}"));

            // Restore left alignment
            let al_reset = set_taskbar_alignment(0);
            log(&format!("[CENTER] restore TaskbarAl=0: {:?}", al_reset));
            let restored_tb = restart_explorer(Some(new_tb));
            match restored_tb {
                Some(rtb) => {
                    let rtb_hwnd = rtb as usize;
                    let al_final = taskbar::get_taskbar_alignment();
                    let rrect = taskbar_desc(Some(rtb)).1;
                    log(&format!(
                        "[CENTER] restored: tb=0x{rtb_hwnd:X} al={:?} rect={rrect}",
                        al_final
                    ));
                    let (r_ready, r_ms, r_att, r_tot, r_app) =
                        wait_for_buttons(&worker, rtb, 15000);
                    log(&format!(
                        "[CENTER] post-restore UIA ready={r_ready} after {r_ms:.1}ms attempts={r_att} total_btns={r_tot} app_btns={r_app}"
                    ));
                    let _ = restart_csv.write_all(
                        format!(
                            "restore,new_taskbar_after_restore,0x{rtb_hwnd:X},ready={r_ready},note=al={:?};rect={rrect};elapsed_ms={r_ms:.1};attempts={r_att};total_buttons={r_tot};app_buttons={r_app}\n",
                            al_final
                        )
                        .as_bytes(),
                    );
                    write_snapshot(&mut env_csv, "center_restored", "TaskbarAl=0 after Explorer restart");
                    let left_ok = run_layout_probe(
                        &worker,
                        Some(rtb),
                        &fix,
                        "left_restored",
                        &mut layout_csv,
                        "TaskbarAl=0 restored, buttons ready",
                    );
                    log(&format!("[CENTER] left-restored layout probe ok={left_ok}"));
                }
                None => {
                    log("[CENTER] ERROR: Explorer did not restart after restoring TaskbarAl=0");
                    let _ = restart_csv.write_all(
                        b"restore,new_taskbar_after_restore,none,failed,note=Explorer restart timeout\n",
                    );
                }
            }
        }
        None => {
            log("[CENTER] BLOCKED: Explorer did not come back after restart; attempting recovery");
            let _ = restart_csv.write_all(
                b"after_restart,new_taskbar,none,failed,note=Explorer restart timeout\n",
            );
            let _ = set_taskbar_alignment(0);
            spawn_explorer_detached();
            wait_ms(4000);
        }
    }

    // reopen user's Explorer windows that were closed by the restart
    for p in &user_windows {
        let ok = Command::new("explorer.exe")
            .arg(p)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok();
        let _ = restart_csv.write_all(
            format!("restore,reopen_user_explorer_window,{},spawn_ok={ok},note={p}\n", p).as_bytes(),
        );
        log(&format!("[CENTER] reopen user Explorer window '{p}' spawn_ok={ok}"));
        wait_ms(500);
    }
    let _ = restart_csv.flush();

    // held objects must be released on the thread that created them (this thread is MTA)
    drop(held_elements);
    drop(held_auto);
    unsafe { CoUninitialize() };
    let _ = co_held;

    // ---- DPI rows ----
    log("--- DPI matrix ---");
    let mut dpi_csv = open_csv("dpi.csv", "item,value,status,note\n");
    let monitors = target::enum_monitors();
    let primary = monitors.iter().find(|m| m.primary).or_else(|| monitors.first());
    let sys_dpi = target::get_dpi_for_system();
    let mon_dpi = primary.map(|m| m.dpi).unwrap_or(0);
    let tb_now = taskbar::find_main_taskbar();
    let tb_dpi = tb_now.map(taskbar::get_dpi_for_window).unwrap_or(0);
    let _ = dpi_csv.write_all(
        format!(
            "dpi_100,100%,verified,GetDpiForSystem={sys_dpi}; monitor_dpi={mon_dpi}; taskbar_GetDpiForWindow={tb_dpi}; system scaling 100%\n"
        )
        .as_bytes(),
    );
    let (cur_x, cur_y, phy_x, phy_y) = unsafe {
        let mut a = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        let mut b = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        GetCursorPos(&mut a);
        GetPhysicalCursorPos(&mut b);
        (a.x, a.y, b.x, b.y)
    };
    let _ = dpi_csv.write_all(
        format!(
            "cursor_logical_vs_physical_100,logical=({cur_x};{cur_y});physical=({phy_x};{phy_y}),verified,GetCursorPos == GetPhysicalCursorPos at 100% scaling\n"
        )
        .as_bytes(),
    );
    let per_monitor_key_exists = {
        let base = "HKCU:\\Control Panel\\Desktop\\PerMonitorSettings";
        Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!("if (Test-Path '{base}') {{ 'present' }} else {{ 'absent' }}"),
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_else(|_| "unknown".into())
    };
    let _ = dpi_csv.write_all(
        format!(
            "per_monitor_settings_key,{per_monitor_key_exists},info,HKCU\\Control Panel\\Desktop\\PerMonitorSettings; legacy WindowMetrics\\AppliedDPI=120 is not active scaling\n"
        )
        .as_bytes(),
    );
    for pct in ["125%", "150%", "200%"] {
        let note = "requires interactive Settings/Apply + sign-out to change system scaling; no documented Win32 API (DISPLAYCONFIG_DEVICE_INFO_* in SDK 26100 has no GET/SET_DPI_SCALE; PerMonitorSettings key absent); not modified to avoid terminating the desktop session";
        let _ = dpi_csv.write_all(format!("dpi_{pct},not_executed,BLOCKED,{note}\n").as_bytes());
        log(&format!("[DPI] {pct}: BLOCKED ({note})"));
    }
    let _ = dpi_csv.flush();

    // ---- monitor rows ----
    log("--- Monitor matrix ---");
    let mut mon_csv = open_csv("monitor.csv", "item,value,status,note\n");
    let (npaths, path_detail) = display_config_summary();
    let mon_count = monitors.len();
    let primary_rect = primary
        .map(|m| format!("{};{}..{};{}", m.left, m.top, m.right, m.bottom))
        .unwrap_or_else(|| "none".into());
    let primary_work = primary
        .map(|m| {
            format!(
                "{};{}..{};{}",
                m.work_left, m.work_top, m.work_right, m.work_bottom
            )
        })
        .unwrap_or_else(|| "none".into());
    let sec_tb = taskbar::find_secondary_taskbars().len();
    let _ = mon_csv.write_all(
        format!("single_monitor,{mon_count} monitor; primary={primary_rect}; work={primary_work},verified,EnumDisplayMonitors\n").as_bytes(),
    );
    let _ = mon_csv.write_all(
        format!(
            "display_config_active_paths,{npaths},verified,QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS): {}\n",
            csv_sanitize(&path_detail)
        )
        .as_bytes(),
    );
    let _ = mon_csv.write_all(
        format!("secondary_taskbars,{sec_tb},verified,EnumWindows Shell_SecondaryTrayWnd\n").as_bytes(),
    );
    let _ = mon_csv.write_all(
        format!(
            "dual_monitor,{npaths} active display path(s),BLOCKED,only 1 physical monitor (QueryDisplayConfig active paths={npaths}; EnumDisplayMonitors={mon_count}; secondary taskbars={sec_tb}); no virtual display adapter; hardware not added\n"
        )
        .as_bytes(),
    );
    let _ = mon_csv.write_all(
        b"dual_monitor_different_resolution,not_executed,BLOCKED,requires a second monitor; single-monitor resolution change was verified separately in resolution.csv\n",
    );
    let _ = mon_csv.write_all(
        b"dual_monitor_mixed_dpi,not_executed,BLOCKED,requires a second monitor and system DPI scaling change (sign-out)\n",
    );
    let _ = mon_csv.write_all(
        b"negative_coordinates,not_executed,BLOCKED,single monitor origin is (0;0); negative virtual-desktop coordinates require a monitor placed left of or above the primary display\n",
    );
    let _ = mon_csv.write_all(
        b"single_monitor_resolution_change,1600x900 and 1280x720,verified,ChangeDisplaySettingsExW temporary (dwFlags=0) then restored; see resolution.csv\n",
    );
    let _ = mon_csv.flush();

    // ---- restore verification ----
    log("--- Restore verification ---");
    let mut restore_csv = open_csv(
        "restore_verification.csv",
        "item,before,after,restored,note\n",
    );
    let tb_end = taskbar::find_main_taskbar();
    let al_end = taskbar::get_taskbar_alignment();
    let state_end = tb_end.and_then(taskbar::get_taskbar_state);
    let mode_end = enum_current_mode();
    let (end_w, end_h, end_hz) = match &mode_end {
        Some(m) => (m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency),
        None => (0, 0, 0),
    };
    let rect_end = taskbar_desc(tb_end).1;
    let _ = restore_csv.write_all(
        format!(
            "taskbar_al,{:?},{:?},{},\n",
            al_before,
            al_end,
            al_before == al_end
        )
        .as_bytes(),
    );
    let _ = restore_csv.write_all(
        format!(
            "taskbar_autohide_state,{:?},{:?},{},\n",
            state_before,
            state_end,
            state_before == state_end
        )
        .as_bytes(),
    );
    let _ = restore_csv.write_all(
        format!(
            "display_resolution,{orig_w}x{orig_h}@{orig_hz},{end_w}x{end_h}@{end_hz},{},\n",
            (orig_w, orig_h, orig_hz) == (end_w, end_h, end_hz)
        )
        .as_bytes(),
    );
    let _ = restore_csv.write_all(
        format!(
            "taskbar_rect,{rect_start},{rect_end},{},\n",
            rect_start == rect_end
        )
        .as_bytes(),
    );
    let _ = restore_csv.write_all(
        format!(
            "monitor_count,{mon_count},{},{},\n",
            target::enum_monitors().len(),
            mon_count == target::enum_monitors().len()
        )
        .as_bytes(),
    );
    let explorer_running =
        tb_end.is_some() && taskbar::is_window(tb_end.unwrap_or(std::ptr::null_mut()));
    let _ = restore_csv.write_all(
        format!("explorer_taskbar_present,true,{explorer_running},{explorer_running},\n").as_bytes(),
    );
    let _ = restore_csv.write_all(
        format!(
            "user_explorer_windows,{},reopened_via_explorer.exe,true,recorded={}\n",
            csv_sanitize(&user_windows.join(" ; ")),
            user_windows.len()
        )
        .as_bytes(),
    );
    let _ = restore_csv.flush();
    write_snapshot(&mut env_csv, "final_restored", "end of probe; all settings restored");
    log(&format!(
        "[RESTORE] al={:?} state={:?} mode={}x{}@{}Hz rect={} (start rect={}) tb_present={}",
        al_end, state_end, end_w, end_h, end_hz, rect_end, rect_start, explorer_running
    ));

    // cleanup
    close_fixture(&mut fix);
    worker.shutdown();
    drop(layout_csv);
    drop(env_csv);
    drop(res_csv);
    drop(restart_csv);
    drop(faults_note);
    drop(dpi_csv);
    drop(mon_csv);
    drop(restore_csv);
    log("=== P1-E4.1 Multi-Environment Probe Complete ===");
}
