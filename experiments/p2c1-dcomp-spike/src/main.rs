//! P2-C1 standalone spike entry point.
//! Modes: cpu | dcomp | compat | layered-probe
#![allow(non_snake_case)]

mod cpu;
mod cpumicro;
mod dcomp;
mod lifecycle;
mod rootcause;
mod util;

use crate::cpu::BenchConfig;
use crate::util::*;
use lumen_protocol::RectI32;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

fn arg_val(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let args: Vec<String> = std::env::args().collect();
    let mode = arg_val(&args, "--mode").unwrap_or_else(|| "cpu".to_string());
    let runs: usize = arg_val(&args, "--runs")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let frames: usize = arg_val(&args, "--frames")
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    let tiles: usize = arg_val(&args, "--tiles")
        .and_then(|s| s.parse().ok())
        .unwrap_or(24);
    let src_w: u32 = arg_val(&args, "--src-w")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1207);
    let src_h: u32 = arg_val(&args, "--src-h")
        .and_then(|s| s.parse().ok())
        .unwrap_or(841);
    let interval_ms: f64 = arg_val(&args, "--interval-ms")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1000.0 / 60.0);
    let sync: u32 = arg_val(&args, "--sync")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let variant = arg_val(&args, "--variant").unwrap_or_else(|| "full-fresh".to_string());
    let cycles: usize = arg_val(&args, "--cycles")
        .and_then(|s| s.parse().ok())
        .unwrap_or(8);
    let idle_ms: u64 = arg_val(&args, "--idle-ms")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1000);
    let final_idle_ms: u64 = arg_val(&args, "--final-idle-ms")
        .and_then(|s| s.parse().ok())
        .unwrap_or(3000);
    let warmup: usize = arg_val(&args, "--warmup")
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);

    match mode.as_str() {
        "compat" => {
            println!("{}", dcomp::run_compat());
        }
        "layered-probe" => {
            println!("{}", dcomp::run_layered_probe());
        }
        "verify-mesh" | "lifecycle" | "rootcause" | "cpu-micro" => {
            let (vx, vy, vw, vh) = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
                )
            };
            let mon_union = RectI32::new(vx, vy, vx + vw, vy + vh);
            let src_rect = RectI32::new(134, 125, 134 + src_w as i32, 125 + src_h as i32);
            let target_rect = RectI32::new(679, 1020, 707, 1061);
            let image = make_test_image(src_w, src_h);
            let cfg = BenchConfig {
                frames,
                tiles,
                src_w,
                src_h,
                interval_ms,
            };
            if mode == "verify-mesh" {
                println!(
                    "{}",
                    dcomp::run_verify_mesh(&cfg, src_rect, target_rect, mon_union, &image)
                );
            } else if mode == "rootcause" {
                if let Err(e) = rootcause::run_rootcause(
                    &variant,
                    cycles,
                    warmup,
                    &cfg,
                    src_rect,
                    target_rect,
                    mon_union,
                    &image,
                ) {
                    println!("{{\"ok\":false,\"mode\":\"b2_rootcause\",\"error\":\"{}\"}}", e.replace('"', "'"));
                    std::process::exit(1);
                }
            } else if mode == "cpu-micro" {
                println!(
                    "{}",
                    cpumicro::run_cpu_micro(&cfg, src_rect, target_rect, mon_union, &image)
                );
            } else if let Err(e) = lifecycle::run_lifecycle(
                &variant,
                cycles,
                idle_ms,
                final_idle_ms,
                &cfg,
                src_rect,
                target_rect,
                mon_union,
                &image,
            ) {
                println!("{{\"ok\":false,\"mode\":\"lifecycle\",\"error\":\"{}\"}}", e.replace('"', "'"));
                std::process::exit(1);
            }
        }
        "cpu" | "dcomp" | "dcomp-keepalive" => {
            let (vx, vy, vw, vh) = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
                )
            };
            let mon_union = RectI32::new(vx, vy, vx + vw, vy + vh);
            let src_rect = RectI32::new(134, 125, 134 + src_w as i32, 125 + src_h as i32);
            // Target column center x=693 (matches P2-B Notepad / test-app target region at 125% DPI).
            let target_rect = RectI32::new(679, 1020, 707, 1061);
            let image = make_test_image(src_w, src_h);
            let cfg = BenchConfig {
                frames,
                tiles,
                src_w,
                src_h,
                interval_ms,
            };
            let persistent = if mode == "dcomp-keepalive" {
                match dcomp::create_persistent_device() {
                    Ok(p) => Some(p),
                    Err(e) => {
                        println!("{{\"ok\":false,\"error\":\"{}\"}}", e.replace('"', "'"));
                        None
                    }
                }
            } else {
                None
            };
            if mode == "dcomp-keepalive" && persistent.is_none() {
                return;
            }
            for run in 0..runs {
                let line = if mode == "cpu" {
                    cpu::run_cpu(&cfg, src_rect, target_rect, mon_union, &image)
                } else {
                    dcomp::run_dcomp(&cfg, src_rect, target_rect, mon_union, &image, sync, persistent.as_ref())
                };
                println!("{}", line);
                if run + 1 < runs {
                    std::thread::sleep(std::time::Duration::from_millis(120));
                }
            }
            if let Some(pd) = persistent {
                let cold = pd.init_ms;
                drop(pd);
                std::thread::sleep(std::time::Duration::from_millis(150));
                let probe = GpuMemProbe::new();
                let (gl, gnl) = probe.query_mb();
                let pm = proc_metrics();
                println!(
                    "{{\"ok\":true,\"mode\":\"dcomp_keepalive_final\",\"cold_device_init_ms\":{cold:.3},\"handles\":{},\"gdi\":{},\"user\":{},\"ws_mb\":{:.2},\"private_mb\":{:.2},\"gpu_local_mb\":{:.2},\"gpu_nonlocal_mb\":{:.2}}}",
                    pm.handles, pm.gdi_objects, pm.user_objects, pm.ws_mb, pm.private_mb, gl, gnl
                );
            }
        }
        other => {
            eprintln!("unknown --mode {other} (expected cpu|dcomp|dcomp-keepalive|compat|layered-probe|verify-mesh|lifecycle|rootcause|cpu-micro)");
            std::process::exit(2);
        }
    }
}
