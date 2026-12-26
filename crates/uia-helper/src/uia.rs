//! Taskbar button locator using UI Automation.
//!
//! P2-B: matches taskbar buttons to a window with an AppId -> title -> process-stem
//! uniqueness-first resolver (same rules validated in E4). Only a unique match yields a
//! target X and validated button rect; `Ambiguous` / `Unresolved` never produce a target.
//! P2-C-P0-3 adds strict target identity validation and geometry bounds; lookup only, no
//! InvokePattern or any click/window operation.
#![allow(dead_code)]

use crate::win;
use lumen_protocol::RectI32;
use std::time::Instant;
use uia_helper_protocol::{
    ErrorCode, Status, Via, MAX_BUTTON_HEIGHT, MAX_BUTTON_WIDTH, MIN_BUTTON_HEIGHT,
    MIN_BUTTON_WIDTH,
};
use windows::core::BSTR;
use windows::Win32::Foundation::{HWND as WinHwnd, RECT as WinRect};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomationElement, TreeScope_Descendants,
    UIA_ButtonControlTypeId, UIA_ControlTypePropertyId,
};

#[derive(Clone, Debug)]
pub struct Candidate {
    pub name: String,
    pub automation_id: String,
    pub class_name: String,
    pub rect: RectI32,
    pub control_type: i32,
    pub is_app_button: bool,
}

#[derive(Clone, Debug)]
pub struct UiaLookup {
    pub target_x: Option<i32>,
    pub matched_rect: Option<RectI32>,
    /// "unique" | "ambiguous" | "unresolved" | "error"
    pub outcome: &'static str,
    /// "appid" | "title" | "process_stem" when a tier matched.
    pub via: Option<&'static str>,
    pub candidates: Vec<Candidate>,
    pub elapsed_ms: f64,
    pub error: Option<String>,
}

/// Window identity fields used by the pure resolver (all lowercase).
#[derive(Clone, Debug, Default)]
pub struct WindowInfo {
    pub title_lower: String,
    pub exe_lower: String,
    pub base_lower: String,
    pub stem_lower: String,
}

impl WindowInfo {
    pub fn from_strings(title: &str, exe_path: &str) -> Self {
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
struct TargetIdentity {
    pid: u32,
    create_time: u64,
    class_name: String,
    exe_path: String,
    title: String,
}

/// Verify that `hwnd` exists and currently belongs to the exact process identity
/// (PID + process creation time) bound by the request.
pub fn verify_target_identity(
    hwnd: win::Hwnd,
    expected_pid: u32,
    expected_create_time: u64,
) -> Result<(), ErrorCode> {
    if expected_pid == 0 || expected_create_time == 0 {
        return Err(ErrorCode::WindowInfoUnavailable);
    }
    if hwnd.is_null() || !win::is_window(hwnd) {
        return Err(ErrorCode::TargetHwndDestroyed);
    }
    let pid = win::get_window_pid(hwnd);
    if pid == 0 || pid != expected_pid {
        return Err(ErrorCode::TargetChangedDuringQuery);
    }
    let create_time =
        win::get_process_creation_time(pid).ok_or(ErrorCode::WindowInfoUnavailable)?;
    if create_time != expected_create_time {
        return Err(ErrorCode::TargetChangedDuringQuery);
    }
    Ok(())
}

fn capture_target_identity(
    hwnd: win::Hwnd,
    expected_pid: u32,
    expected_create_time: u64,
) -> Result<TargetIdentity, ErrorCode> {
    verify_target_identity(hwnd, expected_pid, expected_create_time)?;
    let class_name = win::get_window_class(hwnd);
    if class_name.is_empty() {
        return Err(ErrorCode::WindowInfoUnavailable);
    }
    let exe_path = win::process_image_path(expected_pid).unwrap_or_default();
    let title = win::get_window_title(hwnd);
    Ok(TargetIdentity {
        pid: expected_pid,
        create_time: expected_create_time,
        class_name,
        exe_path,
        title,
    })
}

/// Result of the uniqueness-first button resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    Unique {
        index: usize,
        via: &'static str,
        center_x: i32,
        rect: RectI32,
    },
    Ambiguous {
        via: &'static str,
        candidates: Vec<usize>,
    },
    Unresolved {
        reason: &'static str,
    },
}

