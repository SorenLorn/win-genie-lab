//! UIA (UI Automation) taskbar button locator for E4.
//!
//! Design (per P0):
//! - A dedicated worker thread owns the IUIAutomation object (COINIT_MULTITHREADED);
//!   the caller never blocks on UIA work longer than the explicit timeout.
//! - The worker enumerates descendants of the taskbar window with
//!   ControlType == Button OR ListItem, reads Name / BoundingRectangle /
//!   AutomationId / ClassName / IsOffscreen, and reports per-stage timings.
//! - Scoring follows P0 2.5: exact title +1000, containment +500, process-name
//!   +400, browser aliases +900, title words (>=4 chars) +50 each, taskbar noise
//!   buttons (start/search/task view/widgets, localized too) -500.

#![allow(non_snake_case)]

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND as WinHwnd;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::{VARIANT, VARIANT_0_0, VARIANT_0_0_0, VT_I4};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomationCondition, TreeScope_Descendants,
    UIA_ButtonControlTypeId, UIA_ControlTypePropertyId, UIA_ListItemControlTypeId,
};

#[derive(Clone, Debug)]
pub struct ButtonInfo {
    pub name: String,
    pub automation_id: String,
    pub class_name: String,
    pub control_type: i32,
    pub is_offscreen: bool,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ButtonInfo {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn center_x(&self) -> i32 {
        (self.left + self.right) / 2
    }
}

#[derive(Clone, Debug)]
pub struct QueryOutcome {
    pub buttons: Vec<ButtonInfo>,
    pub find_all_ms: f64,
    pub read_fields_ms: f64,
    pub total_ms: f64,
    pub error: Option<String>,
}

pub enum UiaCommand {
    Query {
        taskbar_hwnd: usize,
        reply: mpsc::Sender<QueryOutcome>,
    },
    Shutdown(mpsc::Sender<()>),
}

pub struct UiaWorker {
    tx: mpsc::Sender<UiaCommand>,
    join: Option<thread::JoinHandle<()>>,
    pub init_ms: f64,
}

impl UiaWorker {
    pub fn start() -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<UiaCommand>();
        let (init_tx, init_rx) = mpsc::channel::<Result<f64, String>>();

        let join = thread::spawn(move || {
            let t0 = Instant::now();
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }

            let automation: Result<IUIAutomation, _> = unsafe {
                match CoCreateInstance::<_, IUIAutomation>(
                    &CUIAutomation8,
                    None::<&windows::core::IUnknown>,
                    CLSCTX_INPROC_SERVER,
                ) {
                    Ok(a) => Ok(a),
                    Err(_) => CoCreateInstance::<_, IUIAutomation>(
                        &CUIAutomation,
                        None::<&windows::core::IUnknown>,
                        CLSCTX_INPROC_SERVER,
                    ),
                }
            };

            let automation = match automation {
                Ok(a) => {
                    let _ = init_tx.send(Ok(t0.elapsed().as_secs_f64() * 1000.0));
                    a
                }
                Err(e) => {
                    let _ = init_tx.send(Err(format!("CoCreateInstance(UIAutomation): {e}")));
                    unsafe { CoUninitialize() };
                    return;
                }
            };

            loop {
                match rx.recv() {
                    Ok(UiaCommand::Query {
                        taskbar_hwnd,
                        reply,
                    }) => {
                        let out = run_query(&automation, taskbar_hwnd);
                        let _ = reply.send(out);
                    }
                    Ok(UiaCommand::Shutdown(ack)) => {
                        let _ = ack.send(());
                        break;
                    }
                    Err(_) => break,
                }
            }
            unsafe { CoUninitialize() };
        });

