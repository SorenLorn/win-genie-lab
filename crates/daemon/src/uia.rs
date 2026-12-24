//! P1 taskbar button locator using UI Automation (behavioral reference: MIT mod's scoring).
#![allow(dead_code)]

use crate::win;
use lumen_protocol::RectI32;
use windows::Win32::Foundation::{HWND as WinHwnd, RECT as WinRect};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomationInvokePattern,
    IUIAutomationLegacyIAccessiblePattern, TreeScope_Descendants, UIA_ButtonControlTypeId,
    UIA_ControlTypePropertyId, UIA_InvokePatternId, UIA_LegacyIAccessiblePatternId,
    UIA_ListItemControlTypeId,
};

#[derive(Clone, Debug)]
pub struct Candidate {
    pub name: String,
    pub rect: RectI32,
    pub score: i32,
    pub control_type: i32,
}

#[derive(Clone, Debug)]
pub struct UiaLookup {
    pub target_x: Option<i32>,
    pub candidates: Vec<Candidate>,
    pub elapsed_ms: f64,
    pub error: Option<String>,
}

fn lower(s: &str) -> String {
    s.to_lowercase()
}

/// Balances CoInitializeEx on every return path (the UIA lookup runs on short-lived threads).
struct ComGuard(bool);
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize(); }
        }
    }
}

fn process_hint(pid: u32) -> String {
    let Some(path) = win::process_image_path(pid) else { return String::new(); };
    let base = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_lowercase();
    let stem = base.strip_suffix(".exe").unwrap_or(&base);
    stem.to_string()
}

fn alias(proc_name: &str) -> &str {
    match proc_name {
        "chrome" => "google chrome",
        "msedge" => "microsoft edge",
        "firefox" => "firefox",
        "brave" => "brave",
        "opera" => "opera",
        "vivaldi" => "vivaldi",
        _ => proc_name,
    }
}

fn score_name(name_lower: &str, title_lower: &str, proc_lower: &str, hint_lower: &str) -> i32 {
    let mut score = 0;
    if title_lower == name_lower {
        score += 1000;
    }
    if !title_lower.is_empty() && title_lower.contains(name_lower) {
        score += 500;
    }
    if !name_lower.is_empty() && name_lower.contains(title_lower) && !title_lower.is_empty() {
        score += 500;
    }
    if !proc_lower.is_empty() && name_lower.contains(proc_lower) {
        score += 400;
    }
    if !hint_lower.is_empty() && hint_lower != proc_lower && name_lower.contains(hint_lower) {
        score += 900;
    }
    // word matches from title (>=4 chars)
    for word in title_lower.split(|c: char| !c.is_alphanumeric()) {
        if word.len() >= 4 && name_lower.contains(word) {
            score += 50;
        }
    }
    for bad in ["start", "search", "task view", "widgets"] {
        if name_lower.contains(bad) {
            score -= 500;
        }
    }
    score
}

/// Queries UIA for taskbar buttons of `tray_hwnd` and scores candidates against `app_hwnd`.
pub fn lookup_taskbar_button(tray_hwnd: win::Hwnd, app_hwnd: win::Hwnd, monitor_right: i32) -> UiaLookup {
    let t0 = std::time::Instant::now();
    let mut out = UiaLookup {
        target_x: None,
        candidates: Vec::new(),
        elapsed_ms: 0.0,
        error: None,
    };
    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _com = ComGuard(hr_init.is_ok());
        let _ = hr_init; // S_FALSE / RPC_E_CHANGED_MODE are both usable enough for P1.
        let automation: Result<IUIAutomation, _> =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER));
        let automation = match automation {
            Ok(a) => a,
            Err(e) => {
                out.error = Some(format!("CoCreateInstance(UI Automation) failed: {e:?}"));
                out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                return out;
            }
        };
        let tray = match automation.ElementFromHandle(WinHwnd(tray_hwnd as *mut core::ffi::c_void)) {
            Ok(e) => e,
            Err(e) => {
                out.error = Some(format!("ElementFromHandle failed: {e:?}"));
                out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                return out;
            }
        };
        let var_btn: VARIANT = (UIA_ButtonControlTypeId.0).into();
        let cond_btn = match automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &var_btn) {
            Ok(c) => c,
            Err(e) => { out.error = Some(format!("CreatePropertyCondition(Button): {e:?}")); out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0; return out; }
        };
        let var_list: VARIANT = (UIA_ListItemControlTypeId.0).into();
        let cond_list = match automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &var_list) {
            Ok(c) => c,
            Err(e) => { out.error = Some(format!("CreatePropertyCondition(ListItem): {e:?}")); out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0; return out; }
        };
        let cond_or = match automation.CreateOrCondition(&cond_btn, &cond_list) {
            Ok(c) => c,
            Err(e) => { out.error = Some(format!("CreateOrCondition: {e:?}")); out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0; return out; }
        };
        let array = match tray.FindAll(TreeScope_Descendants, &cond_or) {
            Ok(a) => a,
            Err(e) => { out.error = Some(format!("FindAll: {e:?}")); out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0; return out; }
        };
        let len = array.Length().unwrap_or(0);
        let title_lower = lower(&win::get_window_title(app_hwnd));
        let app_pid = win::get_window_pid(app_hwnd);
        let proc_lower = process_hint(app_pid);
        let hint_str = alias(&proc_lower).to_string();
        let hint_lower = lower(&hint_str);

        let mut best_score = 0i32;
        let mut best_x: Option<i32> = None;
        for i in 0..len {
            let Ok(item) = array.GetElement(i) else { continue; };
            let Ok(name_bstr) = item.CurrentName() else { continue; };
            let name = name_bstr.display().to_string();
            let name_lower = lower(&name);
            if name_lower.is_empty() { continue; }
            let score = score_name(&name_lower, &title_lower, &proc_lower, &hint_lower);
            let Ok(rc) = item.CurrentBoundingRectangle() else { continue; };
            let rect = RectI32::new(rc.left, rc.top, rc.right, rc.bottom);
            let ctype = item.CurrentControlType().map(|c| c.0).unwrap_or(0);
            out.candidates.push(Candidate { name, rect, score, control_type: ctype });
            if score > best_score && rect.right > rect.left && rect.left < monitor_right - 50 {
                best_score = score;
                best_x = Some(rect.left + (rect.right - rect.left) / 2);
            }
        }
        out.target_x = best_x;
        out.candidates.sort_by(|a, b| b.score.cmp(&a.score));
    }
    out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    out
}

