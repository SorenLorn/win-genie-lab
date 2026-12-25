//! Direct (on-demand) UIA COM helpers for P1-E4.1 lifecycle comparison.
//!
//! Plan A creates an IUIAutomation object per query and releases it; these
//! helpers wrap the COM object creation, the button query (same fields as
//! `uia.rs`), and cached-element reads used for invalidation tests.

#![allow(non_snake_case)]

use std::time::Instant;

use windows::Win32::Foundation::HWND as WinHwnd;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::{VARIANT, VARIANT_0_0, VARIANT_0_0_0, VT_I4};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
    TreeScope_Descendants, UIA_ButtonControlTypeId, UIA_ControlTypePropertyId,
    UIA_ListItemControlTypeId,
};

use crate::uia::{ButtonInfo, QueryOutcome};

pub fn create_automation() -> Result<IUIAutomation, String> {
    unsafe {
        match CoCreateInstance::<_, IUIAutomation>(
            &CUIAutomation8,
            None::<&windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER,
        ) {
            Ok(a) => Ok(a),
            Err(e8) => CoCreateInstance::<_, IUIAutomation>(
                &CUIAutomation,
                None::<&windows::core::IUnknown>,
                CLSCTX_INPROC_SERVER,
            )
            .map_err(|e| format!("CUIAutomation8: {e8}; CUIAutomation: {e}")),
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

fn err_outcome(start: Instant, msg: String) -> QueryOutcome {
    QueryOutcome {
        buttons: Vec::new(),
        find_all_ms: 0.0,
        read_fields_ms: 0.0,
        total_ms: start.elapsed().as_secs_f64() * 1000.0,
        error: Some(msg),
    }
}

/// Same query semantics as `uia::run_query`, but on a caller-owned automation object.
pub fn query(automation: &IUIAutomation, taskbar_hwnd: usize) -> QueryOutcome {
    let t_total = Instant::now();
    let root = match unsafe { automation.ElementFromHandle(WinHwnd(taskbar_hwnd as *mut _)) } {
        Ok(r) => r,
        Err(e) => return err_outcome(t_total, format!("ElementFromHandle: {e}")),
    };
    let cond = match make_condition(automation) {
        Ok(c) => c,
        Err(e) => return err_outcome(t_total, format!("CreatePropertyCondition: {e}")),
    };
    let t_find = Instant::now();
    let arr = match unsafe { root.FindAll(TreeScope_Descendants, &cond) } {
        Ok(a) => a,
        Err(e) => {
            let mut o = err_outcome(t_total, format!("FindAll: {e}"));
            o.find_all_ms = t_find.elapsed().as_secs_f64() * 1000.0;
            return o;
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

/// Returns (root, first_button_element) for the given top-level window, if present.
pub fn first_button_elements(
    automation: &IUIAutomation,
    hwnd: usize,
) -> Result<(IUIAutomationElement, Option<IUIAutomationElement>), String> {
    let root = unsafe { automation.ElementFromHandle(WinHwnd(hwnd as *mut _)) }
        .map_err(|e| format!("ElementFromHandle: {e}"))?;
    let cond = make_condition(automation).map_err(|e| format!("condition: {e}"))?;
    let arr = unsafe { root.FindAll(TreeScope_Descendants, &cond) }
        .map_err(|e| format!("FindAll: {e}"))?;
    let n = unsafe { arr.Length() }.unwrap_or(0);
    let first = if n > 0 {
        unsafe { arr.GetElement(0) }.ok()
    } else {
        None
    };
    Ok((root, first))
}

pub fn read_element_name(el: &IUIAutomationElement) -> Result<String, String> {
    unsafe { el.CurrentName() }
        .map(|b| b.to_string())
        .map_err(|e| format!("{e}"))
}

pub fn read_element_rect(
    el: &IUIAutomationElement,
) -> Result<(i32, i32, i32, i32), String> {
    unsafe { el.CurrentBoundingRectangle() }
        .map(|r| (r.left, r.top, r.right, r.bottom))
        .map_err(|e| format!("{e}"))
}
