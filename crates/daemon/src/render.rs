//! P1 software mesh renderer + layered ghost window (R1-equivalent CPU baseline).
//! The ghost is a WS_EX_LAYERED topmost no-activate popup updated via UpdateLayeredWindow.
#![allow(dead_code)]

use crate::win;
use lumen_geometry::{GeometryF, PointF, warp_grid};
use lumen_protocol::RectI32;
use windows_sys::Win32::Foundation::{CloseHandle, COLORREF, HANDLE, HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HDC,
};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::Threading::{
    CreateWaitableTimerExW, SetEvent, SetWaitableTimer, WaitForSingleObject,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, ShowWindow, UpdateLayeredWindow, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

#[derive(Clone, Debug)]
pub struct FrameSource {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub pixels: Vec<u8>,
    pub rect: RectI32,
}

impl FrameSource {
    pub fn from_snapshot(snap: &crate::capture::Snapshot) -> Self {
        Self {
            width: snap.width,
            height: snap.height,
            stride: snap.stride,
            pixels: snap.pixels.clone(),
            rect: snap.rect,
        }
    }
}

pub struct RenderOptions {
    pub hwnd: HWND,
    pub target_rect: RectI32,
    pub is_restore: bool,
    pub we_cloaked: bool,
    pub duration_ms: f64,
    pub tile_count: usize,
    pub dpi_scale: f32,
    pub monitor_union: RectI32,
    pub restore_transitions: bool,
    pub first_frame_event: Option<HANDLE>,
    pub done_event: Option<HANDLE>,
    pub uncloak_event: Option<HANDLE>,
    pub uncloaked_event: Option<HANDLE>,
}

#[derive(Clone, Debug, Default)]
pub struct RenderMetrics {
    pub canvas_left: i32,
    pub canvas_top: i32,
    pub canvas_w: i32,
    pub canvas_h: i32,
    pub frames_requested: u32,
    pub frames_presented: u32,
    pub degenerate_frames: u32,
    pub setup_ms: f64,
    pub first_frame_ms: f64,
    pub total_ms: f64,
    pub render_ms_p50: f64,
    pub render_ms_p95: f64,
    pub render_ms_max: f64,
    pub interval_ms_p50: f64,
    pub interval_ms_p95: f64,
    pub interval_ms_max: f64,
    pub dropped_frames: u32,
}

fn smoothstep(p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    p * p * (3.0 - 2.0 * p)
}

fn percentile(mut v: Vec<f64>, p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((v.len() - 1) as f64 * p).round() as usize;
    v[idx.min(v.len() - 1)]
}

fn compute_canvas(win_rect: RectI32, target: RectI32, mon_union: RectI32) -> Option<RectI32> {
    let w = GeometryF::from_rect(win_rect);
    let i = GeometryF::from_rect(target);
    let sway = ((w.x - i.x).abs().max((w.x + w.width - i.x - i.width).abs())) / 7.0;
    // The lamp curve's horizontal sway is bounded by sway = |dx| / 7 (see lamp_vertex_macos).
    // Previously we padded by w.width/2 as well, which expanded the canvas to ~full screen width.
    let pad_x = (sway.ceil() as i32) + 2;
    let mut left = win_rect.left.min(target.left) - pad_x;
    let mut right = win_rect.right.max(target.right) + pad_x;
    let mut top = win_rect.top.min(target.top);
    let mut bottom = win_rect.bottom.max(target.bottom);

    let vs = win::virtual_screen_rect();
    left = left.max(mon_union.left).max(vs.left);
    right = right.min(mon_union.right).min(vs.right);
    top = top.max(mon_union.top).max(vs.top);
    bottom = bottom.min(mon_union.bottom).min(vs.bottom);
    // Never clip the window or target column.
    left = left.min(win_rect.left).min(target.left);
    right = right.max(win_rect.right).max(target.right);
    top = top.min(win_rect.top).min(target.top);
    bottom = bottom.max(win_rect.bottom).max(target.bottom);
    if right - left < 2 || bottom - top < 2 {
        return None;
    }
    let r = RectI32::new(left, top, right, bottom);
    if (r.width() as i64) * (r.height() as i64) > lumen_protocol::MAX_SNAPSHOT_PIXELS as i64 {
        return None;
    }
    Some(r)
}

struct HiResTimer(HANDLE);
impl HiResTimer {
    fn new() -> Option<Self> {
        const SYNCHRONIZE: u32 = 0x0010_0000;
        let h = unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                windows_sys::Win32::System::Threading::TIMER_MODIFY_STATE | SYNCHRONIZE,
            )
        };
        if h.is_null() { None } else { Some(Self(h)) }
    }
    fn sleep_ms(&self, ms: f64) {
        if ms <= 0.05 {
            std::thread::yield_now();
            return;
        }
        let due: i64 = -((ms * 10_000.0) as i64);
        unsafe {
            SetWaitableTimer(self.0, &due, 0, None, std::ptr::null(), 0);
            WaitForSingleObject(self.0, 100);
        }
    }
}
impl Drop for HiResTimer {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0); }
    }
}

