//! Independent short-lived UIA Helper prototype for P2-C-P0-2.
//! NOT part of the product build. Reads length-limited framed requests on stdin,
//! writes framed responses on stdout, never invokes/clicks any window.
#![allow(non_snake_case)]

use p2c0_2_uia_helper_spike::protocol::*;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND as WinHwnd, RECT as WinRect};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomationElement, TreeScope_Descendants,
    UIA_ButtonControlTypeId, UIA_ControlTypePropertyId, UIA_ListItemControlTypeId,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, HWND, RECT,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, Thread32First, Thread32Next,
    MODULEENTRY32W, TH32CS_SNAPMODULE, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::Pipes::PeekNamedPipe;
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, K32QueryWorkingSet, K32QueryWorkingSetEx,
    PROCESS_MEMORY_COUNTERS_EX,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetProcessHandleCount, OpenProcess,
    QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindow,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn truncate_utf8(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

#[derive(Debug, Clone)]
struct Config {
    idle_ms: u64,
    max_requests: u64,
    max_lifetime_ms: u64,
    test_hang_ms: u64,
    test_delay_ms: u64,
    test_crash_after_read: bool,
    test_invalid_response: bool,
    test_wrong_request_id: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            idle_ms: 0,
            max_requests: 1,
            max_lifetime_ms: 0,
            test_hang_ms: 0,
            test_delay_ms: 0,
            test_crash_after_read: false,
            test_invalid_response: false,
            test_wrong_request_id: false,
        }
    }
}

fn parse_args() -> Config {
    let mut c = Config::default();
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--idle-ms" => {
                i += 1;
                c.idle_ms = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
            }
            "--max-requests" => {
                i += 1;
                c.max_requests = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
            }
            "--max-lifetime-ms" => {
                i += 1;
                c.max_lifetime_ms = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
            }
            "--test-hang-ms" => {
                i += 1;
                c.test_hang_ms = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
            }
            "--test-delay-ms" => {
                i += 1;
                c.test_delay_ms = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
            }
            "--test-crash-after-read" => c.test_crash_after_read = true,
            "--test-invalid-response" => c.test_invalid_response = true,
            "--test-wrong-request-id" => c.test_wrong_request_id = true,
            _ => {}
        }
        i += 1;
    }
    c
}

struct ComGuard {
    com_ok: bool,
    com_attempted: bool,
    automation: Option<IUIAutomation>,
}

impl ComGuard {
    fn new() -> Self {
        Self {
            com_ok: false,
            com_attempted: false,
            automation: None,
        }
    }

    fn ensure(&mut self) -> Result<u64, String> {
        if let Some(_) = self.automation {
            return Ok(0);
        }
        let t0 = Instant::now();
        unsafe {
            if !self.com_attempted {
                self.com_attempted = true;
                let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
                self.com_ok = hr.is_ok();
            }
            let auto: Result<IUIAutomation, _> =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                    .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER));
            match auto {
                Ok(a) => {
                    self.automation = Some(a);
                    Ok(t0.elapsed().as_micros() as u64)
                }
                Err(e) => Err(format!("CoCreateInstance(UI Automation) failed: {e:?}")),
            }
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        self.automation = None;
        if self.com_ok {
            unsafe { CoUninitialize(); }
        }
    }
}

#[derive(Clone, Debug)]
struct Candidate {
    name: String,
    automation_id: String,
    class_name: String,
    rect: Rect,
    control_type: i32,
    is_app_button: bool,
}

#[derive(Clone, Debug, Default)]
struct WindowInfo {
    title_lower: String,
    exe_lower: String,
    base_lower: String,
    stem_lower: String,
}

impl WindowInfo {
    fn from_strings(title: &str, exe_path: &str) -> Self {
        let exe_lower = exe_path.to_lowercase();
        let base_lower = exe_lower
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .to_string();
        let stem_lower = base_lower
            .strip_suffix(".exe")
            .unwrap_or(&base_lower)
            .to_string();
        WindowInfo {
            title_lower: title.to_lowercase(),
            exe_lower,
            base_lower,
            stem_lower,
        }
    }
}

