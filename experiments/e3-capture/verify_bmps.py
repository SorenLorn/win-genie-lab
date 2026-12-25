#!/usr/bin/env python3
"""Independent BMP verification for E3.1 capture results.

Reads BMPs written by experiments/e3-capture (32bpp BI_RGB, top-down) and
independently verifies dimensions, black/transparent ratios, presence of the
12 known band colors of the test window, band mean colors, and pixel diffs.

ASCII-only output so it runs cleanly on Windows PowerShell.
"""
import os
import struct
import sys

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
BMP_DIR = os.path.join(SCRIPT_DIR, "out", "e3.1-reverify", "bmp")
OUT_TXT = os.path.join(SCRIPT_DIR, "out", "e3.1-reverify", "bmp_verification.txt")

BAND_COUNT = 12
TOL = 10


def band_color(i):
    r = 20 + (i * 180) // BAND_COUNT
    g = 60 + (i * 120) // BAND_COUNT
    b = 200 - (i * 140) // BAND_COUNT
    return (r, g, b)


BANDS = [band_color(i) for i in range(BAND_COUNT)]


def read_bmp(path):
    with open(path, "rb") as f:
        data = f.read()
    if data[:2] != b"BM":
        raise ValueError("not a BMP: " + path)
    off = struct.unpack_from("<I", data, 10)[0]
    w = struct.unpack_from("<i", data, 18)[0]
    h_signed = struct.unpack_from("<i", data, 22)[0]
    bpp = struct.unpack_from("<H", data, 28)[0]
    comp = struct.unpack_from("<I", data, 30)[0]
    top_down = h_signed < 0
    h = abs(h_signed)
    row = w * 4
    px = data[off: off + row * h]
    if len(px) < row * h:
        raise ValueError("truncated pixel data: " + path)
    return {"w": w, "h": h, "bpp": bpp, "comp": comp, "top_down": top_down, "px": px, "row": row}


def analyze(path):
    img = read_bmp(path)
    w, h, px, row = img["w"], img["h"], img["px"], img["row"]
    n = w * h
    non_black = 0
    black = 0
    alpha_zero = 0
    counts = [0] * BAND_COUNT
    buckets = set()
    # mean RGB per exact horizontal band slice of the client region is NOT assumed;
    # instead we compute the centroid row/col of each matched band color.
    sum_y = [0] * BAND_COUNT
    sum_x = [0] * BAND_COUNT

    for y in range(h):
        base = y * row
        for x in range(w):
            p = base + x * 4
            b = px[p]
            g = px[p + 1]
            r = px[p + 2]
            a = px[p + 3]
            if (r | g | b) != 0:
                non_black += 1
            else:
                black += 1
            if a == 0:
                alpha_zero += 1
            if (x % 5 == 0) and (y % 5 == 0):
                buckets.add((r >> 4, g >> 4, b >> 4))
            for i, (er, eg, eb) in enumerate(BANDS):
                if abs(r - er) <= TOL and abs(g - eg) <= TOL and abs(b - eb) <= TOL:
                    counts[i] += 1
                    sum_y[i] += y
                    sum_x[i] += x
                    break

    bands_present = sum(1 for c in counts if c > 0)
    band_centroids = []
    for i, c in enumerate(counts):
        if c > 0:
            band_centroids.append((i, c, round(sum_x[i] / c, 1), round(sum_y[i] / c, 1)))

    return {
        "img": img,
        "n": n,
        "black_ratio": black / n,
        "non_black_ratio": non_black / n,
        "alpha_zero_ratio": alpha_zero / n,
        "counts": counts,
        "bands_present": bands_present,
        "distinct_buckets": len(buckets),
        "band_centroids": band_centroids,
    }


def pixel_diff(a_path, b_path):
    a = read_bmp(a_path)
    b = read_bmp(b_path)
    if a["w"] != b["w"] or a["h"] != b["h"]:
        return None
    w, h = a["w"], a["h"]
    pa, pb = a["px"], b["px"]
    diff = 0
    max_diff = 0
    total = w * h
    for i in range(0, total * 4, 4):
        db = abs(pa[i] - pb[i])
        dg = abs(pa[i + 1] - pb[i + 1])
        dr = abs(pa[i + 2] - pb[i + 2])
        d = max(db, dg, dr)
        if d > 10:
            diff += 1
        if d > max_diff:
            max_diff = d
    return {"w": w, "h": h, "diff_ratio": diff / total, "diff_pixels": diff, "max_channel_diff": max_diff}


