//! E3 Controller: orchestrates PrintWindow vs WGC capture experiments.
//! Tests multiple window states and records timing/quality to CSV.

use std::fs::File;
use std::io::Write;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

const OUT_DIR: &str = r"G:\Github-Warehouse\Lumen Dock\experiments\e3-capture\out";

fn log(msg: &str) {
    let line = format!("[{:?}] {}\n", std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0), msg);
    print!("{}", line);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(format!("{}\\e3-controller.log", OUT_DIR))
    {
        let _ = f.write_all(line.as_bytes());
    }
}

fn csv_header(f: &mut File) {
    let header = "method,window_type,window_state,iter,success,capture_ms,width,height,is_black,is_transparent,is_incomplete,error\n";
    let _ = f.write_all(header.as_bytes());
}

fn csv_row(
    f: &mut File,
    method: &str,
    window_type: &str,
    window_state: &str,
    iter: u32,
    r: &crate::capture::CaptureResult,
) {
    let row = format!(
        "{},{},{},{},{},{:.2},{},{},{},{},{},{}\n",
        method,
        window_type,
        window_state,
        iter,
        r.success,
        r.capture_ms,
        r.width,
        r.height,
        r.is_black,
        r.is_transparent,
        r.is_incomplete,
        r.error.replace(',', ";"),
    );
    let _ = f.write_all(row.as_bytes());
}

pub fn run() {
    std::fs::create_dir_all(OUT_DIR).ok();
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }

    log("=== E3 Capture Experiment Start ===");
    log("Testing PrintWindow vs WGC capture reliability");

    let csv_path = format!("{}\\capture_results.csv", OUT_DIR);
    let mut csv = File::create(&csv_path).expect("create CSV");
    csv_header(&mut csv);

    let win = crate::test_window::create_test_window("E3 Capture Test", 800, 600, 200, 200);
    if win.is_none() {
        log("FATAL: failed to create test window");
        return;
    }
    let win = win.unwrap();
    let hwnd = win.hwnd;
    crate::test_window::wait_ms(500);

    log(&format!("test window created: hwnd=0x{:X} pid={}", hwnd as usize, win.pid));

    let iters_per_state = 10;

    // 1. Visible (foreground)
    log("--- State: visible (foreground) ---");
    crate::test_window::wait_ms(200);
    for i in 0..iters_per_state {
        let pw = crate::capture::print_window_capture(hwnd);
        csv_row(&mut csv, "PrintWindow", "Win32", "visible_foreground", i, &pw);
        let wgc = crate::capture::wgc_capture(hwnd);
        csv_row(&mut csv, "WGC", "Win32", "visible_foreground", i, &wgc);
    }

    // 2. Occluded
    log("--- State: occluded ---");
    if let Some(occluder) = crate::test_window::create_test_window("E3 Occluder", 800, 600, 200, 200) {
        crate::test_window::wait_ms(300);
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SetWindowPos(
                occluder.hwnd,
                windows_sys::Win32::UI::WindowsAndMessaging::HWND_TOP,
                200, 200, 800, 600,
                windows_sys::Win32::UI::WindowsAndMessaging::SWP_SHOWWINDOW,
            );
        }
        crate::test_window::wait_ms(200);
        for i in 0..iters_per_state {
            let pw = crate::capture::print_window_capture(hwnd);
            csv_row(&mut csv, "PrintWindow", "Win32", "occluded", i, &pw);
            let wgc = crate::capture::wgc_capture(hwnd);
            csv_row(&mut csv, "WGC", "Win32", "occluded", i, &wgc);
        }
        crate::test_window::close(&occluder);
        crate::test_window::wait_ms(300);
    }

    // 3. Background (not foreground)
    log("--- State: background ---");
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(
            windows_sys::Win32::UI::WindowsAndMessaging::HWND_DESKTOP,
        );
    }
    crate::test_window::wait_ms(200);
    for i in 0..iters_per_state {
        let pw = crate::capture::print_window_capture(hwnd);
        csv_row(&mut csv, "PrintWindow", "Win32", "background", i, &pw);
        let wgc = crate::capture::wgc_capture(hwnd);
        csv_row(&mut csv, "WGC", "Win32", "background", i, &wgc);
    }

    // 4. Minimized
    log("--- State: minimized ---");
    crate::test_window::minimize(&win);
    crate::test_window::wait_ms(300);
    for i in 0..iters_per_state {
        let pw = crate::capture::print_window_capture(hwnd);
        csv_row(&mut csv, "PrintWindow", "Win32", "minimized", i, &pw);
        let wgc = crate::capture::wgc_capture(hwnd);
        csv_row(&mut csv, "WGC", "Win32", "minimized", i, &wgc);
    }

    // 5. Cloaked
    log("--- State: cloaked ---");
    crate::test_window::restore(&win);
    crate::test_window::wait_ms(300);
    crate::test_window::set_cloaked(hwnd, true);
    crate::test_window::wait_ms(200);
    for i in 0..iters_per_state {
        let pw = crate::capture::print_window_capture(hwnd);
        csv_row(&mut csv, "PrintWindow", "Win32", "cloaked", i, &pw);
        let wgc = crate::capture::wgc_capture(hwnd);
        csv_row(&mut csv, "WGC", "Win32", "cloaked", i, &wgc);
    }
    crate::test_window::set_cloaked(hwnd, false);
    crate::test_window::wait_ms(200);

    // 6. Rapid consecutive captures
    log("--- State: rapid consecutive captures ---");
    for i in 0..30u32 {
        let pw = crate::capture::print_window_capture(hwnd);
        csv_row(&mut csv, "PrintWindow", "Win32", "rapid", i, &pw);
        let wgc = crate::capture::wgc_capture(hwnd);
        csv_row(&mut csv, "WGC", "Win32", "rapid", i, &wgc);
    }

    // 7. Closed/destroyed
    log("--- State: closed/destroyed ---");
    crate::test_window::close(&win);
    crate::test_window::wait_ms(500);
    for i in 0..3u32 {
        let pw = crate::capture::print_window_capture(hwnd);
        csv_row(&mut csv, "PrintWindow", "Win32", "closed", i, &pw);
        let wgc = crate::capture::wgc_capture(hwnd);
        csv_row(&mut csv, "WGC", "Win32", "closed", i, &wgc);
    }

    drop(win.thread);

    log("=== E3 Capture Experiment Complete ===");
    log(&format!("Results saved to: {}", csv_path));
}