#[derive(Clone, Debug)]
enum Resolution {
    Unique { index: usize, via: &'static str, center_x: i32 },
    Ambiguous { via: &'static str, candidates: Vec<usize> },
    Unresolved { reason: &'static str },
}

impl Resolution {
    fn outcome(&self) -> &'static str {
        match self {
            Resolution::Unique { .. } => "unique",
            Resolution::Ambiguous { .. } => "ambiguous",
            Resolution::Unresolved { .. } => "unresolved",
        }
    }
    fn via(&self) -> Option<&'static str> {
        match self {
            Resolution::Unique { via, .. } | Resolution::Ambiguous { via, .. } => Some(via),
            Resolution::Unresolved { .. } => None,
        }
    }
    fn target_x(&self) -> Option<i32> {
        match self {
            Resolution::Unique { center_x, .. } => Some(*center_x),
            _ => None,
        }
    }
}

fn is_taskbar_app_button(class_name: &str, automation_id: &str) -> bool {
    class_name
        .to_lowercase()
        .contains("tasklistbuttonautomationpeer")
        || automation_id.trim().to_lowercase().starts_with("appid:")
}

fn appid_value(automation_id: &str) -> Option<String> {
    let aid = automation_id.trim().to_lowercase();
    aid.strip_prefix("appid:")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn appid_matches_window(automation_id: &str, w: &WindowInfo) -> bool {
    let Some(aid) = appid_value(automation_id) else {
        return false;
    };
    if !w.exe_lower.is_empty() && aid == w.exe_lower {
        return true;
    }
    if !w.base_lower.is_empty()
        && (aid == w.base_lower || aid.ends_with(&format!("\\{}", w.base_lower)))
    {
        return true;
    }
    if w.stem_lower.len() >= 4 && aid.contains(&w.stem_lower) {
        return true;
    }
    false
}

fn decide_tier(
    cands: &[usize],
    via: &'static str,
    buttons: &[Candidate],
    monitor_right: i32,
) -> Option<Resolution> {
    match cands.len() {
        0 => None,
        1 => {
            let idx = cands[0];
            let rect = buttons[idx].rect;
            let valid = rect.right > rect.left && rect.left < monitor_right - 50;
            if valid {
                Some(Resolution::Unique {
                    index: idx,
                    via,
                    center_x: rect.left + (rect.right - rect.left) / 2,
                })
            } else {
                Some(Resolution::Unresolved {
                    reason: "matched_button_rect_invalid",
                })
            }
        }
        _ => Some(Resolution::Ambiguous {
            via,
            candidates: cands.to_vec(),
        }),
    }
}

fn resolve_target(buttons: &[Candidate], info: &WindowInfo, monitor_right: i32) -> Resolution {
    let app_buttons: Vec<usize> = buttons
        .iter()
        .enumerate()
        .filter(|(_, b)| b.is_app_button)
        .map(|(i, _)| i)
        .collect();

    let appid_cands: Vec<usize> = app_buttons
        .iter()
        .copied()
        .filter(|&i| appid_matches_window(&buttons[i].automation_id, info))
        .collect();
    if let Some(res) = decide_tier(&appid_cands, "appid", buttons, monitor_right) {
        return res;
    }

    let title_cands: Vec<usize> = app_buttons
        .iter()
        .copied()
        .filter(|&i| {
            !info.title_lower.is_empty()
                && buttons[i].name.to_lowercase().contains(&info.title_lower)
        })
        .collect();
    if let Some(res) = decide_tier(&title_cands, "title", buttons, monitor_right) {
        return res;
    }

    let stem_cands: Vec<usize> = app_buttons
        .iter()
        .copied()
        .filter(|&i| {
            info.stem_lower.len() >= 4
                && buttons[i].name.to_lowercase().contains(&info.stem_lower)
        })
        .collect();
    if let Some(res) = decide_tier(&stem_cands, "process_stem", buttons, monitor_right) {
        return res;
    }

    Resolution::Unresolved {
        reason: "no_taskbar_button_matches_window",
    }
}

unsafe fn enumerate_taskbar_buttons(
    automation: &IUIAutomation,
    tray: &IUIAutomationElement,
) -> Result<Vec<(IUIAutomationElement, Candidate)>, String> {
    let var_btn: VARIANT = (UIA_ButtonControlTypeId.0).into();
    let cond_btn = automation
        .CreatePropertyCondition(UIA_ControlTypePropertyId, &var_btn)
        .map_err(|e| format!("CreatePropertyCondition(Button): {e:?}"))?;
    let var_list: VARIANT = (UIA_ListItemControlTypeId.0).into();
    let cond_list = automation
        .CreatePropertyCondition(UIA_ControlTypePropertyId, &var_list)
        .map_err(|e| format!("CreatePropertyCondition(ListItem): {e:?}"))?;
    let cond_or = automation
        .CreateOrCondition(&cond_btn, &cond_list)
        .map_err(|e| format!("CreateOrCondition: {e:?}"))?;
    let array = tray
        .FindAll(TreeScope_Descendants, &cond_or)
        .map_err(|e| format!("FindAll: {e:?}"))?;
    let len = array.Length().unwrap_or(0);
    let mut out = Vec::new();
    for i in 0..len {
        let Ok(item) = array.GetElement(i) else { continue; };
        let Ok(name_bstr) = item.CurrentName() else { continue; };
        let name = name_bstr.display().to_string();
        if name.to_lowercase().is_empty() {
            continue;
        }
        let Ok(rc): Result<WinRect, _> = item.CurrentBoundingRectangle() else { continue; };
        let rect = Rect {
            left: rc.left,
            top: rc.top,
            right: rc.right,
            bottom: rc.bottom,
        };
        let control_type = item.CurrentControlType().map(|c| c.0).unwrap_or(0);
        let automation_id = item
            .CurrentAutomationId()
            .map(|b| b.display().to_string())
            .unwrap_or_default();
        let class_name = item
            .CurrentClassName()
            .map(|b| b.display().to_string())
            .unwrap_or_default();
        let is_app_button = is_taskbar_app_button(&class_name, &automation_id);
        out.push((
            item,
            Candidate {
                name,
                automation_id,
                class_name,
                rect,
                control_type,
                is_app_button,
            },
        ));
    }
    Ok(out)
}

fn read_window_title(hwnd: HWND) -> String {
    let mut buf = vec![0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

fn read_process_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn monitor_right_for(hwnd: HWND) -> i32 {
    unsafe {
        let mon: HMONITOR = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if !mon.is_null() {
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(mon, &mut mi) != 0 {
                return mi.rcMonitor.right;
            }
        }
    }
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(0) }
}

fn self_private_ws_bytes(proc: HANDLE) -> u64 {
    unsafe {
        let mut cb: u32 = 1024 * 1024;
        for _ in 0..5 {
            let mut buf = vec![0u8; cb as usize];
            let ok = K32QueryWorkingSet(proc, buf.as_mut_ptr() as *mut c_void, cb);
            if ok != 0 {
                let n = *(buf.as_ptr() as *const usize);
                if n == 0 {
                    return 0;
                }
                let addrs = std::slice::from_raw_parts(
                    buf.as_ptr().add(std::mem::size_of::<usize>()) as *const u64,
                    n,
                );
                let mut ex = vec![0u64; n * 2];
                for (i, a) in addrs.iter().enumerate() {
                    // QueryWorkingSet returns PSAPI_WORKING_SET_BLOCK bitfields whose low 12
                    // bits carry protection/shared flags; mask to the page-aligned address.
                    ex[i * 2] = *a & !0xFFF;
                }
                let ok2 = K32QueryWorkingSetEx(proc, ex.as_mut_ptr() as *mut c_void, (n * 16) as u32);
                if ok2 == 0 {
                    return 0;
                }
                let mut private_pages = 0u64;
                for i in 0..n {
                    let flags = ex[i * 2 + 1];
                    if (flags & 1) != 0 && ((flags >> 15) & 1) == 0 {
                        private_pages += 1;
                    }
                }
                return private_pages * 4096;
            }
            cb = cb.saturating_mul(2);
            if cb > 16 * 1024 * 1024 {
                break;
            }
        }
        0
    }
}

fn self_metrics() -> (u32, u32, u64, u64, u64) {
    unsafe {
        let proc = GetCurrentProcess();
        let mut handles: u32 = 0;
        let _ = GetProcessHandleCount(proc, &mut handles);
        let mut pmc: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let _ = K32GetProcessMemoryInfo(proc, &mut pmc as *mut _ as *mut _, pmc.cb);
        let private_ws = self_private_ws_bytes(proc);
        // Thread count / module count are sampled externally by the harness to keep the
        // helper's per-request latency free of Toolhelp snapshot overhead.
        (
            handles,
            0,
            pmc.PrivateUsage as u64,
            pmc.WorkingSetSize as u64,
            private_ws,
        )
    }
}

fn module_path(name: &str) -> String {
    unsafe {
        let w = wide(name);
        let h = GetModuleHandleW(w.as_ptr());
        if h.is_null() {
            return String::new();
        }
        let mut buf = vec![0u16; 512];
        let n = GetModuleFileNameW(h, buf.as_mut_ptr(), buf.len() as u32);
        if n == 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..n as usize])
        }
    }
}

