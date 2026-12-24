#!/usr/bin/env python3
"""Captures full-screen frames during a slow genie animation (minimize + restore) as BMP.
Used for visual verification of ghost placement, warp and DPI alignment (E1/E5)."""
import argparse, ctypes, os, struct, subprocess, sys, time
from ctypes import wintypes

user32 = ctypes.WinDLL("user32", use_last_error=True)
gdi32 = ctypes.WinDLL("gdi32", use_last_error=True)
user32.SetProcessDpiAwarenessContext.argtypes = [ctypes.c_void_p]
try:
    user32.SetProcessDpiAwarenessContext(ctypes.c_void_p((-4) & 0xFFFFFFFFFFFFFFFF))
except Exception as e:
    print("dpi:", e)

WM_CLOSE = 0x0010
WM_APP_MINIMIZE = 0x8001
WM_APP_RESTORE = 0x8002
SRCCOPY = 0x00CC0020
user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]


class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [("biSize", wintypes.DWORD), ("biWidth", ctypes.c_long), ("biHeight", ctypes.c_long),
                ("biPlanes", wintypes.WORD), ("biBitCount", wintypes.WORD), ("biCompression", wintypes.DWORD),
                ("biSizeImage", wintypes.DWORD), ("biXPelsPerMeter", ctypes.c_long), ("biYPelsPerMeter", ctypes.c_long),
                ("biClrUsed", wintypes.DWORD), ("biClrImportant", wintypes.DWORD)]


class BITMAPINFO(ctypes.Structure):
    _fields_ = [("bmiHeader", BITMAPINFOHEADER), ("bmiColors", wintypes.DWORD * 3)]


def capture_screen(path):
    w = user32.GetSystemMetrics(0); h = user32.GetSystemMetrics(1)
    sdc = user32.GetDC(None)
    mdc = gdi32.CreateCompatibleDC(sdc)
    bmp = gdi32.CreateCompatibleBitmap(sdc, w, h)
    old = gdi32.SelectObject(mdc, bmp)
    gdi32.BitBlt(mdc, 0, 0, w, h, sdc, 0, 0, SRCCOPY)
    bmi = BITMAPINFO()
    bmi.bmiHeader.biSize = ctypes.sizeof(BITMAPINFOHEADER)
    bmi.bmiHeader.biWidth = w; bmi.bmiHeader.biHeight = -h
    bmi.bmiHeader.biPlanes = 1; bmi.bmiHeader.biBitCount = 32; bmi.bmiHeader.biCompression = 0
    buf = ctypes.create_string_buffer(w * h * 4)
    gdi32.GetDIBits(mdc, bmp, 0, h, buf, ctypes.byref(bmi), 0)
    gdi32.SelectObject(mdc, old); gdi32.DeleteObject(bmp); gdi32.DeleteDC(mdc); user32.ReleaseDC(None, sdc)
    data = buf.raw
    hdr = b"BM" + struct.pack("<IHHI", 14 + 40 + len(data), 0, 0, 54) + struct.pack("<IiiHHIIiiII", 40, w, -h, 1, 32, 0, len(data), 0, 0, 0, 0)
    with open(path, "wb") as f:
        f.write(hdr); f.write(data)
    return w, h


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=r"G:\Github-Warehouse\Lumen Dock")
    ap.add_argument("--out", default=r"G:\Github-Warehouse\Lumen Dock\target\p1_evidence\frames")
    ap.add_argument("--duration-ms", type=float, default=1600.0)
    ap.add_argument("--capture-at", type=float, default=0.75)
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    tdir = os.path.join(args.root, "target", "release")
    app = subprocess.Popen([os.path.join(tdir, "lumen-test-app.exe"), "Lumen Frame Test"],
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1)
    ready = app.stdout.readline().strip()
    hwnd = pid = None
    for tok in ready.split():
        if tok.startswith("hwnd="): hwnd = int(tok.split("=")[1], 16)
        if tok.startswith("pid="): pid = int(tok.split("=")[1])
    print("APP:", ready)
    if not hwnd or not pid:
        app.kill(); sys.exit(2)
    daemon = subprocess.Popen([os.path.join(tdir, "lumendockd.exe"), "daemon", "--duration-ms", str(args.duration_ms),
                               "--tiles", "32", "--inject-pid", str(pid), "--hook-dll", os.path.join(tdir, "lumen_hook.dll")],
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1)
    lines = []
    import threading
    def rd():
        for l in iter(daemon.stdout.readline, ""):
            lines.append(l.rstrip())
    threading.Thread(target=rd, daemon=True).start()
    t0 = time.time()
    while time.time() - t0 < 5 and not any("DAEMON_READY" in l for l in lines):
        time.sleep(0.05)
    time.sleep(0.9)
    fmts = {}
    fmts["idle"] = capture_screen(os.path.join(args.out, "screen_idle.bmp"))
    user32.PostMessageW(hwnd, WM_APP_MINIMIZE, 0, 0)
    time.sleep(args.capture_at)
    fmts["min_mid"] = capture_screen(os.path.join(args.out, "screen_min_mid.bmp"))
    time.sleep(max(0.2, args.duration_ms / 1000.0 - args.capture_at + 0.8))
    fmts["min_done"] = capture_screen(os.path.join(args.out, "screen_min_done.bmp"))
    user32.PostMessageW(hwnd, WM_APP_RESTORE, 0, 0)
    time.sleep(args.capture_at)
    fmts["rest_mid"] = capture_screen(os.path.join(args.out, "screen_rest_mid.bmp"))
    time.sleep(max(0.2, args.duration_ms / 1000.0 - args.capture_at + 0.8))
    fmts["rest_done"] = capture_screen(os.path.join(args.out, "screen_rest_done.bmp"))

    user32.PostMessageW(hwnd, WM_CLOSE, 0, 0)
    time.sleep(0.3)
    if app.poll() is None: app.terminate()
    if daemon.poll() is None: daemon.terminate()
    try: app.wait(timeout=2)
    except Exception: app.kill()
    try: daemon.wait(timeout=2)
    except Exception: daemon.kill()
    print("SIZES", fmts)
    print("ANIM_LINES", [l[:150] for l in lines if l.startswith("ANIM")])


if __name__ == "__main__":
    main()
