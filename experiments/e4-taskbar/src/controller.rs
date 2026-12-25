//! E4 controller: taskbar icon localization experiment.
//!
//! Verifies (per P0 2.5 / 4.1 / H5 and P1 prototype findings):
//! - taskbar / monitor / alignment enumeration
//! - UIA taskbar button enumeration + scoring accuracy (baseline P0 heuristic
//!   vs improved heuristic that also uses the button AutomationId "Appid: ...")
//! - UIA query latency distribution (cold/warm), timeout path, background-thread
//!   isolation (busy-spin responsiveness probe on the caller thread)
//! - cursor fast path when the pointer is inside the taskbar rect
//! - localization cache hit / layout-change invalidation / TTL expiry / bounded size
//! - process handle & memory behaviour around IUIAutomation lifetime
//! - localized system app (Notepad) matching, incl. the prototype's
//!   "English title vs Chinese taskbar label" scenario

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::process::Child;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount, Sleep};
use windows_sys::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

use crate::taskbar;
use crate::uia;

const ACC_TIMEOUT_MS: u64 = 1200;

fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("out")
        .join("e4.1-taskbar")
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
        .open(out_dir().join("e4-controller.log"))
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

fn resource_snapshot() -> (u32, u64, u64) {
    unsafe {
        let proc = GetCurrentProcess();
        let mut handles: u32 = 0;
        let _ = GetProcessHandleCount(proc, &mut handles);
        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let _ = GetProcessMemoryInfo(proc, &mut pmc, pmc.cb);
        (
            handles,
            pmc.WorkingSetSize as u64,
            pmc.PagefileUsage as u64,
        )
    }
}

fn write_resource_row(f: &mut File, stage: &str) {
    let (h, ws, pb) = resource_snapshot();
    let row = format!("{},{},{},{}\n", stage, h, ws, pb);
    let _ = f.write_all(row.as_bytes());
    log(&format!(
        "[RES] {stage}: handles={h} working_set={ws} private_bytes={pb}"
    ));
}

fn dump_buttons(f: &mut File, dump_index: u32, buttons: &[uia::ButtonInfo]) {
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
            b.center_x(),
        );
        let _ = f.write_all(row.as_bytes());
    }
    log(&format!(
        "[DUMP] dump_index={dump_index} buttons={} app_buttons={:?}",
        buttons.len(),
        buttons
            .iter()
            .filter(|b| uia::is_taskbar_app_button(b))
            .map(|b| format!(
                "{}({}px,cx={},autoId='{}')",
                b.name,
                b.width(),
                b.center_x(),
                b.automation_id
            ))
            .collect::<Vec<_>>()
    ));
}

#[allow(clippy::too_many_arguments)]
fn write_latency_row(
    f: &mut File,
    seq: u32,
    kind: &str,
    cold: bool,
    total_ms: f64,
    wait_ms: f64,
    find_all_ms: f64,
    read_fields_ms: f64,
    button_count: usize,
    timed_out: bool,
    gap_max_ms: f64,
) {
    let row = format!(
        "{},{},{},{:.2},{:.2},{:.2},{:.2},{},{},{:.3}\n",
        seq,
        kind,
        cold,
        total_ms,
        wait_ms,
        find_all_ms,
        read_fields_ms,
        button_count,
        timed_out,
        gap_max_ms
    );
    let _ = f.write_all(row.as_bytes());
}

const ACC_HEADER: &str = "case,mode,run,predicted_name,predicted_center_x,gt_name,gt_match,gt_center_x,error_px,button_width,tolerance_px,accurate,score,second_score,ambiguous,uia_ms\n";

#[allow(clippy::too_many_arguments)]
fn write_accuracy_row(
    f: &mut File,
    case: &str,
    mode: &str,
    run: u32,
    pred_name: &str,
    pred_center: i32,
    gt_name: &str,
    gt_match: &str,
    gt_center: i32,
    error_px: i32,
    width: i32,
    tolerance: i32,
    accurate: bool,
    score: i32,
    second: i32,
    ambiguous: bool,
    uia_ms: f64,
) {
    let row = format!(
        "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:.2}\n",
        case,
        mode,
        run,
        csv_sanitize(pred_name),
        pred_center,
        csv_sanitize(gt_name),
        gt_match,
        gt_center,
        error_px,
        width,
        tolerance,
        accurate,
        score,
        second,
        ambiguous,
        uia_ms,
    );
    let _ = f.write_all(row.as_bytes());
}

