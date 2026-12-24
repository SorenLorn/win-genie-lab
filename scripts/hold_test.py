#!/usr/bin/env python3
"""Measures Hook-side blocking time T_hold: time from PostMessage(WM_APP_MINIMIZE / RESTORE)
until the window actually becomes iconic / non-iconic (window thread finished original call)."""
import argparse, ctypes, json, os, subprocess, sys, threading, time
from ctypes import wintypes

user32 = ctypes.WinDLL("user32", use_last_error=True)
WM_CLOSE = 0x0010
WM_APP_MINIMIZE = 0x8001
WM_APP_RESTORE = 0x8002
user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.PostMessageW.restype = wintypes.BOOL
user32.IsIconic.argtypes = [wintypes.HWND]; user32.IsIconic.restype = wintypes.BOOL
user32.FindWindowW.argtypes = [wintypes.LPCWSTR, wintypes.LPCWSTR]; user32.FindWindowW.restype = wintypes.HWND


def wait_state(hwnd, want_iconic, timeout=1.0):
    t0 = time.perf_counter()
    while time.perf_counter() - t0 < timeout:
        if bool(user32.IsIconic(hwnd)) == want_iconic:
            return (time.perf_counter() - t0) * 1000.0
        time.sleep(0.0005)
    return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=r"G:\Github-Warehouse\Lumen Dock")
    ap.add_argument("--out", default=r"G:\Github-Warehouse\Lumen Dock\target\p1_evidence\hold")
    ap.add_argument("--cycles", type=int, default=6)
    ap.add_argument("--duration-ms", type=float, default=350.0)
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    tdir = os.path.join(args.root, "target", "release")
    app = subprocess.Popen([os.path.join(tdir, "lumen-test-app.exe"), "Lumen Hold Test"],
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1)
    ready = app.stdout.readline().strip()
    hwnd = pid = None
    for tok in ready.split():
        if tok.startswith("hwnd="): hwnd = int(tok.split("=")[1], 16)
        if tok.startswith("pid="): pid = int(tok.split("=")[1])
    if not hwnd or not pid:
        print("parse failed", ready); app.kill(); sys.exit(2)
    daemon = subprocess.Popen([os.path.join(tdir, "lumendockd.exe"), "daemon", "--duration-ms", str(args.duration_ms),
                               "--tiles", "24", "--inject-pid", str(pid), "--hook-dll", os.path.join(tdir, "lumen_hook.dll")],
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1)
    lines = []
    threading.Thread(target=lambda: [lines.append(l.rstrip()) for l in iter(daemon.stdout.readline, "")], daemon=True).start()
    t0 = time.time()
    while time.time() - t0 < 5 and not any("DAEMON_READY" in l for l in lines):
        time.sleep(0.05)
    time.sleep(1.0)
    mins = []; rests = []
    for i in range(args.cycles):
        user32.PostMessageW(hwnd, WM_APP_MINIMIZE, 0, 0)
        d = wait_state(hwnd, True)
        mins.append(round(d, 2) if d is not None else None)
        time.sleep(0.9)
        user32.PostMessageW(hwnd, WM_APP_RESTORE, 0, 0)
        d = wait_state(hwnd, False)
        rests.append(round(d, 2) if d is not None else None)
        time.sleep(0.9)
    user32.PostMessageW(hwnd, WM_CLOSE, 0, 0)
    time.sleep(0.3)
    if app.poll() is None: app.terminate()
    dw = user32.FindWindowW("LumenDockDaemonWnd", "LumenDockDaemon")
    if dw: user32.PostMessageW(dw, WM_CLOSE, 0, 0)
    time.sleep(0.4)
    if daemon.poll() is None: daemon.terminate()
    try: daemon.wait(timeout=2)
    except Exception: daemon.kill()
    try: app.wait(timeout=2)
    except Exception: app.kill()
    out = dict(cycles=args.cycles, minimize_until_iconic_ms=mins, restore_until_not_iconic_ms=rests,
               minimize_max_ms=max([v for v in mins if v is not None], default=None),
               restore_max_ms=max([v for v in rests if v is not None], default=None))
    with open(os.path.join(args.out, "hold_results.json"), "w", encoding="utf-8") as f:
        json.dump(out, f, indent=2)
    print(json.dumps(out, indent=2))


if __name__ == "__main__":
    main()