fn qpc_freq() -> i64 {
    let mut f = 0i64;
    unsafe { QueryPerformanceFrequency(&mut f); }
    if f <= 0 { 10_000_000 } else { f }
}
fn qpc_now() -> i64 {
    let mut t = 0i64;
    unsafe { QueryPerformanceCounter(&mut t); }
    t
}
fn ms_since(start: i64, freq: i64) -> f64 {
    (qpc_now() - start) as f64 * 1000.0 / freq as f64
}

#[inline]
fn edge(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
    (px - ax) * (by - ay) - (py - ay) * (bx - ax)
}

#[allow(clippy::too_many_arguments)]
fn raster_tri(
    src: &[u8],
    sw: i32,
    sh: i32,
    stride: usize,
    dst: &mut [u8],
    cw: i32,
    ch: i32,
    mut p0: (f32, f32),
    mut p1: (f32, f32),
    mut p2: (f32, f32),
    mut uv0: (f32, f32),
    mut uv1: (f32, f32),
    mut uv2: (f32, f32),
) -> bool {
    let mut area = edge(p0.0, p0.1, p1.0, p1.1, p2.0, p2.1);
    if area.abs() < 1.0e-4 {
        return false;
    }
    if area < 0.0 {
        std::mem::swap(&mut p1, &mut p2);
        std::mem::swap(&mut uv1, &mut uv2);
        area = -area;
    }
    let min_x = p0.0.min(p1.0).min(p2.0).floor() as i32;
    let max_x = p0.0.max(p1.0).max(p2.0).ceil() as i32;
    let min_y = p0.1.min(p1.1).min(p2.1).floor() as i32;
    let max_y = p0.1.max(p1.1).max(p2.1).ceil() as i32;
    let x0 = min_x.max(0);
    let x1 = max_x.min(cw - 1);
    let y0 = min_y.max(0);
    let y1 = max_y.min(ch - 1);
    if x0 > x1 || y0 > y1 {
        return false;
    }
    let inv_area = 1.0 / area;
    let mut drew = false;
    for y in y0..=y1 {
        let py = y as f32 + 0.5;
        let row = (y as usize) * (cw as usize) * 4;
        for x in x0..=x1 {
            let px = x as f32 + 0.5;
            let w0 = edge(p1.0, p1.1, p2.0, p2.1, px, py) * inv_area;
            let w1 = edge(p2.0, p2.1, p0.0, p0.1, px, py) * inv_area;
            let w2 = edge(p0.0, p0.1, p1.0, p1.1, px, py) * inv_area;
            if w0 >= -0.0001 && w1 >= -0.0001 && w2 >= -0.0001 {
                let u = w0 * uv0.0 + w1 * uv1.0 + w2 * uv2.0;
                let v = w0 * uv0.1 + w1 * uv1.1 + w2 * uv2.1;
                let sx = (u.floor() as i32).clamp(0, sw - 1);
                let sy = (v.floor() as i32).clamp(0, sh - 1);
                let si = (sy as usize) * stride + (sx as usize) * 4;
                let di = row + (x as usize) * 4;
                dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
                drew = true;
            }
        }
    }
    drew
}

