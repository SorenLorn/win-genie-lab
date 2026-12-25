//! E4 target discovery helpers: window enumeration, window identity, monitor /
//! DPI queries, taskbar-button matching with unique-only resolution and safe
//! failure. Reuses taskbar.rs helpers and uia::ButtonInfo.

#![allow(non_snake_case)]

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC, HMONITOR,
    MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, GW_OWNER,
    WS_EX_TOOLWINDOW,
};

use crate::taskbar;
use crate::uia;

#[derive(Clone, Debug)]
pub struct MonitorRec {
    pub index: usize,
    pub primary: bool,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub work_left: i32,
    pub work_top: i32,
    pub work_right: i32,
    pub work_bottom: i32,
    pub dpi: u32,
}

#[derive(Clone, Debug)]
pub struct WindowRec {
    pub hwnd: HWND,
    pub pid: u32,
    pub tid: u32,
    pub title: String,
    pub class_name: String,
    pub exe_path: String,
    pub exe_stem: String,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub iconic: bool,
    pub visible: bool,
    pub cloaked: bool,
    pub monitor_index: i32,
    pub dpi: u32,
}

impl WindowRec {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn state_str(&self) -> &'static str {
        if self.cloaked {
            "cloaked"
        } else if self.iconic {
            "minimized"
        } else if self.visible {
            "visible"
        } else {
            "hidden"
        }
    }
}

// ---- Monitors / DPI ----

type GetDpiForMonitorFn =
    unsafe extern "system" fn(HMONITOR, i32, *mut u32, *mut u32) -> i32;

/// Shcore!GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI=0, &dpiX, &dpiY)
pub fn get_dpi_for_monitor(hmon: HMONITOR) -> Option<u32> {
    if hmon.is_null() {
        return None;
    }
    unsafe {
        let hmod = windows_sys::Win32::System::LibraryLoader::LoadLibraryW(
            taskbar::wide("shcore.dll").as_ptr(),
        );
        if hmod.is_null() {
            return None;
        }
        let proc = windows_sys::Win32::System::LibraryLoader::GetProcAddress(
            hmod,
            b"GetDpiForMonitor\0".as_ptr(),
        );
        if proc.is_none() {
            return None;
        }
        let f: GetDpiForMonitorFn = std::mem::transmute(proc.unwrap());
        let mut dx: u32 = 0;
        let mut dy: u32 = 0;
        if f(hmon, 0, &mut dx, &mut dy) >= 0 {
            Some(dx)
        } else {
            None
        }
    }
}

unsafe extern "system" fn enum_monitor_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    data: LPARAM,
) -> windows_sys::core::BOOL {
    let v = &mut *(data as *mut Vec<MonitorRec>);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(hmon, &mut mi) != 0 {
        let index = v.len();
        v.push(MonitorRec {
            index,
            primary: (mi.dwFlags & 1) != 0,
            left: mi.rcMonitor.left,
            top: mi.rcMonitor.top,
            right: mi.rcMonitor.right,
            bottom: mi.rcMonitor.bottom,
            work_left: mi.rcWork.left,
            work_top: mi.rcWork.top,
            work_right: mi.rcWork.right,
            work_bottom: mi.rcWork.bottom,
            dpi: get_dpi_for_monitor(hmon).unwrap_or(0),
        });
    }
    1
}

pub fn enum_monitors() -> Vec<MonitorRec> {
    let mut v: Vec<MonitorRec> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(enum_monitor_proc),
            &mut v as *mut Vec<MonitorRec> as LPARAM,
        );
    }
    v
}

pub fn monitor_index_from_rect(monitors: &[MonitorRec], rc: (i32, i32, i32, i32)) -> i32 {
    for m in monitors {
        if rc.0 >= m.left && rc.0 < m.right && rc.1 >= m.top && rc.1 < m.bottom {
            return m.index as i32;
        }
    }
    if let Some(m) = monitors.first() {
        return m.index as i32;
    }
    -1
}

pub fn monitor_for_hwnd(hwnd: HWND, monitors: &[MonitorRec]) -> Option<usize> {
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if hmon.is_null() {
            return None;
        }
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut mi) == 0 {
            return None;
        }
        monitor_index_from_rect(
            monitors,
            (mi.rcMonitor.left, mi.rcMonitor.top, mi.rcMonitor.right, mi.rcMonitor.bottom),
        )
        .try_into()
        .ok()
    }
}

