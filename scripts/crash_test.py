#!/usr/bin/env python3
"""E2 daemon-crash rollback test: kill lumendockd mid-animation and verify the Hook's
watchdog clears DWM cloak / transitions and the window remains usable."""
import argparse, ctypes, json, os, subprocess, sys, threading, time
from ctypes import wintypes

user32 = ctypes.WinDLL("user32", use_last_error=True)
dwmapi = ctypes.WinDLL("dwmapi", use_last_error=True)

WM_CLOSE = 0x0010
WM_APP_MINIMIZE = 0x8001
WM_APP_RESTORE = 0x8002
DWMWA_CLOAKED = 14

user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.PostMessageW.restype = wintypes.BOOL
user32.IsIconic.argtypes = [wintypes.HWND]
user32.IsIconic.restype = wintypes.BOOL
user32.IsWindowVisible.argtypes = [wintypes.HWND]
user32.IsWindowVisible.restype = wintypes.BOOL
user32.IsWindow.argtypes = [wintypes.HWND]
user32.IsWindow.restype = wintypes.BOOL
dwmapi.DwmGetWindowAttribute.argtypes = [wintypes.HWND, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD]
dwmapi.DwmGetWindowAttribute.restype = ctypes.c_long


def is_cloaked(hwnd):
    v = wintypes.DWORD(0)
    hr = dwmapi.DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, ctypes.byref(v), ctypes.sizeof(v))
    return v.value if hr == 0 else None


def state(hwnd):
    return dict(iconic=bool(user32.IsIconic(hwnd)), visible=bool(user32.IsWindowVisible(hwnd)),
                cloak=is_cloaked(hwnd), window_alive=bool(user32.IsWindow(hwnd)))


class Drain(threading.Thread):
    def __init__(self, pipe, path):
        super().__init__(daemon=True)
        self.pipe = pipe; self.path = path; self.lines = []
    def run(self):
        with open(self.path, "w", encoding="utf-8", buffering=1) as f:
            for line in iter(self.pipe.readline, ""):
                f.write(line); self.lines.append(line.rstrip("\n"))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=r"G:\Github-Warehouse\Lumen Dock")
    ap.add_argument("--out", default=r"G:\Github-Warehouse\Lumen Dock\target\p1_evidence\crash")
    ap.add_argument("--mode", choices=["minimize", "restore"], default="minimize")
    ap.add_argument("--kill-delay", type=float, default=0.12)
    ap.add_argument("--duration-ms", type=float, default=600.0)
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    tdir = os.path.join(args.root, "target", "release")
    app_exe = os.path.join(tdir, "lumen-test-app.exe")
    daemon_exe = os.path.join(tdir, "lumendockd.exe")
    dll = os.path.join(tdir, "lumen_hook.dll")

    app = subprocess.Popen([app_exe, "Lumen Crash Test"], stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, text=True, bufsize=1)
    ready = app.stdout.readline().strip()
    hwnd = pid = None
    for tok in ready.split():
        if tok.startswith("hwnd="): hwnd = int(tok.split("=")[1], 16)
        if tok.startswith("pid="): pid = int(tok.split("=")[1])
    print("APP:", ready)
    if not hwnd or not pid:
        print("failed to parse READY"); app.kill(); sys.exit(2)

    daemon = subprocess.Popen([daemon_exe, "daemon", "--duration-ms", str(args.duration_ms),
                               "--tiles", "24", "--inject-pid", str(pid), "--hook-dll", dll],
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1)
    reader = Drain(daemon.stdout, os.path.join(args.out, f"daemon_{args.mode}.log"))
    reader.start()
    t0 = time.time()
    while time.time() - t0 < 5.0 and not any("DAEMON_READY" in l for l in list(reader.lines)):
        time.sleep(0.05)
    time.sleep(0.8)

    result = dict(mode=args.mode, kill_delay=args.kill_delay)
    if args.mode == "restore":
        # First minimize normally with the daemon alive, wait for the animation to finish.
        user32.PostMessageW(hwnd, WM_APP_MINIMIZE, 0, 0)
        time.sleep(1.2)
        result["after_min"] = state(hwnd)
        user32.PostMessageW(hwnd, WM_APP_RESTORE, 0, 0)
    else:
        user32.PostMessageW(hwnd, WM_APP_MINIMIZE, 0, 0)
    kill_t = time.time()
    time.sleep(args.kill_delay)
    daemon.kill()
    try: daemon.wait(timeout=2)
    except Exception: pass
    result["killed_at_s"] = round(time.time() - kill_t, 3)

    # Poll for up to 5s until cloak is clear (the Hook watchdog should fire on daemon process death).
    trace = []
    recovered_at = None
    deadline = time.time() + 5.0
    while time.time() < deadline:
        st = state(hwnd)
        trace.append(dict(t=round(time.time() - kill_t, 3), **st))
        if st["cloak"] == 0 and (st["iconic"] if args.mode == "minimize" else not st["iconic"]):
            recovered_at = round(time.time() - kill_t, 3)
            break
        time.sleep(0.05)
    result["recovered_at_s"] = recovered_at
    result["trace"] = trace

    # Now exercise the other operation with no daemon (should use plain original path).
    if args.mode == "minimize":
        user32.PostMessageW(hwnd, WM_APP_RESTORE, 0, 0)
        time.sleep(0.6)
        result["final_restore"] = state(hwnd)
    else:
        user32.PostMessageW(hwnd, WM_APP_MINIMIZE, 0, 0)
        time.sleep(0.6)
        result["final_minimize"] = state(hwnd)
        user32.PostMessageW(hwnd, WM_APP_RESTORE, 0, 0)
        time.sleep(0.6)
        result["final_restore"] = state(hwnd)
    result["app_alive"] = app.poll() is None and bool(user32.IsWindow(hwnd))
    result["daemon_exit_code"] = daemon.returncode

    # cleanup
    user32.PostMessageW(hwnd, WM_CLOSE, 0, 0)
    time.sleep(0.3)
    if app.poll() is None: app.terminate()
    try: app.wait(timeout=2)
    except Exception: app.kill()
    reader.join(timeout=1)

    ok = (recovered_at is not None and result["app_alive"]
          and result["final_restore"]["cloak"] == 0
          and result["final_restore"]["visible"] and not result["final_restore"]["iconic"])
    result["ok"] = ok
    print(json.dumps(result, ensure_ascii=False, indent=2))
    with open(os.path.join(args.out, f"crash_{args.mode}.json"), "w", encoding="utf-8") as f:
        json.dump(result, f, ensure_ascii=False, indent=2)
    print("CRASH_SUMMARY", json.dumps(dict(mode=args.mode, ok=ok, recovered_at_s=recovered_at)))
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
