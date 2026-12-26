//! Clean-room Rust implementation of the macOS "lamp" genie warp curve
//! (behavioral reference: MIT-licensed macos-minimize-animation.wh.cpp).
//! Pure math: no Windows dependencies, unit-testable.

use lumen_protocol::RectI32;

const PI: f32 = std::f32::consts::PI;
const SPLIT: f32 = 0.3;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointF {
    pub x: f32,
    pub y: f32,
}

impl PointF {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GeometryF {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl GeometryF {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
    pub fn from_rect(r: RectI32) -> Self {
        Self::new(
            r.left as f32,
            r.top as f32,
            r.width() as f32,
            r.height() as f32,
        )
    }
}

/// Maps mesh vertex (tx,ty in 0..=1) at progress p (0 = window identity, 1 = dock target)
/// to screen coordinates. Assumes target is BELOW the window.
pub fn lamp_vertex_macos(tx: f32, ty: f32, p: f32, w: GeometryF, i: GeometryF) -> PointF {
    let p = p.clamp(0.0, 1.0);
    let k = if p <= SPLIT { p / SPLIT } else { 1.0 };
    let j = if p > SPLIT {
        (p - SPLIT) / (1.0 - SPLIT)
    } else {
        0.0
    };

    let expand_height = i.y - w.y - w.height;
    let full_height = (i.y - w.y) - (expand_height * (1.0 - k));
    let height = full_height - (j * full_height);

    let y = ty * height;
    let x = tx * i.width
        + tx * (w.width - i.width) * (1.0 - j) * (1.0 - ty)
        + tx * (w.width - i.width) * (1.0 - k) * ty;

    let offset_x = (i.x - w.x) * (y / (full_height + 0.1)) * k + (i.x - w.x) * j;
    let offset_y = i.y - w.y - height - (expand_height * (1.0 - k));

    let effect_x = if full_height.abs() > 1.0e-5 {
        (((height - y) / full_height) * 2.0 * PI + PI).sin()
            * (w.x + w.width * tx - (i.x + i.width * tx))
            / 7.0
            * k
    } else {
        0.0
    };

    PointF::new(w.x + x + offset_x + effect_x, w.y + y + offset_y)
}

/// Handles targets above the window by evaluating in vertically mirrored space.
pub fn lamp_vertex(tx: f32, ty: f32, p: f32, w: GeometryF, i: GeometryF) -> PointF {
    let target_below = i.y + i.height * 0.5 >= w.y + w.height * 0.5;
    if target_below {
        return lamp_vertex_macos(tx, ty, p, w, i);
    }
    let wm = GeometryF::new(w.x, -(w.y + w.height), w.width, w.height);
    let im = GeometryF::new(i.x, -(i.y + i.height), i.width, i.height);
    let out = lamp_vertex_macos(tx, 1.0 - ty, p, wm, im);
    PointF::new(out.x, -out.y)
}

/// Computes an (nx+1) x (ny+1) grid of screen-space vertices.
/// `side_dock` swaps w/i x/y axes for left/right docks (as in the reference renderer).
pub fn warp_grid(
    w: GeometryF,
    i: GeometryF,
    p: f32,
    x_tiles: usize,
    y_tiles: usize,
    side_dock: bool,
) -> Vec<PointF> {
    let mut out = Vec::with_capacity((x_tiles + 1) * (y_tiles + 1));
    for y in 0..=y_tiles {
        for x in 0..=x_tiles {
            let tx = x as f32 / x_tiles.max(1) as f32;
            let ty = y as f32 / y_tiles.max(1) as f32;
            let pt = if side_dock {
                let ws = GeometryF::new(w.y, w.x, w.height, w.width);
                let is = GeometryF::new(i.y, i.x, i.height, i.width);
                let p2 = lamp_vertex(ty, tx, p, ws, is);
                PointF::new(p2.y, p2.x)
            } else {
                lamp_vertex(tx, ty, p, w, i)
            };
            out.push(pt);
        }
    }
    out
}

/// Generates a rounded-rectangle outline in canvas-local coordinates, using cubic Beziers.
/// Returned as a polyline approximation for CPU-side hit/AA checks (not used for D2D mask here).
pub fn rounded_rect_polyline(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    radius: f32,
    steps: usize,
) -> Vec<PointF> {
    let r = radius
        .min((right - left) / 2.0)
        .min((bottom - top) / 2.0)
        .max(0.0);
    let steps = steps.max(2);
    let mut pts = Vec::new();
    let corners = [
        (right - r, top + r, -PI / 2.0),
        (right - r, bottom - r, 0.0),
        (left + r, bottom - r, PI / 2.0),
        (left + r, top + r, PI),
    ];
    for (cx, cy, start) in corners {
        for s in 0..=steps {
            let a = start + (PI / 2.0) * (s as f32 / steps as f32);
            pts.push(PointF::new(cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    pts
}

/// Computes a tight canvas bounding box for the warped mesh, clamped to a monitor union.
/// This is a simplified version of the reference bounds logic: we sample the grid at p=0 and p=1
/// plus a small sway margin, and clamp to the union of window and dock monitor rects.
pub fn canvas_bounds(
    win: RectI32,
    target_x: i32,
    monitor_union: RectI32,
    side_dock: bool,
    tile_count: usize,
) -> Option<RectI32> {
    if !win.is_valid() {
        return None;
    }
    let target_w = 22.0_f32;
    let target_h = 33.0_f32;
    let ix = target_x as f32 - target_w * 0.5;
    let iy = monitor_union.bottom as f32 - 70.0;
    let i = GeometryF::new(ix, iy, target_w, target_h);
    let w = GeometryF::from_rect(win);
    let sway = ((w.x - i.x).abs().max((w.x + w.width - i.x - i.width).abs())) / 7.0;
    let pad_x = ((w.width / 2.0).max(sway) + 1.0).ceil() as i32;
    let mut left = win.left.min(target_x - 16) - pad_x;
    let mut right = win.right.max(target_x + 16) + pad_x;
    let mut top = win.top.min(iy.floor() as i32);
    let mut bottom = win.bottom.max((iy + target_h).ceil() as i32);
    if side_dock {
        let pad_y = (((w.y - i.y)
            .abs()
            .max((w.y + w.height - i.y - i.height).abs()))
            / 7.0)
            .ceil() as i32;
        top -= pad_y;
        bottom += pad_y;
    }
    let _ = tile_count;
    // clamp to monitor union
    left = left.max(monitor_union.left);
    right = right.min(monitor_union.right);
    top = top.max(monitor_union.top);
    bottom = bottom.min(monitor_union.bottom);
    // never clip the window or target column
    left = left.min(win.left);
    right = right.max(win.right);
    top = top.min(win.top);
    bottom = bottom.max(win.bottom);
    left = left.min(target_x - 16);
    right = right.max(target_x + 16);
    if right <= left || bottom <= top {
        return None;
    }
    let r = RectI32::new(left, top, right, bottom);
    if (r.width() as i64) * (r.height() as i64) > lumen_protocol::MAX_SNAPSHOT_PIXELS as i64 {
        return None;
    }
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.02
    }

    #[test]
    fn p0_is_identity_for_bottom_target() {
        let w = GeometryF::new(100.0, 80.0, 800.0, 600.0);
        let i = GeometryF::new(400.0, 950.0, 22.0, 33.0);
        for (tx, ty) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.37, 0.62)] {
            let p = lamp_vertex(tx, ty, 0.0, w, i);
            assert!(approx(p.x, w.x + w.width * tx), "x {tx},{ty} -> {p:?}");
            assert!(approx(p.y, w.y + w.height * ty), "y {tx},{ty} -> {p:?}");
        }
    }

    #[test]
    fn p1_collapses_to_target_line() {
        let w = GeometryF::new(100.0, 80.0, 800.0, 600.0);
        let i = GeometryF::new(400.0, 950.0, 22.0, 33.0);
        // The lamp curve collapses vertically to y == i.y (a horizontal line of width i.width).
        for (tx, ty) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.4, 0.7)] {
            let p = lamp_vertex(tx, ty, 1.0, w, i);
            assert!(approx(p.x, i.x + i.width * tx), "x {tx},{ty} -> {p:?}");
            assert!(approx(p.y, i.y), "y {tx},{ty} -> {p:?}");
        }
    }

