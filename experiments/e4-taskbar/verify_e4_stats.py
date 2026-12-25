#!/usr/bin/env python3
"""Independent statistics + consistency check for P1-E4 (e4.2-target-discovery).

Reads the raw CSV files and prints/writes a summary:
- E4-A mapping outcomes (incl. wrong-target count and group/1:N flags)
- click_test rows
- layout / dpi / monitor status counts (verified vs BLOCKED)
- E4-E performance stats per kind (n, success, wrong, min/p50/p95/p99/max/mean)
- E4-F fault recovery rows

ASCII-only output.
"""
import csv
import math
import os
import sys

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
OUT_DIR = os.path.join(SCRIPT_DIR, "out", "e4.2-target-discovery")
STATS_TXT = os.path.join(OUT_DIR, "stats_summary.txt")


def read_csv(name):
    path = os.path.join(OUT_DIR, name)
    if not os.path.exists(path):
        return []
    with open(path, "r", encoding="utf-8", newline="") as f:
        return list(csv.DictReader(f))


def pct(values, p):
    if not values:
        return 0.0
    s = sorted(values)
    n = len(s)
    idx = min(n - 1, max(0, math.ceil(p / 100.0 * n) - 1))
    return s[idx]


def fmt_stats(values, unit="ms"):
    if not values:
        return "n=0"
    mean = sum(values) / len(values)
    dec = 3 if unit == "ms" else 2
    return "n=%d min=%.*f p50=%.*f p95=%.*f p99=%.*f max=%.*f mean=%.*f %s" % (
        len(values),
        dec, min(values),
        dec, pct(values, 50),
        dec, pct(values, 95),
        dec, pct(values, 99),
        dec, max(values),
        dec, mean,
        unit,
    )


def main():
    lines = []

    def out(s=""):
        lines.append(s)
        print(s)

    out("== P1-E4 (e4.2-target-discovery) statistics ==")
    out("out dir: " + OUT_DIR)
    out("")

    # ---- environment ----
    env = read_csv("environment.csv")
    out("== environment (%d rows) ==" % len(env))
    for r in env:
        out("  %s = %s [%s]" % (r["item"], r["value"], r["status"]))
    out("")

    # ---- mapping (E4-A) ----
    mp = read_csv("mapping.csv")
    out("== E4-A mapping (%d cases) ==" % len(mp))
    result_counts = {}
    wrong_total = 0
    group_total = 0
    for r in mp:
        result_counts[r["result"]] = result_counts.get(r["result"], 0) + 1
        wrong_total += int(r["wrong_hwnd_count"] or 0)
        if r["group_shared"] == "true":
            group_total += 1
        out("  %-34s target=%s(pid=%s,state=%s) via=%-5s result=%-20s group=%-5s pid_only_unique=%-5s mapped=%s wrong=%s button='%s'" % (
            r["case"], r["target_hwnd"], r["target_pid"], r["target_state"], r["via"],
            r["result"], r["group_shared"], r["pid_only_unique"], r["mapped_hwnds"],
            r["wrong_hwnd_count"], r["button_name"]))
    out("  result_counts: " + str(result_counts))
    out("  wrong_target_total=%d group_shared_cases=%d" % (wrong_total, group_total))
    out("")

    # ---- click test ----
    ct = read_csv("click_test.csv")
    out("== E4-A real taskbar interaction (click_test, %d rows) ==" % len(ct))
    for r in ct:
        out("  %-30s method=%-11s before=%s after=%s confirmed=%s elapsed=%sms note=%s" % (
            r["case"], r.get("method", ""), r["before_state"], r["after_state"], r["confirmed"], r["elapsed_ms"], r["note"]))
    out("")

    # ---- layout / dpi / monitor ----
    for name in ("layout.csv", "dpi.csv", "monitor.csv"):
        rows = read_csv(name)
        verified = sum(1 for r in rows if r["status"] == "verified")
        blocked = sum(1 for r in rows if r["status"] == "BLOCKED")
        out("== %s (%d rows: verified=%d, BLOCKED=%d) ==" % (name, len(rows), verified, blocked))
        for r in rows:
            out("  %-42s = %-70s [%s]" % (r["item"], r["value"], r["status"]))
        out("")

    # ---- performance (E4-E) ----
    pf = read_csv("performance.csv")
    out("== E4-E performance (%d rows) ==" % len(pf))
    groups = {}
    for r in pf:
        groups.setdefault(r["kind"], []).append(r)
    for kind in sorted(groups):
        rows = groups[kind]
        vals = [float(r["total_ms"]) for r in rows if float(r["total_ms"]) > 0 or kind in ("cursor_fast_path",)]
        if kind == "uia_worker_init" or kind == "uia_cold":
            vals = [float(r["total_ms"]) for r in rows]
        ok = sum(1 for r in rows if r["success"] == "true")
        wrong = sum(1 for r in rows if r["wrong_target"] == "true")
        full_vals = [float(r["total_ms"]) for r in rows]
        unit = "ms"
        show = vals
        if kind == "cursor_fast_path":
            show = [v * 1000.0 for v in vals]
            unit = "us"
        out("  %-22s rows=%d success=%d/%d wrong=%d | %s" % (
            kind, len(rows), ok, len(rows), wrong, fmt_stats(show, unit)))
    out("")

    # ---- fault recovery (E4-F) ----
    fr = read_csv("fault_recovery.csv")
    out("== E4-F fault recovery (%d rows) ==" % len(fr))
    for r in fr:
        out("  %-42s outcome=%-9s resolved=%-5s target_x=%-5s wrong=%-5s reason=%s" % (
            r["case"], r["outcome"], r["resolved"], r["target_x"] or "-", r["wrong_target"], r["reason"]))
    out("")

    # ---- snapshots / buttons counts ----
    snaps = read_csv("windows_snapshot.csv")
    snap_ids = sorted(set(r["snapshot_index"] for r in snaps))
    out("== snapshots: %d rows, indexes=%s ==" % (len(snaps), ",".join(snap_ids)))
    for sid in snap_ids:
        rows = [r for r in snaps if r["snapshot_index"] == sid]
        fx = [r for r in rows if r["exe_stem"].startswith("fixture-")]
        out("  snapshot %s: total=%d fixtures=%d" % (sid, len(rows), len(fx)))
        for r in fx:
            out("    %s pid=%s title='%s' state(iconic=%s,visible=%s,cloaked=%s) rect=%s,%s..%s,%s" % (
                r["hwnd"], r["pid"], r["title"], r["iconic"], r["visible"], r["cloaked"],
                r["left"], r["top"], r["right"], r["bottom"]))
    btns = read_csv("taskbar_buttons.csv")
    dumps = sorted(set(r["dump_index"] for r in btns))
    out("== taskbar_buttons: %d rows, dumps=%s ==" % (len(btns), ",".join(dumps)))
    for d in dumps:
        rows = [r for r in btns if r["dump_index"] == d]
        out("  dump %s: total=%d" % (d, len(rows)))
    out("")

    os.makedirs(OUT_DIR, exist_ok=True)
    with open(STATS_TXT, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    print("saved: " + STATS_TXT)
    return 0


if __name__ == "__main__":
    sys.exit(main())
