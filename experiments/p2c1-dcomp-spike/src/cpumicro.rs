//! P2-C1-B.2 CPU renderer micro-benchmarks (standalone experiment only).
//! Quantifies component costs and candidate optimizations against crates/daemon/src/render.rs
//! without modifying the product renderer.
#![allow(non_snake_case)]

use crate::cpu::{render_frame, BenchConfig};
use crate::util::*;
use lumen_geometry::{lamp_vertex, warp_grid, GeometryF, PointF};
use lumen_protocol::RectI32;

fn smoothstep(p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    p * p * (3.0 - 2.0 * p)
}

#[inline]
fn edge(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
    (px - ax) * (by - ay) - (py - ay) * (bx - ax)
}

#[inline]
unsafe fn copy_px(src: &[u8], si: usize, dst: &mut [u8], di: usize) {
    let v = std::ptr::read_unaligned(src.as_ptr().add(si) as *const u32);
    std::ptr::write_unaligned(dst.as_mut_ptr().add(di) as *mut u32, v);
}

#[allow(clippy::too_many_arguments)]
fn tri_base(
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
fn raster_only(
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
    tri: fn(&[u8], i32, i32, usize, &mut [u8], i32, i32, (f32, f32), (f32, f32), (f32, f32), (f32, f32), (f32, f32), (f32, f32)) -> bool,
) -> bool {
    let mut any = false;
    let row = tiles + 1;
    let cl = canvas_left as f32;
    let ct = canvas_top as f32;
    for ty in 0..tiles {
        for tx in 0..tiles {
            let p1 = grid[ty * row + tx];
            let p2 = grid[ty * row + tx + 1];
            let p3 = grid[(ty + 1) * row + tx];
            let p4 = grid[(ty + 1) * row + tx + 1];
            let c1 = (p1.x - cl, p1.y - ct);
            let c2 = (p2.x - cl, p2.y - ct);
            let c3 = (p3.x - cl, p3.y - ct);
            let c4 = (p4.x - cl, p4.y - ct);
            let u0 = (tx as f32) * (sw as f32) / (tiles as f32);
            let u1 = ((tx + 1) as f32) * (sw as f32) / (tiles as f32);
            let v0 = (ty as f32) * (sh as f32) / (tiles as f32);
            let v1 = ((ty + 1) as f32) * (sh as f32) / (tiles as f32);
            if tri(src, sw, sh, stride, dst, cw, ch, c1, c2, c3, (u0, v0), (u1, v0), (u0, v1)) {
                any = true;
            }
            if tri(src, sw, sh, stride, dst, cw, ch, c2, c4, c3, (u1, v0), (u1, v1), (u0, v1)) {
                any = true;
            }
        }
    }
    any
}

#[allow(clippy::too_many_arguments)]
fn tri_exact(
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
    let dx0 = p2.0 - p1.0;
    let dy0 = p2.1 - p1.1;
    let dx1 = p0.0 - p2.0;
    let dy1 = p0.1 - p2.1;
    let dx2 = p1.0 - p0.0;
    let dy2 = p1.1 - p0.1;
    let mut drew = false;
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
                unsafe { copy_px(src, si, dst, di) };
                drew = true;
            }
        }
    }
    drew
}

#[allow(clippy::too_many_arguments)]
fn tri_fused(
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
    let dx0 = p2.0 - p1.0;
    let dy0 = p2.1 - p1.1;
    let dx1 = p0.0 - p2.0;
    let dy1 = p0.1 - p2.1;
    let dx2 = p1.0 - p0.0;
    let dy2 = p1.1 - p0.1;
    let a0 = dy0 * inv_area;
    let b0 = -dx0 * inv_area;
    let c0 = (p1.1 * dx0 - p1.0 * dy0) * inv_area;
    let a1 = dy1 * inv_area;
    let b1 = -dx1 * inv_area;
    let c1 = (p2.1 * dx1 - p2.0 * dy1) * inv_area;
    let a2 = dy2 * inv_area;
    let b2 = -dx2 * inv_area;
    let c2 = (p0.1 * dx2 - p0.0 * dy2) * inv_area;
    let mut drew = false;
    for y in y0..=y1 {
        let py = y as f32 + 0.5;
        let base0 = b0 * py + c0;
        let base1 = b1 * py + c1;
        let base2 = b2 * py + c2;
        let row = (y as usize) * (cw as usize) * 4;
        for x in x0..=x1 {
            let px = x as f32 + 0.5;
            let w0 = a0 * px + base0;
            let w1 = a1 * px + base1;
            let w2 = a2 * px + base2;
            if w0 >= -0.0001 && w1 >= -0.0001 && w2 >= -0.0001 {
                let u = w0 * uv0.0 + w1 * uv1.0 + w2 * uv2.0;
                let v = w0 * uv0.1 + w1 * uv1.1 + w2 * uv2.1;
                let sx = (u.floor() as i32).clamp(0, sw - 1);
                let sy = (v.floor() as i32).clamp(0, sh - 1);
                let si = (sy as usize) * stride + (sx as usize) * 4;
                let di = row + (x as usize) * 4;
                unsafe { copy_px(src, si, dst, di) };
                drew = true;
            }
        }
    }
    drew
}

