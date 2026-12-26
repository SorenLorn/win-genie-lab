#!/usr/bin/env python3
"""P2-C1-B.2 root-cause control-group runner (standalone experiment).
Runs one variant per process, captures per-cycle samples + external GPU Process Memory
counter CSV, and writes target/p2c1_evidence/b2/b2_results.json plus raw JSONL files.
"""
import argparse
import hashlib
import json
import os
import subprocess
import time

ROOT = os.path.dirname(os.path.abspath(__file__))

VARIANTS = [
    "empty",
    "device-fresh",
    "dcomp-tree-fresh",
    "dcomp-tree-persistent",
    "pipeline-fresh",
    "pipeline-persistent",
    "pipeline-keep-submit",
    "full-persistent",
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
            kind = parts[3]
            val = float(parts[4])
        except Exception:
            continue
        rows.append({"ts": ts, "pid": pid, "kind": kind, "bytes": val})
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


def slope(rows, key):
    if len(rows) < 2:
        return None
    a, b = rows[0].get(key), rows[-1].get(key)
    if not isinstance(a, (int, float)) or not isinstance(b, (int, float)):
        return None
    return round((b - a) / (len(rows) - 1), 3)


def delta(rows, key):
    if len(rows) < 2:
        return None
    a, b = rows[0].get(key), rows[-1].get(key)
    if not isinstance(a, (int, float)) or not isinstance(b, (int, float)):
        return None
    return round(b - a, 3)


def summarize_variant(variant, cmd, proc, out, err, rows, bad, sampler_csv):
    raw_path = os.path.join(OUT_DIR, f"rootcause_{variant}.jsonl")
    with open(raw_path, "w", encoding="utf-8") as f:
        for r in rows:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")

    def first_phase(phase, stage=None):
        for r in rows:
            if r.get("phase") == phase and (stage is None or r.get("stage") == stage):
                return r
        return None

    measured_phase = "after_cycle" if variant == "empty" else (
        "after_round" if variant == "pipeline-keep-submit" else "after_destroy")
    measured = [r for r in rows if r.get("stage") == "measured"
                and r.get("phase") == measured_phase]
    measured_create = [r for r in rows if r.get("stage") == "measured"
                       and r.get("phase") == "after_create"]
    measured_frames = [r for r in rows if r.get("stage") == "measured"
                       and r.get("phase") == "after_frames"]
    warmup = [r for r in rows if r.get("stage") == "warmup"
              and r.get("phase") == measured_phase]
    idle = [r for r in rows if r.get("stage") == "idle" and r.get("phase") == "idle"]
    baseline = first_phase("baseline", "baseline")
    after_probe = first_phase("after_probe")
    persistent_init = first_phase("persistent_init")
    setup = first_phase("setup")
    final_row = first_phase("after_cleanup", "final")

    summary = {
        "cmd": cmd,
        "returncode": proc.returncode,
        "stderr": err.strip(),
        "bad_lines": bad,
        "rows": len(rows),
        "machine": {
            "generated_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
            "spike_sha256": SPIKE_SHA,
        },
        "baseline": baseline,
        "after_probe": after_probe,
        "persistent_init": persistent_init,
        "setup": setup,
        "final": final_row,
        "cycles": len(measured),
        "measured_after_create": measured_create,
        "measured_after_frames": measured_frames,
        "measured": measured,
        "warmup": warmup,
        "idle": idle,
        "cleanup_first": measured[0] if measured else None,
        "cleanup_last": measured[-1] if measured else None,
        "slopes": {
            "private_mb_per_cycle": slope(measured, "private_mb"),
            "private_ws_mb_per_cycle": slope(measured, "private_ws_mb"),
            "ws_mb_per_cycle": slope(measured, "ws_mb"),
            "handles_per_cycle": slope(measured, "handles"),
            "gpu_local_mb_per_cycle": slope(measured, "gpu_local_mb"),
            "gpu_nonlocal_mb_per_cycle": slope(measured, "gpu_nonlocal_mb"),
            "threads_per_cycle": slope(measured, "threads"),
        },
        "delta_first_to_last": {
            "private_mb": delta(measured, "private_mb"),
            "private_ws_mb": delta(measured, "private_ws_mb"),
            "ws_mb": delta(measured, "ws_mb"),
            "handles": delta(measured, "handles"),
            "gpu_local_mb": delta(measured, "gpu_local_mb"),
            "gpu_nonlocal_mb": delta(measured, "gpu_nonlocal_mb"),
        },
        "idle_30s": idle[-1] if idle else None,
        "sampler": parse_sampler(sampler_csv),
        "sampler_csv": sampler_csv,
        "raw_path": raw_path,
    }
    if baseline and idle:
        last_idle = idle[-1]
        summary["idle30_minus_baseline"] = {
            k: (round(last_idle[k] - baseline[k], 3)
                if isinstance(last_idle.get(k), (int, float)) and isinstance(baseline.get(k), (int, float))
                else None)
            for k in ("private_mb", "private_ws_mb", "ws_mb", "handles",
                      "gpu_local_mb", "gpu_nonlocal_mb")
        }
    if after_probe and idle:
        last_idle = idle[-1]
        summary["idle30_minus_after_probe"] = {
            k: (round(last_idle[k] - after_probe[k], 3)
                if isinstance(last_idle.get(k), (int, float)) and isinstance(after_probe.get(k), (int, float))
                else None)
            for k in ("private_mb", "private_ws_mb", "ws_mb", "handles",
                      "gpu_local_mb", "gpu_nonlocal_mb")
        }
    return summary


def main():
    global OUT_DIR, SPIKE_SHA
    ap = argparse.ArgumentParser()
    ap.add_argument("--spike", default=r"experiments\p2c1-dcomp-spike\target\release\p2c1-spike.exe")
    ap.add_argument("--out", default=r"target\p2c1_evidence\b2")
    ap.add_argument("--cycles", type=int, default=10)
    ap.add_argument("--warmup", type=int, default=3)
    ap.add_argument("--frames", type=int, default=20)
    ap.add_argument("--tiles", type=int, default=24)
    ap.add_argument("--src-w", type=int, default=1207)
    ap.add_argument("--src-h", type=int, default=841)
    ap.add_argument("--variants", default="")
    ap.add_argument("--merge", action="store_true")
    args = ap.parse_args()

    spike = os.path.abspath(args.spike)
    OUT_DIR = os.path.abspath(args.out)
    os.makedirs(OUT_DIR, exist_ok=True)
    SPIKE_SHA = hashlib.sha256(open(spike, "rb").read()).hexdigest()
    variants = [v.strip() for v in args.variants.split(",") if v.strip()] or VARIANTS

    result = {
        "generated_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "spike": spike,
        "spike_sha256": SPIKE_SHA,
        "cycles": args.cycles,
        "warmup": args.warmup,
        "frames": args.frames,
        "tiles": args.tiles,
        "src_w": args.src_w,
        "src_h": args.src_h,
        "variants": {},
    }
    out_json = os.path.join(OUT_DIR, "b2_results.json")
    if args.merge and os.path.exists(out_json):
        try:
            old = json.load(open(out_json, encoding="utf-8"))
            result["variants"] = old.get("variants", {})
        except Exception:
            pass

    ps1 = os.path.join(ROOT, "gpu_proc_mem_sampler.ps1")
    for variant in variants:
        print(f"[b2] running {variant} (cycles={args.cycles}, warmup={args.warmup}, 30s idle)...", flush=True)
        cmd = [spike, "--mode", "rootcause", "--variant", variant,
               "--cycles", str(args.cycles), "--warmup", str(args.warmup),
               "--frames", str(args.frames), "--tiles", str(args.tiles),
               "--src-w", str(args.src_w), "--src-h", str(args.src_h)]
        sampler_csv = os.path.join(OUT_DIR, f"gpu_proc_mem_{variant}.csv")
        if os.path.exists(sampler_csv):
            os.remove(sampler_csv)
        proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        ps = subprocess.Popen(
            ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", ps1,
             "-TargetPid", str(proc.pid), "-OutFile", sampler_csv, "-DurationSec", "70"],
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
        try:
            out, err = proc.communicate(timeout=120)
        except subprocess.TimeoutExpired:
            proc.kill()
            out, err = proc.communicate()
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
        summary = summarize_variant(variant, cmd, proc, out, err, rows, bad, sampler_csv)
        result["variants"][variant] = summary
        print(json.dumps({
            "variant": variant,
            "returncode": proc.returncode,
            "rows": len(rows),
            "cycles": summary["cycles"],
            "baseline": {k: summary["baseline"].get(k) for k in ("private_mb", "private_ws_mb", "ws_mb", "handles", "threads", "gpu_local_mb", "gpu_nonlocal_mb")} if summary["baseline"] else None,
            "after_probe": {k: summary["after_probe"].get(k) for k in ("private_mb", "private_ws_mb", "ws_mb", "handles", "threads", "gpu_local_mb", "gpu_nonlocal_mb")} if summary["after_probe"] else None,
            "first": {k: summary["cleanup_first"].get(k) for k in ("private_mb", "private_ws_mb", "ws_mb", "handles", "threads", "gpu_local_mb", "gpu_nonlocal_mb")} if summary["cleanup_first"] else None,
            "last": {k: summary["cleanup_last"].get(k) for k in ("private_mb", "private_ws_mb", "ws_mb", "handles", "threads", "gpu_local_mb", "gpu_nonlocal_mb")} if summary["cleanup_last"] else None,
            "idle30": {k: summary["idle_30s"].get(k) for k in ("private_mb", "private_ws_mb", "ws_mb", "handles", "threads", "gpu_local_mb", "gpu_nonlocal_mb")} if summary["idle_30s"] else None,
            "slopes": summary["slopes"],
            "sampler": summary["sampler"],
        }, ensure_ascii=False), flush=True)

    with open(os.path.join(OUT_DIR, "b2_results.json"), "w", encoding="utf-8") as f:
        json.dump(result, f, ensure_ascii=False, indent=2)
    print("[b2] wrote", os.path.join(OUT_DIR, "b2_results.json"), flush=True)


if __name__ == "__main__":
    main()