pub fn monitor_for_point(x: i32, y: i32, monitors: &[MonitorRec]) -> Option<usize> {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if hmon.is_null() {
            return None;
        }
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut mi) == 0 {
            return None;
        }
        monitor_index_from_rect(
            monitors,
            (mi.rcMonitor.left, mi.rcMonitor.top, mi.rcMonitor.right, mi.rcMonitor.bottom),
        )
        .try_into()
        .ok()
    }
}

pub fn get_dpi_for_system() -> u32 {
    unsafe { GetDpiForSystem() }
}

pub fn get_dpi_for_window(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd) }
}

// ---- Window enumeration (taskbar-eligible top-level windows) ----

fn build_window_rec(hwnd: HWND, monitors: &[MonitorRec]) -> WindowRec {
    let mut pid: u32 = 0;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        GetWindowRect(hwnd, &mut rc);
    }
    let mut cls = [0u16; 128];
    let cls_n = unsafe { GetClassNameW(hwnd, cls.as_mut_ptr(), 128) };
    let class_name = if cls_n > 0 {
        String::from_utf16_lossy(&cls[..cls_n as usize])
    } else {
        String::new()
    };
    let mut title_buf = vec![0u16; 512];
    let t_n = unsafe { GetWindowTextW(hwnd, title_buf.as_mut_ptr(), 512) };
    let title = if t_n > 0 {
        String::from_utf16_lossy(&title_buf[..t_n as usize])
    } else {
        String::new()
    };
    let exe_path = taskbar::get_process_image_path(pid);
    let exe_stem = taskbar::process_stem(&taskbar::process_basename(&exe_path));
    let visible = unsafe { IsWindowVisible(hwnd) } != 0;
    let iconic = unsafe { IsIconic(hwnd) } != 0;
    let cloaked = taskbar::get_cloaked(hwnd).unwrap_or(false);
    let monitor_index = monitor_for_hwnd(hwnd, monitors)
        .map(|i| i as i32)
        .unwrap_or(-1);
    let dpi = get_dpi_for_window(hwnd);
    WindowRec {
        hwnd,
        pid,
        tid,
        title,
        class_name,
        exe_path,
        exe_stem,
        left: rc.left,
        top: rc.top,
        right: rc.right,
        bottom: rc.bottom,
        iconic,
        visible,
        cloaked,
        monitor_index,
        dpi,
    }
}

unsafe extern "system" fn enum_app_window_proc(
    hwnd: HWND,
    lparam: LPARAM,
) -> windows_sys::core::BOOL {
    let ctx = &mut *(lparam as *mut (Vec<MonitorRec>, Vec<WindowRec>));
    // Taskbar-eligible approximation: visible, non-empty title, not tool window,
    // no owner (popups/tool windows don't get their own taskbar button).
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    if GetWindowTextLengthW(hwnd) <= 0 {
        return 1;
    }
    let ex = GetWindowLongW(hwnd, windows_sys::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE);
    if (ex as u32 & (WS_EX_TOOLWINDOW as u32)) != 0 {
        return 1;
    }
    if !GetWindow(hwnd, GW_OWNER).is_null() {
        return 1;
    }
    let rec = build_window_rec(hwnd, &ctx.0);
    ctx.1.push(rec);
    1
}

/// Enumerates visible, titled, unowned top-level windows (approximate taskbar candidates).
pub fn enumerate_taskbar_windows() -> Vec<WindowRec> {
    let monitors = enum_monitors();
    let mut ctx: (Vec<MonitorRec>, Vec<WindowRec>) = (monitors, Vec::new());
    unsafe {
        EnumWindows(
            Some(enum_app_window_proc),
            &mut ctx as *mut (Vec<MonitorRec>, Vec<WindowRec>) as LPARAM,
        );
    }
    ctx.1
}

/// Convenience: full WindowRec for a single HWND (if alive).
pub fn window_rec_for_hwnd(hwnd: HWND) -> Option<WindowRec> {
    if !taskbar::is_window(hwnd) {
        return None;
    }
    let monitors = enum_monitors();
    Some(build_window_rec(hwnd, &monitors))
}

