//! CPU layered baseline: mirrors crates/daemon/src/render.rs (software mesh rasterizer + GDI DIB
//! + UpdateLayeredWindow), using the same canvas, test image, frame count and 60Hz pacing as the
//! DComp spike. Standalone experiment code — does not touch the product renderer.
#![allow(non_snake_case)]

use crate::util::*;
use lumen_geometry::{GeometryF, PointF, warp_grid};
use lumen_protocol::RectI32;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, POINT, SIZE};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, SW_SHOWNOACTIVATE, ShowWindow, ULW_ALPHA, UpdateLayeredWindow,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

#[derive(Clone, Copy, Debug)]
pub struct BenchConfig {
    pub frames: usize,
    pub tiles: usize,
    pub src_w: u32,
    pub src_h: u32,
    pub interval_ms: f64,
}

fn smoothstep(p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    p * p * (3.0 - 2.0 * p)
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_frame(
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

pub fn run_cpu(cfg: &BenchConfig, src_rect: RectI32, target_rect: RectI32, mon_union: RectI32, image: &[u8]) -> String {
    let freq = qpc_freq();
    let canvas = compute_canvas(src_rect, target_rect, mon_union).expect("canvas");
    let cw = canvas.width();
    let ch = canvas.height();
    let input_hash = image_hash(image);
    let tiles = cfg.tiles.clamp(4, 96);
    let sw = cfg.src_w as i32;
    let sh = cfg.src_h as i32;
    let stride = (cfg.src_w * 4) as usize;
    let pm_before = proc_metrics();

    let t0 = qpc_now();
    let ghost = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            windows::core::w!("STATIC"),
            PCWSTR::null(),
            WS_POPUP,
            canvas.left,
            canvas.top,
            cw,
            ch,
            None,
            None,
            None,
            None,
        )
    };
    let ghost = match ghost {
        Ok(h) => h,
        Err(e) => return format!("{{\"ok\":false,\"error\":\"CreateWindowExW: {e}\"}}"),
    };
    let t_win = qpc_now();
    let screen_dc = unsafe { GetDC(None) };
    let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = cw;
    bmi.bmiHeader.biHeight = -ch;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = 0;
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let dib = match unsafe {
        CreateDIBSection(Some(screen_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
    } {
        Ok(h) if !bits.is_null() => h,
        other => {
            let msg = format!("CreateDIBSection failed: {:?}", other.err());
            unsafe {
                DestroyWindow(ghost).ok();
            }
            return format!("{{\"ok\":false,\"error\":\"{msg}\"}}");
        }
    };
    let old_obj = unsafe { SelectObject(mem_dc, dib.into()) };
    let dst = unsafe {
        std::slice::from_raw_parts_mut(bits as *mut u8, (cw as usize) * (ch as usize) * 4)
    };
    let t_init = qpc_now();
    let init_ms = ticks_to_ms(t_init - t0, freq);
    let init_window_ms = ticks_to_ms(t_win - t0, freq);
    let init_dib_ms = ticks_to_ms(t_init - t_win, freq);

    let timer = HiResTimer::new();
    let i_geom = GeometryF::from_rect(target_rect);
    let mut first_raster_ms = 0.0;
    let mut first_submit_ms = 0.0;
    let mut first_dwmflush_ms = 0.0;
    let mut first_total_ms = 0.0;
    let mut first_frame_wall_ms = 0.0;
    let mut presented = 0u32;
    let mut degenerate_frames = 0u32;
    let mut steady_raster: Vec<f64> = Vec::with_capacity(cfg.frames);
    let mut steady_submit: Vec<f64> = Vec::with_capacity(cfg.frames);
    let mut steady_total: Vec<f64> = Vec::with_capacity(cfg.frames);
    let mut steady_intervals: Vec<f64> = Vec::with_capacity(cfg.frames);
    let mut prev_end: Option<i64> = None;
    let mut prev_presented = false;
    let mut last_rf0 = t_init;

    let pm_loop0 = proc_metrics();
    let loop_t0 = qpc_now();
    let n = cfg.frames.max(2);
    for i in 0..n {
        let frame_start = qpc_now();
        let raw = i as f32 / (n - 1) as f32;
        let eased = smoothstep(raw);
        let p = eased;
        let grid = warp_grid(GeometryF::from_rect(src_rect), i_geom, p, tiles, tiles, false);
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

        let rf0 = qpc_now();
        let mut raster_end = rf0;
        let mut submit_end = rf0;
        let mut presented_this = false;
        let mut first_this = false;
        if !degenerate {
            let any = render_frame(image, sw, sh, stride, dst, cw, ch, &grid, tiles, canvas.left, canvas.top);
            raster_end = qpc_now();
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
                        Some(screen_dc),
                        Some(&pt_dst),
                        Some(&size),
                        Some(mem_dc),
                        Some(&pt_src),
                        COLORREF(0),
                        Some(&blend),
                        ULW_ALPHA,
                    )
                };
                submit_end = qpc_now();
                if ok.is_ok() {
                    if presented == 0 {
                        unsafe {
                            ShowWindow(ghost, SW_SHOWNOACTIVATE);
                        }
                        let df0 = qpc_now();
                        unsafe {
                            let _ = DwmFlush();
                        }
                        let df1 = qpc_now();
                        first_raster_ms = ticks_to_ms(raster_end - rf0, freq);
                        first_submit_ms = ticks_to_ms(submit_end - raster_end, freq);
                        first_dwmflush_ms = ticks_to_ms(df1 - df0, freq);
                        first_this = true;
                    }
                    presented += 1;
                    presented_this = true;
                }
            }
        } else {
            degenerate_frames += 1;
        }
        let rf1 = qpc_now();
        let frame_total = ticks_to_ms(rf1 - frame_start, freq);
        if first_this {
            first_total_ms = frame_total;
            first_frame_wall_ms = ticks_to_ms(rf1 - t0, freq);
        }
        let is_steady = presented_this && !first_this;
        if is_steady {
            steady_raster.push(ticks_to_ms(raster_end - rf0, freq));
            steady_submit.push(ticks_to_ms(submit_end - raster_end, freq));
            steady_total.push(frame_total);
            if prev_presented {
                if let Some(pe) = prev_end {
                    steady_intervals.push(ticks_to_ms(rf1 - pe, freq));
                }
            }
        }
        prev_presented = presented_this;
        prev_end = Some(rf1);
        last_rf0 = rf0;

        if i + 1 < n {
            let now = qpc_now();
            let spent = ticks_to_ms(now - last_rf0, freq);
            let wait_ms = cfg.interval_ms - spent;
            if let Some(t) = &timer {
                t.sleep_ms(wait_ms);
            } else {
                std::thread::sleep(std::time::Duration::from_millis(wait_ms.max(0.0) as u64));
            }
        }
    }
    let loop_t1 = qpc_now();
    let pm_loop1 = proc_metrics();
    let loop_wall_ms = ticks_to_ms(loop_t1 - loop_t0, freq);
    let loop_cpu_ms = (pm_loop1.cpu_s - pm_loop0.cpu_s) * 1000.0;
    let loop_cpu_one_core = if loop_wall_ms > 0.0 { loop_cpu_ms / loop_wall_ms * 100.0 } else { 0.0 };

    // Cleanup (same order as render.rs).
    let tc0 = qpc_now();
    unsafe {
        DestroyWindow(ghost).ok();
        SelectObject(mem_dc, old_obj);
        let _ = DeleteObject(dib.into());
        DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);
    }
    let cleanup_ms = ticks_to_ms(qpc_now() - tc0, freq);
    let pm_after = proc_metrics();
    let total_wall_ms = ticks_to_ms(qpc_now() - t0, freq);
    let total_cpu_ms = (pm_after.cpu_s - pm_before.cpu_s) * 1000.0;
    let total_cpu_one_core = if total_wall_ms > 0.0 { total_cpu_ms / total_wall_ms * 100.0 } else { 0.0 };

    let raster_json = fmt_stats(&mut steady_raster);
    let submit_json = fmt_stats(&mut steady_submit);
    let total_json = fmt_stats(&mut steady_total);
    let interval_json = fmt_stats(&mut steady_intervals);

    format!(
        concat!(
            "{{\"ok\":true,\"mode\":\"cpu\",\"canvas_w\":{cw},\"canvas_h\":{ch},\"src_w\":{sw},\"src_h\":{sh},",
            "\"canvas_left\":{cl},\"canvas_top\":{ct},\"mesh_canvas_origin\":[{cl},{ct}],\"input_hash\":\"{ih}\",",
            "\"tiles\":{tiles},\"frames\":{n},\"presented\":{presented},\"degenerate\":{degenerate_frames},",
            "\"init_ms\":{init_ms:.3},\"init_window_ms\":{init_window_ms:.3},\"init_dib_ms\":{init_dib_ms:.3},",
            "\"first_raster_ms\":{first_raster_ms:.3},\"first_submit_ms\":{first_submit_ms:.3},",
            "\"first_dwmflush_ms\":{first_dwmflush_ms:.3},\"first_total_ms\":{first_total_ms:.3},",
            "\"first_frame_wall_ms\":{first_frame_wall_ms:.3},",
            "\"steady_raster_ms\":{raster_json},\"steady_submit_ms\":{submit_json},",
            "\"steady_frame_total_ms\":{total_json},\"steady_interval_ms\":{interval_json},",
            "\"loop_wall_ms\":{loop_wall_ms:.3},\"loop_cpu_ms\":{loop_cpu_ms:.3},",
            "\"loop_cpu_one_core_pct\":{loop_cpu_one_core:.2},",
            "\"total_wall_ms\":{total_wall_ms:.3},\"total_cpu_ms\":{total_cpu_ms:.3},",
            "\"total_cpu_one_core_pct\":{total_cpu_one_core:.2},",
            "\"cleanup_ms\":{cleanup_ms:.3},",
            "\"ws_mb_before\":{ws_b:.3},\"ws_mb_after\":{ws_a:.3},",
            "\"private_mb_before\":{pr_b:.3},\"private_mb_after\":{pr_a:.3},",
            "\"handles_before\":{h_b},\"handles_after\":{h_a},",
            "\"gdi_before\":{g_b},\"gdi_after\":{g_a},",
            "\"user_before\":{u_b},\"user_after\":{u_a}}}"
        ),
        cw = cw,
        ch = ch,
        sw = sw,
        sh = sh,
        cl = canvas.left,
        ct = canvas.top,
        ih = input_hash,
        tiles = tiles,
        n = n,
        presented = presented,
        degenerate_frames = degenerate_frames,
        init_ms = init_ms,
        init_window_ms = init_window_ms,
        init_dib_ms = init_dib_ms,
        first_raster_ms = first_raster_ms,
        first_submit_ms = first_submit_ms,
        first_dwmflush_ms = first_dwmflush_ms,
        first_total_ms = first_total_ms,
        first_frame_wall_ms = first_frame_wall_ms,
        raster_json = raster_json,
        submit_json = submit_json,
        total_json = total_json,
        interval_json = interval_json,
        loop_wall_ms = loop_wall_ms,
        loop_cpu_ms = loop_cpu_ms,
        loop_cpu_one_core = loop_cpu_one_core,
        total_wall_ms = total_wall_ms,
        total_cpu_ms = total_cpu_ms,
        total_cpu_one_core = total_cpu_one_core,
        cleanup_ms = cleanup_ms,
        ws_b = pm_before.ws_mb,
        ws_a = pm_after.ws_mb,
        pr_b = pm_before.private_mb,
        pr_a = pm_after.private_mb,
        h_b = pm_before.handles,
        h_a = pm_after.handles,
        g_b = pm_before.gdi_objects,
        g_a = pm_after.gdi_objects,
        u_b = pm_before.user_objects,
        u_a = pm_after.user_objects,
    )
}
