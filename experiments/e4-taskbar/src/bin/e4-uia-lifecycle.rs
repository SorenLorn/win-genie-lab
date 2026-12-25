//! P1-E4.1 UIA lifecycle comparison experiment (Plan A vs Plan B).
//!
//! Plan A: on-demand UIA COM object per query, released after the query.
//!   - A1: dedicated short-lived thread per query (CoInitializeEx -> CoCreateInstance
//!         -> query -> release -> CoUninitialize -> thread exit).
//!   - A2: COM initialized once on one thread, CoCreateInstance/release per query.
//! Plan B: one dedicated MTA worker thread owns one IUIAutomation object and
//!   reuses it for every query (`uia::UiaWorker`).
//!
//! Also measures: resource growth (handles / working set / private bytes),
//! timeout recovery and queue backlog, invalid/destroyed HWND faults, element
//! invalidation, HWND reuse, whether a background query blocks the caller
//! thread, and cross-thread / cross-apartment use of IUIAutomation.
//!
//! Standalone experiment; does NOT touch product code or system settings.

#![allow(non_snake_case)]

#[path = "../taskbar.rs"]
mod taskbar;
#[path = "../uia.rs"]
mod uia;
#[path = "../uia_direct.rs"]
mod uia_direct;

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Foundation::HWND as WinHwnd;
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::IUIAutomation;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount, Sleep};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows, GetMessageW, GetWindowTextLengthW,
    GetWindowTextW, IsWindowVisible, PostMessageW, PostQuitMessage, RegisterClassExW,
    TranslateMessage, MSG, WNDCLASSEXW, WM_CLOSE, WM_DESTROY, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const OUT_SUBDIR: &str = "e4.3-uia-lifecycle";
const TASKBAR_QUERY_TIMEOUT_MS: u64 = 3000;
const PLAN_A_N: usize = 30;
const PLAN_B_WARM_N: usize = 30;
const PLAN_B_LONG_N: usize = 300;
const PLAN_B_SAMPLE_EVERY: usize = 10;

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
        .open(out_dir().join("e4-uia-lifecycle.log"))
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

fn sample_resources() -> (u32, u64, u64) {
    unsafe {
        let cur = GetCurrentProcess();
        let mut hc: u32 = 0;
        GetProcessHandleCount(cur, &mut hc);
        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let _ = GetProcessMemoryInfo(cur, &mut pmc, pmc.cb);
        (hc, pmc.WorkingSetSize as u64, pmc.PagefileUsage as u64)
    }
}

fn write_res_row(f: &mut File, phase: &str, seq: usize, note: &str) {
    let (h, ws, pb) = sample_resources();
    let _ = f.write_all(
        format!("{},{},{},{},{},{}\n", phase, seq, h, ws, pb, csv_sanitize(note)).as_bytes(),
    );
    let _ = f.flush();
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let rank = (p / 100.0) * (sorted.len() - 1) as f64;
    let lo = rank.floor() as usize;
    let hi = rank.ceil() as usize;
    let frac = rank - lo as f64;
    sorted[lo] + (sorted[hi] - sorted[lo]) * frac
}

