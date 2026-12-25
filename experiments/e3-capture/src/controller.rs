//! E3.1 Controller: re-verifies PrintWindow vs WGC capture with
//! - verified window state before/after every test state,
//! - confirmed minimize / restore / close operations (IsIconic / IsWindow),
//! - separate raw CSV results for PrintWindow and WGC,
//! - representative BMP output for independent image inspection,
//! - a dedicated output directory (out/e3.1-reverify) so the first E3 run is preserved.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, SetForegroundWindow, SetWindowPos, HWND_TOP, SWP_SHOWWINDOW,
};

fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("out")
        .join("e3.1-reverify")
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
        .open(out_dir().join("e3-controller.log"))
    {
        let _ = f.write_all(line.as_bytes());
    }
}

const CAPTURE_HEADER: &str = "method,window_type,window_state,iter,api_ok,success,capture_ms,analysis_ms,width,height,window_rect_w,window_rect_h,size_matches_rect,is_black,is_transparent,alpha_meaningful,is_incomplete,band_present_ratio,band_sample_match_ratio,non_black_ratio,alpha_zero_ratio,distinct_colors,error\n";
const STATE_HEADER: &str = "state,phase,is_window,is_iconic,is_visible,is_cloaked,rect,note\n";
const OP_HEADER: &str = "op,issued,confirmed,elapsed_ms,detail\n";

fn csv_capture_row(f: &mut File, window_state: &str, iter: u32, r: &crate::capture::CaptureResult) {
    let row = format!(
        "{},{},{},{},{},{},{:.2},{:.2},{},{},{},{},{},{},{},{},{},{:.3},{:.3},{:.3},{:.3},{},{}\n",
        r.method,
        "Win32",
        window_state,
        iter,
        r.api_ok,
        r.success,
        r.capture_ms,
        r.analysis_ms,
        r.width,
        r.height,
        r.window_rect_w,
        r.window_rect_h,
        r.size_matches_rect,
        r.is_black,
        r.is_transparent,
        r.alpha_meaningful,
        r.is_incomplete,
        r.band_present_ratio,
        r.band_sample_match_ratio,
        r.non_black_ratio,
        r.alpha_zero_ratio,
        r.distinct_colors,
        r.error.replace(',', ";").replace('\n', " "),
    );
    let _ = f.write_all(row.as_bytes());
}

fn csv_op_row(f: &mut File, o: &crate::test_window::OpOutcome) {
    let row = format!(
        "{},{},{},{:.2},{}\n",
        o.name,
        o.issued,
        o.confirmed,
        o.elapsed_ms,
        o.detail.replace(',', ";"),
    );
    let _ = f.write_all(row.as_bytes());
}

fn rect_string(hwnd: HWND) -> String {
    match crate::test_window::get_window_rect(hwnd) {
        Some(r) => format!(
            "{}x{}+{}+{}",
            r.right - r.left,
            r.bottom - r.top,
            r.left,
            r.top
        ),
        None => "-".to_string(),
    }
}

/// Logs (and writes to state_checks.csv) the real OS-reported window state.
fn state_check(
    checksf: &mut File,
    state: &str,
    phase: &str,
    hwnd: HWND,
    note: &str,
) -> String {
    let is_win = crate::test_window::is_window(hwnd);
    let iconic = if is_win { crate::test_window::is_iconic(hwnd) } else { false };
    let visible = if is_win { crate::test_window::is_visible(hwnd) } else { false };
    let cloaked = if is_win {
        crate::test_window::get_cloaked(hwnd).unwrap_or(false)
    } else {
        false
    };
    let rect = if is_win { rect_string(hwnd) } else { "-".to_string() };
    let row = format!(
        "{},{},{},{},{},{},{},{}\n",
        state,
        phase,
        is_win,
        iconic,
        visible,
        cloaked,
        rect,
        note.replace(',', ";")
    );
    let _ = checksf.write_all(row.as_bytes());
    log(&format!(
        "[STATE] {state}/{phase}: IsWindow={is_win} IsIconic={iconic} IsWindowVisible={visible} Cloaked={cloaked} rect={rect} | {note}"
    ));
    rect
}

#[derive(Default)]
struct MethodTally {
    planned: u32,
    executed: u32,
    success: u32,
    api_ok: u32,
    black: u32,
    incomplete: u32,
}