impl Resolution {
    pub fn outcome(&self) -> &'static str {
        match self {
            Resolution::Unique { .. } => "unique",
            Resolution::Ambiguous { .. } => "ambiguous",
            Resolution::Unresolved { .. } => "unresolved",
        }
    }

    pub fn via(&self) -> Option<&'static str> {
        match self {
            Resolution::Unique { via, .. } | Resolution::Ambiguous { via, .. } => Some(via),
            Resolution::Unresolved { .. } => None,
        }
    }

    /// Resolved button center X. `Ambiguous` and `Unresolved` must never yield `Some`.
    pub fn target_x(&self) -> Option<i32> {
        match self {
            Resolution::Unique { center_x, .. } => Some(*center_x),
            _ => None,
        }
    }

    pub fn matched_rect(&self) -> Option<RectI32> {
        match self {
            Resolution::Unique { rect, .. } => Some(*rect),
            _ => None,
        }
    }

    pub fn via_enum(&self) -> Via {
        match self.via() {
            Some("appid") => Via::AppId,
            Some("title") => Via::Title,
            Some("process_stem") => Via::ProcessStem,
            _ => Via::None,
        }
    }

    pub fn error_code(&self) -> ErrorCode {
        match self {
            Resolution::Unique { .. } | Resolution::Ambiguous { .. } => ErrorCode::None,
            Resolution::Unresolved { reason } => match *reason {
                "no_taskbar_button_matches_window" => ErrorCode::NoTaskbarButtonMatches,
                "matched_button_rect_invalid" => ErrorCode::MatchedRectInvalid,
                "target_hwnd_destroyed" => ErrorCode::TargetHwndDestroyed,
                _ => ErrorCode::InternalError,
            },
        }
    }
}

