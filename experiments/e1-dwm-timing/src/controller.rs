//! E1 Controller process: spawns the Target, drives minimize/restore over a named
//! pipe, creates simple overlay windows to verify timing, and records QPC timings
//! plus DWM state. Standalone experiment code (not part of the product workspace).

mod common;

use common::*;
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicBool;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    BITMAPINFO, BI_RGB, DIB_RGB_COLORS, HDC,
};
use windows_sys::Win32::System::Threading::Sleep;
use windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, FindWindowW, PostMessageW,
    ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_TOOLWINDOW, WS_POPUP,
    SW_SHOWNOACTIVATE, WM_CLOSE,
};

const TARGET_CLASS: &str = "E1TargetWnd";
const TARGET_TITLE: &str = "E1 Target";
const OUT_DIR: &str = r"G:\Github-Warehouse\Lumen Dock\experiments\e1-dwm-timing\out";

static RUNNING: AtomicBool = AtomicBool::new(true);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn log(line: &str) {
    common::log(&format!("{}\\controller.log", OUT_DIR), line);
    println!("{line}");
    let _ = std::io::stdout().flush();
}

fn csv_line(f: &mut std::fs::File, line: &str) {
    let _ = writeln!(f, "{line}");
}

// ---- IPC --------------------------------------------------------------------

struct Conn {
    handle: HANDLE,
}

impl Conn {
    fn send(&self, m: &Msg) -> bool {
        write_msg(self.handle, m)
    }
    fn recv(&self) -> Option<Msg> {
        read_msg(self.handle)
    }
    fn cmd(&self, cmd: u8, arg: i8) -> Option<Msg> {
        let m = Msg { cmd, arg, rect: [0, 0, 0, 0], dpi: 0, cloaked: 0 };
        if !self.send(&m) {
            return None;
        }
        self.recv()
    }
}

fn connect_to_target(pipe_name: &str) -> Option<Conn> {
    let wname = wide(pipe_name);
    let h = unsafe {
        windows_sys::Win32::Storage::FileSystem::CreateFileW(
            wname.as_ptr(),
            0x0000_0003, // GENERIC_READ | GENERIC_WRITE
            0,
            std::ptr::null(),
            windows_sys::Win32::Storage::FileSystem::OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if h.is_null() {
        log(&format!("CreateFileW({pipe_name}) failed: {}", std::io::Error::last_os_error()));
        return None;
    }
    Some(Conn { handle: h })
}

// ---- Overlay window ---------------------------------------------------------

struct Overlay {
    hwnd: HWND,
    mem_dc: HDC,
    dib: HANDLE,
    bits: *mut std::ffi::c_void,
    screen_dc: HDC,
    w: i32,
    h: i32,
}

impl Overlay {
    fn create(rect: [i32; 4], color: u32) -> Option<Self> {
        let (l, t, r, b) = (rect[0], rect[1], rect[2], rect[3]);
        let w = r - l;
        let h = b - t;
        if w <= 0 || h <= 0 {
            return None;
        }
        let class_w = wide("STATIC");
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class_w.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                l,
                t,
                w,
                h,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return None;
        }
        let screen_dc = unsafe { GetDC(std::ptr::null_mut()) };
        let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
        let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
        bmi.bmiHeader.biSize = std::mem::size_of::<windows_sys::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let dib = unsafe {
            CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0)
        };
        if screen_dc.is_null() || mem_dc.is_null() || dib.is_null() || bits.is_null() {
            unsafe {
                if !dib.is_null() { DeleteObject(dib as _); }
                if !mem_dc.is_null() { DeleteDC(mem_dc); }
                if !screen_dc.is_null() { ReleaseDC(std::ptr::null_mut(), screen_dc); }
                DestroyWindow(hwnd);
            }
            return None;
        }
        // Fill the DIB with the overlay color (BGRA, premultiplied alpha).
        let pixels = unsafe { std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize) };
        let b = (color & 0xFF) as u8;
        let g = ((color >> 8) & 0xFF) as u8;
        let rr = ((color >> 16) & 0xFF) as u8;
        let a = 200u8; // semi-transparent so desktop shows through
        for i in (0..pixels.len()).step_by(4) {
            pixels[i] = b;
            pixels[i + 1] = g;
            pixels[i + 2] = rr;
            pixels[i + 3] = a;
        }
        unsafe { SelectObject(mem_dc, dib as _) };
        Some(Self { hwnd, mem_dc, dib, bits, screen_dc, w, h })
    }

    fn present(&self) -> bool {
        let pt_dst = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        let size = windows_sys::Win32::Foundation::SIZE { cx: self.w, cy: self.h };
        let pt_src = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        let blend = windows_sys::Win32::Graphics::Gdi::BLENDFUNCTION {
            BlendOp: windows_sys::Win32::Graphics::Gdi::AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: windows_sys::Win32::Graphics::Gdi::AC_SRC_ALPHA as u8,
        };
        let ok = unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::UpdateLayeredWindow(
                self.hwnd,
                self.screen_dc,
                &pt_dst,
                &size,
                self.mem_dc,
                &pt_src,
                0,
                &blend,
                windows_sys::Win32::UI::WindowsAndMessaging::ULW_ALPHA,
            )
        };
        ok != 0
    }

    fn show(&self) {
        unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE); }
        dwm_flush();
    }

    fn destroy(self) {
        unsafe {
            SelectObject(self.mem_dc, std::ptr::null_mut());
            DeleteObject(self.dib as _);
            DeleteDC(self.mem_dc);
            ReleaseDC(std::ptr::null_mut(), self.screen_dc);
            DestroyWindow(self.hwnd);
        }
    }
}

