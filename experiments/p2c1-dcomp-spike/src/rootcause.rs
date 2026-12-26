//! P2-C1-B.2 resource root-cause control groups.
//! Standalone experiment code. Runs one variant per process, records per-cycle
//! process/GPU/object counters and a 30-second post-destroy idle observation.
#![allow(non_snake_case)]

use crate::cpu::BenchConfig;
use crate::dcomp::*;
use crate::lifecycle::run_frames;
use crate::util::*;
use lumen_protocol::RectI32;
use std::io::Write;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

#[derive(Default)]
struct Counters {
    devices_created: u64,
    devices_destroyed: u64,
    swapchains_created: u64,
    swapchains_destroyed: u64,
    rtvs_created: u64,
    rtvs_destroyed: u64,
    dcomp_devices_created: u64,
    dcomp_devices_destroyed: u64,
    dcomp_targets_created: u64,
    dcomp_targets_destroyed: u64,
    dcomp_visuals_created: u64,
    dcomp_visuals_destroyed: u64,
    ghosts_created: u64,
    ghosts_destroyed: u64,
    pipelines_created: u64,
    pipelines_destroyed: u64,
    core_trees_created: u64,
    core_trees_destroyed: u64,
    frame_submits: u64,
}

fn opt_f64(v: Option<f64>, prec: usize) -> String {
    match v {
        Some(x) => format!("{:.*}", prec, x),
        None => "null".to_string(),
    }
}

fn opt_u32(v: Option<u32>) -> String {
    match v {
        Some(x) => x.to_string(),
        None => "null".to_string(),
    }
}

fn emit(row: String) {
    println!("{row}");
    let _ = std::io::stdout().flush();
}

#[allow(clippy::too_many_arguments)]
fn sample(
    variant: &str,
    phase: &str,
    stage: &str,
    cycle: i32,
    idle_s: i32,
    t0: i64,
    freq: i64,
    probe: Option<&GpuMemProbe>,
    c: &Counters,
) {
    let pm = proc_metrics();
    let t_ms = ms_since(t0, freq);
    let unix = unix_ms();
    let (gpu_local, gpu_nonlocal) = match probe.and_then(|p| p.query()) {
        Some((l, n)) => (
            Some(l as f64 / 1048576.0),
            Some(n as f64 / 1048576.0),
        ),
        None => (None, None),
    };
    let (adapter, adapter_luid) = match probe {
        Some(p) => (p.adapter_name.clone(), p.adapter_luid.clone()),
        None => ("unavailable".to_string(), "unavailable".to_string()),
    };
    emit(format!(
        concat!(
            "{{\"ok\":true,\"mode\":\"b2_rootcause\",\"variant\":\"{variant}\",",
            "\"phase\":\"{phase}\",\"stage\":\"{stage}\",\"cycle\":{cycle},\"idle_s\":{idle_s},",
            "\"pid\":{pid},\"t_ms\":{t_ms:.1},\"unix_ms\":{unix},",
            "\"adapter\":\"{adapter}\",\"adapter_luid\":\"{adapter_luid}\",",
            "\"private_mb\":{priv_mb:.3},\"private_ws_mb\":{priv_ws},",
            "\"ws_mb\":{ws:.3},\"shared_commit_mb\":{shared_commit},",
            "\"handles\":{handles},\"gdi\":{gdi},\"user\":{user},\"threads\":{threads},",
            "\"cpu_s\":{cpu_s:.4},",
            "\"gpu_local_mb\":{gpu_l},\"gpu_nonlocal_mb\":{gpu_nl},",
            "\"devices_created\":{dc},\"devices_destroyed\":{dd},",
            "\"swapchains_created\":{scc},\"swapchains_destroyed\":{scd},",
            "\"rtvs_created\":{rc},\"rtvs_destroyed\":{rd},",
            "\"dcomp_devices_created\":{dcc},\"dcomp_devices_destroyed\":{dcd},",
            "\"dcomp_targets_created\":{dtc},\"dcomp_targets_destroyed\":{dtd},",
            "\"dcomp_visuals_created\":{dvc},\"dcomp_visuals_destroyed\":{dvd},",
            "\"ghosts_created\":{gc},\"ghosts_destroyed\":{gd},",
            "\"pipelines_created\":{pc},\"pipelines_destroyed\":{pd},",
            "\"core_trees_created\":{ctc},\"core_trees_destroyed\":{ctd},",
            "\"frame_submits\":{fs}}}"
        ),
        variant = variant,
        phase = phase,
        stage = stage,
        cycle = cycle,
        idle_s = idle_s,
        pid = std::process::id(),
        t_ms = t_ms,
        unix = unix,
        adapter = adapter,
        adapter_luid = adapter_luid,
        priv_mb = pm.private_mb,
        priv_ws = opt_f64(pm.private_ws_mb, 3),
        ws = pm.ws_mb,
        shared_commit = opt_f64(pm.shared_commit_mb, 3),
        handles = pm.handles,
        gdi = pm.gdi_objects,
        user = pm.user_objects,
        threads = opt_u32(pm.threads),
        cpu_s = pm.cpu_s,
        gpu_l = opt_f64(gpu_local, 3),
        gpu_nl = opt_f64(gpu_nonlocal, 3),
        dc = c.devices_created,
        dd = c.devices_destroyed,
        scc = c.swapchains_created,
        scd = c.swapchains_destroyed,
        rc = c.rtvs_created,
        rd = c.rtvs_destroyed,
        dcc = c.dcomp_devices_created,
        dcd = c.dcomp_devices_destroyed,
        dtc = c.dcomp_targets_created,
        dtd = c.dcomp_targets_destroyed,
        dvc = c.dcomp_visuals_created,
        dvd = c.dcomp_visuals_destroyed,
        gc = c.ghosts_created,
        gd = c.ghosts_destroyed,
        pc = c.pipelines_created,
        pd = c.pipelines_destroyed,
        ctc = c.core_trees_created,
        ctd = c.core_trees_destroyed,
        fs = c.frame_submits,
    ));
}

