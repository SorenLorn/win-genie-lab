#!/usr/bin/env python3
"""Aggregates one or more P1 metrics CSV files (lumendockd --metrics)."""
import csv, json, statistics as st, sys, os


def pct(vals, p):
    if not vals: return None
    s = sorted(vals); i = min(len(s) - 1, max(0, round((len(s) - 1) * p)))
    return round(s[i], 2)


def agg(rows):
    if not rows: return None
    def col(k):
        out = []
        for r in rows:
            try: out.append(float(r[k]))
            except Exception: pass
        return out
    out = dict(n=len(rows), ok=sum(1 for r in rows if r["ok"] == "1"))
    for k in ["capture_ms", "setup_ms", "first_frame_ms", "total_ms", "render_p50", "render_p95",
              "render_max", "interval_p50", "interval_p95", "interval_max", "dropped", "frames_req",
              "frames_pres", "frames_deg", "canvas_w", "canvas_h"]:
        v = col(k)
        out[k] = dict(avg=round(st.mean(v), 2), p50=pct(v, 0.5), p95=pct(v, 0.95), max=round(max(v), 2)) if v else None
    return out


def main():
    for path in sys.argv[1:]:
        rows = list(csv.DictReader(open(path, encoding="utf-8")))
        res = {"file": path, "overall": agg(rows)}
        for kind, label in (("1", "minimize"), ("2", "restore")):
            res[label] = agg([r for r in rows if r["kind"] == kind])
        print(json.dumps(res, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