// ---- Helpers ----------------------------------------------------------------

fn poll_state(conn: &Conn, until: impl Fn(Msg) -> bool, timeout_ms: f64) -> Option<(Msg, f64)> {
    let t0 = qpc_now();
    let deadline = t0 + (timeout_ms * qpc_freq() as f64 / 1000.0) as i64;
    loop {
        let Some(m) = conn.cmd(CMD_GET_STATE, 0) else {
            return None;
        };
        if until(m) {
            return Some((m, qpc_ms_between(t0, qpc_now())));
        }
        if qpc_now() >= deadline {
            return None;
        }
        unsafe { Sleep(3); }
    }
}

fn wait_not_iconic(conn: &Conn, timeout_ms: f64) -> Option<f64> {
    poll_state(conn, |m| (m.arg & 1) == 0, timeout_ms).map(|(_, d)| d)
}

fn wait_iconic(conn: &Conn, timeout_ms: f64) -> Option<f64> {
    poll_state(conn, |m| (m.arg & 1) != 0, timeout_ms).map(|(_, d)| d)
}

fn wait_not_cloaked(conn: &Conn, timeout_ms: f64) -> Option<f64> {
    poll_state(conn, |m| m.cloaked == 0, timeout_ms).map(|(_, d)| d)
}

// ---- Scenarios -------------------------------------------------------------

fn scenario_native(conn: &Conn, csv: &mut std::fs::File, cycles: u32) {
    log("=== scenario native ===");
    for i in 0..cycles {
        // minimize
        let t0 = qpc_now();
        let _ = conn.cmd(CMD_MINIMIZE, 0);
        let t_cmd = qpc_ms_between(t0, qpc_now());
        let iconic_at = wait_iconic(conn, 2000.0);
        csv_line(csv, &format!(
            "native,min,{},{:.3},{},0,0,0",
            i,
            t_cmd,
            iconic_at.map(|v| format!("{:.3}", v)).unwrap_or_else(|| "timeout".into())
        ));
        log(&format!(
            "native min#{i} cmd={:.3}ms iconic_after={:.3}ms",
            t_cmd,
            iconic_at.unwrap_or(-1.0)
        ));
        unsafe { Sleep(300); }
        // restore
        let t1 = qpc_now();
        let _ = conn.cmd(CMD_RESTORE, 0);
        let t_cmd2 = qpc_ms_between(t1, qpc_now());
        let not_iconic_at = wait_not_iconic(conn, 2000.0);
        csv_line(csv, &format!(
            "native,rest,{},{:.3},{},0,0,0",
            i,
            t_cmd2,
            not_iconic_at.map(|v| format!("{:.3}", v)).unwrap_or_else(|| "timeout".into())
        ));
        log(&format!(
            "native rest#{i} cmd={:.3}ms not_iconic_after={:.3}ms",
            t_cmd2,
            not_iconic_at.unwrap_or(-1.0)
        ));
        unsafe { Sleep(300); }
    }
}