// ---- Taskbar button <-> window identity matching ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MatchMode {
    AppIdFirst,
    TitleOnly,
}

#[derive(Clone, Debug)]
pub enum MatchOutcome {
    Unique {
        button_index: usize,
        mapped_hwnds: Vec<isize>,
        group_shared: bool,
        via: &'static str,
    },
    Ambiguous {
        candidates: Vec<String>,
        via: &'static str,
    },
    Unresolved {
        reason: String,
    },
}

fn appid_value(b: &uia::ButtonInfo) -> Option<String> {
    let aid = b.automation_id.trim();
    aid.strip_prefix("Appid:").map(|s| s.trim().to_lowercase())
}

/// True when the button's AutomationId identifies the same application as `win`.
/// Handles Win32 exe-path Appids ("Appid: G:\...\app.exe"), bare AppIds and
/// packaged AppIds that contain the process stem (e.g. "microsoft.windowsnotepad_...").
pub fn appid_matches_window(b: &uia::ButtonInfo, win: &WindowRec) -> bool {
    let aid = match appid_value(b) {
        Some(a) if !a.is_empty() => a,
        _ => return false,
    };
    let exe_lower = win.exe_path.to_lowercase();
    let base_lower = taskbar::process_basename(&win.exe_path).to_lowercase();
    let stem_lower = win.exe_stem.to_lowercase();
    if !exe_lower.is_empty() && aid == exe_lower {
        return true;
    }
    if !base_lower.is_empty() && (aid.ends_with(&format!("\\{}", base_lower)) || aid == base_lower) {
        return true;
    }
    if stem_lower.len() >= 4 && aid.contains(&stem_lower) {
        return true;
    }
    false
}

/// Approximate mapping of a button to the windows it represents (for mapped_hwnds).
fn button_represents_window(b: &uia::ButtonInfo, w: &WindowRec) -> bool {
    if appid_matches_window(b, w) {
        return true;
    }
    let name_lower = b.name.to_lowercase();
    if name_lower.is_empty() {
        return false;
    }
    let stem_lower = w.exe_stem.to_lowercase();
    if stem_lower.len() >= 4 && name_lower.contains(&stem_lower) {
        return true;
    }
    let title_lower = w.title.to_lowercase();
    !title_lower.is_empty() && name_lower.contains(&title_lower)
}

fn win_name_matches_button(b: &uia::ButtonInfo, win: &WindowRec) -> bool {
    let name_lower = b.name.to_lowercase();
    if name_lower.is_empty() {
        return false;
    }
    let t = win.title.to_lowercase();
    if !t.is_empty() && name_lower.contains(&t) {
        return true;
    }
    let stem = win.exe_stem.to_lowercase();
    stem.len() >= 4 && name_lower.contains(&stem)
}

fn mapped_hwnds_for_button(b: &uia::ButtonInfo, all_windows: &[WindowRec], target: &WindowRec) -> Vec<isize> {
    let mut out: Vec<isize> = Vec::new();
    // Always include the target window first if the button represents it.
    if button_represents_window(b, target) {
        if !out.contains(&(target.hwnd as isize)) {
            out.push(target.hwnd as isize);
        }
    }
    for w in all_windows {
        if button_represents_window(b, w) && !out.contains(&(w.hwnd as isize)) {
            out.push(w.hwnd as isize);
        }
    }
    out
}

fn candidates_to_names(buttons: &[uia::ButtonInfo], idxs: &[usize]) -> Vec<String> {
    idxs.iter()
        .map(|&i| format!("{} [autoId={}]", buttons[i].name, buttons[i].automation_id))
        .collect()
}

