#!/usr/bin/env python3
"""Pixel-diff analysis of full-screen frames captured during the slow genie animation."""
import os, struct, sys

def load_bmp(path):
    d = open(path, "rb").read()
    off = struct.unpack_from("<I", d, 10)[0]
    w, h = struct.unpack_from("<ii", d, 18)
    h = abs(h)
    return w, h, d[off:off + w * h * 4]

def diff(a, b, rect, w):
    l, t, r, bt = rect
    n = ch = 0; tot = 0
    for y in range(t, bt, 3):
        for x in range(l, r, 3):
            i = (y * w + x) * 4
            d1 = abs(a[i] - b[i]) + abs(a[i+1] - b[i+1]) + abs(a[i+2] - b[i+2])
            n += 1; tot += d1
            if d1 > 30: ch += 1
    return dict(samples=n, changed_ratio=round(ch / max(1, n), 4), mean_abs_diff=round(tot / max(1, n), 2))

def main():
    dirp = sys.argv[1] if len(sys.argv) > 1 else r"G:\Github-Warehouse\Lumen Dock\target\p1_evidence\frames"
    names = ["idle", "min_mid", "min_done", "rest_mid", "rest_done"]
    imgs = {n: load_bmp(os.path.join(dirp, f"screen_{n}.bmp")) for n in names}
    w, h, _ = imgs["idle"]
    win = (125, 125, 1350, 975)
    below = (100, 975, 1450, 1020)
    taskbar_btn = (620, 1020, 680, 1080)
    out = {}
    for n in ["min_mid", "min_done", "rest_mid", "rest_done"]:
        out[n] = dict(vs_idle_window=diff(imgs["idle"][2], imgs[n][2], win, w),
                      vs_idle_below_window=diff(imgs["idle"][2], imgs[n][2], below, w),
                      vs_idle_taskbar_btn=diff(imgs["idle"][2], imgs[n][2], taskbar_btn, w))
    out["min_mid_vs_min_done_window"] = diff(imgs["min_mid"][2], imgs["min_done"][2], win, w)
    out["rest_mid_vs_rest_done_window"] = diff(imgs["rest_mid"][2], imgs["rest_done"][2], win, w)
    import json
    print(json.dumps(out, indent=2))

if __name__ == "__main__":
    main()