fn scenario_overlay_min(conn: &Conn, csv: &mut std::fs::File, cycles: u32) {
    log("=== scenario overlay_min (G1-like: overlay first, then minimize) ===");
    for i in 0..cycles {
        // Get current rect.
        let Some(st) = conn.cmd(CMD_GET_STATE, 0) else { break; };
        let rect = st.rect;
        // Disable transitions, create overlay covering the window, present first frame.
        let _ = conn.cmd(CMD_SET_TRANS, 1);
        let t0 = qpc_now();
        let Some(ov) = Overlay::create(rect, 0x00AAAA) else {
            log("overlay create failed");
            break;
        };
        ov.present();
        ov.show();
        let t_overlay_first = qpc_ms_between(t0, qpc_now());
        log(&format!("overlay_min#{i} overlay_first={:.3}ms", t_overlay_first));
        // Now minimize the target (window hides under the overlay).
        let t1 = qpc_now();
        let _ = conn.cmd(CMD_MINIMIZE, 0);
        let t_min = qpc_ms_between(t1, qpc_now());
        let iconic_at = wait_iconic(conn, 2000.0);
        csv_line(csv, &format!(
            "overlay_min,{},{:.3},{},{},{},{}",
            i,
            t_overlay_first,
            t_min,
            iconic_at.map(|v| format!("{:.3}", v)).unwrap_or_else(|| "timeout".into()),
            "1", "0"
        ));
        log(&format!(
            "overlay_min#{i} overlay_first={:.3}ms min_cmd={:.3}ms iconic_after={:.3}ms",
            t_overlay_first, t_min, iconic_at.unwrap_or(-1.0)
        ));
        unsafe { Sleep(350); }
        // Teardown: destroy overlay, restore transitions.
        ov.destroy();
        let _ = conn.cmd(CMD_SET_TRANS, 0);
        unsafe { Sleep(150); }
    }
}

fn scenario_cloak_restore(conn: &Conn, csv: &mut std::fs::File, cycles: u32) {
    log("=== scenario cloak_restore (cloak -> restore -> overlay -> uncloak -> destroy) ===");
    for i in 0..cycles {
        // First minimize natively so we start from an iconic window.
        let _ = conn.cmd(CMD_MINIMIZE, 0);
        let _ = wait_iconic(conn, 2000.0);
        unsafe { Sleep(200); }

        // Get the normal-position rect for the overlay.
        let Some(st) = conn.cmd(CMD_GET_STATE, 0) else { break; };
        let rect = st.rect;

        // Disable transitions + cloak the target.
        let _ = conn.cmd(CMD_SET_TRANS, 1);
        let t0 = qpc_now();
        let cloak_hr = conn.cmd(CMD_SET_CLOAK, 1).map(|m| m.cloaked);
        let t_cloak = qpc_ms_between(t0, qpc_now());
        log(&format!(
            "cloak_restore#{i} cloak_set={:.3}ms cloaked={:?}",
            t_cloak, cloak_hr
        ));

        // Restore while cloaked.
        let t1 = qpc_now();
        let _ = conn.cmd(CMD_RESTORE, 0);
        let t_restore = qpc_ms_between(t1, qpc_now());
        let not_iconic_at = wait_not_iconic(conn, 2000.0);
        log(&format!(
            "cloak_restore#{i} restore_cmd={:.3}ms not_iconic_after={:.3}ms",
            t_restore, not_iconic_at.unwrap_or(-1.0)
        ));

        // Create overlay covering the restored rect, present first frame.
        let Some(ov) = Overlay::create(rect, 0x00AAAA) else {
            log("overlay create failed");
            break;
        };
        ov.present();
        ov.show();
        unsafe { Sleep(250); }

        // Uncloak while the overlay still covers the window.
        let t2 = qpc_now();
        let _ = conn.cmd(CMD_SET_CLOAK, 0);
        let t_uncloak = qpc_ms_between(t2, qpc_now());
        let uncloaked_at = wait_not_cloaked(conn, 1000.0);
        log(&format!(
            "cloak_restore#{i} uncloak={:.3}ms uncloaked_after={:.3}ms",
            t_uncloak, uncloaked_at.unwrap_or(-1.0)
        ));

        // Destroy overlay, then restore transitions.
        ov.destroy();
        let _ = conn.cmd(CMD_SET_TRANS, 0);
        unsafe { Sleep(150); }

        csv_line(csv, &format!(
            "cloak_restore,{},{:.3},{:.3},{:.3},{:.3},{}",
            i,
            t_cloak,
            t_restore,
            not_iconic_at.map(|v| format!("{:.3}", v)).unwrap_or_else(|| "timeout".into()),
            uncloaked_at.map(|v| format!("{:.3}", v)).unwrap_or_else(|| "timeout".into()),
            "1"
        ));
    }
}

