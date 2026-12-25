//! Focused re-test of centered taskbar layout + cursor fast path (follow-up to
//! the multi-environment probe where the centered-state SetCursorPos landed at
//! an unexpected position). Restores left alignment and UIA readiness.
#![allow(non_snake_case)]

#[path = "../taskbar.rs"]
mod taskbar;
#[path = "../target.rs"]
mod target;
#[path = "../uia.rs"]
mod uia;

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegSetValueExW, HKEY, KEY_SET_VALUE, REG_DWORD,
};
use windows_sys::Win32::System::Threading::Sleep;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetCursorPos, GetPhysicalCursorPos, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, SetCursorPos, WindowFromPoint,
};

const FIXTURE_TITLE: &str = "E4.1 Env Fixture";

fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("out")
        .join("e4.3-multienv")
}

fn log(msg: &str) {
    let line = format!("[{}] {}\n", taskbar::now_ms(), msg);
    print!("{}", line);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_dir().join("center_retest.log"))
    {
        let _ = f.write_all(line.as_bytes());
    }
}

fn wait_ms(ms: u32) {
    unsafe { Sleep(ms) }
}

fn rect_semi(r: &RECT) -> String {
    format!("{};{}..{};{}", r.left, r.top, r.right, r.bottom)
}

fn set_taskbar_alignment(value: u32) -> bool {
    let subkey = taskbar::wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
    let name = taskbar::wide("TaskbarAl");
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(
            windows_sys::Win32::System::Registry::HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        ) != 0
        {
            return false;
        }
        let data: u32 = value;
        let rc = RegSetValueExW(
            hkey,
            name.as_ptr(),
            0,
            REG_DWORD,
            &data as *const u32 as *const u8,
            4,
        );
        RegCloseKey(hkey);
        rc == 0
    }
}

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
        let t0 = Instant::now();
        while taskbar::is_window(o) && t0.elapsed() < Duration::from_secs(4) {
            wait_ms(20);
        }
    }
    wait_ms(900);
    if taskbar::find_main_taskbar().is_none() {
        spawn_explorer_detached();
    }
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(15) {
        if let Some(h) = taskbar::find_main_taskbar() {
            let mut pid: u32 = 0;
            unsafe {
                GetWindowThreadProcessId(h, &mut pid);
            }
            let r = taskbar::get_window_rect(h).unwrap_or(RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            });
            if r.right - r.left > 0 && (Some(h) != old || pid != old_pid) {
                wait_ms(600);
                return taskbar::find_main_taskbar();
            }
        }
        wait_ms(20);
    }
    None
}

fn wait_ready(worker: &uia::UiaWorker, tb: HWND, timeout_ms: u64) -> (bool, f64, u32, usize) {
    let t0 = Instant::now();
    let mut attempts = 0;
    loop {
        attempts += 1;
        if let Ok(o) = worker.query(tb as usize, Duration::from_millis(2500)) {
            let app = o.buttons.iter().filter(|b| uia::is_taskbar_app_button(b)).count();
            if app > 0 {
                return (true, t0.elapsed().as_secs_f64() * 1000.0, attempts, o.buttons.len());
            }
        }
        if t0.elapsed().as_millis() as u64 >= timeout_ms {
            return (false, t0.elapsed().as_secs_f64() * 1000.0, attempts, 0);
        }
        wait_ms(400);
    }
}