fn grid_canvas_bbox(
    grid: &[PointF],
    canvas_left: i32,
    canvas_top: i32,
    cw: i32,
    ch: i32,
) -> Option<(i32, i32, i32, i32)> {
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
    let x0 = ((min_x - canvas_left as f32).floor() as i32).clamp(0, cw - 1);
    let x1 = ((max_x - canvas_left as f32).ceil() as i32).clamp(0, cw - 1);
    let y0 = ((min_y - canvas_top as f32).floor() as i32).clamp(0, ch - 1);
    let y1 = ((max_y - canvas_top as f32).ceil() as i32).clamp(0, ch - 1);
    if x0 > x1 || y0 > y1 {
        None
    } else {
        Some((x0, y0, x1, y1))
    }
}

fn clear_bbox(dst: &mut [u8], cw: i32, ch: i32, bbox: Option<(i32, i32, i32, i32)>) {
    match bbox {
        None => dst.fill(0),
        Some((x0, y0, x1, y1)) => {
            let row_bytes = cw as usize * 4;
            let a = x0 as usize * 4;
            let b = (x1 as usize + 1) * 4;
            for y in y0..=y1 {
                let off = y as usize * row_bytes;
                dst[off + a..off + b].fill(0);
            }
        }
    }
}

fn warp_grid_reuse(
    out: &mut Vec<PointF>,
    w: GeometryF,
    i: GeometryF,
    p: f32,
    tiles: usize,
) {
    out.clear();
    let inv = tiles.max(1) as f32;
    for y in 0..=tiles {
        let ty = y as f32 / inv;
        for x in 0..=tiles {
            let tx = x as f32 / inv;
            out.push(lamp_vertex(tx, ty, p, w, i));
        }
    }
}

fn time_reps<F: FnMut(usize)>(
    frames: usize,
    reps: usize,
    mut f: F,
) -> Vec<f64> {
    let freq = qpc_freq();
    let mut out = Vec::with_capacity(frames * reps);
    for _ in 0..reps {
        for i in 0..frames {
            let t0 = qpc_now();
            f(i);
            let dt = ticks_to_ms(qpc_now() - t0, freq);
            out.push(dt);
        }
    }
    out
}

fn stat_json(v: &mut Vec<f64>) -> String {
    if v.is_empty() {
        return "{\"n\":0}".to_string();
    }
    let avg = v.iter().sum::<f64>() / v.len() as f64;
    let (p50, p95, max) = summarize(v);
    format!(
        "{{\"n\":{},\"avg\":{:.3},\"p50\":{:.3},\"p95\":{:.3},\"max\":{:.3}}}",
        v.len(),
        avg,
        p50,
        p95,
        max
    )
}

fn hash_rect(dst: &[u8]) -> String {
    image_hash(dst)
}