fn scenario_cancel_mid(conn: &Conn, csv: &mut std::fs::File, cycles: u32) {
    log("=== scenario cancel_mid (cancel animation mid-flight) ===");
    for i in 0..cycles {
        let _ = conn.cmd(CMD_MINIMIZE, 0);
        let _ = wait_iconic(conn, 2000.0);
        unsafe { Sleep(150); }
        let Some(st) = conn.cmd(CMD_GET_STATE, 0) else { break; };
        let rect = st.rect;
        let _ = conn.cmd(CMD_SET_TRANS, 1);
        let _ = conn.cmd(CMD_SET_CLOAK, 1);
        let _ = conn.cmd(CMD_RESTORE, 0);
        let _ = wait_not_iconic(conn, 2000.0);
        let Some(ov) = Overlay::create(rect, 0x00AAAA) else { break; };
        ov.present();
        ov.show();
        unsafe { Sleep(120); }
        // Cancel: destroy overlay, uncloak, restore transitions.
        let t0 = qpc_now();
        ov.destroy();
        let _ = conn.cmd(CMD_SET_CLOAK, 0);
        let _ = conn.cmd(CMD_SET_TRANS, 0);
        let uncloaked_at = wait_not_cloaked(conn, 1000.0);
        csv_line(csv, &format!(
            "cancel_mid,{},{:.3},{},0,0,0",
            i,
            qpc_ms_between(t0, qpc_now()),
            uncloaked_at.map(|v| format!("{:.3}", v)).unwrap_or_else(|| "timeout".into())
        ));
        log(&format!(
            "cancel_mid#{i} teardown={:.3}ms uncloaked_after={:.3}ms",
            qpc_ms_between(t0, qpc_now()),
            uncloaked_at.unwrap_or(-1.0)
        ));
        unsafe { Sleep(150); }
    }
}

fn scenario_repeated(conn: &Conn, csv: &mut std::fs::File, cycles: u32) {
    log("=== scenario repeated (rapid minimize/restore) ===");
    for i in 0..cycles {
        // Fire minimize twice quickly, then restore twice.
        let t0 = qpc_now();
        let _ = conn.cmd(CMD_MINIMIZE, 0);
        let _ = conn.cmd(CMD_MINIMIZE, 0);
        let iconic_at = wait_iconic(conn, 2000.0);
        csv_line(csv, &format!(
            "repeated,min,{},{:.3},{},0,0,0",
            i,
            qpc_ms_between(t0, qpc_now()),
            iconic_at.map(|v| format!("{:.3}", v)).unwrap_or_else(|| "timeout".into())
        ));
        unsafe { Sleep(200); }
        let t1 = qpc_now();
        let _ = conn.cmd(CMD_RESTORE, 0);
        let _ = conn.cmd(CMD_RESTORE, 0);
        let not_iconic_at = wait_not_iconic(conn, 2000.0);
        csv_line(csv, &format!(
            "repeated,rest,{},{:.3},{},0,0,0",
            i,
            qpc_ms_between(t1, qpc_now()),
            not_iconic_at.map(|v| format!("{:.3}", v)).unwrap_or_else(|| "timeout".into())
        ));
        unsafe { Sleep(200); }
    }
}

