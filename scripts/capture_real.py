#!/usr/bin/env python3
"""E3/E4 helper: launch real Windows apps, run `lumendockd capture-test` and `uia-test`
against their top-level windows, analyze captured BMPs, save logs to <out>."""
import argparse, ctypes, json, os, shutil, struct, subprocess, sys, tempfile, time
from ctypes import wintypes

user32 = ctypes.WinDLL("user32", use_last_error=True)
WM_CLOSE = 0x0010

user32.EnumWindows.argtypes = [ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM), wintypes.LPARAM]
user32.IsWindowVisible.argtypes = [wintypes.HWND]; user32.IsWindowVisible.restype = wintypes.BOOL
user32.IsWindow.argtypes = [wintypes.HWND]; user32.IsWindow.restype = wintypes.BOOL
user32.GetWindowTextW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
user32.GetClassNameW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
user32.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
user32.GetWindowRect.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.RECT)]
user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.PostMessageW.restype = wintypes.BOOL


def list_windows():
    out = []
    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def cb(hwnd, _):
        pid = wintypes.DWORD(0)
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        tb = ctypes.create_unicode_buffer(512)
        cb2 = ctypes.create_unicode_buffer(256)
        user32.GetWindowTextW(hwnd, tb, 512)
        user32.GetClassNameW(hwnd, cb2, 256)
        rc = wintypes.RECT()
        user32.GetWindowRect(hwnd, ctypes.byref(rc))
        out.append(dict(hwnd=hwnd, pid=pid.value, title=tb.value, cls=cb2.value,
                        visible=bool(user32.IsWindowVisible(hwnd)),
                        rect=(rc.left, rc.top, rc.right, rc.bottom)))
        return True
    user32.EnumWindows(cb, 0)
    return out


def wait_new_window(before_hwnds, predicate, timeout=7.0):
    deadline = time.time() + timeout
    while time.time() < deadline:
        for w in list_windows():
            if w["hwnd"] in before_hwnds or not w["visible"]:
                continue
            if predicate(w):
                return w
        time.sleep(0.15)
    return None


def analyze_bmp(path):
    if not os.path.exists(path):
        return None
    with open(path, "rb") as f:
        data = f.read()
    if len(data) < 54 or data[:2] != b"BM":
        return None
    off = struct.unpack_from("<I", data, 10)[0]
    w, h = struct.unpack_from("<ii", data, 18)
    bpp = struct.unpack_from("<H", data, 28)[0]
    h = abs(h)
    if bpp != 32 or w <= 0 or h <= 0 or off + w * h * 4 > len(data):
        return None
    px = data[off:off + w * h * 4]
    step = 4 * 13  # sample ~1/13 of pixels
    n = alpha_nz = 0
    lum_sum = 0.0; lum_sq = 0.0
    colors = set()
    for i in range(0, len(px) - 4, step):
        b, g, r, a = px[i], px[i + 1], px[i + 2], px[i + 3]
        n += 1
        if a != 0:
            alpha_nz += 1
            lum = 0.114 * b + 0.587 * g + 0.299 * r
            lum_sum += lum; lum_sq += lum * lum
            colors.add((r >> 4, g >> 4, b >> 4))
    mean = lum_sum / max(1, alpha_nz)
    var = max(0.0, lum_sq / max(1, alpha_nz) - mean * mean)
    return dict(width=w, height=h, samples=n, alpha_nonzero_ratio=round(alpha_nz / max(1, n), 4),
                luma_mean=round(mean, 2), luma_std=round(var ** 0.5, 2), quantized_colors=len(colors),
                looks_black=bool(lum_sq / max(1, alpha_nz) < 36.0 or len(colors) <= 2))