pub fn run_cpu_micro(
    cfg: &BenchConfig,
    src_rect: RectI32,
    target_rect: RectI32,
    mon_union: RectI32,
    image: &[u8],
) -> String {
    let canvas = match compute_canvas(src_rect, target_rect, mon_union) {
        Some(c) => c,
        None => return "{\"ok\":false,\"error\":\"compute_canvas failed\"}".to_string(),
    };
    let cw = canvas.width();
    let ch = canvas.height();
    let sw = cfg.src_w as i32;
    let sh = cfg.src_h as i32;
    let stride = cfg.src_w as usize * 4;
    let tiles = cfg.tiles.clamp(4, 96);
    let frames = cfg.frames.max(2);
    let reps = 5;
    let bytes = cw as usize * ch as usize * 4;

    let w_geom = GeometryF::from_rect(src_rect);
    let i_geom = GeometryF::from_rect(target_rect);
    let ps: Vec<f32> = (0..frames)
        .map(|i| smoothstep(i as f32 / (frames - 1) as f32))
        .collect();
    let grids: Vec<Vec<PointF>> = ps
        .iter()
        .map(|&p| warp_grid(w_geom, i_geom, p, tiles, tiles, false))
        .collect();
    let bboxes: Vec<Option<(i32, i32, i32, i32)>> = grids
        .iter()
        .map(|g| grid_canvas_bbox(g, canvas.left, canvas.top, cw, ch))
        .collect();

    let mut dst = vec![0u8; bytes];

    // 1) warp_grid fresh allocation vs reused Vec.
    let mut warp_alloc = time_reps(frames, reps, |i| {
        let g = warp_grid(w_geom, i_geom, ps[i], tiles, tiles, false);
        std::hint::black_box(&g);
    });
    let mut reuse_buf: Vec<PointF> = Vec::with_capacity((tiles + 1) * (tiles + 1));
    let mut warp_reuse = time_reps(frames, reps, |i| {
        warp_grid_reuse(&mut reuse_buf, w_geom, i_geom, ps[i], tiles);
        std::hint::black_box(&reuse_buf);
    });

    // 2) full-canvas fill vs previous-frame grid-bbox clear.
    let mut fill_full = time_reps(frames, reps, |_| {
        dst.fill(0);
        std::hint::black_box(&dst[0]);
    });
    let mut fill_bbox = time_reps(frames, reps, |i| {
        if i == 0 {
            dst.fill(0);
        } else {
            clear_bbox(&mut dst, cw, ch, bboxes[i - 1]);
        }
        std::hint::black_box(&dst[0]);
    });

    // 3) snapshot clone (restore path FrameSource::from_snapshot clones pixels).
    let mut snapshot_clone = time_reps(frames, reps, |_| {
        let c = image.to_vec();
        std::hint::black_box(&c);
    });

    // 4) reference full-frame render (includes full clear + baseline raster).
    let mut dst_base = vec![0u8; bytes];
    let mut baseline = time_reps(frames, reps, |i| {
        let _ = render_frame(
            image, sw, sh, stride, &mut dst_base, cw, ch, &grids[i], tiles, canvas.left, canvas.top,
        );
        std::hint::black_box(&dst_base[0]);
    });

    // 5) baseline raster without fill.
    let mut dst_raster = vec![0u8; bytes];
    let mut raster_only_t = time_reps(frames, reps, |i| {
        let _ = raster_only(
            image, sw, sh, stride, &mut dst_raster, cw, ch, &grids[i], tiles,
            canvas.left, canvas.top, tri_base,
        );
        std::hint::black_box(&dst_raster[0]);
    });

    // 6) bbox clear + baseline raster.
    let mut dst_bbox = vec![0u8; bytes];
    let mut bbox_base = time_reps(frames, reps, |i| {
        if i == 0 {
            dst_bbox.fill(0);
        } else {
            clear_bbox(&mut dst_bbox, cw, ch, bboxes[i - 1]);
        }
        let _ = raster_only(
            image, sw, sh, stride, &mut dst_bbox, cw, ch, &grids[i], tiles,
            canvas.left, canvas.top, tri_base,
        );
        std::hint::black_box(&dst_bbox[0]);
    });

    // 7) bbox clear + exact precomputed-row raster.
    let mut dst_exact = vec![0u8; bytes];
    let mut bbox_exact = time_reps(frames, reps, |i| {
        if i == 0 {
            dst_exact.fill(0);
        } else {
            clear_bbox(&mut dst_exact, cw, ch, bboxes[i - 1]);
        }
        let _ = raster_only(
            image, sw, sh, stride, &mut dst_exact, cw, ch, &grids[i], tiles,
            canvas.left, canvas.top, tri_exact,
        );
        std::hint::black_box(&dst_exact[0]);
    });

    // 8) bbox clear + fused-coefficient (approximate edge arithmetic) raster.
    let mut dst_fused = vec![0u8; bytes];
    let mut bbox_fused = time_reps(frames, reps, |i| {
        if i == 0 {
            dst_fused.fill(0);
        } else {
            clear_bbox(&mut dst_fused, cw, ch, bboxes[i - 1]);
        }
        let _ = raster_only(
            image, sw, sh, stride, &mut dst_fused, cw, ch, &grids[i], tiles,
            canvas.left, canvas.top, tri_fused,
        );
        std::hint::black_box(&dst_fused[0]);
    });

    // Verification pass: compare each frame against full-clear baseline.
    let mut ref_dst = vec![0u8; bytes];
    let mut v_bbox = vec![0u8; bytes];
    let mut v_exact = vec![0u8; bytes];
    let mut v_fused = vec![0u8; bytes];
    let mut mismatch_bbox = 0u64;
    let mut mismatch_exact = 0u64;
    let mut mismatch_fused = 0u64;
    let mut hash_ref_last = String::new();
    for i in 0..frames {
        ref_dst.fill(0);
        let _ = render_frame(
            image, sw, sh, stride, &mut ref_dst, cw, ch, &grids[i], tiles, canvas.left, canvas.top,
        );
        hash_ref_last = hash_rect(&ref_dst);

        if i == 0 {
            v_bbox.fill(0);
            v_exact.fill(0);
            v_fused.fill(0);
        } else {
            clear_bbox(&mut v_bbox, cw, ch, bboxes[i - 1]);
            clear_bbox(&mut v_exact, cw, ch, bboxes[i - 1]);
            clear_bbox(&mut v_fused, cw, ch, bboxes[i - 1]);
        }
        let _ = raster_only(
            image, sw, sh, stride, &mut v_bbox, cw, ch, &grids[i], tiles,
            canvas.left, canvas.top, tri_base,
        );
        let _ = raster_only(
            image, sw, sh, stride, &mut v_exact, cw, ch, &grids[i], tiles,
            canvas.left, canvas.top, tri_exact,
        );
        let _ = raster_only(
            image, sw, sh, stride, &mut v_fused, cw, ch, &grids[i], tiles,
            canvas.left, canvas.top, tri_fused,
        );
        for j in 0..bytes {
            if ref_dst[j] != v_bbox[j] {
                mismatch_bbox += 1;
            }
            if ref_dst[j] != v_exact[j] {
                mismatch_exact += 1;
            }
            if ref_dst[j] != v_fused[j] {
                mismatch_fused += 1;
            }
        }
    }

    let warp_alloc_s = stat_json(&mut warp_alloc);
    let warp_reuse_s = stat_json(&mut warp_reuse);
    let fill_full_s = stat_json(&mut fill_full);
    let fill_bbox_s = stat_json(&mut fill_bbox);
    let clone_s = stat_json(&mut snapshot_clone);
    let baseline_s = stat_json(&mut baseline);
    let raster_only_s = stat_json(&mut raster_only_t);
    let bbox_base_s = stat_json(&mut bbox_base);
    let bbox_exact_s = stat_json(&mut bbox_exact);
    let bbox_fused_s = stat_json(&mut bbox_fused);

    format!(
        concat!(
            "{{\"ok\":true,\"mode\":\"cpu_micro\",\"canvas_left\":{cl},\"canvas_top\":{ct},",
            "\"canvas_w\":{cw},\"canvas_h\":{ch},\"src_w\":{sw},\"src_h\":{sh},\"tiles\":{tiles},",
            "\"frames\":{frames},\"reps\":{reps},",
            "\"warp_grid_alloc_ms\":{warp_alloc},\"warp_grid_reuse_ms\":{warp_reuse},",
            "\"fill_full_ms\":{fill_full},\"fill_bbox_ms\":{fill_bbox},",
            "\"snapshot_clone_ms\":{clone_ms},",
            "\"render_baseline_ms\":{baseline},\"raster_only_ms\":{raster_only},",
            "\"render_bbox_base_ms\":{bbox_base},\"render_bbox_exact_ms\":{bbox_exact},",
            "\"render_bbox_fused_ms\":{bbox_fused},",
            "\"verify\":{{\"frames\":{frames},\"bytes_per_frame\":{bytes},",
            "\"mismatch_bytes_bbox\":{mismatch_bbox},\"mismatch_bytes_exact\":{mismatch_exact},",
            "\"mismatch_bytes_fused\":{mismatch_fused},\"baseline_last_hash\":\"{hash_ref_last}\"}}}}"
        ),
        cl = canvas.left,
        ct = canvas.top,
        cw = cw,
        ch = ch,
        sw = sw,
        sh = sh,
        tiles = tiles,
        frames = frames,
        reps = reps,
        warp_alloc = warp_alloc_s,
        warp_reuse = warp_reuse_s,
        fill_full = fill_full_s,
        fill_bbox = fill_bbox_s,
        clone_ms = clone_s,
        baseline = baseline_s,
        raster_only = raster_only_s,
        bbox_base = bbox_base_s,
        bbox_exact = bbox_exact_s,
        bbox_fused = bbox_fused_s,
        bytes = bytes,
        mismatch_bbox = mismatch_bbox,
        mismatch_exact = mismatch_exact,
        mismatch_fused = mismatch_fused,
        hash_ref_last = hash_ref_last,
    )
}