#[allow(clippy::too_many_arguments)]
fn run_captures(
    state: &str,
    hwnd: HWND,
    iters: u32,
    save_bmp: bool,
    bmp_dir: &Path,
    pw_csv: &mut File,
    wgc_csv: &mut File,
    pw_tally: &mut MethodTally,
    wgc_tally: &mut MethodTally,
) {
    pw_tally.planned += iters;
    wgc_tally.planned += iters;

    for i in 0..iters {
        // --- PrintWindow ---
        let pw = crate::capture::print_window_capture(hwnd);
        csv_capture_row(pw_csv, state, i, &pw);
        pw_tally.executed += 1;
        if pw.api_ok { pw_tally.api_ok += 1; }
        if pw.success { pw_tally.success += 1; }
        if pw.is_black { pw_tally.black += 1; }
        if pw.is_incomplete { pw_tally.incomplete += 1; }
        if save_bmp && i == 0 && !pw.pixels.is_empty() {
            let p = bmp_dir.join(format!("printwindow_{state}.bmp"));
            let _ = crate::capture::save_bmp(&p, &pw);
            log(&format!("[BMP] saved {} ({}x{} api_ok={} success={} bands={:.2} sample={:.2} non_black={:.3})",
                p.display(), pw.width, pw.height, pw.api_ok, pw.success, pw.band_present_ratio, pw.band_sample_match_ratio, pw.non_black_ratio));
        }
        if i == 0 {
            log(&format!(
                "[PW] {state}#0 api_ok={} success={} {:.2}ms {}x{} (rect {}x{}) size_match={} black={} incomplete={} bands={:.2} sample={:.2} non_black={:.3} distinct={} err='{}'",
                pw.api_ok, pw.success, pw.capture_ms, pw.width, pw.height, pw.window_rect_w, pw.window_rect_h,
                pw.size_matches_rect, pw.is_black, pw.is_incomplete, pw.band_present_ratio, pw.band_sample_match_ratio,
                pw.non_black_ratio, pw.distinct_colors, pw.error
            ));
        }

        // --- WGC ---
        let wgc = crate::capture::wgc_capture(hwnd);
        csv_capture_row(wgc_csv, state, i, &wgc);
        wgc_tally.executed += 1;
        if wgc.api_ok { wgc_tally.api_ok += 1; }
        if wgc.success { wgc_tally.success += 1; }
        if wgc.is_black { wgc_tally.black += 1; }
        if wgc.is_incomplete { wgc_tally.incomplete += 1; }
        if save_bmp && i == 0 && !wgc.pixels.is_empty() {
            let p = bmp_dir.join(format!("wgc_{state}.bmp"));
            let _ = crate::capture::save_bmp(&p, &wgc);
            log(&format!("[BMP] saved {} ({}x{} api_ok={} success={} bands={:.2} sample={:.2} non_black={:.3})",
                p.display(), wgc.width, wgc.height, wgc.api_ok, wgc.success, wgc.band_present_ratio, wgc.band_sample_match_ratio, wgc.non_black_ratio));
        }
        if i == 0 {
            log(&format!(
                "[WGC] {state}#0 api_ok={} success={} {:.2}ms {}x{} size_match={} black={} incomplete={} bands={:.2} sample={:.2} non_black={:.3} distinct={} err='{}'",
                wgc.api_ok, wgc.success, wgc.capture_ms, wgc.width, wgc.height,
                wgc.size_matches_rect, wgc.is_black, wgc.is_incomplete, wgc.band_present_ratio, wgc.band_sample_match_ratio,
                wgc.non_black_ratio, wgc.distinct_colors, wgc.error
            ));
        }
    }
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
            "ntdll.dll".encode_utf16().chain(Some(0)).collect::<Vec<u16>>().as_ptr(),
        );
        if hmod.is_null() {
            return "unknown".into();
        }
        let proc = windows_sys::Win32::System::LibraryLoader::GetProcAddress(hmod, b"RtlGetVersion\0".as_ptr());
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