def run_tool(daemon_exe, args, timeout=30):
    try:
        cp = subprocess.run([daemon_exe] + args, capture_output=True, text=True, timeout=timeout,
                            encoding="utf-8", errors="replace")
        return cp.returncode, cp.stdout + cp.stderr
    except subprocess.TimeoutExpired as e:
        return -1, f"TIMEOUT after {timeout}s\n{e}"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=r"G:\Github-Warehouse\Lumen Dock")
    ap.add_argument("--out", default=r"G:\Github-Warehouse\Lumen Dock\target\p1_evidence\real_apps")
    ap.add_argument("--iters", type=int, default=10)
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    tdir = os.path.join(args.root, "target", "release")
    daemon_exe = os.path.join(tdir, "lumendockd.exe")
    results = {}

    # --- test-app (baseline, own Win32 window) ---
    before = {w["hwnd"] for w in list_windows()}
    procs = {}
    tmpdir = tempfile.mkdtemp(prefix="lumen_capture_")
    procs["testapp"] = subprocess.Popen([os.path.join(tdir, "lumen-test-app.exe"), "Lumen RealApp Baseline"],
                                        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    w = wait_new_window(before, lambda w: w["cls"] == "LumenTestWindowClass", 5)
    if w: results["testapp"] = w

    before = {w["hwnd"] for w in list_windows()}
    try:
        procs["notepad"] = subprocess.Popen(["notepad.exe"])
    except Exception as e:
        results["notepad_error"] = str(e)
    w = wait_new_window(before, lambda w: w["cls"] == "Notepad" or "Notepad" in w["title"] or "记事本" in w["title"], 7)
    if w: results["notepad"] = w

    before = {w["hwnd"] for w in list_windows()}
    try:
        procs["explorer"] = subprocess.Popen(["explorer.exe", tmpdir])
    except Exception as e:
        results["explorer_error"] = str(e)
    w = wait_new_window(before, lambda w: w["cls"] == "CabinetWClass", 7)
    if w: results["explorer"] = w

    before = {w["hwnd"] for w in list_windows()}
    try:
        procs["calc"] = subprocess.Popen(["calc.exe"])
    except Exception as e:
        results["calc_error"] = str(e)
    w = wait_new_window(before, lambda w: ("calc" in w["title"].lower() or "计算器" in w["title"])
                        and w["cls"] != "Shell_TrayWnd", 8)
    if w: results["calc"] = w

    time.sleep(1.0)
    # refresh window info (sizes/titles final)
    lw = {w["hwnd"]: w for w in list_windows()}
    for name in ["testapp", "notepad", "explorer", "calc"]:
        if name in results and results[name]["hwnd"] in lw:
            results[name] = lw[results[name]["hwnd"]]

    report = {"windows": results, "apps": {}}
    for name in ["testapp", "notepad", "explorer", "calc"]:
        if name not in results:
            report["apps"][name] = {"skipped": True}
            continue
        winfo = results[name]
        hx = hex(winfo["hwnd"])
        bmp = os.path.join(args.out, f"capture_{name}.bmp")
        rc, out = run_tool(daemon_exe, ["capture-test", "--hwnd", hx, "--iters", str(args.iters), "--out", bmp])
        with open(os.path.join(args.out, f"capture_{name}.log"), "w", encoding="utf-8") as f:
            f.write(out)
        rc2, out2 = run_tool(daemon_exe, ["uia-test", "--hwnd", hx])
        with open(os.path.join(args.out, f"uia_{name}.log"), "w", encoding="utf-8") as f:
            f.write(out2)
        summary_line = next((l for l in out.splitlines() if l.startswith("CAPTURE_SUMMARY")), None)
        uia_line = next((l for l in out2.splitlines() if l.startswith("UIA target_x")), None)
        uia_warm = next((l for l in out2.splitlines() if l.startswith("UIA_WARM")), None)
        report["apps"][name] = {
            "hwnd": hx, "class": winfo["cls"], "title": winfo["title"], "rect": winfo["rect"],
            "capture_rc": rc, "capture_summary": summary_line,
            "bmp_analysis": analyze_bmp(bmp),
            "uia": uia_line, "uia_warm": uia_warm,
            "uia_candidates": [l.strip() for l in out2.splitlines() if l.strip().startswith("score=")][:6],
        }
        print(name, json.dumps(report["apps"][name], ensure_ascii=False))

    # close windows we opened
    for name, winfo in results.items():
        if user32.IsWindow(winfo["hwnd"]):
            user32.PostMessageW(winfo["hwnd"], WM_CLOSE, 0, 0)
    time.sleep(0.5)
    for p in procs.values():
        try:
            if p.poll() is None: p.terminate()
        except Exception:
            pass
    time.sleep(0.5)
    for p in procs.values():
        try:
            if p.poll() is None: p.kill()
        except Exception:
            pass
    shutil.rmtree(tmpdir, ignore_errors=True)

    with open(os.path.join(args.out, "real_apps.json"), "w", encoding="utf-8") as f:
        json.dump(report, f, ensure_ascii=False, indent=2)
    print("WROTE", os.path.join(args.out, "real_apps.json"))


if __name__ == "__main__":
    main()