        match init_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(init_ms)) => Ok(UiaWorker {
                tx,
                join: Some(join),
                init_ms,
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => Err("UIA worker init timeout".into()),
        }
    }

    /// Sends a query and returns the reply receiver immediately (non-blocking).
    pub fn query_async(&self, taskbar_hwnd: usize) -> mpsc::Receiver<QueryOutcome> {
        let (rtx, rrx) = mpsc::channel();
        let _ = self.tx.send(UiaCommand::Query {
            taskbar_hwnd,
            reply: rtx,
        });
        rrx
    }

    /// Blocking query with timeout. On timeout the caller gets Err("timeout")
    /// and the worker later discards its reply (send fails silently).
    pub fn query(&self, taskbar_hwnd: usize, timeout: Duration) -> Result<QueryOutcome, String> {
        let rx = self.query_async(taskbar_hwnd);
        rx.recv_timeout(timeout)
            .map_err(|_| "timeout".to_string())
    }

    pub fn shutdown(mut self) {
        let (ack_tx, ack_rx) = mpsc::channel();
        let _ = self.tx.send(UiaCommand::Shutdown(ack_tx));
        let _ = ack_rx.recv_timeout(Duration::from_secs(2));
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn variant_i4(v: i32) -> VARIANT {
    let inner = VARIANT_0_0 {
        vt: VT_I4,
        wReserved1: 0,
        wReserved2: 0,
        wReserved3: 0,
        Anonymous: VARIANT_0_0_0 { lVal: v },
    };
    let mut raw: VARIANT = unsafe { std::mem::zeroed() };
    raw.Anonymous.Anonymous = core::mem::ManuallyDrop::new(inner);
    raw
}

fn make_condition(automation: &IUIAutomation) -> windows::core::Result<IUIAutomationCondition> {
    let v_btn = variant_i4(UIA_ButtonControlTypeId.0);
    let btn_cond = unsafe {
        automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &v_btn)?
    };

    let v_item = variant_i4(UIA_ListItemControlTypeId.0);
    let item_cond = unsafe {
        automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &v_item)?
    };

    unsafe { automation.CreateOrCondition(&btn_cond, &item_cond) }
}

fn run_query(automation: &IUIAutomation, taskbar_hwnd: usize) -> QueryOutcome {
    let t_total = Instant::now();

    let root = match unsafe { automation.ElementFromHandle(WinHwnd(taskbar_hwnd as *mut _)) } {
        Ok(r) => r,
        Err(e) => {
            return QueryOutcome {
                buttons: Vec::new(),
                find_all_ms: 0.0,
                read_fields_ms: 0.0,
                total_ms: t_total.elapsed().as_secs_f64() * 1000.0,
                error: Some(format!("ElementFromHandle: {e}")),
            };
        }
    };

    let cond = match make_condition(automation) {
        Ok(c) => c,
        Err(e) => {
            return QueryOutcome {
                buttons: Vec::new(),
                find_all_ms: 0.0,
                read_fields_ms: 0.0,
                total_ms: t_total.elapsed().as_secs_f64() * 1000.0,
                error: Some(format!("CreatePropertyCondition: {e}")),
            };
        }
    };

    let t_find = Instant::now();
    let arr = match unsafe { root.FindAll(TreeScope_Descendants, &cond) } {
        Ok(a) => a,
        Err(e) => {
            return QueryOutcome {
                buttons: Vec::new(),
                find_all_ms: t_find.elapsed().as_secs_f64() * 1000.0,
                read_fields_ms: 0.0,
                total_ms: t_total.elapsed().as_secs_f64() * 1000.0,
                error: Some(format!("FindAll: {e}")),
            };
        }
    };
    let find_all_ms = t_find.elapsed().as_secs_f64() * 1000.0;

    let t_read = Instant::now();
    let mut buttons = Vec::new();
    let length = unsafe { arr.Length() }.unwrap_or(0);
    for i in 0..length {
        let el = match unsafe { arr.GetElement(i) } {
            Ok(e) => e,
            Err(_) => continue,
        };
        let rect = unsafe { el.CurrentBoundingRectangle() }.unwrap_or_default();
        let name = unsafe { el.CurrentName() }
            .map(|b| b.to_string())
            .unwrap_or_default();
        let automation_id = unsafe { el.CurrentAutomationId() }
            .map(|b| b.to_string())
            .unwrap_or_default();
        let class_name = unsafe { el.CurrentClassName() }
            .map(|b| b.to_string())
            .unwrap_or_default();
        let control_type = unsafe { el.CurrentControlType() }
            .map(|c| c.0)
            .unwrap_or(0);
        let is_offscreen = unsafe { el.CurrentIsOffscreen() }
            .map(|b| b.0 != 0)
            .unwrap_or(false);
        buttons.push(ButtonInfo {
            name,
            automation_id,
            class_name,
            control_type,
            is_offscreen,
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        });
    }
    let read_fields_ms = t_read.elapsed().as_secs_f64() * 1000.0;

    QueryOutcome {
        buttons,
        find_all_ms,
        read_fields_ms,
        total_ms: t_total.elapsed().as_secs_f64() * 1000.0,
        error: None,
    }
}

const BROWSER_ALIASES: &[(&str, &[&str])] = &[
    ("chrome", &["chrome", "google chrome"]),
    ("msedge", &["edge", "microsoft edge"]),
    ("firefox", &["firefox"]),
    ("brave", &["brave"]),
    ("opera", &["opera"]),
    ("vivaldi", &["vivaldi"]),
];

const NOISE_WORDS: &[&str] = &[
    "start",
    "search",
    "task view",
    "widgets",
    "开始",
    "搜索",
    "任务视图",
    "小组件",
];