    #[test]
    fn top_target_mirrors_correctly() {
        let w = GeometryF::new(100.0, 300.0, 800.0, 600.0);
        let i = GeometryF::new(400.0, 10.0, 22.0, 33.0);
        let p0 = lamp_vertex(0.3, 0.4, 0.0, w, i);
        assert!(approx(p0.x, w.x + w.width * 0.3));
        assert!(approx(p0.y, w.y + w.height * 0.4));
        let p1 = lamp_vertex(0.0, 0.0, 1.0, w, i);
        assert!(approx(p1.x, i.x));
        // Mirrored evaluation collapses to i.y + i.height (the icon's near edge).
        assert!(approx(p1.y, i.y + i.height));
    }

    #[test]
    fn grid_has_expected_size_and_finite_values() {
        let w = GeometryF::new(0.0, 0.0, 1280.0, 720.0);
        let i = GeometryF::new(600.0, 1010.0, 22.0, 33.0);
        let g = warp_grid(w, i, 0.5, 12, 10, false);
        assert_eq!(g.len(), 13 * 11);
        assert!(g.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
    }

    #[test]
    fn canvas_bounds_never_clips_window() {
        let win = RectI32::new(200, 100, 1200, 800);
        let mon = RectI32::new(0, 0, 1920, 1080);
        let b = canvas_bounds(win, 960, mon, false, 35).expect("bounds");
        assert!(b.left <= win.left && b.right >= win.right);
        assert!(b.top <= win.top && b.bottom >= win.bottom);
        assert!((b.width() as i64) * (b.height() as i64) <= 64 * 1024 * 1024);
    }
}