fn module_count() -> u32 {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, GetCurrentProcessId());
        if snap.is_null() || snap == (-1isize as HANDLE) {
            return 0;
        }
        let mut me: MODULEENTRY32W = std::mem::zeroed();
        me.dwSize = std::mem::size_of::<MODULEENTRY32W>() as u32;
        let mut count = 0u32;
        if Module32FirstW(snap, &mut me) != 0 {
            loop {
                count += 1;
                if Module32NextW(snap, &mut me) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        count
    }
}

fn make_response(
    req: &Request,
    status: Status,
    via: Via,
    target_x: i32,
    rect: Rect,
    candidate_count: u32,
    error: String,
    target_name: String,
    target_aid: String,
    uia_init_us: u64,
    query_us: u64,
    total_us: u64,
    startup_to_request_us: u64,
) -> Response {
    let (handles, threads, private_bytes, working_set, private_ws) = self_metrics();
    Response {
        request_id: req.request_id,
        status: Some(status),
        via,
        target_x,
        rect,
        target_hwnd: req.target_hwnd,
        target_pid: req.target_pid,
        candidate_count,
        helper_pid: unsafe { GetCurrentProcessId() },
        uia_init_us: uia_init_us.min(u32::MAX as u64) as u32,
        query_us: query_us.min(u32::MAX as u64) as u32,
        total_us: total_us.min(u32::MAX as u64) as u32,
        startup_to_request_us: startup_to_request_us.min(u32::MAX as u64) as u32,
        self_handles: handles,
        self_threads: threads,
        self_private_bytes: private_bytes,
        self_working_set: working_set,
        self_private_ws_bytes: private_ws,
        module_count: 0,
        uia_automation_path: module_path("uiautomationcore.dll"),
        uia_manager_path: module_path("UiaManager.dll"),
        error: truncate_utf8(&error, MAX_ERROR),
        target_name: truncate_utf8(&target_name, MAX_BUTTON_NAME),
        target_aid: truncate_utf8(&target_aid, MAX_BUTTON_AID),
    }
}