/// Scores one taskbar button against a window title and process stem (P0 2.5 heuristic).
pub fn score_button(button_name: &str, title: &str, proc_stem: &str) -> i32 {
    let n = button_name.to_lowercase();
    let t = title.to_lowercase();
    let p = proc_stem.to_lowercase();
    let mut s: i32 = 0;

    if !t.is_empty() {
        if n == t {
            s += 1000;
        } else if n.contains(&t) || t.contains(&n) {
            s += 500;
        }
    }
    if !p.is_empty() && n.contains(&p) {
        s += 400;
    }
    for (alias, names) in BROWSER_ALIASES {
        if p.contains(alias) && names.iter().any(|x| n.contains(x)) {
            s += 900;
        }
    }
    if !t.is_empty() {
        for w in t.split(|c: char| !c.is_alphanumeric()) {
            if w.len() >= 4 && n.contains(w) {
                s += 50;
            }
        }
    }
    for noise in NOISE_WORDS {
        if n.contains(noise) {
            s -= 500;
        }
    }
    s
}

#[derive(Clone, Debug)]
pub struct Ranked {
    pub best_idx: Option<usize>,
    pub best_score: i32,
    pub second_score: i32,
    pub ambiguous: bool,
}

/// True when the element looks like a taskbar application button (not a tray/start icon).
pub fn is_taskbar_app_button(b: &ButtonInfo) -> bool {
    !b.is_offscreen
        && b.right > b.left
        && b.bottom > b.top
        && (b.class_name.contains("TaskListButtonAutomationPeer")
            || b.automation_id.starts_with("Appid:"))
}

/// Improved scoring (E4 experiment): baseline P0 2.5 score plus a strong
/// AutomationId bonus when the button's AutomationId (e.g. "Appid: <exe path>",
/// "Appid: Microsoft.WindowsNotepad_...!App") contains the process stem.
/// This addresses localized-name mismatches (e.g. Chinese taskbar label vs English exe).
pub fn score_button_improved(b: &ButtonInfo, title: &str, proc_stem: &str) -> i32 {
    let mut s = score_button(&b.name, title, proc_stem);
    let p = proc_stem.to_lowercase();
    let aid = b.automation_id.to_lowercase();
    if !p.is_empty() && !aid.is_empty() && aid.contains(&p) {
        s += 600;
    }
    s
}

/// Picks the best-scoring taskbar application button.
pub fn rank_buttons(buttons: &[ButtonInfo], title: &str, proc_stem: &str, improved: bool) -> Ranked {
    let mut scored: Vec<(usize, i32)> = buttons
        .iter()
        .enumerate()
        .filter(|(_, b)| is_taskbar_app_button(b))
        .map(|(i, b)| {
            let sc = if improved {
                score_button_improved(b, title, proc_stem)
            } else {
                score_button(&b.name, title, proc_stem)
            };
            (i, sc)
        })
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1));

    let best_idx = scored
        .first()
        .and_then(|&(i, sc)| if sc > 0 { Some(i) } else { None });
    let best_score = scored.first().map(|&(_, sc)| sc.max(0)).unwrap_or(0);
    let second_score = scored.get(1).map(|&(_, sc)| sc.max(0)).unwrap_or(0);
    let ambiguous = best_score > 0 && second_score == best_score;

    Ranked {
        best_idx,
        best_score,
        second_score,
        ambiguous,
    }
}

/// Finds the ground-truth taskbar button (independent of the scoring function):
/// 1) button name contains `hint` (test-provided visible/known label);
/// 2) button name contains the window title (case-insensitive);
/// 3) button name contains the process stem.
/// Returns (index, match_kind) where match_kind is "hint" / "title" / "process".
pub fn find_ground_truth(
    buttons: &[ButtonInfo],
    title: &str,
    proc_stem: &str,
    hint: Option<&str>,
) -> Option<(usize, &'static str)> {
    if let Some(h) = hint {
        let hl = h.to_lowercase();
        if !hl.is_empty() {
            if let Some(i) = buttons
                .iter()
                .position(|b| b.name.to_lowercase().contains(&hl))
            {
                return Some((i, "hint"));
            }
        }
    }
    let t = title.to_lowercase();
    if !t.is_empty() {
        if let Some(i) = buttons
            .iter()
            .position(|b| b.name.to_lowercase().contains(&t))
        {
            return Some((i, "title"));
        }
    }
    let p = proc_stem.to_lowercase();
    if !p.is_empty() {
        if let Some(i) = buttons
            .iter()
            .position(|b| b.name.to_lowercase().contains(&p))
        {
            return Some((i, "process"));
        }
    }
    None
}
