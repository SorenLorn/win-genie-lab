//! P1 software mesh renderer + layered ghost window (R1-equivalent CPU baseline).
//! The ghost is a WS_EX_LAYERED topmost no-activate popup updated via UpdateLayeredWindow.
#![allow(dead_code)]

use crate::win;
use lumen_geometry::{warp_grid, GeometryF, PointF};
use lumen_protocol::RectI32;
use windows_sys::Win32::Foundation::{CloseHandle, COLORREF, HANDLE, HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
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
    /// Consumes a restore-path captured snapshot, transferring ownership of its pixel buffer
    /// without cloning or reallocating it (P2-C-CPU-2). The `Snapshot` is owned exclusively by
    /// the single daemon worker thread on the restore path, so moving `pixels` is safe and
    /// avoids a full-window allocation + memcpy; all snapshot metadata is copied by value.
    pub fn from_snapshot(snap: crate::capture::Snapshot) -> Self {
        Self {
            width: snap.width,
            height: snap.height,
            stride: snap.stride,
            pixels: snap.pixels,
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
    // ---- C1-A corrected timing breakdown (backward-compatible additions) ----
    /// Number of steady-state normal frames included in the `steady_*` statistics
    /// (excludes the first presented frame and all degenerate frames).
    pub steady_frames: u32,
    /// First presented frame breakdown (ms, QPC monotonic).
    pub first_frame_raster_ms: f64,
    pub first_frame_submit_ms: f64,
    pub first_frame_dwmflush_ms: f64,
    pub first_frame_total_ms: f64,
    /// Steady-state normal frames: CPU raster time (`render_frame`, incl. full clear).
    pub steady_raster_ms_p50: f64,
    pub steady_raster_ms_p95: f64,
    pub steady_raster_ms_max: f64,
    /// Steady-state normal frames: `UpdateLayeredWindow` call duration only
    /// (does NOT include DWM composition or screen presentation latency).
    pub steady_submit_ms_p50: f64,
    pub steady_submit_ms_p95: f64,
    pub steady_submit_ms_max: f64,
    /// Steady-state normal frames: whole frame from before `warp_grid` to after submit.
    pub steady_frame_total_ms_p50: f64,
    pub steady_frame_total_ms_p95: f64,
    pub steady_frame_total_ms_max: f64,
    /// Intervals between consecutive presented normal frames (steady-state only).
    pub steady_interval_ms_p50: f64,
    pub steady_interval_ms_p95: f64,
    pub steady_interval_ms_max: f64,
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

fn percentile_sorted(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let idx = ((v.len() - 1) as f64 * p).round() as usize;
    v[idx.min(v.len() - 1)]
}

/// Sorts in place once and returns (p50, p95, max). No per-frame allocation; called once at teardown.
fn summarize_in_place(v: &mut [f64]) -> (f64, f64, f64) {
    if v.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    (
        percentile_sorted(v, 0.50),
        percentile_sorted(v, 0.95),
        v[v.len() - 1],
    )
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
        if h.is_null() {
            None
        } else {
            Some(Self(h))
        }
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
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn qpc_freq() -> i64 {
    let mut f = 0i64;
    unsafe {
        QueryPerformanceFrequency(&mut f);
    }
    if f <= 0 {
        10_000_000
    } else {
        f
    }
}
fn qpc_now() -> i64 {
    let mut t = 0i64;
    unsafe {
        QueryPerformanceCounter(&mut t);
    }
    t
}
fn ms_since(start: i64, freq: i64) -> f64 {
    (qpc_now() - start) as f64 * 1000.0 / freq as f64
}

type BBox = (i32, i32, i32, i32);

#[inline]
fn edge(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
    (px - ax) * (by - ay) - (py - ay) * (bx - ax)
}

/// Copies one 4-byte BGRA pixel through a native-endian aligned `u32` load/store.
///
/// # Safety
///
/// Validated by `raster_tri` before entering the aligned branch:
/// - `src` and `dst` are distinct allocations/slices (Rust's aliasing rules on the
///   `&[u8]` / `&mut [u8]` parameters already forbid overlap).
/// - Both pointers are 4-byte aligned (base pointer alignment, stride and x/y offsets
///   are all multiples of 4) and the 4-byte accesses are in bounds.
/// - Reading and writing with the same native endianness preserves byte order exactly,
///   so the BGRA byte layout is unchanged.
#[inline]
unsafe fn copy_pixel_u32(src: *const u8, dst: *mut u8) {
    let v = std::ptr::read(src as *const u32);
    std::ptr::write(dst as *mut u32, v);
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
    p0: (f32, f32),
    mut p1: (f32, f32),
    mut p2: (f32, f32),
    uv0: (f32, f32),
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
    // Edge coefficients: precomputed once per triangle instead of per pixel. The arithmetic
    // order matches `edge()` exactly: `(px - ax) * (by - ay) - (py - ay) * (bx - ax)`. The
    // `(py - ay) * (bx - ax)` term is invariant across the inner x loop and is hoisted per row.
    let dx0 = p2.0 - p1.0;
    let dy0 = p2.1 - p1.1;
    let dx1 = p0.0 - p2.0;
    let dy1 = p0.1 - p2.1;
    let dx2 = p1.0 - p0.0;
    let dy2 = p1.1 - p0.1;
    // Validate the aligned u32 fast path once per triangle. All offsets into the pixel
    // buffers are multiples of 4 when `stride` is a multiple of 4, so a 4-byte aligned base
    // pointer guarantees aligned 4-byte accesses. Anything unexpected falls back to the
    // original bounds-checked byte copy.
    let src_bytes = stride.checked_mul(sh.max(0) as usize);
    let dst_bytes = (cw.max(0) as usize)
        .checked_mul(ch.max(0) as usize)
        .and_then(|n| n.checked_mul(4));
    let aligned_u32 = sw > 0
        && sh > 0
        && cw > 0
        && ch > 0
        && stride >= (sw as usize) * 4
        && stride.is_multiple_of(4)
        && src_bytes.is_some_and(|n| src.len() >= n)
        && dst_bytes.is_some_and(|n| dst.len() >= n)
        && (src.as_ptr() as usize).is_multiple_of(4)
        && (dst.as_ptr() as usize).is_multiple_of(4);
    let mut drew = false;
    if aligned_u32 {
        let src_ptr = src.as_ptr();
        let dst_ptr = dst.as_mut_ptr();
        for y in y0..=y1 {
            let py = y as f32 + 0.5;
            let row0 = (py - p1.1) * dx0;
            let row1 = (py - p2.1) * dx1;
            let row2 = (py - p0.1) * dx2;
            let row = (y as usize) * (cw as usize) * 4;
            for x in x0..=x1 {
                let px = x as f32 + 0.5;
                let w0 = ((px - p1.0) * dy0 - row0) * inv_area;
                let w1 = ((px - p2.0) * dy1 - row1) * inv_area;
                let w2 = ((px - p0.0) * dy2 - row2) * inv_area;
                if w0 >= -0.0001 && w1 >= -0.0001 && w2 >= -0.0001 {
                    let u = w0 * uv0.0 + w1 * uv1.0 + w2 * uv2.0;
                    let v = w0 * uv0.1 + w1 * uv1.1 + w2 * uv2.1;
                    let sx = (u.floor() as i32).clamp(0, sw - 1);
                    let sy = (v.floor() as i32).clamp(0, sh - 1);
                    let si = (sy as usize) * stride + (sx as usize) * 4;
                    let di = row + (x as usize) * 4;
                    // SAFETY: checked above: both base pointers are 4-byte aligned, stride and
                    // all pixel offsets are multiples of 4, and the slice length checks plus
                    // sx/sy/x/y clamping guarantee `si + 4 <= src.len()` and `di + 4 <= dst.len()`.
                    // `src` and `dst` come from distinct `&[u8]` / `&mut [u8]` parameters.
                    unsafe {
                        copy_pixel_u32(src_ptr.add(si), dst_ptr.add(di));
                    }
                    drew = true;
                }
            }
        }
    } else {
        for y in y0..=y1 {
            let py = y as f32 + 0.5;
            let row0 = (py - p1.1) * dx0;
            let row1 = (py - p2.1) * dx1;
            let row2 = (py - p0.1) * dx2;
            let row = (y as usize) * (cw as usize) * 4;
            for x in x0..=x1 {
                let px = x as f32 + 0.5;
                let w0 = ((px - p1.0) * dy0 - row0) * inv_area;
                let w1 = ((px - p2.0) * dy1 - row1) * inv_area;
                let w2 = ((px - p0.0) * dy2 - row2) * inv_area;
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
    }
    drew
}

/// Bounding box (inclusive, canvas-local pixels) covered by all grid vertices, clipped to the
/// canvas. Returns `None` when the grid is empty, non-finite, or entirely outside the canvas.
fn grid_canvas_bbox(
    grid: &[PointF],
    canvas_left: i32,
    canvas_top: i32,
    cw: i32,
    ch: i32,
) -> Option<BBox> {
    if grid.is_empty() || cw <= 0 || ch <= 0 {
        return None;
    }
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for p in grid {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    if !min_x.is_finite() || !max_x.is_finite() || !min_y.is_finite() || !max_y.is_finite() {
        return None;
    }
    let x0 = ((min_x - canvas_left as f32).floor() as i32).max(0);
    let x1 = ((max_x - canvas_left as f32).ceil() as i32).min(cw - 1);
    let y0 = ((min_y - canvas_top as f32).floor() as i32).max(0);
    let y1 = ((max_y - canvas_top as f32).ceil() as i32).min(ch - 1);
    if x0 > x1 || y0 > y1 {
        None
    } else {
        Some((x0, y0, x1, y1))
    }
}

fn union_bbox(a: Option<BBox>, b: Option<BBox>) -> Option<BBox> {
    match (a, b) {
        (Some((ax0, ay0, ax1, ay1)), Some((bx0, by0, bx1, by1))) => {
            Some((ax0.min(bx0), ay0.min(by0), ax1.max(bx1), ay1.max(by1)))
        }
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

fn clear_bbox(dst: &mut [u8], cw: i32, ch: i32, bbox: BBox) {
    let (x0, y0, x1, y1) = bbox;
    if x0 > x1 || y0 > y1 || cw <= 0 || ch <= 0 {
        return;
    }
    let row_bytes = cw as usize * 4;
    let a = x0 as usize * 4;
    let b = (x1 as usize + 1) * 4;
    for y in y0..=y1 {
        let off = y as usize * row_bytes;
        dst[off + a..off + b].fill(0);
    }
}

/// Renders one frame into `dst` using a bounded clear instead of a full-canvas clear.
///
/// `prev_bbox` is the grid bounding box returned by the previous rendered frame (`None` means
/// clear the whole canvas, which is also safe for the first frame). The cleared region is the
/// union of the previous and current grid bounding boxes. Every pixel that could contain stale
/// data from an earlier frame lies inside `prev_bbox` (all triangles are bounded by grid
/// vertices), and every pixel the current frame can write lies inside the current bbox; pixels
/// outside the union have never been drawn since the last full clear and stay zero.
#[allow(clippy::too_many_arguments)]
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
    prev_bbox: Option<BBox>,
) -> (bool, Option<BBox>) {
    let cur_bbox = grid_canvas_bbox(grid, canvas_left, canvas_top, cw, ch);
    match prev_bbox {
        None => dst.fill(0),
        Some(_) => {
            if let Some(clear) = union_bbox(prev_bbox, cur_bbox) {
                clear_bbox(dst, cw, ch, clear);
            }
        }
    }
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
            if raster_tri(
                src,
                sw,
                sh,
                stride,
                dst,
                cw,
                ch,
                c1,
                c2,
                c3,
                (u0, v0),
                (u1, v0),
                (u0, v1),
            ) {
                any = true;
            }
            if raster_tri(
                src,
                sw,
                sh,
                stride,
                dst,
                cw,
                ch,
                c2,
                c4,
                c3,
                (u1, v0),
                (u1, v1),
                (u0, v1),
            ) {
                any = true;
            }
        }
    }
    (any, cur_bbox)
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
        return Err(format!(
            "CreateWindowExW ghost failed: {}",
            std::io::Error::last_os_error()
        ));
    }

    let screen_dc = unsafe { GetDC(std::ptr::null_mut()) };
    let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader.biSize =
        std::mem::size_of::<windows_sys::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = cw;
    bmi.bmiHeader.biHeight = -ch;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let dib = unsafe {
        CreateDIBSection(
            screen_dc,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        )
    };
    if screen_dc.is_null() || mem_dc.is_null() || dib.is_null() || bits.is_null() {
        if !dib.is_null() {
            unsafe {
                DeleteObject(dib as _);
            }
        }
        if !mem_dc.is_null() {
            unsafe {
                DeleteDC(mem_dc);
            }
        }
        if !screen_dc.is_null() {
            unsafe {
                ReleaseDC(std::ptr::null_mut(), screen_dc);
            }
        }
        unsafe {
            DestroyWindow(ghost);
        }
        return Err("failed to create GDI canvas".into());
    }
    let old_obj = unsafe { SelectObject(mem_dc, dib as _) };
    let dst = unsafe {
        std::slice::from_raw_parts_mut(bits as *mut u8, (cw as usize) * (ch as usize) * 4)
    };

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
    // C1-A steady-state samples: preallocated (no per-frame allocation) and kept separate from
    // degenerate frames / the first presented frame so they cannot pollute steady percentiles.
    let mut steady_raster: Vec<f64> = Vec::with_capacity(512);
    let mut steady_submit: Vec<f64> = Vec::with_capacity(512);
    let mut steady_total: Vec<f64> = Vec::with_capacity(512);
    let mut steady_intervals: Vec<f64> = Vec::with_capacity(512);
    let mut prev_frame_end: Option<i64> = None;
    let mut prev_was_presented = false;
    let mut src_geom = GeometryF::from_rect(source.rect);
    let i_geom = GeometryF::from_rect(opts.target_rect);
    let _ = &mut src_geom;

    let mut frame_idx: u32 = 0;
    // Grid bbox of the previous rendered frame; `None` forces a full clear (first frame, or
    // after a frame whose grid bbox was empty). Degenerate frames are skipped below and leave
    // this untouched so the next rendered frame still clears the previous drawn region.
    let mut prev_bbox: Option<BBox> = None;
    loop {
        frame_idx += 1;
        metrics.frames_requested += 1;
        let frame_start = qpc_now();
        let elapsed = ms_since(start, freq);
        let raw = (elapsed / duration).clamp(0.0, 1.0) as f32;
        let eased = smoothstep(raw);
        let p = if opts.is_restore { 1.0 - eased } else { eased };
        let grid = warp_grid(
            GeometryF::from_rect(source.rect),
            i_geom,
            p,
            tiles,
            tiles,
            false,
        );

        // Degenerate mesh guard (same idea as reference): skip near-collapsed frames.
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for pt in &grid {
            min_x = min_x.min(pt.x);
            max_x = max_x.max(pt.x);
            min_y = min_y.min(pt.y);
            max_y = max_y.max(pt.y);
        }
        let degenerate = (max_x - min_x) < 2.0 || (max_y - min_y) < 2.0;

        // Existing `render_ms` timing window (kept unchanged for backward compatibility):
        // rf0 is after grid/degenerate check, rf1 is after submit (and, on the first presented
        // frame, after ShowWindow + DwmFlush + SetEvent).
        let rf0 = qpc_now();
        let mut raster_end = rf0;
        let mut submit_end = rf0;
        let mut presented_this_frame = false;
        let mut first_this_frame = false;
        if !degenerate {
            let (any, cur_bbox) = render_frame(
                &source.pixels,
                sw,
                sh,
                stride,
                dst,
                cw,
                ch,
                &grid,
                tiles,
                canvas.left,
                canvas.top,
                prev_bbox,
            );
            prev_bbox = cur_bbox;
            raster_end = qpc_now();
            if any {
                let pt_dst = POINT {
                    x: canvas.left,
                    y: canvas.top,
                };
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
                submit_end = qpc_now();
                if ok != 0 {
                    if metrics.frames_presented == 0 {
                        unsafe {
                            ShowWindow(ghost, SW_SHOWNOACTIVATE);
                        }
                        let df0 = qpc_now();
                        unsafe {
                            let _ = DwmFlush();
                        }
                        let df1 = qpc_now();
                        let ff = ms_since(t_setup0, freq);
                        first_frame_at = Some(ff);
                        metrics.first_frame_ms = (elapsed + metrics.setup_ms).max(0.0);
                        metrics.first_frame_raster_ms =
                            (raster_end - rf0) as f64 * 1000.0 / freq as f64;
                        metrics.first_frame_submit_ms =
                            (submit_end - raster_end) as f64 * 1000.0 / freq as f64;
                        metrics.first_frame_dwmflush_ms = (df1 - df0) as f64 * 1000.0 / freq as f64;
                        if let Some(ev) = opts.first_frame_event {
                            unsafe {
                                windows_sys::Win32::System::Threading::SetEvent(ev);
                            }
                        }
                        first_this_frame = true;
                    }
                    metrics.frames_presented += 1;
                    presented_this_frame = true;
                }
            }
        } else {
            metrics.degenerate_frames += 1;
        }
        let rf1 = qpc_now();
        let frame_total_ms = (rf1 - frame_start) as f64 * 1000.0 / freq as f64;
        let raster_ms = (raster_end - rf0) as f64 * 1000.0 / freq as f64;
        let submit_ms = (submit_end - raster_end) as f64 * 1000.0 / freq as f64;

        render_times.push((rf1 - rf0) as f64 * 1000.0 / freq as f64);
        if frame_idx > 1 {
            intervals.push((rf1 - last_frame_start) as f64 * 1000.0 / freq as f64);
        }
        last_frame_start = rf1;

        // C1-A: first presented frame is reported separately; steady stats include only normal
        // frames after it (degenerate frames are counted, never pushed into steady samples).
        if first_this_frame {
            metrics.first_frame_total_ms = frame_total_ms;
        }
        let is_steady = presented_this_frame && !first_this_frame;
        if is_steady {
            steady_raster.push(raster_ms);
            steady_submit.push(submit_ms);
            steady_total.push(frame_total_ms);
            if prev_was_presented {
                if let Some(prev_end) = prev_frame_end {
                    steady_intervals.push((rf1 - prev_end) as f64 * 1000.0 / freq as f64);
                }
            }
        }
        prev_was_presented = presented_this_frame;
        prev_frame_end = Some(rf1);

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
            unsafe {
                SetEvent(ev);
            }
            if let Some(ack) = opts.uncloaked_event {
                let r = unsafe { WaitForSingleObject(ack, 150) };
                if r != 0 {
                    eprintln!(
                        "[render] uncloak ack timeout seq-hwnd=0x{:X}",
                        opts.hwnd as usize
                    );
                }
            }
        } else {
            eprintln!(
                "[render] missing uncloak event hwnd=0x{:X}",
                opts.hwnd as usize
            );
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
    metrics.dropped_frames = intervals_sorted_for_drop
        .iter()
        .filter(|v| **v > drop_threshold)
        .count() as u32;
    metrics.steady_frames = steady_total.len() as u32;
    let (p50, p95, max) = summarize_in_place(&mut steady_raster);
    metrics.steady_raster_ms_p50 = p50;
    metrics.steady_raster_ms_p95 = p95;
    metrics.steady_raster_ms_max = max;
    let (p50, p95, max) = summarize_in_place(&mut steady_submit);
    metrics.steady_submit_ms_p50 = p50;
    metrics.steady_submit_ms_p95 = p95;
    metrics.steady_submit_ms_max = max;
    let (p50, p95, max) = summarize_in_place(&mut steady_total);
    metrics.steady_frame_total_ms_p50 = p50;
    metrics.steady_frame_total_ms_p95 = p95;
    metrics.steady_frame_total_ms_max = max;
    let (p50, p95, max) = summarize_in_place(&mut steady_intervals);
    metrics.steady_interval_ms_p50 = p50;
    metrics.steady_interval_ms_p95 = p95;
    metrics.steady_interval_ms_max = max;
    let _ = first_frame_at;

    if let Some(ev) = opts.done_event {
        unsafe {
            windows_sys::Win32::System::Threading::SetEvent(ev);
        }
    }
    Ok(metrics)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test case tuple: `(p0, p1, p2, uv0, uv1, uv2)` for the rasterizer oracle.
    type RasterCase = (
        (f32, f32),
        (f32, f32),
        (f32, f32),
        (f32, f32),
        (f32, f32),
        (f32, f32),
    );

    // Exact copy of the pre-optimization rasterizer used as the byte-for-byte oracle.
    #[inline]
    fn edge_ref(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
        (px - ax) * (by - ay) - (py - ay) * (bx - ax)
    }

    #[allow(clippy::too_many_arguments)]
    fn raster_tri_ref(
        src: &[u8],
        sw: i32,
        sh: i32,
        stride: usize,
        dst: &mut [u8],
        cw: i32,
        ch: i32,
        p0: (f32, f32),
        mut p1: (f32, f32),
        mut p2: (f32, f32),
        uv0: (f32, f32),
        mut uv1: (f32, f32),
        mut uv2: (f32, f32),
    ) -> bool {
        let mut area = edge_ref(p0.0, p0.1, p1.0, p1.1, p2.0, p2.1);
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
                let w0 = edge_ref(p1.0, p1.1, p2.0, p2.1, px, py) * inv_area;
                let w1 = edge_ref(p2.0, p2.1, p0.0, p0.1, px, py) * inv_area;
                let w2 = edge_ref(p0.0, p0.1, p1.0, p1.1, px, py) * inv_area;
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

    #[allow(clippy::too_many_arguments)]
    fn render_frame_ref(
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
                if raster_tri_ref(
                    src,
                    sw,
                    sh,
                    stride,
                    dst,
                    cw,
                    ch,
                    c1,
                    c2,
                    c3,
                    (u0, v0),
                    (u1, v0),
                    (u0, v1),
                ) {
                    any = true;
                }
                if raster_tri_ref(
                    src,
                    sw,
                    sh,
                    stride,
                    dst,
                    cw,
                    ch,
                    c2,
                    c4,
                    c3,
                    (u1, v0),
                    (u1, v1),
                    (u0, v1),
                ) {
                    any = true;
                }
            }
        }
        any
    }

    fn make_test_image(sw: usize, sh: usize) -> Vec<u8> {
        let mut img = vec![0u8; sw * sh * 4];
        for y in 0..sh {
            for x in 0..sw {
                let i = (y * sw + x) * 4;
                // BGRA bytes; include fully transparent (A=0) and semi-transparent pixels with
                // non-zero RGB so raw byte preservation is exercised.
                img[i] = ((x * 7 + y * 3) & 0xFF) as u8;
                img[i + 1] = ((x * 5 + y * 11) & 0xFF) as u8;
                img[i + 2] = ((x * 13 + y * 17) & 0xFF) as u8;
                img[i + 3] = match (x + y) % 5 {
                    0 => 0,
                    1 => 128,
                    2 => 255,
                    3 => 0,
                    _ => (x * 3 + y) as u8,
                };
            }
        }
        img
    }

    fn animation_grids(
        source: RectI32,
        target: RectI32,
        tiles: usize,
        frames: usize,
        restore: bool,
    ) -> Vec<Vec<PointF>> {
        let w = GeometryF::from_rect(source);
        let i = GeometryF::from_rect(target);
        (0..frames)
            .map(|k| {
                let raw = k as f32 / (frames - 1) as f32;
                let eased = smoothstep(raw);
                let p = if restore { 1.0 - eased } else { eased };
                warp_grid(w, i, p, tiles, tiles, false)
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn assert_sequences_identical(
        sw: i32,
        sh: i32,
        src: &[u8],
        stride: usize,
        cw: i32,
        ch: i32,
        grids: &[Vec<PointF>],
        tiles: usize,
        canvas_left: i32,
        canvas_top: i32,
        skip_flags: &[bool],
    ) -> usize {
        let bytes = (cw as usize) * (ch as usize) * 4;
        // Start with non-zero sentinel bytes to prove the first frame's full clear (and later
        // bounded clears) never leave stale data anywhere.
        let mut dst_ref = vec![0xCCu8; bytes];
        let mut dst_opt = vec![0xCCu8; bytes];
        let mut prev_bbox: Option<BBox> = None;
        let mut rendered = 0usize;
        for (idx, grid) in grids.iter().enumerate() {
            if skip_flags.get(idx).copied().unwrap_or(false) {
                // Mirrors render_genie: degenerate frames skip render_frame and leave dst and
                // prev_bbox untouched.
                continue;
            }
            let any_ref = render_frame_ref(
                src,
                sw,
                sh,
                stride,
                &mut dst_ref,
                cw,
                ch,
                grid,
                tiles,
                canvas_left,
                canvas_top,
            );
            let (any_opt, bbox) = render_frame(
                src,
                sw,
                sh,
                stride,
                &mut dst_opt,
                cw,
                ch,
                grid,
                tiles,
                canvas_left,
                canvas_top,
                prev_bbox,
            );
            prev_bbox = bbox;
            assert_eq!(any_ref, any_opt, "frame {idx}: any mismatch");
            if let Some((x0, y0, x1, y1)) = bbox {
                assert!(
                    x0 >= 0 && y0 >= 0 && x1 < cw && y1 < ch && x0 <= x1 && y0 <= y1,
                    "frame {idx}: bbox out of bounds {bbox:?}"
                );
            }
            assert_eq!(dst_ref, dst_opt, "frame {idx}: byte mismatch");
            rendered += 1;
        }
        rendered
    }

    #[test]
    fn raster_edge_precompute_matches_reference_all_cases() {
        let sw = 40usize;
        let sh = 30usize;
        let src = make_test_image(sw, sh);
        let stride = sw * 4;
        let cw = 64i32;
        let ch = 48i32;
        let bytes = (cw as usize) * (ch as usize) * 4;
        let cases: &[RasterCase] = &[
            // Normal interior triangle (positive winding).
            (
                (5.2, 4.7),
                (50.8, 8.1),
                (22.4, 41.9),
                (0.0, 0.0),
                (39.0, 0.0),
                (0.0, 29.0),
            ),
            // Negative winding (must swap p1/p2 and uv1/uv2 identically).
            (
                (5.2, 4.7),
                (22.4, 41.9),
                (50.8, 8.1),
                (0.0, 0.0),
                (0.0, 29.0),
                (39.0, 0.0),
            ),
            // Partially clipped on every side.
            (
                (-20.5, -13.25),
                (70.75, -4.5),
                (33.1, 60.3),
                (-5.0, -7.0),
                (100.0, 10.0),
                (15.0, 80.0),
            ),
            // Fully outside the canvas.
            (
                (-80.0, -60.0),
                (-10.0, -30.0),
                (-40.0, -5.0),
                (0.0, 0.0),
                (10.0, 0.0),
                (0.0, 10.0),
            ),
            // Completely off the right/bottom.
            (
                (100.0, 90.0),
                (160.0, 95.0),
                (120.0, 150.0),
                (0.0, 0.0),
                (10.0, 0.0),
                (0.0, 10.0),
            ),
            // Zero/near-zero area (< 1e-4) must return false without writes.
            (
                (10.0, 10.0),
                (20.0, 10.0),
                (30.0, 10.0),
                (0.0, 0.0),
                (5.0, 0.0),
                (0.0, 5.0),
            ),
            // Tiny but non-degenerate triangle with fractional vertices.
            (
                (10.25, 10.25),
                (10.75, 10.25),
                (10.25, 10.75),
                (0.0, 0.0),
                (1.0, 0.0),
                (0.0, 1.0),
            ),
            // UVs far outside the source: clamping must match exactly.
            (
                (2.0, 2.0),
                (60.0, 5.0),
                (30.0, 45.0),
                (-100.0, -100.0),
                (500.0, -20.0),
                (20.0, 900.0),
            ),
        ];
        for (ci, &(p0, p1, p2, uv0, uv1, uv2)) in cases.iter().enumerate() {
            let mut ref_buf = vec![0xA5u8; bytes];
            let mut opt_buf = vec![0xA5u8; bytes];
            let drew_ref = raster_tri_ref(
                &src,
                sw as i32,
                sh as i32,
                stride,
                &mut ref_buf,
                cw,
                ch,
                p0,
                p1,
                p2,
                uv0,
                uv1,
                uv2,
            );
            let drew_opt = raster_tri(
                &src,
                sw as i32,
                sh as i32,
                stride,
                &mut opt_buf,
                cw,
                ch,
                p0,
                p1,
                p2,
                uv0,
                uv1,
                uv2,
            );
            assert_eq!(drew_ref, drew_opt, "case {ci} drew mismatch");
            assert_eq!(ref_buf, opt_buf, "case {ci} byte mismatch");
        }

        // Same cases through deliberately misaligned slices: the aligned-u32 fast path must be
        // declined and the original byte-copy fallback must still be byte-identical.
        let mut src_mis = vec![0u8; src.len() + 4];
        src_mis[1..1 + src.len()].copy_from_slice(&src);
        let mut ref_mis = vec![0xA5u8; bytes + 4];
        let mut opt_mis = vec![0xA5u8; bytes + 4];
        let p0 = (5.2, 4.7);
        let p1 = (50.8, 8.1);
        let p2 = (22.4, 41.9);
        let uv0 = (0.0, 0.0);
        let uv1 = (39.0, 0.0);
        let uv2 = (0.0, 29.0);
        let drew_ref = raster_tri_ref(
            &src_mis[1..1 + src.len()],
            sw as i32,
            sh as i32,
            stride,
            &mut ref_mis[1..1 + bytes],
            cw,
            ch,
            p0,
            p1,
            p2,
            uv0,
            uv1,
            uv2,
        );
        let drew_opt = raster_tri(
            &src_mis[1..1 + src.len()],
            sw as i32,
            sh as i32,
            stride,
            &mut opt_mis[1..1 + bytes],
            cw,
            ch,
            p0,
            p1,
            p2,
            uv0,
            uv1,
            uv2,
        );
        assert_eq!(drew_ref, drew_opt);
        assert_eq!(ref_mis, opt_mis);
    }

    #[test]
    fn render_sequences_byte_identical_to_full_clear_reference() {
        let sw = 160usize;
        let sh = 120usize;
        let src = make_test_image(sw, sh);
        let stride = sw * 4;
        let source = RectI32::new(100, 100, 100 + sw as i32, 100 + sh as i32);
        let target = RectI32::new(40, 320, 140, 360);
        let tiles = 8usize;
        let frames = 16usize;
        let (cl, ct, cw, ch) = (20i32, 80i32, 260i32, 300i32);

        // Minimize (shrinking), restore (expanding), repeated cycle (arbitrary jump from end of
        // restore back to start of minimize), with a simulated degenerate skip in the middle.
        let minim = animation_grids(source, target, tiles, frames, false);
        let rest = animation_grids(source, target, tiles, frames, true);
        let mut all = Vec::new();
        all.extend(minim.iter().cloned());
        all.extend(rest.iter().cloned());
        all.extend(minim.iter().cloned());
        all.extend(rest.iter().cloned());
        let mut skips = vec![false; all.len()];
        skips[frames + frames / 2] = true;
        let rendered = assert_sequences_identical(
            sw as i32, sh as i32, &src, stride, cw, ch, &all, tiles, cl, ct, &skips,
        );
        assert_eq!(rendered, all.len() - 1);

        // Clipped canvas: grid extends past every canvas edge; bbox must clamp and remain exact.
        let minim_c = animation_grids(source, target, tiles, frames, false);
        let mut rest_c = animation_grids(source, target, tiles, frames, true);
        let mut clipped = minim_c;
        clipped.append(&mut rest_c);
        let small = assert_sequences_identical(
            sw as i32,
            sh as i32,
            &src,
            stride,
            100,
            70,
            &clipped,
            tiles,
            120,
            130,
            &[],
        );
        assert_eq!(small, clipped.len());
    }

    #[test]
    fn empty_and_degenerate_bbox_reset_handles_stale_pixels() {
        let sw = 96usize;
        let sh = 64usize;
        let src = make_test_image(sw, sh);
        let stride = sw * 4;
        let source = RectI32::new(100, 100, 100 + sw as i32, 100 + sh as i32);
        let target = RectI32::new(40, 320, 140, 360);
        let tiles = 6usize;
        let (cl, ct, cw, ch) = (20i32, 80i32, 240i32, 280i32);
        let normal = warp_grid(
            GeometryF::from_rect(source),
            GeometryF::from_rect(target),
            0.35,
            tiles,
            tiles,
            false,
        );
        // Grid entirely outside the canvas (empty bbox).
        let far_source = RectI32::new(2000, 2000, 2000 + sw as i32, 2000 + sh as i32);
        let far_target = RectI32::new(2500, 2500, 2600, 2540);
        let far = warp_grid(
            GeometryF::from_rect(far_source),
            GeometryF::from_rect(far_target),
            0.4,
            tiles,
            tiles,
            false,
        );
        // Valid grid bbox but all triangles have zero area (near-collapsed grid).
        let point = warp_grid(
            GeometryF::from_rect(source),
            GeometryF::from_rect(target),
            0.0,
            tiles,
            tiles,
            false,
        )[0];
        let collapsed = vec![point; (tiles + 1) * (tiles + 1)];
        // Another normal frame at a very different part of the warp to catch stale pixels.
        let normal2 = warp_grid(
            GeometryF::from_rect(source),
            GeometryF::from_rect(target),
            0.9,
            tiles,
            tiles,
            false,
        );
        let grids = vec![
            normal.clone(),
            collapsed.clone(),
            far.clone(),
            normal2.clone(),
            normal.clone(),
        ];
        let rendered = assert_sequences_identical(
            sw as i32,
            sh as i32,
            &src,
            stride,
            cw,
            ch,
            &grids,
            tiles,
            cl,
            ct,
            &[],
        );
        assert_eq!(rendered, grids.len());

        // Empty bbox as the very first frame must full-clear a non-zero sentinel buffer.
        let first_far = vec![far.clone()];
        assert_sequences_identical(
            sw as i32,
            sh as i32,
            &src,
            stride,
            cw,
            ch,
            &first_far,
            tiles,
            cl,
            ct,
            &[],
        );

        // Empty grid slice (tiles=0) behaves like the full-clear reference.
        let empty_grid: Vec<PointF> = Vec::new();
        assert_sequences_identical(
            sw as i32,
            sh as i32,
            &src,
            stride,
            32,
            24,
            &[empty_grid],
            0,
            0,
            0,
            &[],
        );
    }

    #[test]
    fn transparent_alpha_bytes_are_preserved_exactly() {
        let sw = 2usize;
        let sh = 2usize;
        // Pixel (0,0) is fully transparent (A=0) with non-zero RGB; others have varied alpha.
        let src: Vec<u8> = vec![
            0x11, 0x22, 0x33, 0x00, 0x44, 0x55, 0x66, 0xFF, 0x77, 0x88, 0x99, 0x80, 0xAA, 0xBB,
            0xCC, 0x7F,
        ];
        let stride = sw * 4;
        let cw = 16i32;
        let ch = 16i32;
        let mut dst = vec![0xEEu8; (cw as usize) * (ch as usize) * 4];
        // One tile whose grid covers the canvas: all four source texels are sampled.
        let grid = vec![
            PointF { x: 0.0, y: 0.0 },
            PointF {
                x: cw as f32,
                y: 0.0,
            },
            PointF {
                x: 0.0,
                y: ch as f32,
            },
            PointF {
                x: cw as f32,
                y: ch as f32,
            },
        ];
        let mut ref_dst = dst.clone();
        let any_ref = render_frame_ref(
            &src,
            sw as i32,
            sh as i32,
            stride,
            &mut ref_dst,
            cw,
            ch,
            &grid,
            1,
            0,
            0,
        );
        let (any_opt, bbox) = render_frame(
            &src, sw as i32, sh as i32, stride, &mut dst, cw, ch, &grid, 1, 0, 0, None,
        );
        assert!(any_ref && any_opt);
        assert_eq!(ref_dst, dst);
        assert_eq!(bbox, Some((0, 0, cw - 1, ch - 1))); // clamped to cw-1/ch-1 internally
                                                        // Explicit check that the transparent texel bytes survive unchanged.
        let mut transparent_count = 0usize;
        for px in dst.as_chunks::<4>().0 {
            if *px == [0x11, 0x22, 0x33, 0x00] {
                transparent_count += 1;
            }
        }
        assert!(
            transparent_count > 0,
            "transparent pixel should be copied verbatim"
        );
    }

    #[test]
    fn grid_bbox_and_union_edge_cases() {
        let grid = vec![
            PointF { x: 10.2, y: 20.9 },
            PointF { x: 49.1, y: 21.0 },
            PointF { x: 30.5, y: 59.7 },
        ];
        assert_eq!(
            grid_canvas_bbox(&grid, 0, 0, 100, 100),
            Some((10, 20, 50, 60))
        );
        assert_eq!(
            grid_canvas_bbox(&grid, 20, 30, 100, 100),
            Some((0, 0, 30, 30))
        );
        assert_eq!(grid_canvas_bbox(&grid, 200, 0, 100, 100), None);
        assert_eq!(grid_canvas_bbox(&grid, 0, 200, 100, 100), None);
        assert_eq!(grid_canvas_bbox(&[], 0, 0, 100, 100), None);
        assert_eq!(
            grid_canvas_bbox(
                &[PointF {
                    x: f32::NAN,
                    y: 1.0
                }],
                0,
                0,
                100,
                100
            ),
            None
        );
        assert_eq!(
            union_bbox(Some((1, 2, 3, 4)), Some((0, 3, 5, 2))),
            Some((0, 2, 5, 4))
        );
        assert_eq!(union_bbox(Some((1, 2, 3, 4)), None), Some((1, 2, 3, 4)));
        assert_eq!(union_bbox(None, None), None);

        let mut buf = vec![0xFFu8; 4 * 4 * 4];
        clear_bbox(&mut buf, 4, 4, (1, 1, 2, 2));
        for y in 0..4 {
            for x in 0..4 {
                let idx = (y * 4 + x) * 4;
                let inside = (1..=2).contains(&x) && (1..=2).contains(&y);
                let expected = if inside { 0 } else { 0xFF };
                assert!(
                    buf[idx..idx + 4].iter().all(|&b| b == expected),
                    "pixel ({x},{y})"
                );
            }
        }
    }

    #[test]
    fn from_snapshot_transfers_pixels_without_reallocation() {
        use crate::capture::Snapshot;
        let expected = make_test_image(64, 48);
        let ptr = expected.as_ptr();
        let snap = Snapshot {
            width: 64,
            height: 48,
            stride: 64 * 4,
            pixels: expected,
            rect: RectI32::new(10, 20, 74, 68),
            raw_rect: RectI32::new(12, 22, 72, 66),
            alpha_forced_opaque: false,
            capture_ms: 1.25,
            success: true,
        };
        let fs = FrameSource::from_snapshot(snap);
        assert_eq!(
            fs.pixels.as_ptr(),
            ptr,
            "pixels must be moved, not cloned/reallocated"
        );
        assert_eq!(fs.width, 64);
        assert_eq!(fs.height, 48);
        assert_eq!(fs.stride, 64 * 4);
        assert_eq!(fs.rect, RectI32::new(10, 20, 74, 68));
        assert_eq!(fs.pixels, make_test_image(64, 48));
    }

    // P2-C-CPU-2 controlled handoff comparison at the real restore snapshot size (966x673x4).
    // Run in release only:
    //   cargo test --release -p lumendockd bench_snapshot_handoff_clone_vs_move -- --ignored --nocapture
    #[test]
    #[ignore = "timing benchmark; run with --release --ignored --nocapture"]
    fn bench_snapshot_handoff_clone_vs_move() {
        use crate::capture::Snapshot;
        let width = 966u32;
        let height = 673u32;
        let stride = width * 4;
        let bytes = (width as usize) * (height as usize) * 4;
        let rect = RectI32::new(107, 100, 1073, 773);
        let make_snap = || Snapshot {
            width,
            height,
            stride,
            pixels: vec![0x5Au8; bytes],
            rect,
            raw_rect: rect,
            alpha_forced_opaque: false,
            capture_ms: 0.0,
            success: true,
        };
        let freq = qpc_freq();
        let reps = 40usize;
        // Warm-up both paths.
        for _ in 0..3 {
            let snap = make_snap();
            let old = FrameSource {
                width: snap.width,
                height: snap.height,
                stride: snap.stride,
                pixels: snap.pixels.clone(),
                rect: snap.rect,
            };
            std::hint::black_box(&old);
            let moved = FrameSource::from_snapshot(make_snap());
            std::hint::black_box(&moved);
        }
        let mut clone_times = Vec::with_capacity(reps);
        let mut move_times = Vec::with_capacity(reps);
        let mut mismatches = 0usize;
        for _ in 0..reps {
            // Old path: captured snapshot stays alive while pixels are cloned into FrameSource.
            let snap = make_snap();
            let t0 = qpc_now();
            let old = FrameSource {
                width: snap.width,
                height: snap.height,
                stride: snap.stride,
                pixels: snap.pixels.clone(),
                rect: snap.rect,
            };
            let t1 = qpc_now();
            std::hint::black_box(&old);
            clone_times.push((t1 - t0) as f64 * 1000.0 / freq as f64);

            // New path: captured snapshot is moved into FrameSource with no allocation/copy.
            let snap2 = make_snap();
            let t2 = qpc_now();
            let moved = FrameSource::from_snapshot(snap2);
            let t3 = qpc_now();
            std::hint::black_box(&moved);
            move_times.push((t3 - t2) as f64 * 1000.0 / freq as f64);

            if old.pixels != moved.pixels {
                mismatches += 1;
            }
            drop(old);
            drop(snap);
            drop(moved);
        }
        let stat = |v: &mut Vec<f64>| -> (f64, f64, f64, f64) {
            let avg = v.iter().sum::<f64>() / v.len() as f64;
            let (p50, p95, max) = summarize_in_place(v);
            (avg, p50, p95, max)
        };
        let (ca, c50, c95, cmax) = stat(&mut clone_times);
        let (ma, m50, m95, mmax) = stat(&mut move_times);
        println!(
            "HANDOFF_JSON {{\"snapshot_bytes\":{},\"reps\":{},\"mismatches\":{},\"clone\":{{\"avg\":{:.4},\"p50\":{:.4},\"p95\":{:.4},\"max\":{:.4}}},\"move\":{{\"avg\":{:.4},\"p50\":{:.4},\"p95\":{:.4},\"max\":{:.4}}}}}",
            bytes, reps, mismatches, ca, c50, c95, cmax, ma, m50, m95, mmax
        );
        assert_eq!(mismatches, 0);
    }

    // Controlled same-input timing comparison of the production `render_frame` against the exact
    // pre-optimization oracle. Run in release only:
    //   cargo test --release -p lumendockd bench_formal_render_frame_before_after -- --ignored --nocapture
    #[test]
    #[ignore = "timing benchmark; run with --release --ignored --nocapture"]
    fn bench_formal_render_frame_before_after() {
        let sw = 480usize;
        let sh = 360usize;
        let src = make_test_image(sw, sh);
        let stride = sw * 4;
        let source = RectI32::new(100, 100, 100 + sw as i32, 100 + sh as i32);
        let target = RectI32::new(40, 700, 180, 750);
        let tiles = 16usize;
        let frames = 24usize;
        let (cl, ct, cw, ch) = (20i32, 80i32, 520i32, 700i32);
        let bytes = (cw as usize) * (ch as usize) * 4;
        let mut grids = animation_grids(source, target, tiles, frames, false);
        grids.extend(animation_grids(source, target, tiles, frames, true));

        let freq = qpc_freq();
        let reps = 5usize;
        let mut ref_times = Vec::with_capacity(grids.len() * reps);
        let mut opt_times = Vec::with_capacity(grids.len() * reps);
        let mut dst_ref = vec![0u8; bytes];
        let mut dst_opt = vec![0u8; bytes];
        let mut mismatches = 0usize;
        // Call through opaque function pointers with black-boxed scalar arguments so the
        // compiler cannot constant-propagate/inline either variant into the benchmark loop
        // (production calls receive runtime geometry).
        type RefFn =
            fn(&[u8], i32, i32, usize, &mut [u8], i32, i32, &[PointF], usize, i32, i32) -> bool;
        type OptFn = fn(
            &[u8],
            i32,
            i32,
            usize,
            &mut [u8],
            i32,
            i32,
            &[PointF],
            usize,
            i32,
            i32,
            Option<BBox>,
        ) -> (bool, Option<BBox>);
        let f_ref: RefFn = std::hint::black_box(render_frame_ref as RefFn);
        let f_opt: OptFn = std::hint::black_box(render_frame as OptFn);
        let (sw, sh, stride, cw, ch, tiles, cl, ct) = (
            std::hint::black_box(sw as i32),
            std::hint::black_box(sh as i32),
            std::hint::black_box(stride),
            std::hint::black_box(cw),
            std::hint::black_box(ch),
            std::hint::black_box(tiles),
            std::hint::black_box(cl),
            std::hint::black_box(ct),
        );

        // Warm-up + byte verification pass.
        {
            let mut prev_bbox = None;
            for g in &grids {
                let _ = f_ref(&src, sw, sh, stride, &mut dst_ref, cw, ch, g, tiles, cl, ct);
                let (_, b) = f_opt(
                    &src,
                    sw,
                    sh,
                    stride,
                    &mut dst_opt,
                    cw,
                    ch,
                    g,
                    tiles,
                    cl,
                    ct,
                    prev_bbox,
                );
                prev_bbox = b;
                for (a, b) in dst_ref.iter().zip(dst_opt.iter()) {
                    if a != b {
                        mismatches += 1;
                    }
                }
            }
        }
        for _ in 0..reps {
            let mut prev_bbox = None;
            for g in &grids {
                let t0 = qpc_now();
                let _ = f_ref(&src, sw, sh, stride, &mut dst_ref, cw, ch, g, tiles, cl, ct);
                let t1 = qpc_now();
                let (_, b) = f_opt(
                    &src,
                    sw,
                    sh,
                    stride,
                    &mut dst_opt,
                    cw,
                    ch,
                    g,
                    tiles,
                    cl,
                    ct,
                    prev_bbox,
                );
                prev_bbox = b;
                let t2 = qpc_now();
                ref_times.push((t1 - t0) as f64 * 1000.0 / freq as f64);
                opt_times.push((t2 - t1) as f64 * 1000.0 / freq as f64);
            }
        }
        let stat = |v: &mut Vec<f64>| -> (f64, f64, f64, f64) {
            let avg = v.iter().sum::<f64>() / v.len() as f64;
            let (p50, p95, max) = summarize_in_place(v);
            (avg, p50, p95, max)
        };
        let (ra, r50, r95, rmax) = stat(&mut ref_times);
        let (oa, o50, o95, omax) = stat(&mut opt_times);
        println!(
            "BENCH_JSON {{\"src\":\"bench_480x360\",\"canvas\":\"{}x{}\",\"tiles\":{},\"frames\":{},\"reps\":{},\"samples\":{},\"mismatch_bytes\":{},\"baseline\":{{\"avg\":{:.3},\"p50\":{:.3},\"p95\":{:.3},\"max\":{:.3}}},\"optimized\":{{\"avg\":{:.3},\"p50\":{:.3},\"p95\":{:.3},\"max\":{:.3}}}}}",
            cw, ch, tiles, grids.len(), reps, ref_times.len(), mismatches,
            ra, r50, r95, rmax, oa, o50, o95, omax
        );
        assert_eq!(mismatches, 0);
    }
}