fn stats_line(name: &str, vals: &[f64]) -> String {
    if vals.is_empty() {
        return format!("{name}: n=0\n");
    }
    let mut v = vals.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    format!(
        "{name}: n={} min={:.3} p50={:.3} p95={:.3} p99={:.3} max={:.3} mean={:.3}\n",
        v.len(),
        v[0],
        percentile(&v, 50.0),
        percentile(&v, 95.0),
        percentile(&v, 99.0),
        v[v.len() - 1],
        mean
    )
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

// ---- Plan A helpers ----

struct PlanAResult {
    out: uia::QueryOutcome,
    init_ms: f64,
    create_ms: f64,
    query_ms: f64,
    total_ms: f64,
    co_ok: bool,
}

/// A1: full lifecycle on a fresh short-lived MTA thread.
fn plan_a_threaded(hwnd: usize) -> PlanAResult {
    let (tx, rx) = mpsc::channel::<PlanAResult>();
    let _ = thread::spawn(move || {
        let t0 = Instant::now();
        let co = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let co_ok = co.is_ok();
        let init_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = Instant::now();
        let auto = uia_direct::create_automation();
        let create_ms = t1.elapsed().as_secs_f64() * 1000.0;

        let t2 = Instant::now();
        let out = match auto {
            Ok(a) => {
                let o = uia_direct::query(&a, hwnd);
                drop(a);
                o
            }
            Err(e) => uia::QueryOutcome {
                buttons: Vec::new(),
                find_all_ms: 0.0,
                read_fields_ms: 0.0,
                total_ms: t2.elapsed().as_secs_f64() * 1000.0,
                error: Some(format!("create_automation: {e}")),
            },
        };
        let query_ms = t2.elapsed().as_secs_f64() * 1000.0;
        unsafe { CoUninitialize() };
        let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let _ = tx.send(PlanAResult {
            out,
            init_ms,
            create_ms,
            query_ms,
            total_ms,
            co_ok,
        });
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| PlanAResult {
        out: uia::QueryOutcome {
            buttons: Vec::new(),
            find_all_ms: 0.0,
            read_fields_ms: 0.0,
            total_ms: 5000.0,
            error: Some("plan_a_threaded: timeout waiting for thread".into()),
        },
        init_ms: 0.0,
        create_ms: 0.0,
        query_ms: 0.0,
        total_ms: 5000.0,
        co_ok: false,
    })
}

/// A2: COM initialized once on the calling thread; create/query/release per call.
fn plan_a_same_thread(automation: &IUIAutomation, hwnd: usize) -> PlanAResult {
    let t0 = Instant::now();
    let create_ms = 0.0;
    let t1 = Instant::now();
    let out = uia_direct::query(automation, hwnd);
    let query_ms = t1.elapsed().as_secs_f64() * 1000.0;
    let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
    PlanAResult {
        out,
        init_ms: 0.0,
        create_ms,
        query_ms,
        total_ms,
        co_ok: true,
    }
}

// ---- Fixtures (fixture exe is next to this binary) ----

struct Fixture {
    child: Option<Child>,
    hwnd: HWND,
    title: String,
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

fn spawn_fixture(title: &str) -> Option<Fixture> {
    let exe = std::env::current_exe()
        .ok()?
        .parent()?
        .join("e4-window-fixture.exe");
    let child = Command::new(&exe)
        .arg(title)
        .args(["240", "240", "360", "220"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut hwnd: Option<HWND> = None;
    let ok = wait_until(
        || {
            hwnd = find_window_by_title(title);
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
    Some(Fixture {
        child: Some(child),
        hwnd: hwnd.unwrap(),
        title: title.to_string(),
    })
}

fn close_fixture(f: &mut Fixture) {
    unsafe {
        PostMessageW(f.hwnd, WM_CLOSE, 0, 0);
    }
    let _ = wait_until(|| !taskbar::is_window(f.hwnd), 3000);
    if let Some(mut c) = f.child.take() {
        let _ = c.wait();
    }
}

// ---- In-process window host for HWND destroy/reuse test ----

struct WindowHost {
    hwnd: HWND,
    join: Option<thread::JoinHandle<()>>,
}

unsafe extern "system" fn host_wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }
    DefWindowProcW(hwnd, msg, w, l)
}

fn spawn_host_window(class: &str, title: &str) -> Option<WindowHost> {
    let (tx, rx) = mpsc::channel::<usize>();
    let class_w = taskbar::wide(class);
    let title_w = taskbar::wide(title);
    let join = thread::spawn(move || {
        unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(host_wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_w.as_ptr(),
                hIconSm: std::ptr::null_mut(),
            };
            let _ = RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                0,
                class_w.as_ptr(),
                title_w.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                320,
                320,
                360,
                220,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            let _ = tx.send(hwnd as usize);
            if hwnd.is_null() {
                return;
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    });
    let h = rx.recv_timeout(Duration::from_secs(3)).ok()? as HWND;
    if h.is_null() {
        return None;
    }
    Some(WindowHost {
        hwnd: h,
        join: Some(join),
    })
}

impl WindowHost {
    fn close(&mut self) {
        unsafe {
            PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

// ---- Cross-thread / cross-apartment probe ----

fn cross_thread_test(
    csv: &mut File,
    label: &str,
    creator_sta: bool,
    caller_sta: bool,
    taskbar_hwnd: usize,
) {
    let _ = csv.write_all(
        format!(
            "{},attempt_started,creator_apartment={},caller_apartment={},,\n",
            label,
            if creator_sta { "STA" } else { "MTA" },
            if caller_sta { "STA" } else { "MTA" }
        )
        .as_bytes(),
    );
    let _ = csv.flush();

    let (raw_tx, raw_rx) = mpsc::channel::<usize>();
    let (drop_tx, drop_rx) = mpsc::channel::<()>();
    let (ack_tx, ack_rx) = mpsc::channel::<usize>();
    let label_owned = label.to_string();

    let creator = thread::spawn(move || {
        let co = unsafe {
            CoInitializeEx(
                None,
                if creator_sta {
                    COINIT_APARTMENTTHREADED
                } else {
                    COINIT_MULTITHREADED
                },
            )
        };
        let raw = match uia_direct::create_automation() {
            Ok(a) => {
                let raw = a.as_raw() as usize;
                let _ = raw_tx.send(raw);
                // Keep the automation object alive until the caller is done.
                let _ = drop_rx.recv();
                drop(a);
                raw
            }
            Err(e) => {
                log(&format!("[CROSS] {label_owned}: creator failed: {e}"));
                let _ = raw_tx.send(0);
                0
            }
        };
        unsafe { CoUninitialize() };
        let _ = ack_tx.send(raw);
        let _ = co;
    });

    let raw = raw_rx.recv_timeout(Duration::from_secs(3)).unwrap_or(0);
    let result: String;
    if raw == 0 {
        result = "creator_failed".into();
    } else {
        let (res_tx, res_rx) = mpsc::channel::<String>();
        let caller = thread::spawn(move || {
            let co = unsafe {
                CoInitializeEx(
                    None,
                    if caller_sta {
                        COINIT_APARTMENTTHREADED
                    } else {
                        COINIT_MULTITHREADED
                    },
                )
            };
            let t0 = Instant::now();
            // Raw interface pointer without COM marshaling (intentional misuse probe).
            let a = std::mem::ManuallyDrop::new(unsafe {
                IUIAutomation::from_raw(raw as *mut core::ffi::c_void)
            });
            let res = match unsafe { a.ElementFromHandle(WinHwnd(taskbar_hwnd as *mut _)) } {
                Ok(_) => {
                    let q = uia_direct::query(&a, taskbar_hwnd);
                    match q.error {
                        Some(e) => format!("element_ok_query_err={e}"),
                        None => format!("ok;buttons={}", q.buttons.len()),
                    }
                }
                Err(e) => format!("element_err={e}"),
            };
            let msg = format!(
                "{};caller_co_ok={};elapsed_ms={:.3}",
                res,
                co.is_ok(),
                t0.elapsed().as_secs_f64() * 1000.0
            );
            let _ = res_tx.send(msg);
            unsafe { CoUninitialize() };
        });
        result = res_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| "caller_timeout".into());
        let _ = caller.join();
    }

    let _ = drop_tx.send(());
    let _ = ack_rx.recv_timeout(Duration::from_secs(3));
    let _ = creator.join();

    let _ = csv.write_all(
        format!(
            "{},result,creator_apartment={},caller_apartment={},{},\n",
            label,
            if creator_sta { "STA" } else { "MTA" },
            if caller_sta { "STA" } else { "MTA" },
            csv_sanitize(&result)
        )
        .as_bytes(),
    );
    let _ = csv.flush();
    log(&format!(
        "[CROSS] {label} (creator={}, caller={}): {result}",
        if creator_sta { "STA" } else { "MTA" },
        if caller_sta { "STA" } else { "MTA" }
    ));
}

fn main() {
    std::fs::create_dir_all(out_dir()).expect("create out dir");
    let _ = std::fs::remove_file(out_dir().join("e4-uia-lifecycle.log"));
    log("=== P1-E4.1 UIA Lifecycle Experiment Start ===");

    let taskbar_hwnd = match taskbar::find_main_taskbar() {
        Some(h) => h,
        None => {
            log("FATAL: Shell_TrayWnd not found");
            return;
        }
    };
    let tb_rect_s = taskbar::get_window_rect(taskbar_hwnd)
        .map(|r| format!("{},{}..{},{} ({},{})", r.left, r.top, r.right, r.bottom, r.right - r.left, r.bottom - r.top))
        .unwrap_or_else(|| "none".into());
    log(&format!(
        "[ENV] taskbar_hwnd=0x{:X} rect={}",
        taskbar_hwnd as usize, tb_rect_s
    ));

    let mut stats = String::new();
    let (h0, ws0, pb0) = sample_resources();
    log(&format!(
        "[RES] baseline handles={h0} ws={ws0} private={pb0}"
    ));

    // ================= Plan A1: per-query thread =================
    log("--- Plan A1: per-query thread (CoInitializeEx -> CoCreateInstance -> query -> release -> CoUninitialize) ---");
    let mut csv_a = open_csv(
        "lifecycle_planA.csv",
        "seq,variant,co_ok,init_ms,create_ms,query_ms,find_all_ms,read_fields_ms,total_ms,buttons,error\n",
    );
    let mut res_a = open_csv(
        "resources_planA.csv",
        "phase,seq,handles,ws_bytes,private_bytes,note\n",
    );
    write_res_row(&mut res_a, "planA_threaded_baseline", 0, "before A1");

    let mut a1_total: Vec<f64> = Vec::new();
    let mut a1_create: Vec<f64> = Vec::new();
    let mut a1_query: Vec<f64> = Vec::new();
    let mut a1_find: Vec<f64> = Vec::new();
    let mut a1_read: Vec<f64> = Vec::new();
    let mut a1_errs = 0usize;
    for seq in 1..=PLAN_A_N {
        let r = plan_a_threaded(taskbar_hwnd as usize);
        let err = r.out.error.clone().unwrap_or_default();
        if !err.is_empty() {
            a1_errs += 1;
        }
        if seq == 1 || seq == 2 || seq == 3 || seq == PLAN_A_N || seq % 5 == 0 {
            let (h, ws, pb) = sample_resources();
            let _ = res_a.write_all(
                format!(
                    "planA_threaded,{seq},{h},{ws},{pb},after query\n"
                )
                .as_bytes(),
            );
        }
        let _ = csv_a.write_all(
            format!(
                "{},threaded,{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{},{}\n",
                seq,
                r.co_ok,
                r.init_ms,
                r.create_ms,
                r.query_ms,
                r.out.find_all_ms,
                r.out.read_fields_ms,
                r.total_ms,
                r.out.buttons.len(),
                csv_sanitize(&err)
            )
            .as_bytes(),
        );
        if seq == 1 || seq == PLAN_A_N {
            log(&format!(
                "[A1] seq={seq} total={:.3}ms create={:.3}ms query={:.3}ms buttons={} err='{}'",
                r.total_ms,
                r.create_ms,
                r.query_ms,
                r.out.buttons.len(),
                err
            ));
        }
        if err.is_empty() {
            a1_total.push(r.total_ms);
            a1_create.push(r.create_ms);
            a1_query.push(r.query_ms);
            a1_find.push(r.out.find_all_ms);
            a1_read.push(r.out.read_fields_ms);
        }
    }
    wait_ms(1000);
    write_res_row(&mut res_a, "planA_threaded_after_1s", PLAN_A_N, "1s after A1");
    stats.push_str(&stats_line("planA_threaded_total_ms", &a1_total));
    stats.push_str(&stats_line("planA_threaded_create_ms", &a1_create));
    stats.push_str(&stats_line("planA_threaded_query_ms", &a1_query));
    stats.push_str(&stats_line("planA_threaded_find_all_ms", &a1_find));
    stats.push_str(&stats_line("planA_threaded_read_fields_ms", &a1_read));
    stats.push_str(&format!("planA_threaded_errors: {a1_errs}/{PLAN_A_N}\n"));
    log(&format!("[A1] done: errors={a1_errs}/{PLAN_A_N}"));

    // ================= Plan A2: same-thread create/release per query =================
    log("--- Plan A2: same-thread CoInitializeEx once, CoCreateInstance/release per query ---");
    let co_main = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    log(&format!("[A2] main CoInitializeEx(MTA) ok={}", co_main.is_ok()));
    write_res_row(&mut res_a, "planA_same_thread_baseline", 0, "before A2");
    let mut a2_total: Vec<f64> = Vec::new();
    let mut a2_create: Vec<f64> = Vec::new();
    let mut a2_query: Vec<f64> = Vec::new();
    let mut a2_errs = 0usize;
    for seq in 1..=PLAN_A_N {
        let t0 = Instant::now();
        let auto = uia_direct::create_automation();
        let create_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let t1 = Instant::now();
        let (out, err) = match auto {
            Ok(a) => {
                let o = uia_direct::query(&a, taskbar_hwnd as usize);
                drop(a);
                let e = o.error.clone().unwrap_or_default();
                (o, e)
            }
            Err(e) => (
                uia::QueryOutcome {
                    buttons: Vec::new(),
                    find_all_ms: 0.0,
                    read_fields_ms: 0.0,
                    total_ms: 0.0,
                    error: Some(format!("create_automation: {e}")),
                },
                format!("create_automation: {e}"),
            ),
        };
        let query_ms = t1.elapsed().as_secs_f64() * 1000.0;
        let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
        if !err.is_empty() {
            a2_errs += 1;
        }
        if seq == 1 || seq == 2 || seq == 3 || seq == PLAN_A_N || seq % 5 == 0 {
            let (h, ws, pb) = sample_resources();
            let _ = res_a.write_all(
                format!("planA_same_thread,{seq},{h},{ws},{pb},after query\n").as_bytes(),
            );
        }
        let _ = csv_a.write_all(
            format!(
                "{},same_thread,true,0.000,{:.3},{:.3},{:.3},{:.3},{:.3},{},{}\n",
                seq,
                create_ms,
                query_ms,
                out.find_all_ms,
                out.read_fields_ms,
                total_ms,
                out.buttons.len(),
                csv_sanitize(&err)
            )
            .as_bytes(),
        );
        if err.is_empty() {
            a2_total.push(total_ms);
            a2_create.push(create_ms);
            a2_query.push(query_ms);
        }
    }
    wait_ms(1000);
    write_res_row(&mut res_a, "planA_same_thread_after_1s", PLAN_A_N, "1s after A2");
    unsafe { CoUninitialize() };
    wait_ms(500);
    write_res_row(&mut res_a, "planA_all_after_1s", 0, "1s after A2 CoUninitialize");
    stats.push_str(&stats_line("planA_same_thread_total_ms", &a2_total));
    stats.push_str(&stats_line("planA_same_thread_create_ms", &a2_create));
    stats.push_str(&stats_line("planA_same_thread_query_ms", &a2_query));
    stats.push_str(&format!("planA_same_thread_errors: {a2_errs}/{PLAN_A_N}\n"));
    log(&format!("[A2] done: errors={a2_errs}/{PLAN_A_N}"));
    drop(csv_a);
    drop(res_a);

    // ================= Plan B: dedicated MTA worker holding IUIAutomation =================
    log("--- Plan B: dedicated MTA worker owns one IUIAutomation object ---");
    let mut csv_b = open_csv(
        "lifecycle_planB.csv",
        "seq,kind,total_ms,find_all_ms,read_fields_ms,buttons,error\n",
    );
    let mut res_b = open_csv(
        "resources_planB.csv",
        "phase,seq,handles,ws_bytes,private_bytes,note\n",
    );
    write_res_row(&mut res_b, "planB_before_start", 0, "before worker start");
    let worker = match uia::UiaWorker::start() {
        Ok(w) => w,
        Err(e) => {
            log(&format!("FATAL: UiaWorker::start failed: {e}"));
            stats.push_str(&format!("planB_init_failed: {e}\n"));
            std::fs::write(out_dir().join("stats_summary.txt"), &stats).ok();
            return;
        }
    };
    log(&format!("[B] worker init_ms={:.3}", worker.init_ms));
    stats.push_str(&format!("planB_worker_init_ms: {:.3}\n", worker.init_ms));
    write_res_row(&mut res_b, "planB_after_start", 0, "worker started");

    // B1: warm queries
    let mut b_warm: Vec<f64> = Vec::new();
    let mut b_warm_find: Vec<f64> = Vec::new();
    let mut b_warm_read: Vec<f64> = Vec::new();
    let mut b_warm_errs = 0usize;
    let mut b_seq = 0usize;
    for _ in 1..=PLAN_B_WARM_N {
        b_seq += 1;
        let r = worker.query(taskbar_hwnd as usize, Duration::from_millis(TASKBAR_QUERY_TIMEOUT_MS));
        match r {
            Ok(o) => {
                let err = o.error.clone().unwrap_or_default();
                if !err.is_empty() {
                    b_warm_errs += 1;
                }
                let _ = csv_b.write_all(
                    format!(
                        "{},warm,{:.3},{:.3},{:.3},{},{}\n",
                        b_seq,
                        o.total_ms,
                        o.find_all_ms,
                        o.read_fields_ms,
                        o.buttons.len(),
                        csv_sanitize(&err)
                    )
                    .as_bytes(),
                );
                if err.is_empty() {
                    b_warm.push(o.total_ms);
                    b_warm_find.push(o.find_all_ms);
                    b_warm_read.push(o.read_fields_ms);
                }
            }
            Err(e) => {
                b_warm_errs += 1;
                let _ = csv_b.write_all(
                    format!("{},warm,0,0,0,0,{}\n", b_seq, csv_sanitize(&e)).as_bytes(),
                );
            }
        }
        if b_seq == 1 || b_seq == PLAN_B_WARM_N {
            let (h, ws, pb) = sample_resources();
            let _ = res_b.write_all(
                format!("planB_warm,{b_seq},{h},{ws},{pb},after warm query\n").as_bytes(),
            );
            log(&format!("[B] warm seq={b_seq} res handles={h} ws={ws} private={pb}"));
        }
    }
    stats.push_str(&stats_line("planB_warm_total_ms", &b_warm));
    stats.push_str(&stats_line("planB_warm_find_all_ms", &b_warm_find));
    stats.push_str(&stats_line("planB_warm_read_fields_ms", &b_warm_read));
    stats.push_str(&format!("planB_warm_errors: {b_warm_errs}/{PLAN_B_WARM_N}\n"));

    // B2: long run for memory / handle trend
    log(&format!("--- Plan B long run: {PLAN_B_LONG_N} queries ---"));
    let mut b_long: Vec<f64> = Vec::new();
    let mut b_long_errs = 0usize;
    let mut b_long_rows: Vec<(usize, f64, usize, usize, u64, u64, u64)> = Vec::new();
    for i in 1..=PLAN_B_LONG_N {
        b_seq += 1;
        let r = worker.query(taskbar_hwnd as usize, Duration::from_millis(TASKBAR_QUERY_TIMEOUT_MS));
        let (total_ms, buttons, err) = match r {
            Ok(o) => {
                let e = o.error.clone().unwrap_or_default();
                (o.total_ms, o.buttons.len(), e)
            }
            Err(e) => (0.0, 0, e),
        };
        if !err.is_empty() {
            b_long_errs += 1;
        } else {
            b_long.push(total_ms);
        }
        let _ = csv_b.write_all(
            format!(
                "{},longrun,{:.3},0,0,{},{}\n",
                b_seq,
                total_ms,
                buttons,
                csv_sanitize(&err)
            )
            .as_bytes(),
        );
        if i % PLAN_B_SAMPLE_EVERY == 0 || i == 1 {
            let (h, ws, pb) = sample_resources();
            let _ = res_b.write_all(
                format!("planB_longrun,{i},{h},{ws},{pb},queries_done={i}\n").as_bytes(),
            );
            b_long_rows.push((i, total_ms, buttons, h as usize, ws, pb, 0));
        }
        if i % 50 == 0 {
            log(&format!("[B] longrun {i}/{PLAN_B_LONG_N}"));
        }
    }
    let (h_after_long, ws_after_long, pb_after_long) = sample_resources();
    log(&format!(
        "[B] after longrun handles={h_after_long} ws={ws_after_long} private={pb_after_long}"
    ));
    stats.push_str(&stats_line("planB_longrun_total_ms", &b_long));
    stats.push_str(&format!("planB_longrun_errors: {b_long_errs}/{PLAN_B_LONG_N}\n"));
    let _ = b_long_rows;

    // B3: timeout recovery
    log("--- Plan B timeout recovery ---");
    let mut faults = open_csv(
        "lifecycle_faults.csv",
        "phase,step,elapsed_ms,outcome,note\n",
    );
    for i in 1..=3 {
        let t0 = Instant::now();
        let r = worker.query(taskbar_hwnd as usize, Duration::from_millis(1));
        let el = t0.elapsed().as_secs_f64() * 1000.0;
        let (outcome, note) = match r {
            Ok(o) => (
                "ok".to_string(),
                format!("buttons={} total_ms={:.3}", o.buttons.len(), o.total_ms),
            ),
            Err(e) => ("err".to_string(), e),
        };
        let _ = faults.write_all(
            format!("timeout,timeout_1ms_{i},{el:.3},{},{}\n", outcome, csv_sanitize(&note)).as_bytes(),
        );
        log(&format!("[B] timeout#{i}: elapsed={el:.3}ms outcome={outcome} {note}"));
        wait_ms(450); // let the worker finish the abandoned query
        let t1 = Instant::now();
        let r2 = worker.query(taskbar_hwnd as usize, Duration::from_millis(TASKBAR_QUERY_TIMEOUT_MS));
        let el2 = t1.elapsed().as_secs_f64() * 1000.0;
        let (oc2, note2) = match r2 {
            Ok(o) => {
                let e = o.error.clone().unwrap_or_default();
                (
                    if e.is_empty() { "ok" } else { "query_err" }.to_string(),
                    format!("buttons={} total_ms={:.3} err='{}'", o.buttons.len(), o.total_ms, e),
                )
            }
            Err(e) => ("err".to_string(), e),
        };
        let _ = faults.write_all(
            format!("timeout,post_timeout_query_{i},{el2:.3},{},{}\n", oc2, csv_sanitize(&note2)).as_bytes(),
        );
        log(&format!("[B] post-timeout query#{i}: elapsed={el2:.3}ms {oc2} {note2}"));
    }
    // Rapid timeouts -> backlog check
    for i in 1..=5 {
        let t0 = Instant::now();
        let r = worker.query(taskbar_hwnd as usize, Duration::from_millis(1));
        let el = t0.elapsed().as_secs_f64() * 1000.0;
        let outcome = if r.is_err() { "err" } else { "ok" };
        let _ = faults.write_all(
            format!("timeout,rapid_timeout_{i},{el:.3},{outcome},queued query may still run\n").as_bytes(),
        );
    }
    let t0 = Instant::now();
    let r = worker.query(taskbar_hwnd as usize, Duration::from_millis(TASKBAR_QUERY_TIMEOUT_MS));
    let el = t0.elapsed().as_secs_f64() * 1000.0;
    let (oc, note) = match r {
        Ok(o) => (
            "ok".to_string(),
            format!("buttons={} total_ms={:.3} err='{}'", o.buttons.len(), o.total_ms, o.error.unwrap_or_default()),
        ),
        Err(e) => ("err".to_string(), e),
    };
    let _ = faults.write_all(
        format!("timeout,post_rapid_timeouts_query,{el:.3},{},{}\n", oc, csv_sanitize(&note)).as_bytes(),
    );
    log(&format!("[B] post-rapid-timeouts query: elapsed={el:.3}ms {oc} {note}"));

    // B4: invalid / destroyed HWND faults
    let t0 = Instant::now();
    let r = worker.query(0x7FFF_FFF0, Duration::from_millis(1500));
    let el = t0.elapsed().as_secs_f64() * 1000.0;
    let (oc, note) = match r {
        Ok(o) => (
            "ok".to_string(),
            format!("buttons={} err='{}'", o.buttons.len(), o.error.unwrap_or_default()),
        ),
        Err(e) => ("err".to_string(), e),
    };
    let _ = faults.write_all(
        format!("invalid_hwnd,query_bogus_hwnd,{el:.3},{},{}\n", oc, csv_sanitize(&note)).as_bytes(),
    );
    log(&format!("[B] bogus hwnd: elapsed={el:.3}ms {oc} {note}"));

    let mut fix_c = match spawn_fixture("E4.1 Lifecycle Fixture C") {
        Some(f) => f,
        None => {
            log("[B] WARN: fixture C spawn failed");
            Fixture {
                child: None,
                hwnd: std::ptr::null_mut(),
                title: String::new(),
            }
        }
    };
    let destroyed_hwnd = fix_c.hwnd as usize;
    close_fixture(&mut fix_c);
    let t0 = Instant::now();
    let r = worker.query(destroyed_hwnd, Duration::from_millis(1500));
    let el = t0.elapsed().as_secs_f64() * 1000.0;
    let (oc, note) = match r {
        Ok(o) => (
            "ok".to_string(),
            format!("buttons={} err='{}'", o.buttons.len(), o.error.unwrap_or_default()),
        ),
        Err(e) => ("err".to_string(), e),
    };
    let _ = faults.write_all(
        format!(
            "destroyed_hwnd,query_destroyed_fixture_hwnd,{el:.3},{},{}\n",
            oc,
            csv_sanitize(&note)
        )
        .as_bytes(),
    );
    log(&format!("[B] destroyed hwnd 0x{destroyed_hwnd:X}: elapsed={el:.3}ms {oc} {note}"));

    // post-fault valid query
    let t0 = Instant::now();
    let r = worker.query(taskbar_hwnd as usize, Duration::from_millis(TASKBAR_QUERY_TIMEOUT_MS));
    let el = t0.elapsed().as_secs_f64() * 1000.0;
    let (oc, note) = match r {
        Ok(o) => (
            if o.error.is_none() { "ok" } else { "query_err" }.to_string(),
            format!("buttons={} total_ms={:.3} err='{}'", o.buttons.len(), o.total_ms, o.error.unwrap_or_default()),
        ),
        Err(e) => ("err".to_string(), e),
    };
    let _ = faults.write_all(
        format!("post_fault,query_valid_after_faults,{el:.3},{},{}\n", oc, csv_sanitize(&note)).as_bytes(),
    );
    log(&format!("[B] valid query after faults: elapsed={el:.3}ms {oc} {note}"));

    // B5: does a background UIA query block the caller thread?
    let mut probe_csv = open_csv(
        "blocking_probe.csv",
        "trial,max_gap_ms,iterations,query_ms,buttons,error\n",
    );
    log("--- Plan B non-blocking probe: main thread spin while worker queries ---");
    for trial in 1..=3 {
        let (tx, rx) = mpsc::channel::<Result<uia::QueryOutcome, String>>();
        let mut max_gap = 0.0f64;
        let mut iters: u64 = 0;
        let mut result: Option<Result<uia::QueryOutcome, String>> = None;
        let spin_t0 = Instant::now();
        let hwnd_u = taskbar_hwnd as usize;
        let worker_addr = &worker as *const uia::UiaWorker as usize;
        std::thread::scope(|s| {
            let h = s.spawn(move || {
                let r = unsafe {
                    let w = &*(worker_addr as *const uia::UiaWorker);
                    w.query(hwnd_u, Duration::from_millis(TASKBAR_QUERY_TIMEOUT_MS))
                };
                let _ = tx.send(r);
            });
            let mut last = Instant::now();
            loop {
                match rx.try_recv() {
                    Ok(r) => {
                        result = Some(r);
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        let now = Instant::now();
                        let gap = now.duration_since(last).as_secs_f64() * 1000.0;
                        if gap > max_gap {
                            max_gap = gap;
                        }
                        last = now;
                        iters += 1;
                        std::hint::spin_loop();
                        if spin_t0.elapsed() > Duration::from_secs(5) {
                            break;
                        }
                    }
                    Err(mpsc::TryRecvError::Disconnected) => break,
                }
            }
            let _ = h.join();
        });
        let (qms, btns, err) = match result {
            Some(Ok(o)) => (o.total_ms, o.buttons.len(), o.error.unwrap_or_default()),
            Some(Err(e)) => (0.0, 0, e),
            None => (0.0, 0, "probe_timeout".to_string()),
        };
        let _ = probe_csv.write_all(
            format!(
                "{trial},{max_gap:.3},{iters},{qms:.3},{btns},{}\n",
                csv_sanitize(&err)
            )
            .as_bytes(),
        );
        stats.push_str(&format!(
            "blocking_probe_trial_{trial}: max_gap_ms={max_gap:.3} iterations={iters} query_ms={qms:.3}\n"
        ));
        log(&format!(
            "[B] blocking probe#{trial}: max_gap={max_gap:.3}ms iterations={iters} query={qms:.3}ms buttons={btns}"
        ));
        wait_ms(150);
    }
    drop(probe_csv);
    drop(faults);

    // B6: shutdown and resource release
    let mut shutdown_csv = open_csv(
        "worker_shutdown.csv",
        "phase,handles,ws_bytes,private_bytes,note\n",
    );
    let (h_pre, ws_pre, pb_pre) = sample_resources();
    let _ = shutdown_csv.write_all(
        format!("before_shutdown,{h_pre},{ws_pre},{pb_pre},worker alive\n").as_bytes(),
    );
    worker.shutdown();
    let (h_post, ws_post, pb_post) = sample_resources();
    let _ = shutdown_csv.write_all(
        format!("after_shutdown,{h_post},{ws_post},{pb_post},worker joined\n").as_bytes(),
    );
    wait_ms(1500);
    let (h_late, ws_late, pb_late) = sample_resources();
    let _ = shutdown_csv.write_all(
        format!("after_shutdown_1_5s,{h_late},{ws_late},{pb_late},1.5s later\n").as_bytes(),
    );
    let _ = res_b.write_all(
        format!("planB_after_shutdown,0,{h_post},{ws_post},{pb_post},worker joined\n").as_bytes(),
    );
    let _ = res_b.write_all(
        format!("planB_after_shutdown_1_5s,0,{h_late},{ws_late},{pb_late},1.5s later\n").as_bytes(),
    );
    log(&format!(
        "[B] shutdown: pre handles={h_pre} ws={ws_pre} private={pb_pre}; post handles={h_post} ws={ws_post} private={pb_post}; 1.5s handles={h_late} ws={ws_late} private={pb_late}"
    ));
    stats.push_str(&format!(
        "planB_shutdown_handles: pre={h_pre} post={h_post} later={h_late}\n"
    ));
    stats.push_str(&format!(
        "planB_shutdown_ws: pre={ws_pre} post={ws_post} later={ws_late}\n"
    ));
    stats.push_str(&format!(
        "planB_shutdown_private: pre={pb_pre} post={pb_post} later={pb_late}\n"
    ));
    drop(shutdown_csv);
    drop(csv_b);
    drop(res_b);

    // ================= Element invalidation & HWND destroy/reuse =================
    log("--- Element invalidation (fixture close) ---");
    let mut inv_csv = open_csv("element_invalidation.csv", "step,result,note\n");
    let co_el = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let auto = match uia_direct::create_automation() {
        Ok(a) => a,
        Err(e) => {
            log(&format!("FATAL: create_automation for invalidation: {e}"));
            let _ = inv_csv.write_all(format!("create_automation,err,{}\n", csv_sanitize(&e)).as_bytes());
            unsafe { CoUninitialize() };
            std::fs::write(out_dir().join("stats_summary.txt"), &stats).ok();
            return;
        }
    };
    let _ = co_el;

    let mut fix_a = spawn_fixture("E4.1 Lifecycle Fixture A");
    if let Some(f) = fix_a.as_mut() {
        let hwnd_a = f.hwnd as usize;
        let name_before = match uia_direct::first_button_elements(&auto, hwnd_a) {
            Ok((root, _)) => {
                let rn = uia_direct::read_element_name(&root).unwrap_or_else(|e| format!("err:{e}"));
                let rr = uia_direct::read_element_rect(&root)
                    .map(|r| format!("{},{},{},{}", r.0, r.1, r.2, r.3))
                    .unwrap_or_else(|e| format!("err:{e}"));
                let _ = inv_csv.write_all(
                    format!("fixture_a_before_close,ok,root_name='{}';root_rect={}\n", csv_sanitize(&rn), rr).as_bytes(),
                );
                rn
            }
            Err(e) => {
                let _ = inv_csv.write_all(
                    format!("fixture_a_before_close,err,{}\n", csv_sanitize(&e)).as_bytes(),
                );
                String::new()
            }
        };
        log(&format!("[INV] fixture A element name before close: '{name_before}'"));
        // Hold the element across provider/window destruction.
        let held = uia_direct::first_button_elements(&auto, hwnd_a).ok().and_then(|(r, _)| Some(r));
        let title = f.title.clone();
        let hwnd_a_copy = hwnd_a;
        close_fixture(f);
        log(&format!("[INV] fixture '{title}' closed; IsWindow={}", taskbar::is_window(hwnd_a_copy as HWND)));
        if let Some(el) = held {
            let t0 = Instant::now();
            let name_after = uia_direct::read_element_name(&el);
            let rect_after = uia_direct::read_element_rect(&el);
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            let name_s = match &name_after {
                Ok(s) => format!("ok:'{s}'"),
                Err(e) => format!("err:{e}"),
            };
            let rect_s = match &rect_after {
                Ok(r) => format!("ok:{},{},{},{}", r.0, r.1, r.2, r.3),
                Err(e) => format!("err:{e}"),
            };
            let _ = inv_csv.write_all(
                format!(
                    "stale_element_after_close,{},elapsed_ms={ms:.3};name={};rect={}\n",
                    if name_after.is_ok() || rect_after.is_ok() { "partially_readable" } else { "invalidated" },
                    csv_sanitize(&name_s),
                    csv_sanitize(&rect_s)
                )
                .as_bytes(),
            );
            log(&format!("[INV] stale element after close: name={name_s} rect={rect_s} ({ms:.3}ms)"));
        }
        let t0 = Instant::now();
        let requery = unsafe { auto.ElementFromHandle(WinHwnd(hwnd_a as *mut _)) };
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let (oc, note) = match requery {
            Ok(_) => ("ok".to_string(), "unexpectedly returned element".to_string()),
            Err(e) => ("err".to_string(), format!("{e}")),
        };
        let _ = inv_csv.write_all(
            format!("element_from_destroyed_hwnd,{oc},elapsed_ms={ms:.3};{note}\n").as_bytes(),
        );
        log(&format!("[INV] ElementFromHandle(destroyed) => {oc} {note} ({ms:.3}ms)"));
    } else {
        let _ = inv_csv.write_all(b"fixture_a_spawn,err,spawn failed\n");
    }

    // Fresh fixture after destruction
    let mut fix_b = spawn_fixture("E4.1 Lifecycle Fixture B");
    if let Some(f) = fix_b.as_mut() {
        let hwnd_b = f.hwnd as usize;
        match uia_direct::first_button_elements(&auto, hwnd_b) {
            Ok((root, _)) => {
                let rn = uia_direct::read_element_name(&root).unwrap_or_else(|e| format!("err:{e}"));
                let _ = inv_csv.write_all(
                    format!("fresh_fixture_after_destroy,ok,name='{}'\n", csv_sanitize(&rn)).as_bytes(),
                );
                log(&format!("[INV] fresh fixture element name='{rn}'"));
            }
            Err(e) => {
                let _ = inv_csv.write_all(
                    format!("fresh_fixture_after_destroy,err,{}\n", csv_sanitize(&e)).as_bytes(),
                );
            }
        }
        close_fixture(f);
    }

    // In-process HWND destroy & reuse
    log("--- HWND destroy & reuse (in-process window host) ---");
    let mut reuse_csv = open_csv("hwnd_reuse.csv", "step,old_hwnd,new_hwnd,reused,result\n");
    let class = "E41LifecycleTestWnd";
    let mut host_a = spawn_host_window(class, "E4.1 InProc Window A");
    if let Some(ha) = host_a.as_mut() {
        let old = ha.hwnd as usize;
        let (el_name_before, el_rect_before) = match uia_direct::first_button_elements(&auto, old) {
            Ok((root, _)) => (
                uia_direct::read_element_name(&root).unwrap_or_else(|e| format!("err:{e}")),
                uia_direct::read_element_rect(&root)
                    .map(|r| format!("{},{},{},{}", r.0, r.1, r.2, r.3))
                    .unwrap_or_else(|e| format!("err:{e}")),
            ),
            Err(e) => (format!("err:{e}"), format!("err:{e}")),
        };
        let _ = reuse_csv.write_all(
            format!("before_close,0x{old:X},,n/a,name='{}';rect={}\n", csv_sanitize(&el_name_before), el_rect_before).as_bytes(),
        );
        log(&format!("[REUSE] host A hwnd=0x{old:X} name='{el_name_before}' rect={el_rect_before}"));
        let held = uia_direct::first_button_elements(&auto, old).ok().map(|(r, _)| r);
        ha.close();
        let is_alive = taskbar::is_window(old as HWND);
        if let Some(el) = held {
            let n = uia_direct::read_element_name(&el);
            let r = uia_direct::read_element_rect(&el);
            let n_s = n
                .as_ref()
                .map(|s| format!("ok:'{s}'"))
                .unwrap_or_else(|e| format!("err:{e}"));
            let r_s = r
                .as_ref()
                .map(|v| format!("ok:{},{},{},{}", v.0, v.1, v.2, v.3))
                .unwrap_or_else(|e| format!("err:{e}"));
            let _ = reuse_csv.write_all(
                format!(
                    "after_close_stale_element,0x{old:X},,n/a,alive={is_alive};name={};rect={}\n",
                    csv_sanitize(&n_s),
                    csv_sanitize(&r_s)
                )
                .as_bytes(),
            );
            log(&format!("[REUSE] stale element after close: name={n_s} rect={r_s} alive={is_alive}"));
        }
        let requery = unsafe { auto.ElementFromHandle(WinHwnd(old as *mut _)) };
        let rq = match requery {
            Ok(_) => "ok(unexpected)".to_string(),
            Err(e) => format!("err:{e}"),
        };
        let _ = reuse_csv.write_all(
            format!("after_close_element_from_old_hwnd,0x{old:X},,n/a,alive={is_alive};{rq}\n").as_bytes(),
        );
        log(&format!("[REUSE] ElementFromHandle(old) => {rq}"));
    }
    // Create a new host window; Windows often reuses the just-freed HWND slot.
    let mut host_b = spawn_host_window(class, "E4.1 InProc Window B");
    if let Some(hb) = host_b.as_mut() {
        let new = hb.hwnd as usize;
        let old = host_a.as_ref().map(|h| h.hwnd as usize).unwrap_or(0);
        let reused = old != 0 && new == old;
        let (name_new, rect_new) = match uia_direct::first_button_elements(&auto, new) {
            Ok((root, _)) => (
                uia_direct::read_element_name(&root).unwrap_or_else(|e| format!("err:{e}")),
                uia_direct::read_element_rect(&root)
                    .map(|r| format!("{},{},{},{}", r.0, r.1, r.2, r.3))
                    .unwrap_or_else(|e| format!("err:{e}")),
            ),
            Err(e) => (format!("err:{e}"), format!("err:{e}")),
        };
        let _ = reuse_csv.write_all(
            format!(
                "new_window_after_close,0x{old:X},0x{new:X},{reused},name='{}';rect={}\n",
                csv_sanitize(&name_new),
                rect_new
            )
            .as_bytes(),
        );
        log(&format!(
            "[REUSE] host B hwnd=0x{new:X} reused={reused} name='{name_new}' rect={rect_new}"
        ));
        hb.close();
    }
    drop(host_a);
    drop(host_b);
    drop(reuse_csv);

    // Cross-thread / cross-apartment tests (intentional raw-pointer misuse; run last)
    log("--- Cross-thread / cross-apartment IUIAutomation use ---");
    let mut cross_csv = open_csv(
        "cross_thread.csv",
        "test,phase,creator_apartment,caller_apartment,result,note\n",
    );
    cross_thread_test(&mut cross_csv, "mta_creator_mta_caller", false, false, taskbar_hwnd as usize);
    cross_thread_test(&mut cross_csv, "mta_creator_sta_caller", false, true, taskbar_hwnd as usize);
    cross_thread_test(&mut cross_csv, "sta_creator_sta_caller", true, true, taskbar_hwnd as usize);
    cross_thread_test(&mut cross_csv, "sta_creator_mta_caller", true, false, taskbar_hwnd as usize);
    drop(cross_csv);

    unsafe { CoUninitialize() };
    std::fs::write(out_dir().join("stats_summary.txt"), &stats).ok();
    log("=== P1-E4.1 UIA Lifecycle Experiment Complete ===");
}
