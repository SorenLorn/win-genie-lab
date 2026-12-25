//! P1-E4.1 follow-up: HWND destroy & reuse probe (40 create/destroy cycles).
//! Checks whether Windows reuses a destroyed HWND for a later window, and if so
//! whether stale UIA elements follow the old window or the new one.
#![allow(non_snake_case)]

#[path = "../uia.rs"]
mod uia;
#[path = "../uia_direct.rs"]
mod uia_direct;

use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::UI::Accessibility::IUIAutomationElement;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::Sleep;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PostMessageW, PostQuitMessage,
    RegisterClassExW, TranslateMessage, MSG, WNDCLASSEXW, WM_CLOSE, WM_DESTROY, WS_OVERLAPPEDWINDOW,
    WS_VISIBLE,
};

fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("out")
        .join("e4.3-uia-lifecycle")
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct Host {
    hwnd: HWND,
    join: Option<thread::JoinHandle<()>>,
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }
    DefWindowProcW(hwnd, msg, w, l)
}

fn spawn_host(class: &str, title: &str, x: i32) -> Option<Host> {
    let (tx, rx) = mpsc::channel::<usize>();
    let class_w = wide(class);
    let title_w = wide(title);
    let join = thread::spawn(move || unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wndproc),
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
            x,
            300,
            300,
            180,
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
    });
    let h = rx.recv_timeout(Duration::from_secs(3)).ok()? as HWND;
    if h.is_null() {
        return None;
    }
    Some(Host {
        hwnd: h,
        join: Some(join),
    })
}

impl Host {
    fn close(&mut self) {
        unsafe {
            PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn res_name(el: &IUIAutomationElement) -> (bool, String) {
    match uia_direct::read_element_name(el) {
        Ok(s) => (true, format!("ok:'{s}'")),
        Err(e) => (false, format!("err:{e}")),
    }
}

fn main() {
    let _ = std::fs::create_dir_all(out_dir());
    let mut csv = File::create(out_dir().join("hwnd_reuse_multi.csv")).expect("csv");
    let _ = csv.write_all(
        b"iteration,title,hwnd,reused_from_iteration,name_before_close,stale_element_after_close,element_from_new_hwnd,elapsed_ms\n",
    );
    let mut log = String::new();

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let auto = match uia_direct::create_automation() {
        Ok(a) => a,
        Err(e) => {
            println!("create_automation failed: {e}");
            return;
        }
    };

    let class = "E41HwndReuseProbe";
    let mut destroyed: HashMap<usize, (usize, IUIAutomationElement, String)> = HashMap::new();
    let mut reuse_count = 0usize;
    let mut success_reads = 0usize;

    for i in 1..=40usize {
        let title = format!("E4.1 Reuse Probe {i}");
        let x = 200 + ((i as i32 * 7) % 500);
        let mut host = match spawn_host(class, &title, x) {
            Some(h) => h,
            None => {
                log.push_str(&format!("iter {i}: spawn failed\n"));
                continue;
            }
        };
        let hwnd = host.hwnd as usize;
        let t0 = Instant::now();
        let (el, name_before) = match uia_direct::first_button_elements(&auto, hwnd) {
            Ok((root, _)) => {
                let (ok, s) = res_name(&root);
                if ok {
                    success_reads += 1;
                }
                (Some(root), s)
            }
            Err(e) => (None, format!("err:{e}")),
        };
        let reused_from = destroyed.get(&hwnd).map(|(it, _, _)| *it).unwrap_or(0);
        let mut from_new = String::new();
        if let Some((_, old_el, old_title)) = destroyed.get(&hwnd) {
            reuse_count += 1;
            let (_, stale) = res_name(old_el);
            let (_, fresh) = match uia_direct::first_button_elements(&auto, hwnd) {
                Ok((root, _)) => res_name(&root),
                Err(e) => (false, format!("err:{e}")),
            };
            from_new = format!(
                "reused_old_title='{old_title}';stale_old_el={stale};new_el={fresh}"
            );
        }
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        host.close();
        // verify destroyed
        let alive = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(host.hwnd) != 0 };
        let _ = alive;
        let stale_after = match &el {
            Some(e) => {
                let (_, s) = res_name(e);
                s
            }
            None => "n/a".into(),
        };
        if let Some(e) = el {
            let title_clone = title.clone();
            destroyed.insert(hwnd, (i, e, title_clone));
        }
        let _ = csv.write_all(
            format!(
                "{i},{title_csv},0x{hwnd:X},{reused_from},{name_before},{stale_after},{from_new},{elapsed_ms:.2}\n",
                title_csv = csv_sanitize(&title),
                name_before = csv_sanitize(&name_before),
                stale_after = csv_sanitize(&stale_after),
                from_new = csv_sanitize(&from_new)
            )
            .as_bytes(),
        );
        let _ = csv.flush();
        log.push_str(&format!(
            "iter={i} hwnd=0x{hwnd:X} reused_from={reused_from} before={name_before} after_close={stale_after} {from_new}\n"
        ));
        unsafe {
            Sleep(10);
        }
    }

    log.push_str(&format!(
        "SUMMARY: iterations=40 reads_ok={success_reads} reuse_events={reuse_count} distinct_destroyed_hwnds={}\n",
        destroyed.len()
    ));
    std::fs::write(out_dir().join("hwnd_reuse_multi.log"), &log).ok();
    print!("{log}");
    unsafe {
        CoUninitialize();
    }
}

fn csv_sanitize(s: &str) -> String {
    s.replace(',', ";").replace('\n', " ").replace('\r', " ")
}
