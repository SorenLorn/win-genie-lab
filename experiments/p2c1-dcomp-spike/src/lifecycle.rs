//! P2-C1-B.1 resource lifecycle diagnostics: run repeated animation cycles and emit
//! per-phase process/GPU samples. Standalone experiment code; does not touch the product.
#![allow(non_snake_case)]

use crate::cpu::BenchConfig;
use crate::dcomp::*;
use crate::util::*;
use lumen_geometry::{GeometryF, warp_grid};
use lumen_protocol::RectI32;
use std::io::Write;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, ShowWindow, SW_SHOWNOACTIVATE,
};

fn emit(row: String) {
    println!("{row}");
    let _ = std::io::stdout().flush();
}

#[allow(clippy::too_many_arguments)]
fn sample_row(
    variant: &str,
    cycle: i32,
    phase: &str,
    t0: i64,
    freq: i64,
    probe: &GpuMemProbe,
    peak: (f64, f64),
    presented: u32,
    degenerate: u32,
    note: &str,
) -> String {
    let pm = proc_metrics();
    let (gl, gnl) = probe.query_mb();
    let t_ms = ticks_to_ms(qpc_now() - t0, freq);
    format!(
        concat!(
            "{{\"ok\":true,\"mode\":\"lifecycle\",\"variant\":\"{variant}\",\"cycle\":{cycle},",
            "\"phase\":\"{phase}\",\"pid\":{pid},\"t_ms\":{t_ms:.1},\"unix_ms\":{unix},",
            "\"adapter\":\"{adapter}\",\"adapter_luid\":\"{aluid}\",\"probe_luid\":\"{pluid}\",",
            "\"handles\":{h},\"gdi\":{g},\"user\":{u},\"ws_mb\":{ws:.3},\"private_mb\":{priv_mb:.3},",
            "\"gpu_local_mb\":{gl:.2},\"gpu_nonlocal_mb\":{gnl:.2},",
            "\"gpu_peak_local_mb\":{pkl:.2},\"gpu_peak_nonlocal_mb\":{pkn:.2},",
            "\"cpu_s\":{cpu:.3},\"presented\":{pres},\"degenerate\":{deg},\"note\":\"{note}\"}}"
        ),
        variant = variant,
        cycle = cycle,
        phase = phase,
        pid = std::process::id(),
        t_ms = t_ms,
        unix = unix_ms(),
        adapter = probe.adapter_name,
        aluid = probe.adapter_luid,
        pluid = probe.adapter_luid,
        h = pm.handles,
        g = pm.gdi_objects,
        u = pm.user_objects,
        ws = pm.ws_mb,
        priv_mb = pm.private_mb,
        gl = gl,
        gnl = gnl,
        pkl = peak.0,
        pkn = peak.1,
        cpu = pm.cpu_s,
        pres = presented,
        deg = degenerate,
        note = note,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_frames(
    core: &GpuCore,
    mp: &MeshPipeline,
    ghost: HWND,
    cfg: &BenchConfig,
    src_rect: RectI32,
    target_rect: RectI32,
    probe: &GpuMemProbe,
) -> Result<(u32, u32, f64, f64), String> {
    let tiles = cfg.tiles.clamp(4, 96);
    let i_geom = GeometryF::from_rect(target_rect);
    let timer = HiResTimer::new();
    let n = cfg.frames.max(2);
    let (mut peak_l, mut peak_nl) = probe.query_mb();
    let mut presented = 0u32;
    let mut degenerate = 0u32;
    for i in 0..n {
        let frame_start = qpc_now();
        let raw = i as f32 / (n - 1) as f32;
        let eased = {
            let p = raw.clamp(0.0, 1.0);
            p * p * (3.0 - 2.0 * p)
        };
        let grid = warp_grid(
            GeometryF::from_rect(src_rect),
            i_geom,
            eased,
            tiles,
            tiles,
            false,
        );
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
        let is_degenerate = (max_x - min_x) < 2.0 || (max_y - min_y) < 2.0;
        if !is_degenerate {
            update_mesh_vertices(core, mp, &grid, cfg.src_w, cfg.src_h)?;
            match draw_mesh(core, mp, 0) {
                Ok(()) => {
                    if presented == 0 {
                        unsafe {
                            ShowWindow(ghost, SW_SHOWNOACTIVATE);
                            let _ = DwmFlush();
                        }
                    }
                    presented += 1;
                }
                Err(hr) => {
                    return Err(format!("Present failed: 0x{:08X}", hr.0 as u32));
                }
            }
        } else {
            degenerate += 1;
        }
        if let Some((l, nl)) = probe.query() {
            peak_l = peak_l.max(l as f64 / 1048576.0);
            peak_nl = peak_nl.max(nl as f64 / 1048576.0);
        }
        if i + 1 < n {
            let spent = ticks_to_ms(qpc_now() - frame_start, qpc_freq());
            let wait_ms = cfg.interval_ms - spent;
            if let Some(t) = &timer {
                t.sleep_ms(wait_ms);
            } else {
                std::thread::sleep(std::time::Duration::from_millis(wait_ms.max(0.0) as u64));
            }
        }
    }
    Ok((presented, degenerate, peak_l, peak_nl))
}

pub fn run_lifecycle(
    variant: &str,
    cycles: usize,
    idle_ms: u64,
    final_idle_ms: u64,
    cfg: &BenchConfig,
    src_rect: RectI32,
    target_rect: RectI32,
    mon_union: RectI32,
    image: &[u8],
) -> Result<(), String> {
    let freq = qpc_freq();
    let t0 = qpc_now();
    let canvas = compute_canvas(src_rect, target_rect, mon_union)
        .ok_or_else(|| "compute_canvas failed".to_string())?;
    let cw = canvas.width();
    let ch = canvas.height();
    let tiles = cfg.tiles.clamp(4, 96);
    let _input_hash = image_hash(image);

    let probe0 = GpuMemProbe::new();
    emit(sample_row(
        variant, -1, "baseline", t0, freq, &probe0, (0.0, 0.0), 0, 0, "before_any_d3d",
    ));

    match variant {
        "device-only" => {
            for cycle in 0..cycles {
                let pd = create_persistent_device()?;
                let probe = GpuMemProbe::from_adapter(&pd.adapter);
                let (l, nl) = probe.query_mb();
                emit(sample_row(
                    variant, cycle as i32, "after_init", t0, freq, &probe, (l, nl), 0, 0,
                    "device_created",
                ));
                drop(pd);
                emit(sample_row(
                    variant, cycle as i32, "after_cleanup", t0, freq, &probe, (l, nl), 0, 0,
                    "device_dropped",
                ));
                std::thread::sleep(std::time::Duration::from_millis(idle_ms));
                emit(sample_row(
                    variant, cycle as i32, "idle", t0, freq, &probe, (l, nl), 0, 0,
                    "idle_after_drop",
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(final_idle_ms));
            emit(sample_row(
                variant, -1, "final_idle", t0, freq, &probe0, (0.0, 0.0), 0, 0,
                "final_idle",
            ));
        }
        "core-only" => {
            for cycle in 0..cycles {
                let ghost = create_noredir_ghost(canvas.left, canvas.top, cw, ch)?;
                let core = match create_gpu_core(ghost, cw as u32, ch as u32) {
                    Ok(c) => c,
                    Err(e) => {
                        unsafe { let _ = DestroyWindow(ghost); }
                        return Err(e);
                    }
                };
                let probe = GpuMemProbe::from_adapter(&core.adapter);
                let (l, nl) = probe.query_mb();
                emit(sample_row(
                    variant, cycle as i32, "after_init", t0, freq, &probe, (l, nl), 0, 0,
                    "ghost_core_created",
                ));
                shutdown_gpu_core(core, ghost);
                emit(sample_row(
                    variant, cycle as i32, "after_cleanup", t0, freq, &probe, (l, nl), 0, 0,
                    "ghost_core_destroyed",
                ));
                std::thread::sleep(std::time::Duration::from_millis(idle_ms));
                emit(sample_row(
                    variant, cycle as i32, "idle", t0, freq, &probe, (l, nl), 0, 0,
                    "idle_after_cleanup",
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(final_idle_ms));
            emit(sample_row(
                variant, -1, "final_idle", t0, freq, &probe0, (0.0, 0.0), 0, 0,
                "final_idle",
            ));
        }
        "pipeline-only" => {
            let pd = create_persistent_device()?;
            let probe = GpuMemProbe::from_adapter(&pd.adapter);
            let (l, nl) = probe.query_mb();
            emit(sample_row(
                variant, -1, "persistent_init", t0, freq, &probe, (l, nl), 0, 0,
                "persistent_device_created",
            ));
            for cycle in 0..cycles {
                let ghost = create_noredir_ghost(canvas.left, canvas.top, cw, ch)?;
                let core = match create_gpu_core_reuse(&pd, ghost, cw as u32, ch as u32) {
                    Ok(c) => c,
                    Err(e) => {
                        unsafe { let _ = DestroyWindow(ghost); }
                        return Err(e);
                    }
                };
                let mp = match create_mesh_pipeline(
                    &core, cw as u32, ch as u32, tiles, cfg.src_w, cfg.src_h, image,
                    canvas.left, canvas.top,
                ) {
                    Ok(p) => p,
                    Err(e) => {
                        shutdown_gpu_core(core, ghost);
                        return Err(e);
                    }
                };
                let (l, nl) = probe.query_mb();
                emit(sample_row(
                    variant, cycle as i32, "after_init", t0, freq, &probe, (l, nl), 0, 0,
                    "swapchain_dcomp_pipeline_created",
                ));
                drop(mp);
                shutdown_gpu_core(core, ghost);
                emit(sample_row(
                    variant, cycle as i32, "after_cleanup", t0, freq, &probe, (l, nl), 0, 0,
                    "swapchain_dcomp_pipeline_destroyed",
                ));
                std::thread::sleep(std::time::Duration::from_millis(idle_ms));
                emit(sample_row(
                    variant, cycle as i32, "idle", t0, freq, &probe, (l, nl), 0, 0,
                    "idle_after_cleanup",
                ));
            }
            drop(pd);
            emit(sample_row(
                variant, -1, "after_device_drop", t0, freq, &probe, (l, nl), 0, 0,
                "persistent_device_dropped",
            ));
            std::thread::sleep(std::time::Duration::from_millis(final_idle_ms));
            emit(sample_row(
                variant, -1, "final_idle", t0, freq, &probe0, (0.0, 0.0), 0, 0,
                "final_idle",
            ));
        }
        "full-fresh" => {
            for cycle in 0..cycles {
                let ghost = create_noredir_ghost(canvas.left, canvas.top, cw, ch)?;
                let core = match create_gpu_core(ghost, cw as u32, ch as u32) {
                    Ok(c) => c,
                    Err(e) => {
                        unsafe { let _ = DestroyWindow(ghost); }
                        return Err(e);
                    }
                };
                let mp = match create_mesh_pipeline(
                    &core, cw as u32, ch as u32, tiles, cfg.src_w, cfg.src_h, image,
                    canvas.left, canvas.top,
                ) {
                    Ok(p) => p,
                    Err(e) => {
                        shutdown_gpu_core(core, ghost);
                        return Err(e);
                    }
                };
                set_viewport(&core, cw as u32, ch as u32);
                bind_mesh_state(&core, &mp);
                let probe = GpuMemProbe::from_adapter(&core.adapter);
                let (l, nl) = probe.query_mb();
                emit(sample_row(
                    variant, cycle as i32, "after_init", t0, freq, &probe, (l, nl), 0, 0,
                    "full_fresh_created",
                ));
                let (presented, degenerate, peak_l, peak_nl) =
                    run_frames(&core, &mp, ghost, cfg, src_rect, target_rect, &probe)?;
                emit(sample_row(
                    variant, cycle as i32, "after_loop", t0, freq, &probe, (peak_l, peak_nl),
                    presented, degenerate, "frames_done_before_cleanup",
                ));
                drop(mp);
                shutdown_gpu_core(core, ghost);
                emit(sample_row(
                    variant, cycle as i32, "after_cleanup", t0, freq, &probe, (peak_l, peak_nl),
                    presented, degenerate, "full_fresh_destroyed",
                ));
                std::thread::sleep(std::time::Duration::from_millis(idle_ms));
                emit(sample_row(
                    variant, cycle as i32, "idle", t0, freq, &probe, (peak_l, peak_nl),
                    presented, degenerate, "idle_after_cleanup",
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(final_idle_ms));
            emit(sample_row(
                variant, -1, "final_idle", t0, freq, &probe0, (0.0, 0.0), 0, 0,
                "final_idle",
            ));
        }
        "full-persistent" => {
            let pd = create_persistent_device()?;
            let probe = GpuMemProbe::from_adapter(&pd.adapter);
            let (l, nl) = probe.query_mb();
            emit(sample_row(
                variant, -1, "persistent_init", t0, freq, &probe, (l, nl), 0, 0,
                "persistent_device_created",
            ));
            for cycle in 0..cycles {
                let ghost = create_noredir_ghost(canvas.left, canvas.top, cw, ch)?;
                let core = match create_gpu_core_reuse(&pd, ghost, cw as u32, ch as u32) {
                    Ok(c) => c,
                    Err(e) => {
                        unsafe { let _ = DestroyWindow(ghost); }
                        return Err(e);
                    }
                };
                let mp = match create_mesh_pipeline(
                    &core, cw as u32, ch as u32, tiles, cfg.src_w, cfg.src_h, image,
                    canvas.left, canvas.top,
                ) {
                    Ok(p) => p,
                    Err(e) => {
                        shutdown_gpu_core(core, ghost);
                        return Err(e);
                    }
                };
                set_viewport(&core, cw as u32, ch as u32);
                bind_mesh_state(&core, &mp);
                let (l, nl) = probe.query_mb();
                emit(sample_row(
                    variant, cycle as i32, "after_init", t0, freq, &probe, (l, nl), 0, 0,
                    "full_persistent_created",
                ));
                let (presented, degenerate, peak_l, peak_nl) =
                    run_frames(&core, &mp, ghost, cfg, src_rect, target_rect, &probe)?;
                emit(sample_row(
                    variant, cycle as i32, "after_loop", t0, freq, &probe, (peak_l, peak_nl),
                    presented, degenerate, "frames_done_before_cleanup",
                ));
                drop(mp);
                shutdown_gpu_core(core, ghost);
                emit(sample_row(
                    variant, cycle as i32, "after_cleanup", t0, freq, &probe, (peak_l, peak_nl),
                    presented, degenerate, "full_persistent_destroyed",
                ));
                std::thread::sleep(std::time::Duration::from_millis(idle_ms));
                emit(sample_row(
                    variant, cycle as i32, "idle", t0, freq, &probe, (peak_l, peak_nl),
                    presented, degenerate, "idle_after_cleanup",
                ));
            }
            drop(pd);
            emit(sample_row(
                variant, -1, "after_device_drop", t0, freq, &probe, (l, nl), 0, 0,
                "persistent_device_dropped",
            ));
            std::thread::sleep(std::time::Duration::from_millis(final_idle_ms));
            emit(sample_row(
                variant, -1, "final_idle", t0, freq, &probe0, (0.0, 0.0), 0, 0,
                "final_idle",
            ));
        }
        other => return Err(format!("unknown lifecycle variant: {other}")),
    }
    Ok(())
}