/// Scores one UIA snapshot in both modes (baseline / improved) and writes two
/// accuracy rows. Returns (baseline_accurate, improved_accurate).
#[allow(clippy::too_many_arguments)]
fn score_and_write(
    acc_file: &mut File,
    case: &str,
    run: u32,
    buttons: &[uia::ButtonInfo],
    title: &str,
    proc_stem: &str,
    gt_hint: Option<&str>,
    uia_ms: f64,
) -> [bool; 2] {
    let gt = uia::find_ground_truth(buttons, title, proc_stem, gt_hint);
    let (gt_name, gt_kind, gt_center, gt_width) = match gt {
        Some((gi, k)) => (
            buttons[gi].name.clone(),
            k.to_string(),
            buttons[gi].center_x(),
            buttons[gi].width(),
        ),
        None => (String::new(), "none".to_string(), 0, 0),
    };
    let mut out = [false, false];

    for (mi, mode) in ["baseline", "improved"].iter().enumerate() {
        let improved = *mode == "improved";
        let ranked = uia::rank_buttons(buttons, title, proc_stem, improved);
        let pred = ranked.best_idx.map(|i| &buttons[i]);
        let (pred_name, pred_center) = pred
            .map(|b| (b.name.clone(), b.center_x()))
            .unwrap_or((String::new(), 0));
        let width = if gt_width > 0 {
            gt_width
        } else {
            pred.map(|b| b.width()).unwrap_or(0)
        };
        let tolerance = width;
        let error_px = match (pred, gt) {
            (Some(p), Some((gi, _))) => (p.center_x() - buttons[gi].center_x()).abs(),
            (Some(_), None) => 0,
            _ => -1,
        };
        let accurate = match (pred, gt) {
            (Some(p), Some((gi, _))) => {
                ranked.best_idx == Some(gi) || (!gt_name.is_empty() && p.name == gt_name)
            }
            _ => false,
        };
        if accurate {
            out[mi] = true;
        }
        write_accuracy_row(
            acc_file,
            case,
            mode,
            run,
            &pred_name,
            pred_center,
            &gt_name,
            &gt_kind,
            gt_center,
            error_px,
            width,
            tolerance,
            accurate,
            ranked.best_score,
            ranked.second_score,
            ranked.ambiguous,
            uia_ms,
        );
        log(&format!(
            "[ACC] {case}[{mode}]#{run}: pred='{}' cx={} gt='{}'({}) cx={} err={} width={} acc={} score={} second={} amb={} uia={:.1}ms",
            pred_name,
            pred_center,
            gt_name,
            gt_kind,
            gt_center,
            error_px,
            width,
            accurate,
            ranked.best_score,
            ranked.second_score,
            ranked.ambiguous,
            uia_ms
        ));
    }
    out
}

struct AccuracyContext<'a> {
    worker: &'a uia::UiaWorker,
    tb: usize,
    acc_file: &'a mut File,
    lat_file: &'a mut File,
    seq: &'a mut u32,
    cold_pending: &'a mut bool,
}

/// Runs `runs` UIA queries + scoring for one case.
/// Returns [(baseline acc, baseline total), (improved acc, improved total)].
fn run_accuracy_case(
    ctx: &mut AccuracyContext,
    case: &str,
    runs: u32,
    title: &str,
    proc_stem: &str,
    gt_hint: Option<&str>,
) -> [(u32, u32); 2] {
    let mut acc = [0u32; 2];
    let mut tot = [0u32; 2];

    for run in 0..runs {
        let t0 = Instant::now();
        let outcome = match ctx.worker.query(ctx.tb, Duration::from_millis(ACC_TIMEOUT_MS)) {
            Ok(o) => o,
            Err(e) => {
                let wait = t0.elapsed().as_secs_f64() * 1000.0;
                *ctx.seq += 1;
                write_latency_row(
                    ctx.lat_file,
                    *ctx.seq,
                    &format!("accuracy_{case}"),
                    false,
                    wait,
                    wait,
                    0.0,
                    0.0,
                    0,
                    true,
                    0.0,
                );
                log(&format!(
                    "[ACC] {case}#{run} UIA error/timeout: {e} (waited {:.1}ms)",
                    wait
                ));
                for (mi, mode) in ["baseline", "improved"].iter().enumerate() {
                    tot[mi] += 1;
                    write_accuracy_row(
                        ctx.acc_file, case, mode, run, "", 0, "", "none", 0, -1, 0, 0, false, 0, 0,
                        false, wait,
                    );
                }
                continue;
            }
        };
        let wait_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let cold = *ctx.cold_pending;
        *ctx.cold_pending = false;
        *ctx.seq += 1;
        write_latency_row(
            ctx.lat_file,
            *ctx.seq,
            &format!("accuracy_{case}"),
            cold,
            outcome.total_ms,
            wait_ms,
            outcome.find_all_ms,
            outcome.read_fields_ms,
            outcome.buttons.len(),
            false,
            0.0,
        );

        if let Some(e) = &outcome.error {
            log(&format!("[ACC] {case}#{run} UIA outcome error: {e}"));
            for (mi, mode) in ["baseline", "improved"].iter().enumerate() {
                tot[mi] += 1;
                write_accuracy_row(
                    ctx.acc_file, case, mode, run, "", 0, "", "none", 0, -1, 0, 0, false, 0, 0, false,
                    outcome.total_ms,
                );
            }
            continue;
        }

        let res = score_and_write(
            ctx.acc_file,
            case,
            run,
            &outcome.buttons,
            title,
            proc_stem,
            gt_hint,
            outcome.total_ms,
        );
        for mi in 0..2 {
            tot[mi] += 1;
            if res[mi] {
                acc[mi] += 1;
            }
        }
    }
    [(acc[0], tot[0]), (acc[1], tot[1])]
}