/// Balances CoInitializeEx on every return path (the UIA lookup runs on short-lived threads).
struct ComGuard(bool);
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub fn is_taskbar_app_button(class_name: &str, automation_id: &str) -> bool {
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

/// Same AppId rule validated in E4:
/// exact exe path, exe basename (optionally after `\`), or process stem (>=4 chars) inside AppId.
pub fn appid_matches_window(automation_id: &str, w: &WindowInfo) -> bool {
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

fn rect_width_i64(r: RectI32) -> i64 {
    r.right as i64 - r.left as i64
}

fn rect_height_i64(r: RectI32) -> i64 {
    r.bottom as i64 - r.top as i64
}

fn rect_within(inner: RectI32, outer: RectI32) -> bool {
    inner.left >= outer.left
        && inner.top >= outer.top
        && inner.right <= outer.right
        && inner.bottom <= outer.bottom
}

/// Strict button rectangle validation shared with the protocol bounds: non-empty,
/// bounded size, inside tray and monitor, and center X equal to `target_x`.
fn validate_button_rect(
    rect: RectI32,
    target_x: i32,
    tray_rect: RectI32,
    monitor_rect: RectI32,
) -> bool {
    let w = rect_width_i64(rect);
    let h = rect_height_i64(rect);
    if w < MIN_BUTTON_WIDTH as i64
        || h < MIN_BUTTON_HEIGHT as i64
        || w > MAX_BUTTON_WIDTH as i64
        || h > MAX_BUTTON_HEIGHT as i64
    {
        return false;
    }
    if !tray_rect.is_valid()
        || !monitor_rect.is_valid()
        || rect_width_i64(monitor_rect) > 32768
        || rect_height_i64(monitor_rect) > 32768
    {
        return false;
    }
    if !rect_within(rect, tray_rect) || !rect_within(rect, monitor_rect) {
        return false;
    }
    let center_x = rect.left as i64 + w / 2;
    let center_y = rect.top as i64 + h / 2;
    if center_x != target_x as i64 {
        return false;
    }
    center_x >= tray_rect.left as i64
        && center_x <= tray_rect.right as i64
        && center_y >= tray_rect.top as i64
        && center_y <= tray_rect.bottom as i64
        && center_x >= monitor_rect.left as i64
        && center_x <= monitor_rect.right as i64
        && center_y >= monitor_rect.top as i64
        && center_y <= monitor_rect.bottom as i64
}

fn decide_tier(
    cands: &[usize],
    via: &'static str,
    buttons: &[Candidate],
    tray_rect: RectI32,
    monitor_rect: RectI32,
) -> Option<Resolution> {
    match cands.len() {
        0 => None,
        1 => {
            let idx = cands[0];
            let rect = buttons[idx].rect;
            let w = rect_width_i64(rect);
            if w > 0 {
                let center = rect.left as i64 + w / 2;
                if center >= i32::MIN as i64
                    && center <= i32::MAX as i64
                    && validate_button_rect(rect, center as i32, tray_rect, monitor_rect)
                {
                    return Some(Resolution::Unique {
                        index: idx,
                        via,
                        center_x: center as i32,
                        rect,
                    });
                }
            }
            // The unique match is invalid: fail safely instead of falling through
            // to a weaker tier that could hit an unrelated button.
            Some(Resolution::Unresolved {
                reason: "matched_button_rect_invalid",
            })
        }
        _ => Some(Resolution::Ambiguous {
            via,
            candidates: cands.to_vec(),
        }),
    }
}

/// Uniqueness-first resolution: AppId -> button name contains window title -> name contains exe stem.
/// More than one candidate in a tier is `Ambiguous` (never picks the first); zero in all tiers is
/// `Unresolved`. A unique candidate must have a valid in-tray/in-monitor rect.
pub fn resolve_target(
    buttons: &[Candidate],
    info: &WindowInfo,
    tray_rect: RectI32,
    monitor_rect: RectI32,
) -> Resolution {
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
    if let Some(res) = decide_tier(&appid_cands, "appid", buttons, tray_rect, monitor_rect) {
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
    if let Some(res) = decide_tier(&title_cands, "title", buttons, tray_rect, monitor_rect) {
        return res;
    }

    let stem_cands: Vec<usize> = app_buttons
        .iter()
        .copied()
        .filter(|&i| {
            info.stem_lower.len() >= 4 && buttons[i].name.to_lowercase().contains(&info.stem_lower)
        })
        .collect();
    if let Some(res) = decide_tier(
        &stem_cands,
        "process_stem",
        buttons,
        tray_rect,
        monitor_rect,
    ) {
        return res;
    }

    Resolution::Unresolved {
        reason: "no_taskbar_button_matches_window",
    }
}

fn candidate_labels(buttons: &[Candidate], idxs: &[usize]) -> Vec<String> {
    idxs.iter()
        .map(|&i| format!("{} [autoId={}]", buttons[i].name, buttons[i].automation_id))
        .collect()
}

fn resolution_error(res: &Resolution, buttons: &[Candidate]) -> Option<String> {
    match res {
        Resolution::Unique { .. } => None,
        Resolution::Ambiguous { via, candidates } => Some(format!(
            "ambiguous via={via} candidates={:?}",
            candidate_labels(buttons, candidates)
        )),
        Resolution::Unresolved { reason } => Some(format!("unresolved reason={reason}")),
    }
}

const MAX_UIA_ELEMENTS: usize = 4096;
const MAX_CANDIDATES: usize = 512;
const MAX_STRING_CHARS: usize = 1024;

#[derive(Clone, Debug)]
pub struct ProtocolLookup {
    pub status: Status,
    pub via: Via,
    pub target_x: Option<i32>,
    pub matched_rect: Option<RectI32>,
    pub error_code: ErrorCode,
    pub candidates: Vec<Candidate>,
    pub app_button_count: u32,
    pub elapsed_ms: f64,
    pub error_text: Option<String>,
}

fn sort_candidates(buttons: &mut [Candidate]) {
    buttons.sort_by_key(|c| (!c.is_app_button, c.rect.left, c.rect.top));
}

fn validate_text(value: &str) -> Result<(), ErrorCode> {
    if value.chars().count() > MAX_STRING_CHARS {
        Err(ErrorCode::EnumerationTruncated)
    } else {
        Ok(())
    }
}

/// Convert a provider BSTR only after checking its UTF-16 length, so an overlong
/// provider string cannot force an unbounded extra String allocation.
fn bstr_to_string(bstr: BSTR) -> Result<String, ErrorCode> {
    if bstr.len() > MAX_STRING_CHARS {
        return Err(ErrorCode::EnumerationTruncated);
    }
    let text = bstr.display().to_string();
    validate_text(&text)?;
    Ok(text)
}

/// Shared bounded enumeration for `lookup_protocol`.
/// Any provider error or truncation aborts the whole enumeration (fail-closed): a partial
/// candidate list must never be mistaken for a unique match.
///
/// # Safety
///
/// `automation` and `tray` must be valid, live COM objects that stay alive for the
/// duration of the call; `deadline` must be a valid `Instant`.
unsafe fn enumerate_taskbar_buttons(
    automation: &IUIAutomation,
    tray: &IUIAutomationElement,
    deadline: Instant,
) -> Result<Vec<(IUIAutomationElement, Candidate)>, ErrorCode> {
    if Instant::now() >= deadline {
        return Err(ErrorCode::DeadlineExceeded);
    }
    let var_btn: VARIANT = (UIA_ButtonControlTypeId.0).into();
    let cond_btn = automation
        .CreatePropertyCondition(UIA_ControlTypePropertyId, &var_btn)
        .map_err(|_| ErrorCode::EnumerationFailed)?;
    let var_list: VARIANT = (windows::Win32::UI::Accessibility::UIA_ListItemControlTypeId.0).into();
    let cond_list = automation
        .CreatePropertyCondition(UIA_ControlTypePropertyId, &var_list)
        .map_err(|_| ErrorCode::EnumerationFailed)?;
    let cond_or = automation
        .CreateOrCondition(&cond_btn, &cond_list)
        .map_err(|_| ErrorCode::EnumerationFailed)?;
    let array = tray
        .FindAll(TreeScope_Descendants, &cond_or)
        .map_err(|_| ErrorCode::EnumerationFailed)?;
    let len = array.Length().map_err(|_| ErrorCode::EnumerationFailed)?;
    if len as usize > MAX_UIA_ELEMENTS {
        return Err(ErrorCode::EnumerationTruncated);
    }
    let mut out = Vec::new();
    for i in 0..len {
        if Instant::now() >= deadline {
            return Err(ErrorCode::DeadlineExceeded);
        }
        let item = array
            .GetElement(i)
            .map_err(|_| ErrorCode::EnumerationFailed)?;
        let name = bstr_to_string(
            item.CurrentName()
                .map_err(|_| ErrorCode::PropertyReadFailed)?,
        )?;
        if name.to_lowercase().is_empty() {
            continue;
        }
        let rc: WinRect = item
            .CurrentBoundingRectangle()
            .map_err(|_| ErrorCode::PropertyReadFailed)?;
        let rect = RectI32::new(rc.left, rc.top, rc.right, rc.bottom);
        let control_type = item
            .CurrentControlType()
            .map(|c| c.0)
            .map_err(|_| ErrorCode::PropertyReadFailed)?;
        let automation_id = bstr_to_string(
            item.CurrentAutomationId()
                .map_err(|_| ErrorCode::PropertyReadFailed)?,
        )?;
        let class_name = bstr_to_string(
            item.CurrentClassName()
                .map_err(|_| ErrorCode::PropertyReadFailed)?,
        )?;
        if out.len() >= MAX_CANDIDATES {
            return Err(ErrorCode::EnumerationTruncated);
        }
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

/// Hardened lookup used by the helper protocol. Bounded, identity-checked before/after
/// UIA enumeration, geometry-checked; no Invoke or window action.
pub fn lookup_protocol(
    tray_hwnd: win::Hwnd,
    app_hwnd: win::Hwnd,
    tray_rect: RectI32,
    monitor_rect: RectI32,
    expected_pid: u32,
    expected_create_time: u64,
    deadline: Instant,
) -> ProtocolLookup {
    let t0 = Instant::now();
    let mut out = ProtocolLookup {
        status: Status::HelperError,
        via: Via::None,
        target_x: None,
        matched_rect: None,
        error_code: ErrorCode::InternalError,
        candidates: Vec::new(),
        app_button_count: 0,
        elapsed_ms: 0.0,
        error_text: None,
    };
    let before = match capture_target_identity(app_hwnd, expected_pid, expected_create_time) {
        Ok(v) => v,
        Err(code) => {
            out.status = Status::Unresolved;
            out.error_code = code;
            out.error_text = Some(code.as_str().to_string());
            out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            return out;
        }
    };
    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_MULTITHREADED);
        if hr_init.is_err() {
            out.error_code = ErrorCode::ComInitFailed;
            out.error_text = Some(format!("CoInitializeEx failed: {hr_init:?}"));
            out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            return out;
        }
        let _com = ComGuard(true);
        let automation: Result<IUIAutomation, _> =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER));
        let automation = match automation {
            Ok(a) => a,
            Err(e) => {
                out.error_code = ErrorCode::ComCreateFailed;
                out.error_text = Some(format!("CoCreateInstance(UI Automation) failed: {e:?}"));
                out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                return out;
            }
        };
        let tray = match automation.ElementFromHandle(WinHwnd(tray_hwnd)) {
            Ok(e) => e,
            Err(e) => {
                out.error_code = ErrorCode::ElementFromHandleFailed;
                out.error_text = Some(format!("ElementFromHandle failed: {e:?}"));
                out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                return out;
            }
        };
        let raw = match enumerate_taskbar_buttons(&automation, &tray, deadline) {
            Ok(v) => v,
            Err(code) => {
                out.error_code = code;
                out.status = if code == ErrorCode::DeadlineExceeded {
                    Status::Unresolved
                } else {
                    Status::HelperError
                };
                out.error_text = Some(code.as_str().to_string());
                out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                return out;
            }
        };
        let mut candidates: Vec<Candidate> = raw.iter().map(|(_, c)| c.clone()).collect();
        sort_candidates(&mut candidates);
        out.app_button_count = candidates.iter().filter(|c| c.is_app_button).count() as u32;
        out.candidates = candidates;
        if Instant::now() >= deadline {
            out.status = Status::Unresolved;
            out.via = Via::None;
            out.target_x = None;
            out.matched_rect = None;
            out.error_code = ErrorCode::DeadlineExceeded;
            out.error_text = Some(ErrorCode::DeadlineExceeded.as_str().to_string());
            out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            return out;
        }
        // Re-verify target window identity after the UIA query before trusting the result.
        let after = match capture_target_identity(app_hwnd, expected_pid, expected_create_time) {
            Ok(v) => v,
            Err(code) => {
                out.status = Status::Unresolved;
                out.via = Via::None;
                out.target_x = None;
                out.matched_rect = None;
                out.error_code = code;
                out.error_text = Some(code.as_str().to_string());
                out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                return out;
            }
        };
        if after.class_name != before.class_name || after.exe_path != before.exe_path {
            out.status = Status::Unresolved;
            out.via = Via::None;
            out.target_x = None;
            out.matched_rect = None;
            out.error_code = ErrorCode::TargetChangedDuringQuery;
            out.error_text = Some(ErrorCode::TargetChangedDuringQuery.as_str().to_string());
            out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            return out;
        }
        let info = WindowInfo::from_strings(&after.title, &after.exe_path);
        let resolution = resolve_target(&out.candidates, &info, tray_rect, monitor_rect);
        if Instant::now() >= deadline {
            out.status = Status::Unresolved;
            out.via = Via::None;
            out.target_x = None;
            out.matched_rect = None;
            out.error_code = ErrorCode::DeadlineExceeded;
            out.error_text = Some(ErrorCode::DeadlineExceeded.as_str().to_string());
            out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            return out;
        }
        out.status = match resolution {
            Resolution::Unique { .. } => Status::Unique,
            Resolution::Ambiguous { .. } => Status::Ambiguous,
            Resolution::Unresolved { .. } => Status::Unresolved,
        };
        out.via = resolution.via_enum();
        out.target_x = resolution.target_x();
        out.matched_rect = resolution.matched_rect();
        out.error_code = resolution.error_code();
        out.error_text = resolution_error(&resolution, &out.candidates);
    }
    out.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    out
}

/// Diagnostic lookup wrapper preserving the original P2-B lookup shape (lookup only).
pub fn lookup_taskbar_button(
    tray_hwnd: win::Hwnd,
    app_hwnd: win::Hwnd,
    _monitor_right: i32,
) -> UiaLookup {
    let deadline = Instant::now() + std::time::Duration::from_millis(1800);
    let tray_rect = win::get_window_rect(tray_hwnd).unwrap_or_default();
    let monitor_rect = win::primary_monitor_rect(tray_hwnd);
    let pid = win::get_window_pid(app_hwnd);
    let create_time = win::get_process_creation_time(pid).unwrap_or(0);
    let res = lookup_protocol(
        tray_hwnd,
        app_hwnd,
        tray_rect,
        monitor_rect,
        pid,
        create_time,
        deadline,
    );
    UiaLookup {
        target_x: res.target_x,
        matched_rect: res.matched_rect,
        outcome: res.status.outcome_str(),
        via: res.via.as_opt_str(),
        candidates: res.candidates,
        elapsed_ms: res.elapsed_ms,
        error: res.error_text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP_CLASS: &str = "TaskListButtonAutomationPeer";

    fn tray_rect() -> RectI32 {
        RectI32::new(0, 1032, 1920, 1080)
    }

    fn monitor_rect() -> RectI32 {
        RectI32::new(0, 0, 1920, 1080)
    }

    fn btn(name: &str, aid: &str, class: &str, l: i32, t: i32, r: i32, b: i32) -> Candidate {
        Candidate {
            name: name.to_string(),
            automation_id: aid.to_string(),
            class_name: class.to_string(),
            rect: RectI32::new(l, t, r, b),
            control_type: UIA_ButtonControlTypeId.0,
            is_app_button: is_taskbar_app_button(class, aid),
        }
    }

    fn app_btn(name: &str, aid: &str, l: i32, r: i32) -> Candidate {
        btn(name, aid, APP_CLASS, l, 1032, r, 1080)
    }

    fn start_btn() -> Candidate {
        btn(
            "开始 StartButton",
            "StartButton",
            "ToggleButton",
            0,
            1032,
            55,
            1080,
        )
    }

    #[test]
    fn notepad_localized_name_matches_via_appid() {
        let buttons = vec![
            start_btn(),
            app_btn(
                "记事本 - 1 个运行窗口",
                "Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App",
                539,
                583,
            ),
            app_btn(
                "文件资源管理器 - 1 个运行窗口 已固定",
                "Appid: Microsoft.Windows.Explorer",
                143,
                187,
            ),
        ];
        let info = WindowInfo::from_strings(
            "使用说明.txt - Notepad",
            r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad_11.0\x64__8wekyb3d8bbwe\Notepad\Notepad.exe",
        );
        let res = resolve_target(&buttons, &info, tray_rect(), monitor_rect());
        assert_eq!(
            res,
            Resolution::Unique {
                index: 1,
                via: "appid",
                center_x: 561,
                rect: RectI32::new(539, 1032, 583, 1080),
            }
        );
        assert_eq!(res.target_x(), Some(561));
    }

    #[test]
    fn explorer_appid_unique_even_with_decoy_title_word() {
        let buttons = vec![
            start_btn(),
            app_btn(
                "文件资源管理器 - 1 个运行窗口 已固定",
                "Appid: Microsoft.Windows.Explorer",
                143,
                187,
            ),
            // Another app button whose name contains the same localized title word.
            app_btn("文件资源管理器 帮助", "Appid: SomeOtherApp!App", 300, 344),
        ];
        let info = WindowInfo::from_strings(
            "dsh-mari-skin-dev - 文件资源管理器",
            r"C:\Windows\explorer.exe",
        );
        let res = resolve_target(&buttons, &info, tray_rect(), monitor_rect());
        assert_eq!(
            res,
            Resolution::Unique {
                index: 1,
                via: "appid",
                center_x: 165,
                rect: RectI32::new(143, 1032, 187, 1080),
            }
        );
        assert_eq!(res.target_x(), Some(165));
    }

    #[test]
    fn ambiguous_appid_never_returns_target() {
        let exe = r"C:\Apps\lumen-test-app.exe";
        let buttons = vec![
            start_btn(),
            app_btn(
                "lumen-test-app.exe - 1 个运行窗口",
                r"Appid: C:\Apps\lumen-test-app.exe",
                671,
                715,
            ),
            app_btn(
                "lumen-test-app.exe - 1 个运行窗口",
                r"Appid: C:\Apps\lumen-test-app.exe",
                715,
                759,
            ),
        ];
        let info = WindowInfo::from_strings("Lumen Test App", exe);
        let res = resolve_target(&buttons, &info, tray_rect(), monitor_rect());
        assert!(matches!(res, Resolution::Ambiguous { via: "appid", .. }));
        assert_eq!(res.target_x(), None);
    }

    #[test]
    fn ambiguous_title_never_returns_target() {
        let buttons = vec![
            start_btn(),
            app_btn("Editor - 1 个运行窗口", "Appid: Vendor.EditorOne", 100, 144),
            app_btn("Editor - 2 个运行窗口", "Appid: Vendor.EditorTwo", 144, 188),
        ];
        let info = WindowInfo::from_strings("Editor", r"C:\Apps\unknownapp.exe");
        let res = resolve_target(&buttons, &info, tray_rect(), monitor_rect());
        assert!(matches!(res, Resolution::Ambiguous { via: "title", .. }));
        assert_eq!(res.target_x(), None);
    }

    #[test]
    fn stem_unique_and_ambiguous() {
        let info = WindowInfo::from_strings(
            "Lumen Test App",
            r"G:\Github-Warehouse\Lumen Dock\target\release\lumen-test-app.exe",
        );
        // Unique via process stem (AppId does not match the exe).
        let buttons = vec![
            start_btn(),
            app_btn(
                "lumen-test-app.exe - 1 个运行窗口",
                "Appid: SomeUnrelatedApp",
                682,
                704,
            ),
        ];
        let res = resolve_target(&buttons, &info, tray_rect(), monitor_rect());
        assert_eq!(
            res,
            Resolution::Unique {
                index: 1,
                via: "process_stem",
                center_x: 693,
                rect: RectI32::new(682, 1032, 704, 1080),
            }
        );

        // Two stem matches -> Ambiguous, no target.
        let tie_buttons = vec![
            start_btn(),
            app_btn(
                "lumen-test-app.exe - 1 个运行窗口",
                "Appid: SomeUnrelatedApp",
                682,
                704,
            ),
            app_btn(
                "lumen-test-app.exe - 2 个运行窗口",
                "Appid: AnotherUnrelatedApp",
                704,
                726,
            ),
        ];
        let tie = resolve_target(&tie_buttons, &info, tray_rect(), monitor_rect());
        assert!(matches!(
            tie,
            Resolution::Ambiguous {
                via: "process_stem",
                ..
            }
        ));
        assert_eq!(tie.target_x(), None);
    }

    #[test]
    fn non_app_buttons_are_filtered_out() {
        let buttons = vec![
            start_btn(),
            // A non-app button (class/automation id don't identify a taskbar app button)
            // whose name matches the title; it must never be selected.
            btn(
                "Notepad 帮助",
                "HelpButton",
                "ToolbarButton",
                300,
                1032,
                344,
                1080,
            ),
            btn(
                "Notepad 托盘",
                "SystemTrayIcon",
                "SystemTrayIcon",
                344,
                1032,
                388,
                1080,
            ),
        ];
        let info = WindowInfo::from_strings("Notepad 帮助", r"C:\Windows\System32\notepad.exe");
        let res = resolve_target(&buttons, &info, tray_rect(), monitor_rect());
        assert!(matches!(res, Resolution::Unresolved { .. }));
        assert_eq!(res.target_x(), None);
    }

    #[test]
    fn unresolved_and_invalid_rect_never_return_target() {
        let info = WindowInfo::from_strings("Nothing Matches", r"C:\Apps\zzzz-app.exe");
        let buttons = vec![
            start_btn(),
            app_btn("Other - 1 个运行窗口", "Appid: OtherApp", 100, 144),
        ];
        let res = resolve_target(&buttons, &info, tray_rect(), monitor_rect());
        assert!(matches!(res, Resolution::Unresolved { .. }));
        assert_eq!(res.target_x(), None);

        // Unique AppId match but invalid button rect (zero width).
        let zero_width = vec![
            start_btn(),
            app_btn(
                "记事本 - 1 个运行窗口",
                "Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App",
                539,
                539,
            ),
        ];
        let n_info = WindowInfo::from_strings(
            "x.txt - Notepad",
            r"C:\Program Files\WindowsApps\Notepad\Notepad.exe",
        );
        let r1 = resolve_target(&zero_width, &n_info, tray_rect(), monitor_rect());
        assert!(matches!(r1, Resolution::Unresolved { .. }));
        assert_eq!(r1.target_x(), None);

        // Rect left outside the monitor bounds.
        let off_screen = vec![
            start_btn(),
            app_btn(
                "记事本 - 1 个运行窗口",
                "Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App",
                1900,
                1944,
            ),
        ];
        let r2 = resolve_target(&off_screen, &n_info, tray_rect(), monitor_rect());
        assert!(matches!(r2, Resolution::Unresolved { .. }));
        assert_eq!(r2.target_x(), None);
    }

    #[test]
    fn strict_rect_bounds_reject_zero_height_oversize_and_out_of_tray() {
        let n_info = WindowInfo::from_strings(
            "x.txt - Notepad",
            r"C:\Program Files\WindowsApps\Notepad\Notepad.exe",
        );
        let aid = "Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App";

        // Zero height.
        let zero_height = vec![
            start_btn(),
            btn("记事本", aid, APP_CLASS, 539, 1032, 583, 1032),
        ];
        let r = resolve_target(&zero_height, &n_info, tray_rect(), monitor_rect());
        assert!(matches!(r, Resolution::Unresolved { .. }));

        // Oversized width (> MAX_BUTTON_WIDTH).
        let huge = vec![
            start_btn(),
            btn("记事本", aid, APP_CLASS, 0, 1032, 1500, 1080),
        ];
        let r = resolve_target(&huge, &n_info, tray_rect(), monitor_rect());
        assert!(matches!(r, Resolution::Unresolved { .. }));

        // Tiny width (< MIN_BUTTON_WIDTH).
        let tiny = vec![
            start_btn(),
            btn("记事本", aid, APP_CLASS, 539, 1032, 543, 1080),
        ];
        let r = resolve_target(&tiny, &n_info, tray_rect(), monitor_rect());
        assert!(matches!(r, Resolution::Unresolved { .. }));

        // Outside the tray rect (above taskbar).
        let above = vec![
            start_btn(),
            btn("记事本", aid, APP_CLASS, 539, 900, 583, 950),
        ];
        let r = resolve_target(&above, &n_info, tray_rect(), monitor_rect());
        assert!(matches!(r, Resolution::Unresolved { .. }));

        // Outside the monitor rect.
        let outside_monitor = vec![
            start_btn(),
            btn("记事本", aid, APP_CLASS, 1800, 1032, 1900, 1080),
        ];
        let narrow_tray = RectI32::new(0, 1032, 1850, 1080);
        let r = resolve_target(&outside_monitor, &n_info, narrow_tray, monitor_rect());
        assert!(matches!(r, Resolution::Unresolved { .. }));
    }

    #[test]
    fn bstr_text_is_bounded_before_conversion() {
        let ok = BSTR::from_wide(&vec![b'a' as u16; MAX_STRING_CHARS]);
        assert_eq!(bstr_to_string(ok).map(|s| s.len()), Ok(MAX_STRING_CHARS));
        let too_long = BSTR::from_wide(&vec![b'a' as u16; MAX_STRING_CHARS + 1]);
        assert_eq!(
            bstr_to_string(too_long),
            Err(ErrorCode::EnumerationTruncated)
        );
    }

    #[test]
    fn ambiguous_and_unresolved_never_produce_target_x_across_cases() {
        // Property check over representative ambiguous/unresolved resolutions.
        let cases = [
            Resolution::Ambiguous {
                via: "appid",
                candidates: vec![0, 1],
            },
            Resolution::Ambiguous {
                via: "title",
                candidates: vec![0, 1],
            },
            Resolution::Ambiguous {
                via: "process_stem",
                candidates: vec![0, 1],
            },
            Resolution::Unresolved {
                reason: "no_taskbar_button_matches_window",
            },
            Resolution::Unresolved {
                reason: "matched_button_rect_invalid",
            },
        ];
        for r in &cases {
            assert_eq!(r.target_x(), None, "unexpected target for {r:?}");
            assert_eq!(r.matched_rect(), None, "unexpected rect for {r:?}");
        }
    }
}