def main():
    lines = []

    def out(s=""):
        lines.append(s)
        print(s)

    if not os.path.isdir(BMP_DIR):
        print("BMP dir not found: " + BMP_DIR)
        return 1

    files = sorted(f for f in os.listdir(BMP_DIR) if f.lower().endswith(".bmp"))
    out("== E3.1 independent BMP verification ==")
    out("dir: " + BMP_DIR)
    out("files: " + ", ".join(files))
    out("")

    results = {}
    for fn in files:
        path = os.path.join(BMP_DIR, fn)
        r = analyze(path)
        img = r["img"]
        results[fn] = r
        out("== %s ==" % fn)
        out("size: %dx%d bpp=%d comp=%d top_down=%s" % (
            img["w"], img["h"], img["bpp"], img["comp"], img["top_down"]))
        out("black_ratio: %.6f  non_black_ratio: %.6f" % (r["black_ratio"], r["non_black_ratio"]))
        out("alpha_zero_ratio: %.6f (BI_RGB alpha is not a transparency signal for PrintWindow)" % r["alpha_zero_ratio"])
        out("bands_present: %d/%d" % (r["bands_present"], BAND_COUNT))
        out("band_pixel_counts: " + " ".join(str(c) for c in r["counts"]))
        out("distinct_color_buckets(4bit): %d" % r["distinct_buckets"])
        if r["band_centroids"]:
            out("band_centroids(band,count,cx,cy): " + " ".join(
                "(%d,%d,%.0f,%.0f)" % c for c in r["band_centroids"]))
        out("")

    # Same-size pairwise diffs (content stability across states).
    pairs = [
        ("printwindow_visible_foreground.bmp", "printwindow_occluded.bmp"),
        ("printwindow_visible_foreground.bmp", "printwindow_background.bmp"),
        ("printwindow_visible_foreground.bmp", "printwindow_cloaked_unachieved.bmp"),
        ("printwindow_visible_foreground.bmp", "printwindow_rapid.bmp"),
        ("printwindow_visible_foreground.bmp", "printwindow_minimized.bmp"),
        ("wgc_visible_foreground.bmp", "wgc_occluded.bmp"),
        ("wgc_visible_foreground.bmp", "wgc_background.bmp"),
        ("wgc_visible_foreground.bmp", "wgc_cloaked_unachieved.bmp"),
        ("wgc_visible_foreground.bmp", "wgc_rapid.bmp"),
    ]
    out("== pairwise pixel diffs (threshold: max channel diff > 10) ==")
    for a, b in pairs:
        pa, pb = os.path.join(BMP_DIR, a), os.path.join(BMP_DIR, b)
        if a in files and b in files:
            d = pixel_diff(pa, pb)
            if d is None:
                out("%s vs %s: size mismatch" % (a, b))
            else:
                out("%s vs %s: %dx%d diff_ratio=%.6f diff_pixels=%d max_channel_diff=%d" % (
                    a, b, d["w"], d["h"], d["diff_ratio"], d["diff_pixels"], d["max_channel_diff"]))
        else:
            out("%s vs %s: missing file" % (a, b))
    out("")

    # Cross-method summary
    out("== cross-method summary ==")
    for fn in ("printwindow_visible_foreground.bmp", "wgc_visible_foreground.bmp",
               "printwindow_minimized.bmp", "printwindow_cloaked_unachieved.bmp",
               "wgc_cloaked_unachieved.bmp"):
        if fn in results:
            r = results[fn]
            img = r["img"]
            out("%s: %dx%d black=%.4f non_black=%.4f bands=%d/12 distinct=%d" % (
                fn, img["w"], img["h"], r["black_ratio"], r["non_black_ratio"],
                r["bands_present"], r["distinct_buckets"]))
        else:
            out("%s: MISSING" % fn)

    os.makedirs(os.path.dirname(OUT_TXT), exist_ok=True)
    with open(OUT_TXT, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    print("saved: " + OUT_TXT)
    return 0


if __name__ == "__main__":
    sys.exit(main())