fn render_frame(
    src: &[u8],
    sw: i32,
    sh: i32,
    stride: usize,
    dst: &mut [u8],
    cw: i32,
    ch: i32,
    grid: &[PointF],
    tiles: usize,
    canvas_left: i32,
    canvas_top: i32,
) -> bool {
    dst.fill(0);
    let mut any = false;
    let row = tiles + 1;
    for ty in 0..tiles {
        for tx in 0..tiles {
            let p1 = grid[ty * row + tx];
            let p2 = grid[ty * row + tx + 1];
            let p3 = grid[(ty + 1) * row + tx];
            let p4 = grid[(ty + 1) * row + tx + 1];
            let c1 = (p1.x - canvas_left as f32, p1.y - canvas_top as f32);
            let c2 = (p2.x - canvas_left as f32, p2.y - canvas_top as f32);
            let c3 = (p3.x - canvas_left as f32, p3.y - canvas_top as f32);
            let c4 = (p4.x - canvas_left as f32, p4.y - canvas_top as f32);
            let u0 = (tx as f32) * (sw as f32) / (tiles as f32);
            let u1 = ((tx + 1) as f32) * (sw as f32) / (tiles as f32);
            let v0 = (ty as f32) * (sh as f32) / (tiles as f32);
            let v1 = ((ty + 1) as f32) * (sh as f32) / (tiles as f32);
            if raster_tri(src, sw, sh, stride, dst, cw, ch, c1, c2, c3, (u0, v0), (u1, v0), (u0, v1)) {
                any = true;
            }
            if raster_tri(src, sw, sh, stride, dst, cw, ch, c2, c4, c3, (u1, v0), (u1, v1), (u0, v1)) {
                any = true;
            }
        }
    }
    any
}