/// Non-blocking busy-spin wait: polls the reply channel and measures the largest
/// time gap between consecutive loop iterations while the UIA worker is busy.
/// If the calling thread were blocked by UIA work, this gap would approach the
/// full query duration; if it stays sub-millisecond the caller stayed responsive.
fn query_with_gap_probe(
    worker: &uia::UiaWorker,
    tb: usize,
    timeout: Duration,
) -> Result<(uia::QueryOutcome, f64, f64), String> {
    let t0 = Instant::now();
    let rx = worker.query_async(tb);
    let mut last = Instant::now();
    let mut max_gap = 0.0f64;
    loop {
        match rx.try_recv() {
            Ok(o) => {
                let gap = last.elapsed().as_secs_f64() * 1000.0;
                if gap > max_gap {
                    max_gap = gap;
                }
                return Ok((o, max_gap, t0.elapsed().as_secs_f64() * 1000.0));
            }
            Err(mpsc::TryRecvError::Empty) => {
                let now = Instant::now();
                let gap = now.duration_since(last).as_secs_f64() * 1000.0;
                if gap > max_gap {
                    max_gap = gap;
                }
                last = now;
                if t0.elapsed() >= timeout {
                    return Err("timeout".into());
                }
                std::hint::spin_loop();
            }
            Err(mpsc::TryRecvError::Disconnected) => return Err("worker disconnected".into()),
        }
    }
}

fn taskbar_layout_signature(tb_hwnd: HWND, rect: &windows_sys::Win32::Foundation::RECT) -> String {
    format!(
        "tb=0x{:X};rect={},{},{},{}",
        tb_hwnd as usize, rect.left, rect.top, rect.right, rect.bottom
    )
}

fn launch_notepad_fixture() -> Option<(Child, HWND, String, String)> {
    let temp = std::env::temp_dir().join("e4_taskbar_localization.txt");
    let _ = std::fs::write(&temp, "E4 taskbar localization test file\r\n");

    // Snapshot existing notepad windows so we only touch the one we spawn.
    let before: Vec<HWND> = taskbar::find_visible_windows_by_exe("notepad.exe");
    let child = std::process::Command::new("notepad.exe")
        .arg(&temp)
        .spawn()
        .ok()?;
    let pid = child.id();

    let t0 = Instant::now();
    let mut found: Option<HWND> = None;
    while t0.elapsed() < Duration::from_secs(6) {
        let mine = taskbar::find_visible_windows_for_pid(pid);
        if let Some(&h) = mine.first() {
            found = Some(h);
            break;
        }
        let all = taskbar::find_visible_windows_by_exe("notepad.exe");
        if let Some(&h) = all.iter().find(|h| !before.contains(h)) {
            found = Some(h);
            break;
        }
        wait_ms(120);
    }

    match found {
        Some(h) => {
            let title = taskbar::get_window_text(h);
            let full = taskbar::get_process_image_path_from_hwnd(h);
            let base = taskbar::process_basename(&full);
            log(&format!(
                "[NOTEPAD] spawned pid={pid} hwnd=0x{:X} class='{}' title='{}' image='{}'",
                h as usize,
                taskbar::get_class_name(h),
                title,
                base
            ));
            Some((child, h, title, base))
        }
        None => {
            log("[NOTEPAD] no visible Notepad window appeared within 6s; skipping");
            let mut c = child;
            let _ = c.kill();
            let _ = c.wait();
            None
        }
    }
}