/// Resolves the taskbar button for `win`.
/// - Never equates PID with window identity (the window is identified by HWND,
///   and button matching uses Appid/title/exe-stem only).
/// - Returns `Ambiguous` when more than one button remains; never picks randomly.
pub fn resolve_target(
    win: &WindowRec,
    buttons: &[uia::ButtonInfo],
    all_windows: &[WindowRec],
    mode: MatchMode,
) -> MatchOutcome {
    if !taskbar::is_window(win.hwnd) {
        return MatchOutcome::Unresolved {
            reason: "target_hwnd_destroyed".into(),
        };
    }
    let app_buttons: Vec<usize> = buttons
        .iter()
        .enumerate()
        .filter(|(_, b)| uia::is_taskbar_app_button(b))
        .map(|(i, _)| i)
        .collect();

    let finish_unique = |idx: usize, via: &'static str| -> MatchOutcome {
        let b = &buttons[idx];
        let mapped = mapped_hwnds_for_button(b, all_windows, win);
        let group_shared = mapped.len() > 1;
        MatchOutcome::Unique {
            button_index: idx,
            mapped_hwnds: mapped,
            group_shared,
            via,
        }
    };

    match mode {
        MatchMode::AppIdFirst => {
            // 1) Strong identity: AutomationId "Appid: ..." matches the window's app.
            let appid_cands: Vec<usize> = app_buttons
                .iter()
                .copied()
                .filter(|&i| appid_matches_window(&buttons[i], win))
                .collect();
            if appid_cands.len() == 1 {
                return finish_unique(appid_cands[0], "appid");
            }
            if appid_cands.len() > 1 {
                return MatchOutcome::Ambiguous {
                    candidates: candidates_to_names(buttons, &appid_cands),
                    via: "appid",
                };
            }
            // 2) Weak fallback: button name contains the window title.
            let title_cands: Vec<usize> = app_buttons
                .iter()
                .copied()
                .filter(|&i| {
                    let t = win.title.to_lowercase();
                    !t.is_empty() && buttons[i].name.to_lowercase().contains(&t)
                })
                .collect();
            if title_cands.len() == 1 {
                return finish_unique(title_cands[0], "title");
            }
            if title_cands.len() > 1 {
                return MatchOutcome::Ambiguous {
                    candidates: candidates_to_names(buttons, &title_cands),
                    via: "title",
                };
            }
            // 3) Name contains process stem / exe stem.
            let stem_cands: Vec<usize> = app_buttons
                .iter()
                .copied()
                .filter(|&i| win_name_matches_button(&buttons[i], win) && {
                    let s = win.exe_stem.to_lowercase();
                    s.len() >= 4 && buttons[i].name.to_lowercase().contains(&s)
                })
                .collect();
            if stem_cands.len() == 1 {
                return finish_unique(stem_cands[0], "process_stem");
            }
            if stem_cands.len() > 1 {
                return MatchOutcome::Ambiguous {
                    candidates: candidates_to_names(buttons, &stem_cands),
                    via: "process_stem",
                };
            }
            MatchOutcome::Unresolved {
                reason: "no_taskbar_button_matches_window".into(),
            }
        }
        MatchMode::TitleOnly => {
            let title_cands: Vec<usize> = app_buttons
                .iter()
                .copied()
                .filter(|&i| {
                    let t = win.title.to_lowercase();
                    !t.is_empty() && buttons[i].name.to_lowercase().contains(&t)
                })
                .collect();
            if title_cands.len() == 1 {
                finish_unique(title_cands[0], "title")
            } else if title_cands.len() > 1 {
                MatchOutcome::Ambiguous {
                    candidates: candidates_to_names(buttons, &title_cands),
                    via: "title",
                }
            } else {
                MatchOutcome::Unresolved {
                    reason: "no_title_match".into(),
                }
            }
        }
    }
}

// ---- Unified localization result with priority fallback ----

#[derive(Clone, Debug)]
pub enum LocalizeResult {
    CursorFast {
        x: i32,
        cursor: (i32, i32),
    },
    Unique {
        button: uia::ButtonInfo,
        center_x: i32,
        mapped_hwnds: Vec<isize>,
        group_shared: bool,
        via: &'static str,
    },
    CacheHit {
        x: i32,
    },
    Ambiguous {
        candidates: Vec<String>,
        via: &'static str,
    },
    Unresolved {
        reason: String,
    },
}