/// Runs one ghost animation (minimize: p 0->1, restore: p 1->0).
/// Performs DWM transitions/cloak restoration in teardown for consistency.
pub fn render_genie(source: &FrameSource, opts: &RenderOptions) -> Result<RenderMetrics, String> {
    let freq = qpc_freq();
    let t_setup0 = qpc_now();
    let canvas = compute_canvas(source.rect, opts.target_rect, opts.monitor_union)
        .ok_or_else(|| "compute_canvas failed".to_string())?;
    let cw = canvas.width();
    let ch = canvas.height();
    let tiles = opts.tile_count.clamp(4, 96);
    let sw = source.width as i32;
    let sh = source.height as i32;
    let stride = source.stride as usize;
    if sw <= 0 || sh <= 0 || source.pixels.len() < stride * (sh as usize) {
        return Err("invalid source snapshot".into());
    }

    let mut metrics = RenderMetrics {
        canvas_left: canvas.left,
        canvas_top: canvas.top,
        canvas_w: cw,
        canvas_h: ch,
        ..Default::default()
    };

    let ghost_class = win::to_wide("STATIC");
    let ghost = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            ghost_class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            canvas.left,
            canvas.top,
            cw,
            ch,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if ghost.is_null() {
        return Err(format!("CreateWindowExW ghost failed: {}", std::io::Error::last_os_error()));
    }

    let screen_dc = unsafe { GetDC(std::ptr::null_mut()) };
    let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader.biSize = std::mem::size_of::<windows_sys::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = cw;
    bmi.bmiHeader.biHeight = -ch;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let dib = unsafe { CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0) };
    if screen_dc.is_null() || mem_dc.is_null() || dib.is_null() || bits.is_null() {
        if !dib.is_null() { unsafe { DeleteObject(dib as _); } }
        if !mem_dc.is_null() { unsafe { DeleteDC(mem_dc); } }
        if !screen_dc.is_null() { unsafe { ReleaseDC(std::ptr::null_mut(), screen_dc); } }
        unsafe { DestroyWindow(ghost); }
        return Err("failed to create GDI canvas".into());
    }
    let old_obj = unsafe { SelectObject(mem_dc, dib as _) };
    let dst = unsafe { std::slice::from_raw_parts_mut(bits as *mut u8, (cw as usize) * (ch as usize) * 4) };

    metrics.setup_ms = ms_since(t_setup0, freq);

    let refresh_hz = win::composition_refresh_hz().min(60.0);
    let frame_interval_ms = 1000.0 / refresh_hz.max(30.0);
    let timer = HiResTimer::new();
    let duration = opts.duration_ms.max(50.0);
    let start = qpc_now();
    let mut last_frame_start = start;
    let mut first_frame_at: Option<f64> = None;
    let mut render_times: Vec<f64> = Vec::new();
    let mut intervals: Vec<f64> = Vec::new();
    let mut src_geom = GeometryF::from_rect(source.rect);
    let i_geom = GeometryF::from_rect(opts.target_rect);
    let _ = &mut src_geom;

    let mut frame_idx: u32 = 0;
    loop {
        frame_idx += 1;
        metrics.frames_requested += 1;
        let elapsed = ms_since(start, freq);
        let raw = (elapsed / duration).clamp(0.0, 1.0) as f32;
        let eased = smoothstep(raw);
        let p = if opts.is_restore { 1.0 - eased } else { eased };
        let grid = warp_grid(GeometryF::from_rect(source.rect), i_geom, p, tiles, tiles, false);

        // Degenerate mesh guard (same idea as reference): skip near-collapsed frames.
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for pt in &grid {
            min_x = min_x.min(pt.x); max_x = max_x.max(pt.x);
            min_y = min_y.min(pt.y); max_y = max_y.max(pt.y);
        }
        let degenerate = (max_x - min_x) < 2.0 || (max_y - min_y) < 2.0;

        let rf0 = qpc_now();
        if !degenerate {
            let any = render_frame(
                &source.pixels, sw, sh, stride, dst, cw, ch, &grid, tiles, canvas.left, canvas.top,
            );
            if any {
                let pt_dst = POINT { x: canvas.left, y: canvas.top };
                let size = SIZE { cx: cw, cy: ch };
                let pt_src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let ok = unsafe {
                    UpdateLayeredWindow(
                        ghost,
                        screen_dc,
                        &pt_dst,
                        &size,
                        mem_dc,
                        &pt_src,
                        0 as COLORREF,
                        &blend,
                        ULW_ALPHA,
                    )
                };
                if ok != 0 {
                    if metrics.frames_presented == 0 {
                        unsafe { ShowWindow(ghost, SW_SHOWNOACTIVATE); }
                        unsafe { let _ = DwmFlush(); }
                        let ff = ms_since(t_setup0, freq);
                        first_frame_at = Some(ff);
                        metrics.first_frame_ms = (elapsed + metrics.setup_ms).max(0.0);
                        if let Some(ev) = opts.first_frame_event {
                            unsafe { windows_sys::Win32::System::Threading::SetEvent(ev); }
                        }
                    }
                    metrics.frames_presented += 1;
                }
            }
        } else {
            metrics.degenerate_frames += 1;
        }
        let rf1 = qpc_now();
        render_times.push((rf1 - rf0) as f64 * 1000.0 / freq as f64);
        if frame_idx > 1 {
            intervals.push((rf1 - last_frame_start) as f64 * 1000.0 / freq as f64);
        }
        last_frame_start = rf1;

        if raw >= 1.0 {
            break;
        }
        // Frame pacing: period=max(render, interval) measured from frame start.
        let now = qpc_now();
        let spent = (now - rf0) as f64 * 1000.0 / freq as f64;
        let wait_ms = frame_interval_ms - spent;
        if let Some(t) = &timer {
            t.sleep_ms(wait_ms);
        } else {
            std::thread::sleep(std::time::Duration::from_millis(wait_ms.max(0.0) as u64));
        }
        if frame_idx > 500 {
            break; // safety bound
        }
    }

    metrics.total_ms = ms_since(start, freq);

    // Teardown order: for restore, request the window-owning Hook to uncloak WHILE ghost still covers it,
    // wait for acknowledgement, then destroy ghost, then restore transitions.
    if opts.is_restore && opts.we_cloaked {
        if let Some(ev) = opts.uncloak_event {
            unsafe { SetEvent(ev); }
            if let Some(ack) = opts.uncloaked_event {
                let r = unsafe { WaitForSingleObject(ack, 150) };
                if r != 0 {
                    eprintln!("[render] uncloak ack timeout seq-hwnd=0x{:X}", opts.hwnd as usize);
                }
            }
        } else {
            eprintln!("[render] missing uncloak event hwnd=0x{:X}", opts.hwnd as usize);
        }
    }
    unsafe {
        DestroyWindow(ghost);
    }
    if opts.restore_transitions {
        win::set_transitions_disabled(opts.hwnd, false);
    }
    unsafe {
        SelectObject(mem_dc, old_obj);
        DeleteObject(dib as _);
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
    }

    let intervals_sorted_for_drop = intervals.clone();
    metrics.render_ms_p50 = percentile(render_times.clone(), 0.50);
    metrics.render_ms_p95 = percentile(render_times.clone(), 0.95);
    metrics.render_ms_max = render_times.iter().cloned().fold(0.0_f64, f64::max);
    metrics.interval_ms_p50 = percentile(intervals.clone(), 0.50);
    metrics.interval_ms_p95 = percentile(intervals.clone(), 0.95);
    metrics.interval_ms_max = intervals.iter().cloned().fold(0.0_f64, f64::max);
    let drop_threshold = frame_interval_ms * 1.5;
    metrics.dropped_frames = intervals_sorted_for_drop.iter().filter(|v| **v > drop_threshold).count() as u32;
    let _ = first_frame_at;

    if let Some(ev) = opts.done_event {
        unsafe { windows_sys::Win32::System::Threading::SetEvent(ev); }
    }
    Ok(metrics)
}