fn scenario_window_close_during_anim(conn: &Conn, csv: &mut std::fs::File, cycles: u32) {
    log("=== scenario window_close_during_anim ===");
    for i in 0..cycles {
        let _ = conn.cmd(CMD_MINIMIZE, 0);
        let _ = wait_iconic(conn, 2000.0);
        unsafe { Sleep(150); }
        let Some(st) = conn.cmd(CMD_GET_STATE, 0) else { break; };
        let rect = st.rect;
        let _ = conn.cmd(CMD_SET_TRANS, 1);
        let _ = conn.cmd(CMD_SET_CLOAK, 1);
        let _ = conn.cmd(CMD_RESTORE, 0);
        let _ = wait_not_iconic(conn, 2000.0);
        let Some(ov) = Overlay::create(rect, 0x00AAAA) else { break; };
        ov.present();
        ov.show();
        unsafe { Sleep(120); }
        // Close the target window while the overlay is up.
        let class_w = wide(TARGET_CLASS);
        let target_hwnd = unsafe { FindWindowW(class_w.as_ptr(), std::ptr::null()) };
        if !target_hwnd.is_null() {
            unsafe { PostMessageW(target_hwnd, WM_CLOSE as u32, 0, 0); }
        }
        unsafe { Sleep(150); }
        // Clean up overlay + transitions; cloak clearing is the Target's job on destroy.
        ov.destroy();
        let _ = conn.cmd(CMD_SET_TRANS, 0);
        csv_line(csv, &format!("window_close,{},0,0,0,0,0", i));
        log(&format!("window_close#{i} target closed during overlay"));
        unsafe { Sleep(200); }
    }
}

fn scenario_ipc_break(conn: &Conn, csv: &mut std::fs::File, cycles: u32) {
    log("=== scenario ipc_break (close pipe mid-cloak, watchdog recovers) ===");
    for i in 0..cycles {
        let _ = conn.cmd(CMD_MINIMIZE, 0);
        let _ = wait_iconic(conn, 2000.0);
        unsafe { Sleep(150); }
        let _ = conn.cmd(CMD_SET_TRANS, 1);
        let _ = conn.cmd(CMD_SET_CLOAK, 1);
        let _ = conn.cmd(CMD_RESTORE, 0);
        let _ = wait_not_iconic(conn, 2000.0);
        // Drop the pipe (simulate IPC break / controller crash).
        let h = conn.handle;
        unsafe { CloseHandle(h); }
        // The Target's watchdog should clear cloak + transitions within ~200ms.
        unsafe { Sleep(600); }
        // Reconnect to a new pipe instance.
        let Some(pipe_name) = reconnect_pipe_name() else { break; };
        let Some(conn2) = connect_to_target(&pipe_name) else { break; };
        let t0 = qpc_now();
        let Some(st) = conn2.cmd(CMD_GET_STATE, 0) else { break; };
        let recovered = st.cloaked == 0;
        csv_line(csv, &format!(
            "ipc_break,{},{:.3},{},{},{},{}",
            i,
            qpc_ms_between(t0, qpc_now()),
            recovered,
            st.cloaked,
            0,
            0
        ));
        log(&format!(
            "ipc_break#{i} reconnect={:.3}ms cloaked_now={} recovered={}",
            qpc_ms_between(t0, qpc_now()),
            st.cloaked,
            recovered
        ));
        unsafe { CloseHandle(conn2.handle); }
        unsafe { Sleep(200); }
    }
}

fn reconnect_pipe_name() -> Option<String> {
    // Find the E1Target pipe by scanning for a window of the target class.
    let class_w = wide(TARGET_CLASS);
    let hwnd = unsafe { FindWindowW(class_w.as_ptr(), std::ptr::null()) };
    if hwnd.is_null() {
        return None;
    }
    let (pid, _tid) = unsafe {
        let mut pid = 0u32;
        windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, &mut pid);
        (pid, 0)
    };
    if pid == 0 {
        return None;
    }
    Some(pipe_name(pid))
}