impl LocalizeResult {
    pub fn target_x(&self) -> Option<i32> {
        match self {
            LocalizeResult::CursorFast { x, .. } => Some(*x),
            LocalizeResult::Unique { center_x, .. } => Some(*center_x),
            LocalizeResult::CacheHit { x } => Some(*x),
            LocalizeResult::Ambiguous { .. } => None,
            LocalizeResult::Unresolved { .. } => None,
        }
    }
    pub fn route(&self) -> &'static str {
        match self {
            LocalizeResult::CursorFast { .. } => "cursor_fast_path",
            LocalizeResult::Unique { via, .. } => match *via {
                "appid" => "uia_appid",
                "title" => "uia_title",
                "process_stem" => "uia_process_stem",
                _ => "uia",
            },
            LocalizeResult::CacheHit { .. } => "cache",
            LocalizeResult::Ambiguous { .. } => "ambiguous_safe_fail",
            LocalizeResult::Unresolved { .. } => "unresolved_safe_fail",
        }
    }
    pub fn resolved(&self) -> bool {
        self.target_x().is_some()
    }
    pub fn describe(&self) -> String {
        match self {
            LocalizeResult::CursorFast { x, cursor } => {
                format!("cursor_fast_path x={x} cursor=({},{})", cursor.0, cursor.1)
            }
            LocalizeResult::Unique {
                button,
                center_x,
                mapped_hwnds,
                group_shared,
                via,
            } => format!(
                "unique via={via} button='{}' center_x={center_x} mapped_hwnds={:?} group_shared={group_shared}",
                button.name, mapped_hwnds
            ),
            LocalizeResult::CacheHit { x } => format!("cache_hit x={x}"),
            LocalizeResult::Ambiguous { candidates, via } => {
                format!("ambiguous via={via} candidates={:?}", candidates)
            }
            LocalizeResult::Unresolved { reason } => format!("unresolved reason={reason}"),
        }
    }
}

/// Priority fallback chain per P0:
/// 1) cursor fast path (cursor inside taskbar rect) -> cursor X
/// 2) UIA target resolution (unique only; ambiguous -> safe fail, no fallback pick)
/// 3) cache hit (only when UIA returned unresolved/unavailable)
/// 4) unresolved safe fail
pub fn resolve_with_fallback(
    win: &WindowRec,
    uia_buttons: Option<&[uia::ButtonInfo]>,
    all_windows: &[WindowRec],
    cursor: Option<(i32, i32)>,
    taskbar_rect: &RECT,
    cache: Option<&taskbar::LocCache>,
) -> LocalizeResult {
    if let Some(c) = cursor {
        if let Some(x) = taskbar::fast_path_target(c, taskbar_rect) {
            return LocalizeResult::CursorFast { x, cursor: c };
        }
    }
    if let Some(buttons) = uia_buttons {
        match resolve_target(win, buttons, all_windows, MatchMode::AppIdFirst) {
            MatchOutcome::Unique {
                button_index,
                mapped_hwnds,
                group_shared,
                via,
            } => {
                let b = buttons[button_index].clone();
                let center_x = b.center_x();
                return LocalizeResult::Unique {
                    button: b,
                    center_x,
                    mapped_hwnds,
                    group_shared,
                    via,
                };
            }
            MatchOutcome::Ambiguous { candidates, via } => {
                return LocalizeResult::Ambiguous { candidates, via };
            }
            MatchOutcome::Unresolved { reason } => {
                if let Some(c) = cache {
                    if let Some(x) = c.lookup(win.hwnd as isize) {
                        return LocalizeResult::CacheHit { x };
                    }
                }
                return LocalizeResult::Unresolved {
                    reason: format!("{reason};no_cache"),
                };
            }
        }
    }
    if let Some(c) = cache {
        if let Some(x) = c.lookup(win.hwnd as isize) {
            return LocalizeResult::CacheHit { x };
        }
    }
    LocalizeResult::Unresolved {
        reason: "uia_unavailable;no_cache".into(),
    }
}

/// Group-button-only view: given a button, list the taskbar windows it maps to.
/// (Used to show that a grouped button is 1:N and cannot pick one HWND.)
pub fn windows_for_button(button: &uia::ButtonInfo, all_windows: &[WindowRec]) -> Vec<WindowRec> {
    all_windows
        .iter()
        .filter(|w| button_represents_window(button, w))
        .cloned()
        .collect()
}
