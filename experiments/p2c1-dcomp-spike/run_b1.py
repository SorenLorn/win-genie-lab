#!/usr/bin/env python3
"""P2-C1-B.1 orchestrator: fair CPU/DComp benchmark + mesh coordinate verification +
multi-cycle resource lifecycle runs with optional external GPU Process Memory sampling.
Standalone experiment script; does not touch the product workspace."""
import argparse
import hashlib
import json
import os
import statistics as st
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.abspath(__file__))


def run_lines(cmd, timeout=180):
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    rows, bad = [], []
    for line in p.stdout.splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            rows.append(json.loads(line))
        except Exception as e:
            bad.append({"line": line[:300], "error": str(e)})
    return {"cmd": cmd, "returncode": p.returncode, "stderr": p.stderr.strip(), "rows": rows, "bad": bad}


def run_single(cmd, timeout=120):
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    row = None
    try:
        for line in p.stdout.splitlines():
            line = line.strip()
            if line:
                row = json.loads(line)
                break
    except Exception:
        pass
    return {"cmd": cmd, "returncode": p.returncode, "stderr": p.stderr.strip(), "json": row}


def summarize(rows, fields):
    out = {"n": len(rows)}
    for f in fields:
        vals = []
        for r in rows:
            v = r.get(f)
            if isinstance(v, (int, float)) and not isinstance(v, bool):
                vals.append(float(v))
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


def flatten_bench(row):
    flat = {k: v for k, v in row.items() if not isinstance(v, (dict, list))}
    for p in ("steady_raster_ms", "steady_submit_ms", "steady_frame_total_ms", "steady_interval_ms",
              "steady_cpu_work_ms", "steady_draw_ms", "steady_present_ms"):
        if p in row:
            flat.update(stat_fields(row, p))
    if "gpu_mem_before_mb" in row:
        flat["gpu_before_local_mb"], flat["gpu_before_nonlocal_mb"] = row["gpu_mem_before_mb"]
    if "gpu_mem_after_init_mb" in row:
        flat["gpu_init_local_mb"], flat["gpu_init_nonlocal_mb"] = row["gpu_mem_after_init_mb"]
    if "gpu_mem_peak_mb" in row:
        flat["gpu_peak_local_mb"], flat["gpu_peak_nonlocal_mb"] = row["gpu_mem_peak_mb"]
    if "gpu_mem_after_cleanup_mb" in row:
        flat["gpu_after_local_mb"], flat["gpu_after_nonlocal_mb"] = row["gpu_mem_after_cleanup_mb"]
    return flat


BENCH_FIELDS = [
    "canvas_left", "canvas_top", "canvas_w", "canvas_h", "presented", "degenerate", "present_failures",
    "init_ms", "init_window_ms", "init_dib_ms", "init_device_ms", "init_swapchain_ms", "init_dcomp_ms",
    "init_shader_compile_ms", "init_pipeline_resources_ms", "cold_device_init_ms",
    "first_raster_ms", "first_submit_ms", "first_draw_ms", "first_dwmflush_ms", "first_total_ms",
    "first_frame_wall_ms",
    "steady_raster_ms_p50", "steady_raster_ms_p95", "steady_raster_ms_max",
    "steady_draw_ms_p50", "steady_draw_ms_p95", "steady_draw_ms_max",
    "steady_submit_ms_p50", "steady_submit_ms_p95", "steady_submit_ms_max",
    "steady_frame_total_ms_p50", "steady_frame_total_ms_p95", "steady_frame_total_ms_max",
    "steady_interval_ms_p50", "steady_interval_ms_p95", "steady_interval_ms_max",
    "loop_cpu_one_core_pct", "total_cpu_one_core_pct", "cleanup_ms",
    "gpu_init_local_mb", "gpu_init_nonlocal_mb", "gpu_peak_local_mb", "gpu_peak_nonlocal_mb",
    "gpu_after_local_mb", "gpu_after_nonlocal_mb",
    "handles_before", "handles_after", "gdi_before", "gdi_after", "user_before", "user_after",
    "ws_mb_before", "ws_mb_after", "private_mb_before", "private_mb_after",
]


