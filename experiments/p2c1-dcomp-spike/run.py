#!/usr/bin/env python3
"""P2-C1 spike orchestrator: runs CPU layered baseline, DComp benchmark (sync 0/1),
compatibility checks and the layered-window probe; saves raw JSON and a summary.
Standalone experiment script — does not touch the product workspace."""
import argparse
import json
import os
import re
import statistics as st
import subprocess
import sys
import threading
import time


def run_json_lines(cmd, timeout=60):
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    out = p.stdout.strip().splitlines()
    err = p.stderr.strip()
    rows = []
    bad = []
    for line in out:
        line = line.strip()
        if not line:
            continue
        try:
            rows.append(json.loads(line))
        except Exception as e:
            bad.append({"line": line, "error": str(e)})
    return {"cmd": cmd, "returncode": p.returncode, "stderr": err, "rows": rows, "bad": bad}


def run_json_single(cmd, timeout=90):
    res = run_json_lines(cmd, timeout)
    row = res["rows"][0] if res["rows"] else None
    return {"cmd": cmd, "returncode": res["returncode"], "stderr": res["stderr"], "json": row, "bad": res["bad"]}


def sample_gpu_util(pid, spike_cmd, seconds=4, interval=1):
    """Runs spike_cmd while sampling \\GPU Engine(*)\\Utilization Percentage via PowerShell."""
    ps_cmd = [
        "powershell", "-NoProfile", "-Command",
        f"Get-Counter '\\GPU Engine(*)\\Utilization Percentage' -SampleInterval {interval} -MaxSamples {seconds} "
        "| ForEach-Object { $_.CounterSamples | ForEach-Object { '{0},{1}' -f $_.InstanceName, $_.CookedValue } }"
    ]
    proc = subprocess.Popen(spike_cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    ps = subprocess.Popen(ps_cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    out, err = proc.communicate(timeout=60)
    ps_out, ps_err = ps.communicate(timeout=30)
    rows = []
    for line in out.strip().splitlines():
        try:
            rows.append(json.loads(line))
        except Exception:
            pass
    samples = []
    pat = re.compile(r"pid_(\d+)_(.+)")
    for line in ps_out.splitlines():
        line = line.strip()
        if not line or "," not in line:
            continue
        inst, val = line.rsplit(",", 1)
        m = pat.match(inst)
        if not m:
            continue
        if int(m.group(1)) != pid:
            continue
        try:
            samples.append({"engine": m.group(2), "pct": float(val)})
        except Exception:
            pass
    # aggregate per timestamp-ish: PowerShell flattens samples without timestamps; group by count
    # of samples/seconds is not preserved, so report raw entries and max per engine.
    engines = {}
    for s in samples:
        engines.setdefault(s["engine"], []).append(s["pct"])
    per_engine = {k: {"n": len(v), "avg": round(st.mean(v), 2), "max": round(max(v), 2)} for k, v in engines.items()}
    total_avg = round(sum(v["avg"] for v in per_engine.values()), 2) if per_engine else None
    return {
        "spike_returncode": proc.returncode,
        "spike_stderr": err.strip(),
        "ps_returncode": ps.returncode,
        "ps_stderr": ps_err.strip(),
        "rows_parsed": len(rows),
        "per_engine": per_engine,
        "sum_engine_avg_pct": total_avg,
        "raw_count": len(samples),
    }


def summarize_runs(rows, fields):
    out = {"n": len(rows)}
    for f in fields:
        vals = [r.get(f) for r in rows if isinstance(r.get(f), (int, float))]
        if vals:
            out[f] = {
                "avg": round(st.mean(vals), 3),
                "median": round(st.median(vals), 3),
                "min": round(min(vals), 3),
                "max": round(max(vals), 3),
            }
    return out


def stat_fields(row, prefix):
    d = row.get(prefix) or {}
    return {f"{prefix}_{k}": d.get(k) for k in ("p50", "p95", "max", "n")}


def flatten(row):
    flat = {k: v for k, v in row.items() if not isinstance(v, (dict, list))}
    for p in ("steady_raster_ms", "steady_submit_ms", "steady_frame_total_ms", "steady_interval_ms",
              "steady_cpu_work_ms", "steady_draw_ms", "steady_present_ms"):
        if p in row:
            flat.update(stat_fields(row, p))
    if "gpu_mem_peak_mb" in row:
        flat["gpu_peak_local_mb"] = row["gpu_mem_peak_mb"][0]
        flat["gpu_peak_nonlocal_mb"] = row["gpu_mem_peak_mb"][1]
    if "gpu_mem_after_cleanup_mb" in row:
        flat["gpu_after_local_mb"] = row["gpu_mem_after_cleanup_mb"][0]
        flat["gpu_after_nonlocal_mb"] = row["gpu_mem_after_cleanup_mb"][1]
    if "gpu_mem_after_init_mb" in row:
        flat["gpu_init_local_mb"] = row["gpu_mem_after_init_mb"][0]
        flat["gpu_init_nonlocal_mb"] = row["gpu_mem_after_init_mb"][1]
    if "gpu_mem_before_mb" in row:
        flat["gpu_before_local_mb"] = row["gpu_mem_before_mb"][0]
        flat["gpu_before_nonlocal_mb"] = row["gpu_mem_before_mb"][1]
    return flat


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--spike", default=r"experiments\p2c1-dcomp-spike\target\release\p2c1-spike.exe")
    ap.add_argument("--out", default=r"target\p2c1_evidence\spike")
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--frames", type=int, default=20)
    ap.add_argument("--tiles", type=int, default=24)
    ap.add_argument("--src-w", type=int, default=1207)
    ap.add_argument("--src-h", type=int, default=841)
    ap.add_argument("--skip-gpu-util", action="store_true")
    args = ap.parse_args()

    os.makedirs(args.out, exist_ok=True)
    spike = os.path.abspath(args.spike)
    if not os.path.exists(spike):
        print("MISSING spike binary:", spike)
        sys.exit(2)

    common = ["--frames", str(args.frames), "--tiles", str(args.tiles),
              "--src-w", str(args.src_w), "--src-h", str(args.src_h)]
    result = {"spike": spike, "frames": args.frames, "tiles": args.tiles,
              "src_w": args.src_w, "src_h": args.src_h, "runs_requested": args.runs}

    # 1) CPU layered baseline
    cpu_res = run_json_lines([spike, "--mode", "cpu", "--runs", str(args.runs)] + common)
    result["cpu_raw"] = cpu_res
    cpu_rows = [r for r in cpu_res["rows"] if r.get("ok")]
    cpu_flat = [flatten(r) for r in cpu_rows]
    result["cpu_summary"] = summarize_runs(cpu_flat, [
        "canvas_w", "canvas_h", "init_ms", "init_window_ms", "init_dib_ms",
        "first_raster_ms", "first_submit_ms", "first_dwmflush_ms", "first_total_ms", "first_frame_wall_ms",
        "steady_raster_ms_p50", "steady_raster_ms_p95", "steady_raster_ms_max",
        "steady_submit_ms_p50", "steady_submit_ms_p95", "steady_submit_ms_max",
        "steady_frame_total_ms_p50", "steady_frame_total_ms_p95", "steady_frame_total_ms_max",
        "steady_interval_ms_p50", "steady_interval_ms_p95", "steady_interval_ms_max",
        "loop_cpu_one_core_pct", "total_cpu_one_core_pct", "cleanup_ms",
        "ws_mb_before", "ws_mb_after", "private_mb_before", "private_mb_after",
        "handles_before", "handles_after", "gdi_before", "gdi_after", "user_before", "user_after",
    ])

    # 2) DComp sync 0 and sync 1
    for sync in (0, 1):
        key = f"dcomp_sync{sync}"
        res = run_json_lines([spike, "--mode", "dcomp", "--sync", str(sync), "--runs", str(args.runs)] + common)
        result[f"{key}_raw"] = res
        rows = [r for r in res["rows"] if r.get("ok")]
        flat = [flatten(r) for r in rows]
        result[f"{key}_summary"] = summarize_runs(flat, [
            "canvas_w", "canvas_h", "init_ms", "init_window_ms", "init_device_swapchain_dcomp_ms",
            "init_device_ms", "init_swapchain_ms", "init_dcomp_ms",
            "init_pipeline_texture_ms", "init_shader_compile_ms", "init_pipeline_resources_ms", "init_bind_ms",
            "first_cpu_work_ms", "first_draw_ms", "first_present_ms", "first_submit_ms",
            "first_dwmflush_ms", "first_total_ms", "first_frame_wall_ms",
            "steady_cpu_work_ms_p50", "steady_cpu_work_ms_p95", "steady_cpu_work_ms_max",
            "steady_draw_ms_p50", "steady_draw_ms_p95", "steady_draw_ms_max",
            "steady_present_ms_p50", "steady_present_ms_p95", "steady_present_ms_max",
            "steady_submit_ms_p50", "steady_submit_ms_p95", "steady_submit_ms_max",
            "steady_frame_total_ms_p50", "steady_frame_total_ms_p95", "steady_frame_total_ms_max",
            "steady_interval_ms_p50", "steady_interval_ms_p95", "steady_interval_ms_max",
            "loop_cpu_one_core_pct", "total_cpu_one_core_pct", "cleanup_ms",
            "gpu_before_local_mb", "gpu_init_local_mb", "gpu_peak_local_mb", "gpu_after_local_mb",
            "gpu_before_nonlocal_mb", "gpu_init_nonlocal_mb", "gpu_peak_nonlocal_mb", "gpu_after_nonlocal_mb",
            "ws_mb_before", "ws_mb_after", "private_mb_before", "private_mb_after",
            "handles_before", "handles_after", "gdi_before", "gdi_after", "user_before", "user_after",
        ])

    # 2b) DComp keepalive (persistent D3D11 device across runs; per-animation swapchain/DComp/pipeline)
    ka_res = run_json_lines([spike, "--mode", "dcomp-keepalive", "--sync", "0", "--runs", str(args.runs)] + common)
    result["dcomp_keepalive_raw"] = ka_res
    ka_rows = [r for r in ka_res["rows"] if r.get("ok") and r.get("mode") == "dcomp"]
    ka_flat = [flatten(r) for r in ka_rows]
    result["dcomp_keepalive_summary"] = summarize_runs(ka_flat, [
        "cold_device_init_ms", "init_ms", "init_window_ms", "init_swapchain_ms", "init_dcomp_ms",
        "init_shader_compile_ms", "init_pipeline_resources_ms", "init_pipeline_texture_ms",
        "first_cpu_work_ms", "first_draw_ms", "first_present_ms", "first_submit_ms",
        "first_dwmflush_ms", "first_total_ms", "first_frame_wall_ms",
        "steady_cpu_work_ms_p50", "steady_draw_ms_p50", "steady_draw_ms_p95",
        "steady_present_ms_p50", "steady_present_ms_p95", "steady_submit_ms_p50", "steady_submit_ms_p95",
        "steady_frame_total_ms_p50", "steady_frame_total_ms_p95", "steady_frame_total_ms_max",
        "steady_interval_ms_p50", "steady_interval_ms_p95", "steady_interval_ms_max",
        "loop_cpu_one_core_pct", "total_cpu_one_core_pct", "cleanup_ms",
        "gpu_peak_local_mb", "gpu_after_local_mb", "gpu_peak_nonlocal_mb", "gpu_after_nonlocal_mb",
        "ws_mb_before", "ws_mb_after", "private_mb_before", "private_mb_after",
        "handles_before", "handles_after", "gdi_before", "gdi_after", "user_before", "user_after",
    ])
    result["dcomp_keepalive_final"] = [r for r in ka_res["rows"] if r.get("mode") == "dcomp_keepalive_final"]

    # 3) Compatibility checks
    result["compat"] = run_json_single([spike, "--mode", "compat"])
    result["layered_probe"] = run_json_single([spike, "--mode", "layered-probe"])

    # 4) GPU utilization sampling (longer loop, 8 runs) for CPU and DComp sync0/sync1
    if not args.skip_gpu_util:
        util = {}
        for name, extra in (("cpu", ["--mode", "cpu"]), ("dcomp_sync0", ["--mode", "dcomp", "--sync", "0"]),
                            ("dcomp_sync1", ["--mode", "dcomp", "--sync", "1"])):
            # spawn so we know the pid; sample_gpu_util launches its own child, so replicate here.
            cmd = [spike] + extra + ["--runs", "8"] + common
            ps_cmd = [
                "powershell", "-NoProfile", "-Command",
                "Get-Counter '\\GPU Engine(*)\\Utilization Percentage' -SampleInterval 1 -MaxSamples 4 "
                "| ForEach-Object { $_.CounterSamples | ForEach-Object { '{0},{1}' -f $_.InstanceName, $_.CookedValue } }"
            ]
            p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            ps = subprocess.Popen(ps_cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            out, err = p.communicate(timeout=90)
            ps_out, ps_err = ps.communicate(timeout=40)
            pat = re.compile(r"pid_(\d+)_(.+)")
            engines = {}
            for line in ps_out.splitlines():
                line = line.strip()
                if not line or "," not in line:
                    continue
                inst, val = line.rsplit(",", 1)
                m = pat.match(inst)
                if not m or int(m.group(1)) != p.pid:
                    continue
                try:
                    v = float(val)
                except Exception:
                    continue
                engines.setdefault(m.group(2), []).append(v)
            per_engine = {k: {"n": len(v), "avg": round(st.mean(v), 2), "max": round(max(v), 2)}
                          for k, v in engines.items()}
            util[name] = {
                "spike_returncode": p.returncode,
                "spike_stderr": err.strip()[:500],
                "ps_returncode": ps.returncode,
                "ps_stderr": ps_err.strip()[:300],
                "rows": len([l for l in out.splitlines() if l.strip()]),
                "per_engine": per_engine,
                "sum_engine_avg_pct": round(sum(v["avg"] for v in per_engine.values()), 2) if per_engine else None,
            }
        result["gpu_utilization"] = util

    with open(os.path.join(args.out, "spike_results.json"), "w", encoding="utf-8") as f:
        json.dump(result, f, ensure_ascii=False, indent=2)
    # Compact console summary
    print(json.dumps({
        "cpu_summary": result["cpu_summary"],
        "dcomp_sync0_summary": result.get("dcomp_sync0_summary"),
        "dcomp_sync1_summary": result.get("dcomp_sync1_summary"),
        "dcomp_keepalive_summary": result.get("dcomp_keepalive_summary"),
        "dcomp_keepalive_final": result.get("dcomp_keepalive_final"),
        "compat": result["compat"].get("json"),
        "layered_probe": result["layered_probe"].get("json"),
        "gpu_utilization": result.get("gpu_utilization"),
    }, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