fn raw_device() -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    unsafe {
        let mut device: Option<ID3D11Device> = None;
        let mut level = D3D_FEATURE_LEVEL::default();
        let mut context: Option<ID3D11DeviceContext> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut level),
            Some(&mut context),
        )
        .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;
        let device = device.ok_or("D3D11CreateDevice: no device")?;
        let context = context.ok_or("D3D11CreateDevice: no context")?;
        Ok((device, context))
    }
}

fn make_fresh_core(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    c: &mut Counters,
) -> Result<(HWND, GpuCore), String> {
    let ghost = create_noredir_ghost(x, y, w, h)?;
    c.ghosts_created += 1;
    match create_gpu_core(ghost, w as u32, h as u32) {
        Ok(core) => {
            c.devices_created += 1;
            c.swapchains_created += 1;
            c.rtvs_created += 1;
            c.dcomp_devices_created += 1;
            c.dcomp_targets_created += 1;
            c.dcomp_visuals_created += 1;
            c.core_trees_created += 1;
            Ok((ghost, core))
        }
        Err(e) => {
            unsafe {
                let _ = DestroyWindow(ghost);
            }
            c.ghosts_destroyed += 1;
            Err(e)
        }
    }
}

fn drop_fresh_core(core: GpuCore, ghost: HWND, c: &mut Counters) {
    shutdown_gpu_core(core, ghost);
    c.rtvs_destroyed += 1;
    c.dcomp_visuals_destroyed += 1;
    c.dcomp_targets_destroyed += 1;
    c.dcomp_devices_destroyed += 1;
    c.swapchains_destroyed += 1;
    c.devices_destroyed += 1;
    c.ghosts_destroyed += 1;
    c.core_trees_destroyed += 1;
}

fn make_reuse_core(
    pd: &PersistentDevice,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    c: &mut Counters,
) -> Result<(HWND, GpuCore), String> {
    let ghost = create_noredir_ghost(x, y, w, h)?;
    c.ghosts_created += 1;
    match create_gpu_core_reuse(pd, ghost, w as u32, h as u32) {
        Ok(core) => {
            c.swapchains_created += 1;
            c.rtvs_created += 1;
            c.dcomp_devices_created += 1;
            c.dcomp_targets_created += 1;
            c.dcomp_visuals_created += 1;
            c.core_trees_created += 1;
            Ok((ghost, core))
        }
        Err(e) => {
            unsafe {
                let _ = DestroyWindow(ghost);
            }
            c.ghosts_destroyed += 1;
            Err(e)
        }
    }
}