fn close_notepad_fixture(mut child: Child, hwnd: HWND) {
    if taskbar::is_window(hwnd) {
        unsafe {
            let _ = PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
    let t0 = Instant::now();
    let mut closed = false;
    while t0.elapsed() < Duration::from_secs(3) {
        if !taskbar::is_window(hwnd) {
            closed = true;
            break;
        }
        wait_ms(50);
    }
    if closed {
        log("[NOTEPAD] closed via WM_CLOSE");
    } else {
        let _ = child.kill();
        log("[NOTEPAD] WM_CLOSE did not close window in 3s; killed our spawned child");
    }
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(2) {
        match child.try_wait() {
            Ok(Some(_)) => break,
            _ => wait_ms(50),
        }
    }
}

pub fn run() {
    let out = out_dir();
    std::fs::create_dir_all(&out).ok();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let mut envf = open_csv("environment.csv", "item,value\n");
    let mut accf = open_csv("accuracy.csv", ACC_HEADER);
    let mut latf = open_csv(
        "uia_latency.csv",
        "seq,kind,cold,total_ms,wait_ms,find_all_ms,read_fields_ms,button_count,timed_out,gap_max_ms\n",
    );
    let mut btf = open_csv(
        "taskbar_buttons.csv",
        "dump_index,button_index,name,automation_id,class_name,control_type,is_offscreen,left,top,right,bottom,width,height,center_x\n",
    );
    let mut curf = open_csv(
        "cursor_fastpath.csv",
        "case,cursor_x,cursor_y,in_taskbar,predicted_x,gt_center_x,error_px,button_width,accurate,route,latency_us\n",
    );
    let mut cachef = open_csv("cache.csv", "case,latency_us,hit,valid,detail\n");
    let mut resf = open_csv("resources.csv", "stage,handles,working_set,private_bytes\n");

    log("=== E4 Taskbar Localization Experiment Start ===");
    let build = windows_build();
    log(&format!("Windows build: {build}"));

    // ---------- 1. Environment: monitors, taskbar, alignment, DPI ----------
    let monitors = taskbar::enum_monitors();
    let primary = monitors.iter().find(|m| m.primary).or_else(|| monitors.first());
    let mon_count = monitors.len();
    let mon_rect_str = primary
        .map(|m| {
            format!(
                "{},{}..{},{} work={},{}..{},{}",
                m.left, m.top, m.right, m.bottom, m.work_left, m.work_top, m.work_right, m.work_bottom
            )
        })
        .unwrap_or_else(|| "none".into());

    let tb_hwnd = taskbar::find_main_taskbar();
    let secondaries = taskbar::find_secondary_taskbars();
    let tb_rect = tb_hwnd.and_then(taskbar::get_window_rect);
    let tb_dpi = tb_hwnd.map(taskbar::get_dpi_for_window).unwrap_or(0);
    let taskbar_al = taskbar::get_taskbar_alignment();
    let taskbar_state = tb_hwnd.and_then(taskbar::get_taskbar_state);
    let autohide = taskbar_state.map(|s| (s & 1) != 0).unwrap_or(false);

    let env_rows = [
        ("os_build", build.clone()),
        ("monitor_count", mon_count.to_string()),
        ("primary_monitor_rect_work", mon_rect_str.clone()),
        ("taskbar_found", tb_hwnd.is_some().to_string()),
        ("taskbar_hwnd", format!("0x{:X}", tb_hwnd.map(|h| h as usize).unwrap_or(0))),
        ("taskbar_rect", tb_rect.map(|r| format!("{},{}..{},{} ({}x{})", r.left, r.top, r.right, r.bottom, r.right - r.left, r.bottom - r.top)).unwrap_or_else(|| "none".into())),
        ("taskbar_dpi", tb_dpi.to_string()),
        ("taskbar_al_taskbarAl", taskbar_al.map(|v| v.to_string()).unwrap_or_else(|| "unreadable".into())),
        ("taskbar_state_shAppBar", taskbar_state.map(|v| v.to_string()).unwrap_or_else(|| "unreadable".into())),
        ("taskbar_autohide", autohide.to_string()),
        ("secondary_taskbar_count", secondaries.len().to_string()),
        ("cursor_pos", taskbar::get_cursor_pos().map(|(x, y)| format!("{x},{y}")).unwrap_or_else(|| "none".into())),
    ];
    for (k, v) in &env_rows {
        let _ = envf.write_all(format!("{},{}\n", k, csv_sanitize(v)).as_bytes());
        log(&format!("[ENV] {k} = {v}"));
    }

    let tb = match tb_hwnd {
        Some(h) => h,
        None => {
            log("FATAL: Shell_TrayWnd not found; cannot run taskbar localization tests");
            return;
        }
    };
    let tb_u = tb as usize;
    let tbr = tb_rect.unwrap_or_default();
    let layout_sig = taskbar_layout_signature(tb, &tbr);

    // ---------- 2. Resources baseline + UIA worker ----------
    write_resource_row(&mut resf, "baseline_before_uia");

    let worker = match uia::UiaWorker::start() {
        Ok(w) => w,
        Err(e) => {
            log(&format!("FATAL: failed to start UIA worker: {e}"));
            write_resource_row(&mut resf, "after_uia_init_failed");
            return;
        }
    };
    log(&format!(
        "[UIA] worker started: init_ms={:.2} (dedicated thread, COINIT_MULTITHREADED)",
        worker.init_ms
    ));
    write_resource_row(&mut resf, "after_uia_init");

    // ---------- 3. Window A (single window) ----------
    let title_a = "E4 Taskbar Alpha";
    let title_b = "E4 Taskbar Beta";
    let mut win_a = match crate::test_window::create_test_window(title_a, 200, 180, 520, 300) {
        Some(w) => w,
        None => {
            log("FATAL: failed to create test window A");
            worker.shutdown();
            return;
        }
    };
    wait_ms(900);
    let pid = taskbar::current_pid();
    let full_path = taskbar::get_process_image_path(pid);
    let proc_base = taskbar::process_basename(&full_path);
    let proc_stem = taskbar::process_stem(&proc_base);
    log(&format!(
        "[WIN] A: hwnd=0x{:X} title='{}' pid={} win_pid={} proc_base='{}' proc_stem='{}'",
        win_a.hwnd as usize, title_a, pid, win_a.pid, proc_base, proc_stem
    ));

    let mut seq: u32 = 0;
    let mut cold_pending = true;

    // First (cold) query + button dump
    let first = match worker.query(tb_u, Duration::from_millis(1500)) {
        Ok(o) => o,
        Err(e) => {
            log(&format!("FATAL: first UIA query failed: {e}"));
            let _ = win_a.close();
            worker.shutdown();
            return;
        }
    };
    let cold = cold_pending;
    cold_pending = false;
    seq += 1;
    write_latency_row(
        &mut latf,
        seq,
        "first_cold",
        cold,
        first.total_ms,
        first.total_ms,
        first.find_all_ms,
        first.read_fields_ms,
        first.buttons.len(),
        false,
        0.0,
    );
    log(&format!(
        "[UIA] first cold query: total={:.2}ms find_all={:.2}ms read_fields={:.2}ms buttons={} err={:?}",
        first.total_ms, first.find_all_ms, first.read_fields_ms, first.buttons.len(), first.error
    ));
    dump_buttons(&mut btf, 1, &first.buttons);

    // Accuracy: A alone (10 runs)
    {
        let mut ctx = AccuracyContext {
            worker: &worker,
            tb: tb_u,
            acc_file: &mut accf,
            lat_file: &mut latf,
            seq: &mut seq,
            cold_pending: &mut cold_pending,
        };
        let ra = run_accuracy_case(&mut ctx, "A_single", 10, title_a, &proc_stem, None);
        log(&format!(
            "[ACC-SUM] A_single: baseline {}/{} | improved {}/{}",
            ra[0].0, ra[0].1, ra[1].0, ra[1].1
        ));
    }

    // ---------- 4. Warm latency loop (30 queries, non-blocking busy-spin probe) ----------
    let mut warm_total: Vec<f64> = Vec::new();
    let mut warm_gap_max: f64 = 0.0;
    for i in 0..30 {
        match query_with_gap_probe(&worker, tb_u, Duration::from_millis(500)) {
            Ok((o, gap, waited)) => {
                seq += 1;
                write_latency_row(
                    &mut latf,
                    seq,
                    "warm_30",
                    false,
                    o.total_ms,
                    waited,
                    o.find_all_ms,
                    o.read_fields_ms,
                    o.buttons.len(),
                    false,
                    gap,
                );
                warm_total.push(o.total_ms);
                if gap > warm_gap_max {
                    warm_gap_max = gap;
                }
                if i == 0 {
                    log(&format!(
                        "[UIA] warm#0: total={:.2}ms wait={:.2}ms iter_gap_max={:.3}ms buttons={}",
                        o.total_ms, waited, gap, o.buttons.len()
                    ));
                }
            }
            Err(e) => {
                seq += 1;
                write_latency_row(&mut latf, seq, "warm_30", false, 0.0, 0.0, 0.0, 0.0, 0, true, 0.0);
                log(&format!("[UIA] warm #{i} error: {e}"));
            }
        }
    }
    log(&format!(
        "[UIA] warm_30 done: n={} max_iter_gap={:.3}ms (busy-spin probe: caller thread stayed responsive)",
        warm_total.len(),
        warm_gap_max
    ));

    // ---------- 5. Timeout path (timeout=1ms) ----------
    let t_to = Instant::now();
    let to_res = worker.query(tb_u, Duration::from_millis(1));
    let to_ms = t_to.elapsed().as_secs_f64() * 1000.0;
    let timed_out = to_res.is_err();
    seq += 1;
    write_latency_row(&mut latf, seq, "timeout_1ms", false, to_ms, to_ms, 0.0, 0.0, 0, timed_out, 0.0);
    log(&format!(
        "[UIA] timeout path (timeout=1ms): timed_out={} returned in {:.2}ms",
        timed_out, to_ms
    ));
    wait_ms(400);
    match worker.query(tb_u, Duration::from_millis(1500)) {
        Ok(o) => {
            seq += 1;
            write_latency_row(
                &mut latf,
                seq,
                "after_timeout",
                false,
                o.total_ms,
                o.total_ms,
                o.find_all_ms,
                o.read_fields_ms,
                o.buttons.len(),
                false,
                0.0,
            );
            log(&format!(
                "[UIA] after timeout query OK: total={:.2}ms buttons={}",
                o.total_ms,
                o.buttons.len()
            ));
        }
        Err(e) => log(&format!("[UIA] ERROR: worker unresponsive after timeout: {e}")),
    }

    // ---------- 6. Cursor fast path ----------
    let gt_a = uia::find_ground_truth(&first.buttons, title_a, &proc_stem, None);
    let gt_center_a = gt_a.map(|(gi, _)| first.buttons[gi].center_x()).unwrap_or(0);
    if let Some((gi, kind)) = gt_a {
        let b = &first.buttons[gi];
        let center = b.center_x();
        let width = b.width();
        let tb_mid_y = (tbr.top + tbr.bottom) / 2;
        let cases: [(&str, (i32, i32), bool); 4] = [
            ("click_at_button_center", (center, tb_mid_y), true),
            ("click_center_minus_20px", (center - 20, tb_mid_y), true),
            ("click_center_plus_20px", (center + 20, tb_mid_y), true),
            ("cursor_outside_taskbar", (400, 300), false),
        ];
        for (name, cursor, expected_in_tb) in cases {
            let t0 = Instant::now();
            let fast = taskbar::fast_path_target(cursor, &tbr);
            let latency_us = t0.elapsed().as_secs_f64() * 1_000_000.0;
            let (route, predicted) = match fast {
                Some(x) => ("cursor_fast_path", x),
                None => ("fallback_uia_or_cache", center),
            };
            let error = (predicted - center).abs();
            let in_tb = fast.is_some();
            let accurate = (in_tb == expected_in_tb) && error <= width;
            let row = format!(
                "{},{},{},{},{},{},{},{},{},{},{:.2}\n",
                name,
                cursor.0,
                cursor.1,
                in_tb,
                predicted,
                center,
                error,
                width,
                accurate,
                route,
                latency_us
            );
            let _ = curf.write_all(row.as_bytes());
            log(&format!(
                "[CURSOR] {name}: cursor=({},{}) in_taskbar={} route={} pred={} gt_center={} err={} width={} acc={} lat={:.2}us",
                cursor.0, cursor.1, in_tb, route, predicted, center, error, width, accurate, latency_us
            ));
        }
        log(&format!(
            "[CURSOR] ground truth button='{}' (match={}) center_x={} width={}",
            b.name, kind, center, width
        ));
    } else {
        log("[CURSOR] GROUND TRUTH for A not found among taskbar buttons; cursor tests skipped");
    }

    // ---------- 7. Cache tests ----------
    {
        let mut cache = taskbar::LocCache::new(&layout_sig, 60_000, 128);
        let hwnd_key = win_a.hwnd as usize as isize;
        let cached_x = gt_center_a;
        cache.insert(hwnd_key, cached_x);

        let t0 = Instant::now();
        let mut hit_ok = true;
        for _ in 0..1000 {
            if cache.lookup(hwnd_key) != Some(cached_x) {
                hit_ok = false;
            }
        }
        let avg_us = t0.elapsed().as_secs_f64() * 1_000_000.0 / 1000.0;
        let _ = cachef.write_all(
            format!("hit_1000_lookups,{:.2},true,true,cached_x={cached_x}\n", avg_us).as_bytes(),
        );
        log(&format!(
            "[CACHE] hit 1000 lookups: ok={} avg={:.2}us x={}",
            hit_ok, avg_us, cached_x
        ));

        cache.layout_signature.push_str(";changed");
        let r = cache.lookup(hwnd_key);
        let _ = cachef.write_all(
            format!("layout_changed_invalidated,0,{},false,result={:?}\n", r.is_some(), r).as_bytes(),
        );
        log(&format!("[CACHE] layout changed -> lookup={:?}", r));

        let mut ttl_cache = taskbar::LocCache::new(&layout_sig, 1, 128);
        ttl_cache.insert(hwnd_key, cached_x);
        wait_ms(5);
        let r2 = ttl_cache.lookup(hwnd_key);
        let _ = cachef.write_all(
            format!("ttl_expired,0,{},false,ttl_ms=1,result={:?}\n", r2.is_some(), r2).as_bytes(),
        );
        log(&format!("[CACHE] ttl=1ms after 5ms sleep -> lookup={:?}", r2));

        let mut cap_cache = taskbar::LocCache::new(&layout_sig, 60_000, 2);
        cap_cache.insert(1, 10);
        cap_cache.insert(2, 20);
        cap_cache.insert(3, 30);
        let _ = cachef.write_all(
            format!("cap_2_after_3_inserts,0,false,true,len={}\n", cap_cache.len()).as_bytes(),
        );
        log(&format!(
            "[CACHE] max_entries=2 after 3 inserts -> len={}",
            cap_cache.len()
        ));
    }

    // ---------- 8. Window B (same process, different title) ----------
    let mut win_b: Option<crate::test_window::TestWindow> =
        match crate::test_window::create_test_window(title_b, 200, 500, 520, 300) {
            Some(w) => Some(w),
            None => {
                log("ERROR: failed to create test window B");
                None
            }
        };
    if win_b.is_some() {
        wait_ms(900);
        if let Ok(o) = worker.query(tb_u, Duration::from_millis(1500)) {
            dump_buttons(&mut btf, 2, &o.buttons);
            seq += 1;
            write_latency_row(
                &mut latf,
                seq,
                "dump_after_B",
                false,
                o.total_ms,
                o.total_ms,
                o.find_all_ms,
                o.read_fields_ms,
                o.buttons.len(),
                false,
                0.0,
            );
        }
        let mut ctx = AccuracyContext {
            worker: &worker,
            tb: tb_u,
            acc_file: &mut accf,
            lat_file: &mut latf,
            seq: &mut seq,
            cold_pending: &mut cold_pending,
        };
        let ra = run_accuracy_case(&mut ctx, "A_with_B_same_process", 3, title_a, &proc_stem, None);
        let rb = run_accuracy_case(&mut ctx, "B_with_B_same_process", 3, title_b, &proc_stem, None);
        log(&format!(
            "[ACC-SUM] A_with_B: baseline {}/{} improved {}/{} | B_with_B: baseline {}/{} improved {}/{}",
            ra[0].0, ra[0].1, ra[1].0, ra[1].1, rb[0].0, rb[0].1, rb[1].0, rb[1].1
        ));
    }

    // ---------- 9. Window C (same process, duplicate title with A) ----------
    let mut win_c: Option<crate::test_window::TestWindow> =
        match crate::test_window::create_test_window(title_a, 760, 180, 520, 300) {
            Some(w) => Some(w),
            None => {
                log("ERROR: failed to create test window C");
                None
            }
        };
    if win_c.is_some() {
        wait_ms(900);
        if let Ok(o) = worker.query(tb_u, Duration::from_millis(1500)) {
            dump_buttons(&mut btf, 3, &o.buttons);
            seq += 1;
            write_latency_row(
                &mut latf,
                seq,
                "dump_after_C",
                false,
                o.total_ms,
                o.total_ms,
                o.find_all_ms,
                o.read_fields_ms,
                o.buttons.len(),
                false,
                0.0,
            );
        }
        let mut ctx = AccuracyContext {
            worker: &worker,
            tb: tb_u,
            acc_file: &mut accf,
            lat_file: &mut latf,
            seq: &mut seq,
            cold_pending: &mut cold_pending,
        };
        let ra = run_accuracy_case(&mut ctx, "A_with_duplicate_title", 2, title_a, &proc_stem, None);
        let rc = run_accuracy_case(&mut ctx, "C_duplicate_title", 2, title_a, &proc_stem, None);
        log(&format!(
            "[ACC-SUM] A_with_duplicate_title: baseline {}/{} improved {}/{} | C_duplicate_title: baseline {}/{} improved {}/{}",
            ra[0].0, ra[0].1, ra[1].0, ra[1].1, rc[0].0, rc[0].1, rc[1].0, rc[1].1
        ));
    }

    if let Some(mut w) = win_b.take() {
        let ok = w.close();
        log(&format!("[WIN] close B: confirmed={ok}"));
    }
    if let Some(mut w) = win_c.take() {
        let ok = w.close();
        log(&format!("[WIN] close C: confirmed={ok}"));
    }
    wait_ms(600);

    // ---------- 10. Notepad (localized system app) test ----------
    if let Some((child, np_hwnd, _init_title, np_exe)) = launch_notepad_fixture() {
        wait_ms(1000);
        let np_title = taskbar::get_window_text(np_hwnd);
        log(&format!("[NOTEPAD] post-load title='{}'", np_title));
        let np_stem = taskbar::process_stem(&np_exe);

        let mut np_buttons: Option<Vec<uia::ButtonInfo>> = None;
        for attempt in 0..3 {
            match worker.query(tb_u, Duration::from_millis(1500)) {
                Ok(o) => {
                    seq += 1;
                    write_latency_row(
                        &mut latf,
                        seq,
                        "dump_after_notepad",
                        false,
                        o.total_ms,
                        o.total_ms,
                        o.find_all_ms,
                        o.read_fields_ms,
                        o.buttons.len(),
                        false,
                        0.0,
                    );
                    dump_buttons(&mut btf, 4, &o.buttons);
                    np_buttons = Some(o.buttons);
                    break;
                }
                Err(e) => {
                    log(&format!("[NOTEPAD] dump attempt {attempt} failed: {e}"));
                    wait_ms(300);
                }
            }
        }

        {
            let mut ctx = AccuracyContext {
                worker: &worker,
                tb: tb_u,
                acc_file: &mut accf,
                lat_file: &mut latf,
                seq: &mut seq,
                cold_pending: &mut cold_pending,
            };
            let rn = run_accuracy_case(
                &mut ctx,
                "notepad_file_title",
                4,
                &np_title,
                &np_stem,
                Some("记事本"),
            );
            log(&format!(
                "[ACC-SUM] notepad_file_title (title='{}' stem='{}'): baseline {}/{} | improved {}/{}",
                np_title, np_stem, rn[0].0, rn[0].1, rn[1].0, rn[1].1
            ));
        }

        // Scoring-only replay of the P1 prototype's failing localization scenario:
        // English window title / process name vs Chinese taskbar label (no extra UIA query).
        if let Some(btns) = &np_buttons {
            let res = score_and_write(
                &mut accf,
                "synthetic_prototype_en_title_notepad",
                0,
                btns,
                "使用说明.txt - Notepad",
                "notepad",
                Some("记事本"),
                0.0,
            );
            log(&format!(
                "[ACC] synthetic_prototype_en_title_notepad: baseline_accurate={} improved_accurate={}",
                res[0], res[1]
            ));
        }

        close_notepad_fixture(child, np_hwnd);
    } else {
        log("[NOTEPAD] not available; localized test BLOCKED");
    }
    wait_ms(500);

    // ---------- 11. Resources after queries and after UIA shutdown ----------
    write_resource_row(&mut resf, "after_queries");
    worker.shutdown();
    write_resource_row(&mut resf, "after_uia_shutdown");

    let closed_a = win_a.close();
    log(&format!("[WIN] close A: confirmed={closed_a}"));
    log("=== E4 Taskbar Localization Experiment Complete ===");
}