def parse_sampler(path):
    rows = []
    if not os.path.exists(path):
        return {"rows": 0, "error": "missing sampler file"}
    for line in open(path, encoding="utf-8-sig"):
        parts = line.strip().split(",")
        if len(parts) < 5:
            continue
        try:
            ts = int(parts[0])
            pid = int(parts[1])
            inst, kind = parts[2], parts[3]
            val = float(parts[4])
        except Exception:
            continue
        rows.append({"ts": ts, "pid": pid, "instance": inst, "kind": kind, "bytes": val})
    out = {"rows": len(rows)}
    for kind in ("dedicated", "shared"):
        vals = [r["bytes"] for r in rows if r["kind"] == kind]
        if vals:
            out[kind] = {
                "n": len(vals),
                "min_mb": round(min(vals) / 1048576.0, 3),
                "max_mb": round(max(vals) / 1048576.0, 3),
                "last_mb": round(vals[-1] / 1048576.0, 3),
                "values_mb": [round(v / 1048576.0, 3) for v in vals],
            }
    return out


def run_lifecycle_variant(spike, common, variant, cycles, idle_ms, final_idle_ms, out_dir):
    cmd = [spike, "--mode", "lifecycle", "--variant", variant, "--cycles", str(cycles),
           "--idle-ms", str(idle_ms), "--final-idle-ms", str(final_idle_ms)] + common
    sampler_csv = os.path.join(out_dir, f"gpu_proc_mem_{variant}.csv")
    if os.path.exists(sampler_csv):
        os.remove(sampler_csv)
    ps1 = os.path.join(ROOT, "gpu_proc_mem_sampler.ps1")
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    ps = subprocess.Popen(
        ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", ps1,
         "-TargetPid", str(proc.pid), "-OutFile", sampler_csv, "-DurationSec", "90"],
        stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    out, err = proc.communicate(timeout=150)
    try:
        ps.wait(timeout=10)
    except subprocess.TimeoutExpired:
        ps.terminate()
        try:
            ps.wait(timeout=5)
        except Exception:
            ps.kill()
    rows, bad = [], []
    for line in out.splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            rows.append(json.loads(line))
        except Exception as e:
            bad.append({"line": line[:300], "error": str(e)})
    raw_path = os.path.join(out_dir, f"lifecycle_{variant}.jsonl")
    with open(raw_path, "w", encoding="utf-8") as f:
        for r in rows:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    by_cycle = {}
    for r in rows:
        by_cycle.setdefault((r.get("cycle"), r.get("phase")), r)
    clean = [r for r in rows if r.get("phase") == "after_cleanup"
             and isinstance(r.get("cycle"), int) and r.get("cycle") >= 0]
    idle = [r for r in rows if r.get("phase") == "idle"
            and isinstance(r.get("cycle"), int) and r.get("cycle") >= 0]
    summary = {
        "cmd": cmd,
        "returncode": proc.returncode,
        "stderr": err.strip(),
        "bad_lines": bad,
        "rows": len(rows),
        "baseline": by_cycle.get((-1, "baseline")),
        "persistent_init": by_cycle.get((-1, "persistent_init")),
        "after_device_drop": by_cycle.get((-1, "after_device_drop")),
        "final_idle": by_cycle.get((-1, "final_idle")),
        "cycles": cycles,
        "after_cleanup": clean,
        "idle": idle,
        "sampler": parse_sampler(sampler_csv),
        "sampler_csv": sampler_csv,
    }
    if clean:
        summary["cleanup_first"] = clean[0]
        summary["cleanup_last"] = clean[-1]
        if len(clean) >= 2:
            summary["cleanup_private_delta_first_to_last_mb"] = round(
                clean[-1]["private_mb"] - clean[0]["private_mb"], 3)
            summary["cleanup_ws_delta_first_to_last_mb"] = round(
                clean[-1]["ws_mb"] - clean[0]["ws_mb"], 3)
            summary["cleanup_private_per_cycle_mb"] = round(
                (clean[-1]["private_mb"] - clean[0]["private_mb"]) / (len(clean) - 1), 3)
            summary["cleanup_ws_per_cycle_mb"] = round(
                (clean[-1]["ws_mb"] - clean[0]["ws_mb"]) / (len(clean) - 1), 3)
    if idle:
        summary["idle_first"] = idle[0]
        summary["idle_last"] = idle[-1]
        if clean and len(clean) == len(idle):
            summary["idle_minus_cleanup_private_mb"] = [
                round(idle[i]["private_mb"] - clean[i]["private_mb"], 3) for i in range(len(clean))
            ]
    return summary


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--spike", default=r"experiments\p2c1-dcomp-spike\target\release\p2c1-spike.exe")
    ap.add_argument("--out", default=r"target\p2c1_evidence\b1")
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--frames", type=int, default=20)
    ap.add_argument("--tiles", type=int, default=24)
    ap.add_argument("--src-w", type=int, default=1207)
    ap.add_argument("--src-h", type=int, default=841)
    ap.add_argument("--skip-lifecycle", action="store_true")
    args = ap.parse_args()

    spike = os.path.abspath(args.spike)
    out_dir = os.path.abspath(args.out)
    os.makedirs(out_dir, exist_ok=True)
    common = ["--frames", str(args.frames), "--tiles", str(args.tiles),
              "--src-w", str(args.src_w), "--src-h", str(args.src_h)]
    result = {
        "generated_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "spike": spike,
        "spike_sha256": hashlib.sha256(open(spike, "rb").read()).hexdigest(),
        "runs": args.runs, "frames": args.frames, "tiles": args.tiles,
        "src_w": args.src_w, "src_h": args.src_h,
    }

    # 1) Mesh coordinate verification
    verify = run_single([spike, "--mode", "verify-mesh"] + common)
    result["verify_mesh"] = verify
    with open(os.path.join(out_dir, "verify_mesh.json"), "w", encoding="utf-8") as f:
        json.dump(verify, f, ensure_ascii=False, indent=2)

    # 2) Fair benchmark: CPU vs DComp (sync0/sync1) and persistent-device reuse
    bench = {}
    for key, extra in (
        ("cpu", ["--mode", "cpu"]),
        ("dcomp_sync0", ["--mode", "dcomp", "--sync", "0"]),
        ("dcomp_sync1", ["--mode", "dcomp", "--sync", "1"]),
        ("dcomp_keepalive", ["--mode", "dcomp-keepalive", "--sync", "0"]),
    ):
        res = run_lines([spike] + extra + ["--runs", str(args.runs)] + common)
        rows = [r for r in res["rows"] if r.get("ok") and r.get("mode") in ("cpu", "dcomp")]
        flat = [flatten_bench(r) for r in rows]
        raw_path = os.path.join(out_dir, f"bench_{key}.jsonl")
        with open(raw_path, "w", encoding="utf-8") as f:
            for r in res["rows"]:
                f.write(json.dumps(r, ensure_ascii=False) + "\n")
        bench[key] = {
            "returncode": res["returncode"],
            "stderr": res["stderr"],
            "bad_lines": res["bad"],
            "rows": len(rows),
            "raw": res["rows"],
            "summary": summarize(flat, BENCH_FIELDS),
            "raw_path": raw_path,
        }
    result["bench"] = bench

    # 3) Resource lifecycle multi-cycle runs
    if not args.skip_lifecycle:
        life = {}
        variants = [
            ("full-fresh", 8, 1000, 3000),
            ("full-persistent", 8, 1000, 3000),
            ("device-only", 10, 200, 1000),
            ("core-only", 8, 200, 1000),
            ("pipeline-only", 8, 200, 1000),
        ]
        for variant, cycles, idle_ms, final_idle_ms in variants:
            print(f"[lifecycle] {variant} cycles={cycles}...", flush=True)
            life[variant] = run_lifecycle_variant(
                spike, common, variant, cycles, idle_ms, final_idle_ms, out_dir)
        result["lifecycle"] = life

    with open(os.path.join(out_dir, "b1_results.json"), "w", encoding="utf-8") as f:
        json.dump(result, f, ensure_ascii=False, indent=2)

    # Compact console summary
    print(json.dumps({
        "verify_mesh": verify.get("json"),
        "bench": {k: {"returncode": v["returncode"], "rows": v["rows"], "summary": v["summary"]}
                  for k, v in bench.items()},
        "lifecycle": {k: {
            "returncode": v["returncode"],
            "baseline": v.get("baseline"),
            "cleanup_first": v.get("cleanup_first"),
            "cleanup_last": v.get("cleanup_last"),
            "after_device_drop": v.get("after_device_drop"),
            "final_idle": v.get("final_idle"),
            "cleanup_private_per_cycle_mb": v.get("cleanup_private_per_cycle_mb"),
            "cleanup_ws_per_cycle_mb": v.get("cleanup_ws_per_cycle_mb"),
            "sampler": v.get("sampler"),
        } for k, v in result.get("lifecycle", {}).items()},
    }, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