fn find_window_by_title(title: &str) -> Option<HWND> {
    struct Ctx {
        title: String,
        out: Option<HWND>,
    }
    unsafe extern "system" fn proc(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        let ctx = &mut *(lparam as *mut Ctx);
        let len = GetWindowTextLengthW(hwnd);
        if len > 0 {
            let mut buf = vec![0u16; len as usize + 1];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
            if n > 0 && String::from_utf16_lossy(&buf[..n as usize]) == ctx.title {
                ctx.out = Some(hwnd);
                return 0;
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

fn setup_fixture() -> Option<HWND> {
    if let Some(h) = find_window_by_title(FIXTURE_TITLE) {
        return Some(h);
    }
    let cur = std::env::current_exe().ok()?;
    let exe = cur.parent()?.join("fixtures").join("fixture-e41.exe");
    if !exe.exists() {
        return None;
    }
    let _child = Command::new(&exe)
        .arg(FIXTURE_TITLE)
        .args(["120", "120", "460", "280"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(6) {
        if let Some(h) = find_window_by_title(FIXTURE_TITLE) {
            return Some(h);
        }
        wait_ms(50);
    }
    None
}

fn probe_state(
    worker: &uia::UiaWorker,
    tb: HWND,
    fix_hwnd: HWND,
    state: &str,
    csv: &mut File,
) {
    let tb_rect = taskbar::get_window_rect(tb).unwrap_or(RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    });
    let o = match worker.query(tb as usize, Duration::from_millis(2500)) {
        Ok(o) => o,
        Err(e) => {
            log(&format!("[{state}] worker err: {e}"));
            return;
        }
    };
    let app: Vec<&uia::ButtonInfo> = o
        .buttons
        .iter()
        .filter(|b| uia::is_taskbar_app_button(b))
        .collect();
    let block_l = app.iter().map(|b| b.left).min().unwrap_or(0);
    let block_r = app.iter().map(|b| b.right).max().unwrap_or(0);
    let block_c = if app.is_empty() { 0 } else { (block_l + block_r) / 2 };
    let screen_cx = target::enum_monitors()
        .iter()
        .find(|m| m.primary)
        .map(|m| (m.left + m.right) / 2)
        .unwrap_or(0);
    let rec = match target::window_rec_for_hwnd(fix_hwnd) {
        Some(r) => r,
        None => {
            log(&format!("[{state}] fixture window rec none"));
            return;
        }
    };
    let all = target::enumerate_taskbar_windows();
    let idx = match target::resolve_target(&rec, &o.buttons, &all, target::MatchMode::AppIdFirst) {
        target::MatchOutcome::Unique { button_index, via, .. } => {
            log(&format!("[{state}] resolved via={via} button_index={button_index}"));
            button_index
        }
        other => {
            log(&format!("[{state}] resolve failed: {other:?}"));
            return;
        }
    };
    let b = &o.buttons[idx];
    let cx = b.center_x();
    let cy = (b.top + b.bottom) / 2;
    let btn_rect = format!("{};{}..{};{}", b.left, b.top, b.right, b.bottom);

    for attempt in 1..=3 {
        let mut prev = POINT { x: 0, y: 0 };
        unsafe {
            GetCursorPos(&mut prev);
            let ok = SetCursorPos(cx, cy);
            let err = GetLastError();
            wait_ms(180);
            let mut cur = POINT { x: 0, y: 0 };
            let mut phy = POINT { x: 0, y: 0 };
            GetCursorPos(&mut cur);
            GetPhysicalCursorPos(&mut phy);
            let wfp = WindowFromPoint(POINT { x: cx, y: cy });
            let wfp_cls = if wfp.is_null() {
                "null".to_string()
            } else {
                taskbar::get_class_name(wfp)
            };
            let wfp_root = windows_sys::Win32::UI::WindowsAndMessaging::GetAncestor(
                wfp,
                windows_sys::Win32::UI::WindowsAndMessaging::GA_ROOT,
            );
            let wfp_root_cls = taskbar::get_class_name(wfp_root);
            let fast = taskbar::fast_path_target((cur.x, cur.y), &tb_rect);
            let fast_ok = fast == Some(cx);
            let wrong = fast.map(|x| x < b.left || x >= b.right).unwrap_or(false);
            let _ = csv.write_all(
                format!(
                    "{state},{attempt},{block_l},{block_r},{block_c},{screen_cx},{block_c}-{screen_cx},{btn_rect},{cx};{cy},{ok},{err},{cur_x};{cur_y},{phy_x};{phy_y},{fast_str},{fast_ok},{wrong},{wfp_cls},{wfp_root_cls},{prev_x};{prev_y}\n",
                    cur_x = cur.x,
                    cur_y = cur.y,
                    phy_x = phy.x,
                    phy_y = phy.y,
                    fast_str = fast.map(|v| v.to_string()).unwrap_or_else(|| "none".into()),
                    prev_x = prev.x,
                    prev_y = prev.y
                )
                .as_bytes(),
            );
            let _ = csv.flush();
            log(&format!(
                "[{state}] attempt#{attempt}: btn_rect={btn_rect} center=({cx};{cy}) SetCursorPos_ok={ok} last_err={err} cursor=({};{}) physical=({};{}) fast={:?} fast_ok={fast_ok} WindowFromPoint=({wfp_cls} root={wfp_root_cls}) prev=({};{})",
                cur.x, cur.y, phy.x, phy.y, fast, prev.x, prev.y
            ));
            SetCursorPos(prev.x, prev.y);
        }
        wait_ms(200);
    }
}

fn main() {
    std::fs::create_dir_all(out_dir()).ok();
    let _ = std::fs::remove_file(out_dir().join("center_retest.log"));
    log("=== P1-E4.1 Center Alignment Re-test Start ===");

    let mut csv = File::create(out_dir().join("center_retest.csv")).expect("csv");
    let _ = csv.write_all(
        b"state,attempt,block_left,block_right,block_center,screen_center_x,offset,button_rect,button_center,set_cursor_ok,set_cursor_lasterr,cursor_x_y,physical_x_y,fast_x,fast_ok,wrong_target,window_from_point_class,window_from_point_root_class,prev_cursor\n",
    );

    let fix_hwnd = match setup_fixture() {
        Some(h) => h,
        None => {
            log("FATAL: fixture unavailable");
            return;
        }
    };
    log(&format!("[FIX] hwnd=0x{:X}", fix_hwnd as usize));
    let worker = uia::UiaWorker::start().expect("worker");
    log(&format!("[UIA] init_ms={:.3}", worker.init_ms));

    // ---- baseline ----
    if let Some(tb) = taskbar::find_main_taskbar() {
        let (r, ms, att, n) = wait_ready(&worker, tb, 3000);
        log(&format!("[BASE] ready={r} {ms:.1}ms attempts={att} buttons={n}"));
        probe_state(&worker, tb, fix_hwnd, "baseline_left", &mut csv);
    }

    // ---- center ----
    log("--- set TaskbarAl=1 + restart Explorer ---");
    let old = taskbar::find_main_taskbar();
    log(&format!("[CENTER] set TaskbarAl=1 ok={}", set_taskbar_alignment(1)));
    match restart_explorer(old) {
        Some(ntb) => {
            let (r, ms, att, n) = wait_ready(&worker, ntb, 15000);
            log(&format!(
                "[CENTER] new_tb=0x{:X} al={:?} ready={r} {ms:.1}ms attempts={att} buttons={n}",
                ntb as usize,
                taskbar::get_taskbar_alignment()
            ));
            log(&format!(
                "[CENTER] rect={}",
                taskbar::get_window_rect(ntb).map(|r| rect_semi(&r)).unwrap_or_else(|| "none".into())
            ));
            probe_state(&worker, ntb, fix_hwnd, "center_bottom", &mut csv);

            // ---- restore left ----
            log("--- set TaskbarAl=0 + restart Explorer ---");
            log(&format!("[RESTORE] set TaskbarAl=0 ok={}", set_taskbar_alignment(0)));
            match restart_explorer(Some(ntb)) {
                Some(rtb) => {
                    let (r, ms, att, n) = wait_ready(&worker, rtb, 15000);
                    log(&format!(
                        "[RESTORE] tb=0x{:X} al={:?} ready={r} {ms:.1}ms attempts={att} buttons={n}",
                        rtb as usize,
                        taskbar::get_taskbar_alignment()
                    ));
                    probe_state(&worker, rtb, fix_hwnd, "left_restored", &mut csv);
                }
                None => log("[RESTORE] FAILED: explorer did not restart"),
            }
        }
        None => {
            log("[CENTER] FAILED: explorer did not restart; restoring TaskbarAl=0");
            set_taskbar_alignment(0);
            spawn_explorer_detached();
        }
    }

    // close fixture via WM_CLOSE
    if taskbar::is_window(fix_hwnd) {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                fix_hwnd,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                0,
                0,
            );
        }
        let t0 = Instant::now();
        while taskbar::is_window(fix_hwnd) && t0.elapsed() < Duration::from_secs(3) {
            wait_ms(20);
        }
    }
    worker.shutdown();
    log("=== P1-E4.1 Center Alignment Re-test Complete ===");
}