// ---- Main ------------------------------------------------------------------

fn spawn_target() -> Option<(Child, String)> {
    let exe = std::env::current_exe().ok()?.parent()?.join("e1-target.exe");
    if !exe.exists() {
        eprintln!("e1-target.exe not found at {exe:?}");
        return None;
    }
    let mut child = Command::new(&exe)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    // Read READY line.
    use std::io::{BufRead, BufReader};
    let Some(out) = child.stdout.take() else {
        eprintln!("failed to take target stdout");
        let _ = child.kill();
        return None;
    };
    let mut reader = BufReader::new(out);
    let mut pipe_name: Option<String> = None;
    let mut buf = String::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        buf.clear();
        match reader.read_line(&mut buf) {
            Ok(0) => break, // EOF
            Ok(_) => {
                let trimmed = buf.trim();
                if trimmed.starts_with("READY") {
                    if let Some(token) = trimmed
                        .split_whitespace()
                        .find(|t| t.starts_with("pipe="))
                    {
                        pipe_name = Some(token.trim_start_matches("pipe=").to_string());
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }
    let Some(pipe_name) = pipe_name else {
        eprintln!("did not receive READY line from target");
        let _ = child.kill();
        return None;
    };
    Some((child, pipe_name))
}

fn main() {
    std::fs::create_dir_all(OUT_DIR).ok();
    unsafe { SetThreadDpiAwarenessContext(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }

    let args: Vec<String> = std::env::args().skip(1).collect();
    let scenario = args.first().map(String::as_str).unwrap_or("native");
    let cycles: u32 = args
        .iter()
        .position(|a| a.as_str() == "--cycles")
        .and_then(|pos| args.get(pos + 1))
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(5);

    let csv_path = format!("{}\\timing.csv", OUT_DIR);
    let mut csv = std::fs::OpenOptions::new().create(true).append(true).open(&csv_path).ok();
    if let Some(f) = csv.as_mut() {
        csv_line(f, "scenario,idx,t1_ms,t2_ms,t3_ms,we_cloaked,we_trans_off");
    }

    log(&format!("controller start scenario={scenario} cycles={cycles}"));

    let Some((mut child, pipe_name)) = spawn_target() else {
        eprintln!("failed to spawn target");
        std::process::exit(2);
    };
    log(&format!("target spawned pipe={pipe_name}"));
    unsafe { Sleep(400); }

    let Some(conn) = connect_to_target(&pipe_name) else {
        eprintln!("failed to connect to target");
        let _ = child.kill();
        std::process::exit(2);
    };
    log("connected to target");

    let t_hello = qpc_now();
    let Some(st) = conn.cmd(CMD_HELLO, 0) else {
        eprintln!("hello failed");
        let _ = child.kill();
        std::process::exit(2);
    };
    log(&format!(
        "hello state iconic={} visible={} cloaked={} rect={:?} dpi={}",
        st.arg & 1,
        (st.arg >> 1) & 1,
        st.cloaked,
        st.rect,
        st.dpi
    ));
    let _ = qpc_ms_between(t_hello, qpc_now());

    match scenario {
        "native" => scenario_native(&conn, csv.as_mut().unwrap(), cycles),
        "overlay_min" => scenario_overlay_min(&conn, csv.as_mut().unwrap(), cycles),
        "cloak_restore" => scenario_cloak_restore(&conn, csv.as_mut().unwrap(), cycles),
        "cancel_mid" => scenario_cancel_mid(&conn, csv.as_mut().unwrap(), cycles),
        "repeated" => scenario_repeated(&conn, csv.as_mut().unwrap(), cycles),
        "window_close" => scenario_window_close_during_anim(&conn, csv.as_mut().unwrap(), cycles),
        "ipc_break" => scenario_ipc_break(&conn, csv.as_mut().unwrap(), cycles),
        other => {
            eprintln!("unknown scenario: {other}");
        }
    }

    // Clean shutdown.
    let _ = conn.cmd(CMD_CLOSE, 0);
    unsafe { Sleep(200); }
    let _ = child.kill();
    let _ = child.wait();
    log("controller exit");
}