pub fn run() {
    let out = out_dir();
    let bmp_dir = out.join("bmp");
    std::fs::create_dir_all(&out).ok();
    std::fs::create_dir_all(&bmp_dir).ok();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let mut pw_csv = File::create(out.join("printwindow_results.csv")).expect("create printwindow csv");
    let mut wgc_csv = File::create(out.join("wgc_results.csv")).expect("create wgc csv");
    let mut checksf = File::create(out.join("state_checks.csv")).expect("create state_checks csv");
    let mut opsf = File::create(out.join("operations.csv")).expect("create operations csv");
    let _ = pw_csv.write_all(CAPTURE_HEADER.as_bytes());
    let _ = wgc_csv.write_all(CAPTURE_HEADER.as_bytes());
    let _ = checksf.write_all(STATE_HEADER.as_bytes());
    let _ = opsf.write_all(OP_HEADER.as_bytes());

    log("=== E3.1 Capture Re-verification Start ===");
    log(&format!("Windows build: {}", windows_build()));
    log(&format!("Output dir: {}", out.display()));

    let mut win = match crate::test_window::create_test_window("E3 Capture Test", 800, 600, 200, 200) {
        Some(w) => w,
        None => {
            log("FATAL: failed to create test window");
            return;
        }
    };
    let hwnd = win.hwnd;
    crate::test_window::wait_ms(300);
    log(&format!(
        "test window created: hwnd=0x{:X} pid={} tid={} rect={} extended_frame_bounds={:?} client={:?}",
        hwnd as usize,
        win.pid,
        win.tid,
        rect_string(hwnd),
        crate::test_window::get_extended_frame_bounds(hwnd),
        crate::test_window::get_client_rect(hwnd)
    ));

    let mut pw_tally = MethodTally::default();
    let mut wgc_tally = MethodTally::default();

    // ---- 1. visible_foreground ----
    log("--- State: visible_foreground ---");
    state_check(&mut checksf, "visible_foreground", "before", hwnd, "expect IsWindow=true IsIconic=false Visible=true Cloaked=false");
    run_captures("visible_foreground", hwnd, 10, true, &bmp_dir, &mut pw_csv, &mut wgc_csv, &mut pw_tally, &mut wgc_tally);
    state_check(&mut checksf, "visible_foreground", "after", hwnd, "state unchanged");
    log(&format!("visible_foreground: PW {}/{} success, WGC {}/{} success",
        pw_tally.success, 10, wgc_tally.success, 10));

    // ---- 2. occluded ----
    log("--- State: occluded ---");
    if let Some(mut occ) = crate::test_window::create_test_window("E3 Occluder", 800, 600, 200, 200) {
        crate::test_window::wait_ms(200);
        unsafe {
            SetWindowPos(occ.hwnd, HWND_TOP, 200, 200, 800, 600, SWP_SHOWWINDOW);
        }
        crate::test_window::wait_ms(200);
        state_check(&mut checksf, "occluded", "before", hwnd, &format!("occluder hwnd=0x{:X} placed on top at same rect", occ.hwnd as usize));
        run_captures("occluded", hwnd, 10, true, &bmp_dir, &mut pw_csv, &mut wgc_csv, &mut pw_tally, &mut wgc_tally);
        state_check(&mut checksf, "occluded", "after", hwnd, "state unchanged");
        let _ = occ.close();
        crate::test_window::wait_ms(200);
    } else {
        log("ERROR: failed to create occluder window; occluded state skipped");
    }

    // ---- 3. background ----
    log("--- State: background ---");
    if let Some(mut fg) = crate::test_window::create_test_window("E3 Foreground", 400, 300, 900, 200) {
        crate::test_window::wait_ms(150);
        unsafe {
            SetForegroundWindow(fg.hwnd);
        }
        crate::test_window::wait_ms(200);
        let fg_now = unsafe { GetForegroundWindow() };
        let note = format!(
            "GetForegroundWindow=0x{:X} test_window_is_foreground={}",
            fg_now as usize,
            fg_now == hwnd
        );
        state_check(&mut checksf, "background", "before", hwnd, &note);
        run_captures("background", hwnd, 10, true, &bmp_dir, &mut pw_csv, &mut wgc_csv, &mut pw_tally, &mut wgc_tally);
        state_check(&mut checksf, "background", "after", hwnd, "state unchanged");
        let _ = fg.close();
        crate::test_window::wait_ms(200);
    } else {
        log("ERROR: failed to create foreground window; background state skipped");
    }

    // ---- 4. minimize / restore operation tests (separately validated) ----
    log("--- Operation tests: minimize / restore cycles ---");
    for cycle in 0..3 {
        let m = win.minimize();
        csv_op_row(&mut opsf, &m);
        log(&format!("[OP] cycle {cycle} minimize: issued={} confirmed={} {:.2}ms {}", m.issued, m.confirmed, m.elapsed_ms, m.detail));
        let r = win.restore();
        csv_op_row(&mut opsf, &r);
        log(&format!("[OP] cycle {cycle} restore: issued={} confirmed={} {:.2}ms {}", r.issued, r.confirmed, r.elapsed_ms, r.detail));
        crate::test_window::wait_ms(150);
    }

    // ---- 5. minimized ----
    log("--- State: minimized ---");
    let m = win.minimize();
    csv_op_row(&mut opsf, &m);
    log(&format!("[OP] enter minimized: issued={} confirmed={} {:.2}ms {}", m.issued, m.confirmed, m.elapsed_ms, m.detail));
    state_check(&mut checksf, "minimized", "before", hwnd, "expect IsIconic=true");
    run_captures("minimized", hwnd, 10, true, &bmp_dir, &mut pw_csv, &mut wgc_csv, &mut pw_tally, &mut wgc_tally);
    state_check(&mut checksf, "minimized", "after", hwnd, "still minimized");
    let r = win.restore();
    csv_op_row(&mut opsf, &r);
    log(&format!("[OP] leave minimized (restore): issued={} confirmed={} {:.2}ms {}", r.issued, r.confirmed, r.elapsed_ms, r.detail));
    crate::test_window::wait_ms(250);
    state_check(&mut checksf, "restored", "after_restore", hwnd, "expect IsIconic=false Visible=true");

    // ---- 6. cloaked (DWM cloak attempt + independent verification) ----
    log("--- State: cloaked ---");
    let set_res = crate::test_window::set_cloaked(hwnd, true);
    crate::test_window::wait_ms(200);
    let cloaked_raw = crate::test_window::get_cloaked_raw(hwnd);
    let (probe_match, probe_total) = crate::test_window::screen_band_probe(hwnd);
    let cloak_achieved = crate::test_window::get_cloaked(hwnd).unwrap_or(false);
    let cloak_note = match &set_res {
        Ok(_) => format!(
            "DwmSetWindowAttribute(DWMWA_CLOAK=1) returned S_OK; DWMWA_CLOAKED raw={:?}; screen_band_probe={}/{} band pixels visible on screen => cloak_achieved={}",
            cloaked_raw, probe_match, probe_total, cloak_achieved
        ),
        Err(e) => format!("DwmSetWindowAttribute failed: {e}; cloak_achieved=false"),
    };
    log(&format!("[OP] set_cloaked(true): {cloak_note}"));
    let state_label = if cloak_achieved { "cloaked" } else { "cloaked_unachieved" };
    if !cloak_achieved {
        log("[WARN] DWM cloak was NOT achieved on this system; captures below are of a non-cloaked visible window and must NOT be reported as cloaked-state results.");
    }
    state_check(&mut checksf, state_label, "before", hwnd, &cloak_note);
    run_captures(state_label, hwnd, 10, true, &bmp_dir, &mut pw_csv, &mut wgc_csv, &mut pw_tally, &mut wgc_tally);
    state_check(&mut checksf, state_label, "after", hwnd, "state unchanged during captures");
    let uncloak_note = match crate::test_window::set_cloaked(hwnd, false) {
        Ok(v) => format!("uncloak ok; DWMWA_CLOAKED raw={:?} confirmed={}", crate::test_window::get_cloaked_raw(hwnd), v),
        Err(e) => format!("uncloak failed: {e}"),
    };
    log(&format!("[OP] set_cloaked(false): {uncloak_note}"));
    crate::test_window::wait_ms(150);
    state_check(&mut checksf, "uncloaked", "after_uncloak", hwnd, &uncloak_note);

    // ---- 7. rapid ----
    log("--- State: rapid ---");
    let before_rect = state_check(&mut checksf, "rapid", "before", hwnd, "expect normal visible state");
    run_captures("rapid", hwnd, 30, true, &bmp_dir, &mut pw_csv, &mut wgc_csv, &mut pw_tally, &mut wgc_tally);
    let after_rect = state_check(&mut checksf, "rapid", "after", hwnd, "state residual check (rect must equal before)");
    log(&format!(
        "[RAPID] residual check: rect_before={} rect_after={} equal={}",
        before_rect,
        after_rect,
        before_rect == after_rect
    ));

    // ---- 8. close + closed ----
    log("--- Operation test: close ---");
    let c = win.close();
    csv_op_row(&mut opsf, &c);
    log(&format!("[OP] close: issued={} confirmed={} {:.2}ms {}", c.issued, c.confirmed, c.elapsed_ms, c.detail));
    crate::test_window::wait_ms(200);
    state_check(&mut checksf, "closed", "before_capture", hwnd, "expect IsWindow=false");
    run_captures("closed", hwnd, 3, false, &bmp_dir, &mut pw_csv, &mut wgc_csv, &mut pw_tally, &mut wgc_tally);
    state_check(&mut checksf, "closed", "after_capture", hwnd, "expect IsWindow=false");

    // ---- summary ----
    log("=== E3.1 Summary ===");
    log(&format!(
        "PrintWindow: planned={} executed={} api_ok={} success={} black={} incomplete={}",
        pw_tally.planned, pw_tally.executed, pw_tally.api_ok, pw_tally.success, pw_tally.black, pw_tally.incomplete
    ));
    log(&format!(
        "WGC: planned={} executed={} api_ok={} success={} black={} incomplete={}",
        wgc_tally.planned, wgc_tally.executed, wgc_tally.api_ok, wgc_tally.success, wgc_tally.black, wgc_tally.incomplete
    ));
    log("=== E3.1 Capture Re-verification Complete ===");
}