fn drop_reuse_core(core: GpuCore, ghost: HWND, c: &mut Counters) {
    shutdown_gpu_core(core, ghost);
    c.rtvs_destroyed += 1;
    c.dcomp_visuals_destroyed += 1;
    c.dcomp_targets_destroyed += 1;
    c.dcomp_devices_destroyed += 1;
    c.swapchains_destroyed += 1;
    c.ghosts_destroyed += 1;
    c.core_trees_destroyed += 1;
}

fn idle_observe(
    variant: &str,
    t0: i64,
    freq: i64,
    probe: Option<&GpuMemProbe>,
    c: &Counters,
) {
    let start = Instant::now();
    for sec in [1u64, 2, 5, 10, 15, 20, 25, 30] {
        let target = Duration::from_secs(sec);
        if let Some(rem) = target.checked_sub(start.elapsed()) {
            std::thread::sleep(rem);
        }
        sample(variant, "idle", "idle", -1, sec as i32, t0, freq, probe, c);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run_rootcause(
    variant: &str,
    cycles: usize,
    warmup: usize,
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
    let mut c = Counters::default();

    // Baseline before any DXGI/D3D object exists (including the probe itself).
    sample(variant, "baseline", "baseline", -1, -1, t0, freq, None, &c);

    let has_gpu = variant != "empty";
    let probe = if has_gpu {
        let p = GpuMemProbe::new();
        sample(
            variant,
            "after_probe",
            "baseline",
            -1,
            -1,
            t0,
            freq,
            Some(&p),
            &c,
        );
        Some(p)
    } else {
        None
    };
    let probe_ref = probe.as_ref();

    match variant {
        "empty" => {
            for w in 0..warmup {
                std::thread::sleep(Duration::from_millis(30));
                sample(variant, "after_cycle", "warmup", w as i32, -1, t0, freq, probe_ref, &c);
            }
            for cyc in 0..cycles {
                std::thread::sleep(Duration::from_millis(30));
                sample(variant, "after_cycle", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
            }
            sample(variant, "after_cleanup", "final", -1, 0, t0, freq, probe_ref, &c);
            idle_observe(variant, t0, freq, probe_ref, &c);
        }
        "device-fresh" => {
            for w in 0..warmup {
                let (dev, ctx) = raw_device()?;
                c.devices_created += 1;
                drop(ctx);
                drop(dev);
                c.devices_destroyed += 1;
                sample(variant, "after_destroy", "warmup", w as i32, -1, t0, freq, probe_ref, &c);
            }
            for cyc in 0..cycles {
                let (dev, ctx) = raw_device()?;
                c.devices_created += 1;
                sample(variant, "after_create", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
                drop(ctx);
                drop(dev);
                c.devices_destroyed += 1;
                sample(variant, "after_destroy", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
            }
            sample(variant, "after_cleanup", "final", -1, 0, t0, freq, probe_ref, &c);
            idle_observe(variant, t0, freq, probe_ref, &c);
        }
        "dcomp-tree-fresh" => {
            for w in 0..warmup {
                let (ghost, core) = make_fresh_core(canvas.left, canvas.top, cw, ch, &mut c)?;
                drop_fresh_core(core, ghost, &mut c);
                sample(variant, "after_destroy", "warmup", w as i32, -1, t0, freq, probe_ref, &c);
            }
            for cyc in 0..cycles {
                let (ghost, core) = make_fresh_core(canvas.left, canvas.top, cw, ch, &mut c)?;
                sample(variant, "after_create", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
                drop_fresh_core(core, ghost, &mut c);
                sample(variant, "after_destroy", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
            }
            sample(variant, "after_cleanup", "final", -1, 0, t0, freq, probe_ref, &c);
            idle_observe(variant, t0, freq, probe_ref, &c);
        }
        "dcomp-tree-persistent" => {
            let pd = create_persistent_device()?;
            c.devices_created += 1;
            sample(variant, "persistent_init", "baseline", -1, -1, t0, freq, probe_ref, &c);
            for w in 0..warmup {
                let (ghost, core) =
                    make_reuse_core(&pd, canvas.left, canvas.top, cw, ch, &mut c)?;
                drop_reuse_core(core, ghost, &mut c);
                sample(variant, "after_destroy", "warmup", w as i32, -1, t0, freq, probe_ref, &c);
            }
            for cyc in 0..cycles {
                let (ghost, core) =
                    make_reuse_core(&pd, canvas.left, canvas.top, cw, ch, &mut c)?;
                sample(variant, "after_create", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
                drop_reuse_core(core, ghost, &mut c);
                sample(variant, "after_destroy", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
            }
            drop(pd);
            c.devices_destroyed += 1;
            sample(variant, "after_cleanup", "final", -1, 0, t0, freq, probe_ref, &c);
            idle_observe(variant, t0, freq, probe_ref, &c);
        }
        "pipeline-fresh" => {
            for w in 0..warmup {
                let (ghost, core) = make_fresh_core(canvas.left, canvas.top, cw, ch, &mut c)?;
                let mp = create_mesh_pipeline(
                    &core, cw as u32, ch as u32, cfg.tiles, cfg.src_w, cfg.src_h, image,
                    canvas.left, canvas.top,
                )?;
                c.pipelines_created += 1;
                drop(mp);
                c.pipelines_destroyed += 1;
                drop_fresh_core(core, ghost, &mut c);
                sample(variant, "after_destroy", "warmup", w as i32, -1, t0, freq, probe_ref, &c);
            }
            for cyc in 0..cycles {
                let (ghost, core) = make_fresh_core(canvas.left, canvas.top, cw, ch, &mut c)?;
                let mp = create_mesh_pipeline(
                    &core, cw as u32, ch as u32, cfg.tiles, cfg.src_w, cfg.src_h, image,
                    canvas.left, canvas.top,
                )?;
                c.pipelines_created += 1;
                sample(variant, "after_create", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
                drop(mp);
                c.pipelines_destroyed += 1;
                drop_fresh_core(core, ghost, &mut c);
                sample(variant, "after_destroy", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
            }
            sample(variant, "after_cleanup", "final", -1, 0, t0, freq, probe_ref, &c);
            idle_observe(variant, t0, freq, probe_ref, &c);
        }
        "pipeline-persistent" => {
            // Keep one device + core tree alive; only create/drop the mesh pipeline per cycle.
            let (ghost, core) = make_fresh_core(canvas.left, canvas.top, cw, ch, &mut c)?;
            sample(variant, "persistent_init", "baseline", -1, -1, t0, freq, probe_ref, &c);
            for w in 0..warmup {
                let mp = create_mesh_pipeline(
                    &core, cw as u32, ch as u32, cfg.tiles, cfg.src_w, cfg.src_h, image,
                    canvas.left, canvas.top,
                )?;
                c.pipelines_created += 1;
                drop(mp);
                c.pipelines_destroyed += 1;
                sample(variant, "after_destroy", "warmup", w as i32, -1, t0, freq, probe_ref, &c);
            }
            for cyc in 0..cycles {
                let mp = create_mesh_pipeline(
                    &core, cw as u32, ch as u32, cfg.tiles, cfg.src_w, cfg.src_h, image,
                    canvas.left, canvas.top,
                )?;
                c.pipelines_created += 1;
                sample(variant, "after_create", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
                drop(mp);
                c.pipelines_destroyed += 1;
                sample(variant, "after_destroy", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
            }
            drop_fresh_core(core, ghost, &mut c);
            sample(variant, "after_cleanup", "final", -1, 0, t0, freq, probe_ref, &c);
            idle_observe(variant, t0, freq, probe_ref, &c);
        }
        "pipeline-persistent-flush" => {
            // Minimal-fix experiment: same as pipeline-persistent, but submit/flush the D3D11
            // command queue after releasing the pipeline so deferred destruction can complete.
            let (ghost, core) = make_fresh_core(canvas.left, canvas.top, cw, ch, &mut c)?;
            sample(variant, "persistent_init", "baseline", -1, -1, t0, freq, probe_ref, &c);
            for w in 0..warmup {
                let mp = create_mesh_pipeline(
                    &core, cw as u32, ch as u32, cfg.tiles, cfg.src_w, cfg.src_h, image,
                    canvas.left, canvas.top,
                )?;
                c.pipelines_created += 1;
                drop(mp);
                c.pipelines_destroyed += 1;
                unsafe { core.context.Flush(); }
                sample(variant, "after_destroy", "warmup", w as i32, -1, t0, freq, probe_ref, &c);
            }
            for cyc in 0..cycles {
                let mp = create_mesh_pipeline(
                    &core, cw as u32, ch as u32, cfg.tiles, cfg.src_w, cfg.src_h, image,
                    canvas.left, canvas.top,
                )?;
                c.pipelines_created += 1;
                sample(variant, "after_create", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
                drop(mp);
                c.pipelines_destroyed += 1;
                unsafe { core.context.Flush(); }
                sample(variant, "after_destroy", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
            }
            drop_fresh_core(core, ghost, &mut c);
            sample(variant, "after_cleanup", "final", -1, 0, t0, freq, probe_ref, &c);
            idle_observe(variant, t0, freq, probe_ref, &c);
        }
        "pipeline-keep-submit" => {
            // Keep device + core tree + pipeline alive; repeatedly submit frames.
            let (ghost, core) = make_fresh_core(canvas.left, canvas.top, cw, ch, &mut c)?;
            let mp = create_mesh_pipeline(
                &core, cw as u32, ch as u32, cfg.tiles, cfg.src_w, cfg.src_h, image,
                canvas.left, canvas.top,
            )?;
            c.pipelines_created += 1;
            set_viewport(&core, cw as u32, ch as u32);
            bind_mesh_state(&core, &mp);
            sample(variant, "setup", "baseline", -1, -1, t0, freq, probe_ref, &c);
            for w in 0..warmup {
                let (presented, _deg, _pl, _pnl) = run_frames(
                    &core, &mp, ghost, cfg, src_rect, target_rect, probe_ref.unwrap(),
                )?;
                c.frame_submits += presented as u64;
                sample(variant, "after_round", "warmup", w as i32, -1, t0, freq, probe_ref, &c);
            }
            for cyc in 0..cycles {
                let (presented, _deg, _pl, _pnl) = run_frames(
                    &core, &mp, ghost, cfg, src_rect, target_rect, probe_ref.unwrap(),
                )?;
                c.frame_submits += presented as u64;
                sample(variant, "after_round", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
            }
            drop(mp);
            c.pipelines_destroyed += 1;
            drop_fresh_core(core, ghost, &mut c);
            sample(variant, "after_cleanup", "final", -1, 0, t0, freq, probe_ref, &c);
            idle_observe(variant, t0, freq, probe_ref, &c);
        }
        "full-persistent" => {
            let pd = create_persistent_device()?;
            c.devices_created += 1;
            sample(variant, "persistent_init", "baseline", -1, -1, t0, freq, probe_ref, &c);
            for w in 0..warmup {
                let (ghost, core) =
                    make_reuse_core(&pd, canvas.left, canvas.top, cw, ch, &mut c)?;
                let mp = create_mesh_pipeline(
                    &core, cw as u32, ch as u32, cfg.tiles, cfg.src_w, cfg.src_h, image,
                    canvas.left, canvas.top,
                )?;
                c.pipelines_created += 1;
                set_viewport(&core, cw as u32, ch as u32);
                bind_mesh_state(&core, &mp);
                let _ = run_frames(
                    &core, &mp, ghost, cfg, src_rect, target_rect, probe_ref.unwrap(),
                )?;
                drop(mp);
                c.pipelines_destroyed += 1;
                drop_reuse_core(core, ghost, &mut c);
                sample(variant, "after_destroy", "warmup", w as i32, -1, t0, freq, probe_ref, &c);
            }
            for cyc in 0..cycles {
                let (ghost, core) =
                    make_reuse_core(&pd, canvas.left, canvas.top, cw, ch, &mut c)?;
                let mp = create_mesh_pipeline(
                    &core, cw as u32, ch as u32, cfg.tiles, cfg.src_w, cfg.src_h, image,
                    canvas.left, canvas.top,
                )?;
                c.pipelines_created += 1;
                set_viewport(&core, cw as u32, ch as u32);
                bind_mesh_state(&core, &mp);
                sample(variant, "after_create", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
                let (presented, _deg, _pl, _pnl) = run_frames(
                    &core, &mp, ghost, cfg, src_rect, target_rect, probe_ref.unwrap(),
                )?;
                c.frame_submits += presented as u64;
                sample(variant, "after_frames", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
                drop(mp);
                c.pipelines_destroyed += 1;
                drop_reuse_core(core, ghost, &mut c);
                sample(variant, "after_destroy", "measured", cyc as i32, -1, t0, freq, probe_ref, &c);
            }
            drop(pd);
            c.devices_destroyed += 1;
            sample(variant, "after_cleanup", "final", -1, 0, t0, freq, probe_ref, &c);
            idle_observe(variant, t0, freq, probe_ref, &c);
        }
        other => return Err(format!("unknown rootcause variant: {other}")),
    }
    Ok(())
}