fn handle_request(
    req: &Request,
    com: &mut ComGuard,
    cfg: &Config,
    startup_to_request_us: u64,
) -> Response {
    let t0 = Instant::now();
    let mut uia_init_us = 0u64;
    let mut query_us = 0u64;

    // Fault injection: simulate a helper crash during query.
    if cfg.test_crash_after_read {
        let _ = com.ensure();
        std::process::exit(42);
    }

    // Validate target window identity before touching UIA.
    let target_hwnd = req.target_hwnd as HWND;
    if req.target_hwnd == 0 || unsafe { IsWindow(target_hwnd) == 0 } {
        return make_response(
            req,
            Status::NotFound,
            Via::None,
            0,
            Rect::default(),
            0,
            "target_hwnd_destroyed".into(),
            String::new(),
            String::new(),
            uia_init_us,
            query_us,
            t0.elapsed().as_micros() as u64,
            startup_to_request_us,
        );
    }
    let mut live_pid = 0u32;
    unsafe { GetWindowThreadProcessId(target_hwnd, &mut live_pid); }
    if live_pid != req.target_pid {
        return make_response(
            req,
            Status::Error,
            Via::None,
            0,
            Rect::default(),
            0,
            "target_pid_mismatch".into(),
            String::new(),
            String::new(),
            uia_init_us,
            query_us,
            t0.elapsed().as_micros() as u64,
            startup_to_request_us,
        );
    }

    // Initialize COM/UIA inside the helper process.
    match com.ensure() {
        Ok(us) => uia_init_us = us,
        Err(e) => {
            return make_response(
                req,
                Status::Error,
                Via::None,
                0,
                Rect::default(),
                0,
                e,
                String::new(),
                String::new(),
                uia_init_us,
                query_us,
                t0.elapsed().as_micros() as u64,
                startup_to_request_us,
            );
        }
    }

    // Fault injection: simulate a hung UIA provider after runtime initialization.
    if cfg.test_hang_ms > 0 {
        std::thread::sleep(Duration::from_millis(cfg.test_hang_ms));
    }

    let tq = Instant::now();
    let automation = com.automation.as_ref().unwrap();
    let tray_cls = wide("Shell_TrayWnd");
    let tray = unsafe { FindWindowW(tray_cls.as_ptr(), std::ptr::null()) };
    if tray.is_null() {
        query_us = tq.elapsed().as_micros() as u64;
        return make_response(
            req,
            Status::Error,
            Via::None,
            0,
            Rect::default(),
            0,
            "taskbar_not_found".into(),
            String::new(),
            String::new(),
            uia_init_us,
            query_us,
            t0.elapsed().as_micros() as u64,
            startup_to_request_us,
        );
    }
    let mut tray_rc: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(tray, &mut tray_rc) } == 0 {
        query_us = tq.elapsed().as_micros() as u64;
        return make_response(
            req,
            Status::Error,
            Via::None,
            0,
            Rect::default(),
            0,
            "taskbar_rect_failed".into(),
            String::new(),
            String::new(),
            uia_init_us,
            query_us,
            t0.elapsed().as_micros() as u64,
            startup_to_request_us,
        );
    }
    let monitor_right = monitor_right_for(tray);

    // Read live window identity (same semantics as P2-B WindowInfo::from_hwnd).
    let live_title = {
        let t = read_window_title(target_hwnd);
        if t.is_empty() { req.title.clone() } else { t }
    };
    let live_exe = read_process_path(live_pid).unwrap_or_else(|| req.exe_path.clone());
    let info = WindowInfo::from_strings(&live_title, &live_exe);

    let tray_elem = match unsafe { automation.ElementFromHandle(WinHwnd(tray as *mut core::ffi::c_void)) } {
        Ok(e) => e,
        Err(e) => {
            query_us = tq.elapsed().as_micros() as u64;
            return make_response(
                req,
                Status::Error,
                Via::None,
                0,
                Rect::default(),
                0,
                format!("ElementFromHandle failed: {e:?}"),
                String::new(),
                String::new(),
                uia_init_us,
                query_us,
                t0.elapsed().as_micros() as u64,
                startup_to_request_us,
            );
        }
    };
    let raw = match unsafe { enumerate_taskbar_buttons(automation, &tray_elem) } {
        Ok(v) => v,
        Err(e) => {
            query_us = tq.elapsed().as_micros() as u64;
            return make_response(
                req,
                Status::Error,
                Via::None,
                0,
                Rect::default(),
                0,
                e,
                String::new(),
                String::new(),
                uia_init_us,
                query_us,
                t0.elapsed().as_micros() as u64,
                startup_to_request_us,
            );
        }
    };
    let mut buttons: Vec<Candidate> = raw.iter().map(|(_, c)| c.clone()).collect();
    buttons.sort_by_key(|c| (!c.is_app_button, c.rect.left, c.rect.top));
    let total_buttons = buttons.len() as u32;
    let resolution = resolve_target(&buttons, &info, monitor_right);
    query_us = tq.elapsed().as_micros() as u64;

    // Re-validate target window after the query; never return a target for a gone window.
    if unsafe { IsWindow(target_hwnd) == 0 } {
        return make_response(
            req,
            Status::NotFound,
            Via::None,
            0,
            Rect::default(),
            total_buttons,
            "target_hwnd_destroyed".into(),
            String::new(),
            String::new(),
            uia_init_us,
            query_us,
            t0.elapsed().as_micros() as u64,
            startup_to_request_us,
        );
    }
    let mut post_pid = 0u32;
    unsafe { GetWindowThreadProcessId(target_hwnd, &mut post_pid); }
    if post_pid != req.target_pid {
        return make_response(
            req,
            Status::Error,
            Via::None,
            0,
            Rect::default(),
            total_buttons,
            "target_pid_changed".into(),
            String::new(),
            String::new(),
            uia_init_us,
            query_us,
            t0.elapsed().as_micros() as u64,
            startup_to_request_us,
        );
    }

    let via = match resolution.via() {
        Some("appid") => Via::AppId,
        Some("title") => Via::Title,
        Some("process_stem") => Via::ProcessStem,
        _ => Via::None,
    };

    match resolution {
        Resolution::Unique { index, center_x, .. } => {
            let b = &buttons[index];
            if !b.rect.is_valid_button_rect(monitor_right) || center_x != b.rect.center_x() {
                return make_response(
                    req,
                    Status::NotFound,
                    Via::None,
                    0,
                    Rect::default(),
                    total_buttons,
                    "matched_button_rect_invalid".into(),
                    String::new(),
                    String::new(),
                    uia_init_us,
                    query_us,
                    t0.elapsed().as_micros() as u64,
                    startup_to_request_us,
                );
            }
            make_response(
                req,
                Status::Unique,
                via,
                b.rect.center_x(),
                b.rect,
                1,
                String::new(),
                b.name.clone(),
                b.automation_id.clone(),
                uia_init_us,
                query_us,
                t0.elapsed().as_micros() as u64,
                startup_to_request_us,
            )
        }
        Resolution::Ambiguous { via: _, ref candidates } => {
            let labels: Vec<String> = candidates
                .iter()
                .map(|&i| format!("{} [autoId={}]", buttons[i].name, buttons[i].automation_id))
                .collect();
            let outcome = resolution.outcome();
            make_response(
                req,
                Status::Ambiguous,
                via,
                0,
                Rect::default(),
                candidates.len() as u32,
                format!("ambiguous via={} candidates={:?}", outcome, labels),
                String::new(),
                String::new(),
                uia_init_us,
                query_us,
                t0.elapsed().as_micros() as u64,
                startup_to_request_us,
            )
        }
        Resolution::Unresolved { reason } => make_response(
            req,
            Status::NotFound,
            Via::None,
            0,
            Rect::default(),
            total_buttons,
            format!("unresolved reason={reason}"),
            String::new(),
            String::new(),
            uia_init_us,
            query_us,
            t0.elapsed().as_micros() as u64,
            startup_to_request_us,
        ),
    }
}