#[derive(Clone, Debug)]
pub struct UiaInvokeResult {
    pub target_x: Option<i32>,
    pub name: Option<String>,
    pub rect: Option<RectI32>,
    pub elapsed_ms: f64,
    pub error: Option<String>,
}

/// Resolves the taskbar button the same way as `lookup_taskbar_button` and calls its UIA
/// InvokePattern — this exercises Explorer's own taskbar click handler (no synthetic mouse input).
pub fn invoke_taskbar_button(tray_hwnd: win::Hwnd, app_hwnd: win::Hwnd, monitor_right: i32) -> UiaInvokeResult {
    let t0 = std::time::Instant::now();
    let mut out = UiaInvokeResult { target_x: None, name: None, rect: None, elapsed_ms: 0.0, error: None };
    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _com = ComGuard(hr_init.is_ok());
        let automation: Result<IUIAutomation, _> =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER));
        let automation = match automation {
            Ok(a) => a,
            Err(e) => { out.error = Some(format!("CoCreateInstance(UI Automation) failed: {e:?}")); out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0; return out; }
        };
        let tray = match automation.ElementFromHandle(WinHwnd(tray_hwnd as *mut core::ffi::c_void)) {
            Ok(e) => e,
            Err(e) => { out.error = Some(format!("ElementFromHandle failed: {e:?}")); out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0; return out; }
        };
        let var_btn: VARIANT = (UIA_ButtonControlTypeId.0).into();
        let cond_btn = match automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &var_btn) {
            Ok(c) => c,
            Err(e) => { out.error = Some(format!("CreatePropertyCondition(Button): {e:?}")); out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0; return out; }
        };
        let var_list: VARIANT = (UIA_ListItemControlTypeId.0).into();
        let cond_list = match automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &var_list) {
            Ok(c) => c,
            Err(e) => { out.error = Some(format!("CreatePropertyCondition(ListItem): {e:?}")); out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0; return out; }
        };
        let cond_or = match automation.CreateOrCondition(&cond_btn, &cond_list) {
            Ok(c) => c,
            Err(e) => { out.error = Some(format!("CreateOrCondition: {e:?}")); out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0; return out; }
        };
        let array = match tray.FindAll(TreeScope_Descendants, &cond_or) {
            Ok(a) => a,
            Err(e) => { out.error = Some(format!("FindAll: {e:?}")); out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0; return out; }
        };
        let len = array.Length().unwrap_or(0);
        let title_lower = lower(&win::get_window_title(app_hwnd));
        let app_pid = win::get_window_pid(app_hwnd);
        let proc_lower = process_hint(app_pid);
        let hint_str = alias(&proc_lower).to_string();
        let hint_lower = lower(&hint_str);
        let mut best_score = 0i32;
        let mut best: Option<(windows::Win32::UI::Accessibility::IUIAutomationElement, RectI32, String)> = None;
        for i in 0..len {
            let Ok(item) = array.GetElement(i) else { continue; };
            let Ok(name_bstr) = item.CurrentName() else { continue; };
            let name = name_bstr.display().to_string();
            let name_lower = lower(&name);
            if name_lower.is_empty() { continue; }
            let score = score_name(&name_lower, &title_lower, &proc_lower, &hint_lower);
            let Ok(rc) = item.CurrentBoundingRectangle() else { continue; };
            let rect = RectI32::new(rc.left, rc.top, rc.right, rc.bottom);
            if score > best_score && rect.right > rect.left && rect.left < monitor_right - 50 {
                best_score = score;
                best = Some((item, rect, name));
            }
        }
        if let Some((elem, rect, name)) = best {
            out.target_x = Some(rect.left + rect.width() / 2);
            out.name = Some(name);
            out.rect = Some(rect);
            match elem.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                Ok(pat) => {
                    if let Err(e) = pat.Invoke() {
                        out.error = Some(format!("Invoke failed: {e:?}"));
                    }
                }
                Err(e1) => {
                    // Some taskbar buttons do not expose InvokePattern via GetCurrentPatternAs;
                    // fall back to LegacyIAccessible DoDefaultAction (same click default action).
                    let mut msg = format!("GetCurrentPatternAs(Invoke): {e1:?}");
                    if let Ok(legacy) = elem.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId) {
                        match legacy.DoDefaultAction() {
                            Ok(()) => { msg = format!("{msg}; legacy DoDefaultAction ok"); }
                            Err(e2) => { msg = format!("{msg}; legacy DoDefaultAction: {e2:?}"); }
                        }
                    } else {
                        msg = format!("{msg}; no LegacyIAccessible pattern");
                    }
                    out.error = Some(msg);
                }
            }
        } else {
            out.error = Some("no matching taskbar button".into());
        }
    }
    out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    out
}
