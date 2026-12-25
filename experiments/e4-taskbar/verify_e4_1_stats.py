# P1-E4.1 verification / summary helper (read-only over raw CSV outputs).
import csv
import os

BASE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out")
LIFE = os.path.join(BASE, "e4.3-uia-lifecycle")
ENV = os.path.join(BASE, "e4.3-multienv")


def read_csv(path):
    with open(path, encoding="utf-8-sig", newline="") as f:
        return list(csv.DictReader(f))


def pct(vals, p):
    if not vals:
        return 0.0
    v = sorted(vals)
    if len(v) == 1:
        return v[0]
    rank = (p / 100.0) * (len(v) - 1)
    lo = int(rank)
    hi = min(lo + 1, len(v) - 1)
    frac = rank - lo
    return v[lo] + (v[hi] - v[lo]) * frac


def stats(name, vals):
    if not vals:
        print(f"{name}: n=0")
        return
    print(
        f"{name}: n={len(vals)} min={min(vals):.3f} p50={pct(vals,50):.3f} "
        f"p95={pct(vals,95):.3f} p99={pct(vals,99):.3f} max={max(vals):.3f} "
        f"mean={sum(vals)/len(vals):.3f}"
    )


def lifecycle():
    print("=== UIA lifecycle ===")
    pa = read_csv(os.path.join(LIFE, "lifecycle_planA.csv"))
    for variant in ["threaded", "same_thread"]:
        v = [r for r in pa if r["variant"] == variant]
        ok = [r for r in v if not r["error"]]
        stats(f"planA_{variant}_total_ms", [float(r["total_ms"]) for r in ok])
        stats(f"planA_{variant}_create_ms", [float(r["create_ms"]) for r in ok])
        stats(f"planA_{variant}_query_ms", [float(r["query_ms"]) for r in ok])
        print(
            f"  planA_{variant}: first_total={v[0]['total_ms']}ms "
            f"last_total={v[-1]['total_ms']}ms errors={len(v)-len(ok)}/{len(v)}"
        )
    pb = read_csv(os.path.join(LIFE, "lifecycle_planB.csv"))
    for kind in ["warm", "longrun"]:
        v = [r for r in pb if r["kind"] == kind]
        ok = [r for r in v if not r["error"]]
        stats(f"planB_{kind}_total_ms", [float(r["total_ms"]) for r in ok])
        if ok:
            print(
                f"  planB_{kind}: first={ok[0]['total_ms']}ms last={ok[-1]['total_ms']}ms "
                f"errors={len(v)-len(ok)}/{len(v)}"
            )
    with open(os.path.join(LIFE, "stats_summary.txt"), encoding="utf-8") as f:
        for line in f:
            if any(k in line for k in ["init_ms", "shutdown", "blocking"]):
                print("  " + line.strip())
    print("--- resources Plan A---")
    for r in read_csv(os.path.join(LIFE, "resources_planA.csv")):
        if r["phase"] in (
            "planA_threaded_baseline",
            "planA_threaded",
            "planA_threaded_after_1s",
            "planA_same_thread_baseline",
            "planA_same_thread_after_1s",
            "planA_all_after_1s",
        ) and (r["seq"] in ("1", "2", "3", "30", "0")):
            print(
                f"  {r['phase']} seq={r['seq']} handles={r['handles']} "
                f"ws={int(r['ws_bytes'])/1048576:.2f}MiB private={int(r['private_bytes'])/1048576:.2f}MiB"
            )
    print("--- resources Plan B ---")
    for r in read_csv(os.path.join(LIFE, "resources_planB.csv")):
        if r["phase"] != "planB_longrun" or r["seq"] in ("1", "50", "100", "150", "200", "250", "300"):
            print(
                f"  {r['phase']} seq={r['seq']} handles={r['handles']} "
                f"ws={int(r['ws_bytes'])/1048576:.2f}MiB private={int(r['private_bytes'])/1048576:.2f}MiB"
            )


def env():
    print("\n=== Multi-environment ===")
    for name in ["layout.csv", "resolution.csv", "dpi.csv", "monitor.csv", "restore_verification.csv", "explorer_restart.csv", "auto_hide_notes.csv"]:
        p = os.path.join(ENV, name)
        if not os.path.exists(p):
            continue
        print(f"--- {name} ---")
        rows = read_csv(p)
        for r in rows:
            print("  " + " | ".join(f"{k}={v}" for k, v in r.items() if v))


if __name__ == "__main__":
    lifecycle()
    env()