enum ReadOutcome {
    Frame(FrameHeader, Vec<u8>),
    IdleTimeout,
    Eof,
    Error(String),
}

fn read_exact_with_deadline(
    handle: HANDLE,
    buf: &mut [u8],
    deadline: Option<Instant>,
) -> Result<bool, &'static str> {
    // Ok(true) = filled, Ok(false) = idle timeout before any byte, Err = EOF/error
    let mut got = 0usize;
    while got < buf.len() {
        let mut avail: u32 = 0;
        let ok = unsafe {
            PeekNamedPipe(handle, std::ptr::null_mut(), 0, std::ptr::null_mut(), &mut avail, std::ptr::null_mut())
        };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err == 109 {
                return Err("eof");
            }
            return Err("peek_failed");
        }
        if avail > 0 {
            let want = (buf.len() - got).min(avail as usize);
            let mut nread: u32 = 0;
            let ok_read = unsafe {
                ReadFile(
                    handle,
                    buf[got..got + want].as_mut_ptr(),
                    want as u32,
                    &mut nread,
                    std::ptr::null_mut(),
                )
            };
            if ok_read == 0 {
                let err = unsafe { GetLastError() };
                if err == 109 {
                    return Err("eof");
                }
                return Err("read_failed");
            }
            if nread == 0 {
                return Err("eof");
            }
            got += nread as usize;
            continue;
        }
        if let Some(dl) = deadline {
            if Instant::now() >= dl {
                if got == 0 {
                    return Ok(false);
                }
                return Err("timeout_partial");
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(true)
}

fn read_frame(handle: HANDLE, deadline: Option<Instant>) -> ReadOutcome {
    let mut header = [0u8; HEADER_SIZE];
    match read_exact_with_deadline(handle, &mut header, deadline) {
        Ok(true) => {}
        Ok(false) => return ReadOutcome::IdleTimeout,
        Err("eof") => return ReadOutcome::Eof,
        Err(e) => return ReadOutcome::Error(e.to_string()),
    }
    let h = match decode_header(&header) {
        Ok(h) => h,
        Err(e) => return ReadOutcome::Error(format!("bad_header: {e}")),
    };
    if h.msg_type != MSG_REQUEST {
        return ReadOutcome::Error(format!("unexpected_msg_type {}", h.msg_type));
    }
    if h.payload_len > MAX_REQUEST_PAYLOAD {
        return ReadOutcome::Error(format!("request_too_large {}", h.payload_len));
    }
    let mut payload = vec![0u8; h.payload_len];
    match read_exact_with_deadline(handle, &mut payload, deadline) {
        Ok(true) => ReadOutcome::Frame(h, payload),
        Ok(false) => ReadOutcome::IdleTimeout,
        Err("eof") => ReadOutcome::Eof,
        Err(e) => ReadOutcome::Error(e.to_string()),
    }
}

fn write_raw(handle: HANDLE, bytes: &[u8]) -> Result<(), String> {
    let mut written: u32 = 0;
    let ok = unsafe {
        WriteFile(
            handle,
            bytes.as_ptr(),
            bytes.len() as u32,
            &mut written,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || written as usize != bytes.len() {
        return Err(format!(
            "write failed err={} written={}/{}",
            unsafe { GetLastError() },
            written,
            bytes.len()
        ));
    }
    Ok(())
}

fn write_frame(handle: HANDLE, resp: &Response) -> Result<(), String> {
    let frame = encode_response(resp)?;
    write_raw(handle, &frame)
}

fn main() {
    let process_start = Instant::now();
    let cfg = parse_args();
    let dbg = std::env::var("HELPER_DEBUG").is_ok();
    let stdin_handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    let stdout_handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    let mut com = ComGuard::new();
    let mut handled = 0u64;
    let mut first_request = true;
    if dbg {
        eprintln!("DBG start in={:?} out={:?} cfg={:?}", stdin_handle, stdout_handle, cfg);
    }

    loop {
        let deadline = if first_request {
            None
        } else if cfg.idle_ms > 0 {
            let mut d = Instant::now() + Duration::from_millis(cfg.idle_ms);
            if cfg.max_lifetime_ms > 0 {
                let life = process_start + Duration::from_millis(cfg.max_lifetime_ms);
                if life < d {
                    d = life;
                }
            }
            Some(d)
        } else {
            // idle_ms == 0 means exit after one response; loop shouldn't wait again.
            break;
        };

        let (header, payload) = match read_frame(stdin_handle, deadline) {
            ReadOutcome::Frame(h, p) => (h, p),
            ReadOutcome::IdleTimeout => {
                if dbg { eprintln!("DBG idle_timeout"); }
                break;
            }
            ReadOutcome::Eof => {
                if dbg { eprintln!("DBG eof"); }
                break;
            }
            ReadOutcome::Error(e) => {
                // Malformed/oversized frame: fail closed and exit non-zero.
                eprintln!("HELPER_PROTOCOL_ERROR {e}");
                std::process::exit(3);
            }
        };
        if dbg { eprintln!("DBG got frame payload_len={}", payload.len()); }
        let startup_to_request_us = if first_request {
            first_request = false;
            process_start.elapsed().as_micros() as u64
        } else {
            0
        };
        let _ = header;

        let req = match decode_request(&payload) {
            Ok(r) => r,
            Err(e) => {
                // If request_id can be recovered safely, emit a structured Error response.
                let req_id = if payload.len() >= 8 {
                    u64::from_le_bytes([
                        payload[0], payload[1], payload[2], payload[3],
                        payload[4], payload[5], payload[6], payload[7],
                    ])
                } else {
                    0
                };
                let dummy = Request {
                    request_id: req_id,
                    target_hwnd: 0,
                    target_pid: 0,
                    flags: 0,
                    title: String::new(),
                    exe_path: String::new(),
                    app_id: String::new(),
                };
                let resp = make_response(
                    &dummy,
                    Status::Error,
                    Via::None,
                    0,
                    Rect::default(),
                    0,
                    format!("invalid_request: {e}"),
                    String::new(),
                    String::new(),
                    0,
                    0,
                    process_start.elapsed().as_micros() as u64,
                    startup_to_request_us,
                );
                let _ = write_frame(stdout_handle, &resp);
                handled += 1;
                if cfg.idle_ms == 0 || (cfg.max_requests > 0 && handled >= cfg.max_requests) {
                    break;
                }
                continue;
            }
        };

        let mut resp = handle_request(&req, &mut com, &cfg, startup_to_request_us);
        if cfg.test_delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(cfg.test_delay_ms));
        }
        if cfg.test_wrong_request_id {
            resp.request_id = resp.request_id.wrapping_add(1000);
        }

        if cfg.test_invalid_response {
            // Deliberately malformed response frame (bad magic + oversized length).
            let mut bad = vec![0u8; HEADER_SIZE];
            bad[0..4].copy_from_slice(b"BAD!");
            bad[4..6].copy_from_slice(&VERSION.to_le_bytes());
            bad[6..8].copy_from_slice(&MSG_RESPONSE.to_le_bytes());
            bad[8..12].copy_from_slice(&(MAX_RESPONSE_PAYLOAD as u32 + 999).to_le_bytes());
            let _ = write_raw(stdout_handle, &bad);
            break;
        }

        if let Err(e) = write_frame(stdout_handle, &resp) {
            eprintln!("HELPER_WRITE_ERROR {e}");
            std::process::exit(4);
        }
        handled += 1;
        if cfg.idle_ms == 0 || (cfg.max_requests > 0 && handled >= cfg.max_requests) {
            break;
        }
        if cfg.max_lifetime_ms > 0
            && process_start.elapsed() >= Duration::from_millis(cfg.max_lifetime_ms)
        {
            break;
        }
    }
    // Drop COM interface and uninitialize before normal process exit.
    drop(com);
}
