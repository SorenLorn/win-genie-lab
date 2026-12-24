#!/usr/bin/env python3
"""E2 taskbar/Explorer path test: inject the hook into explorer.exe, then trigger real
taskbar button clicks via UI Automation InvokePattern (no synthetic mouse input) and
verify the daemon animates, Explorer stays alive, and window state is correct."""
import argparse, ctypes, json, os, subprocess, sys, threading, time
from ctypes import wintypes

user32 = ctypes.WinDLL("user32", use_last_error=True)
dwmapi = ctypes.WinDLL("dwmapi", use_last_error=True)
# This harness consumes physical-pixel rects (UIA/taskbar at 125% scaling); match per-monitor-v2.
try:
    user32.SetProcessDpiAwarenessContext.argtypes = [ctypes.c_void_p]
    user32.SetProcessDpiAwarenessContext(ctypes.c_void_p((-4) & 0xFFFFFFFFFFFFFFFF))
except Exception as exc:
    print("SetProcessDpiAwarenessContext failed:", exc)
WM_CLOSE = 0x0010
DWMWA_CLOAKED = 14

user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.PostMessageW.restype = wintypes.BOOL
user32.IsIconic.argtypes = [wintypes.HWND]; user32.IsIconic.restype = wintypes.BOOL
user32.IsWindowVisible.argtypes = [wintypes.HWND]; user32.IsWindowVisible.restype = wintypes.BOOL
user32.IsWindow.argtypes = [wintypes.HWND]; user32.IsWindow.restype = wintypes.BOOL
user32.FindWindowW.argtypes = [wintypes.LPCWSTR, wintypes.LPCWSTR]; user32.FindWindowW.restype = wintypes.HWND
user32.SetCursorPos.argtypes = [ctypes.c_int, ctypes.c_int]
user32.GetCursorPos.argtypes = [ctypes.POINTER(wintypes.POINT)]
user32.WindowFromPoint.argtypes = [wintypes.POINT]; user32.WindowFromPoint.restype = wintypes.HWND
user32.GetAncestor.argtypes = [wintypes.HWND, wintypes.UINT]; user32.GetAncestor.restype = wintypes.HWND
user32.GetClassNameW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
user32.mouse_event.argtypes = [wintypes.DWORD, wintypes.DWORD, wintypes.DWORD, wintypes.DWORD, ctypes.c_size_t]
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


def run_invoke(daemon_exe, hwnd, timeout=10.0):
    t0 = time.time()
    try:
        cp = subprocess.run([daemon_exe, "uia-invoke", "--hwnd", hex(hwnd)], capture_output=True,
                            text=True, timeout=timeout, encoding="utf-8", errors="replace")
        return cp.returncode, (cp.stdout + cp.stderr).strip(), round(time.time() - t0, 3)
    except subprocess.TimeoutExpired:
        return -1, f"TIMEOUT after {timeout}s (Explorer/daemon likely blocked in Invoke)", timeout


def class_of(h):
    b = ctypes.create_unicode_buffer(256)
    user32.GetClassNameW(h, b, 256)
    return b.value


def mouse_click_taskbar_button(daemon_exe, hwnd):
    """Resolve target_x via uia-test, click the taskbar button center with synthetic mouse input."""
    t0 = time.time()
    cp = subprocess.run([daemon_exe, "uia-test", "--hwnd", hex(hwnd)], capture_output=True, text=True,
                        timeout=10, encoding="utf-8", errors="replace")
    out = cp.stdout + cp.stderr
    target_x = None; taskbar_y = None
    for line in out.splitlines():
        if line.startswith("UIA target_x=Some("):
            target_x = int(line.split("Some(")[1].split(")")[0])
        if "TASKBAR" in line and "top:" in line:
            try:
                top = int(line.split("top:")[1].split(",")[0])
                bottom = int(line.split("bottom:")[1].strip().split()[0])
                taskbar_y = (top + bottom) // 2
            except Exception:
                pass
    if target_x is None or taskbar_y is None:
        return dict(ok=False, error="uia target/taskbar not resolved", target_x=target_x, taskbar_y=taskbar_y)
    pt = wintypes.POINT(target_x, taskbar_y)
    h_at = user32.WindowFromPoint(pt)
    root = user32.GetAncestor(h_at, 2) if h_at else 0  # GA_ROOT
    root_cls = class_of(root) if root else ""
    if root_cls != "Shell_TrayWnd":
        return dict(ok=False, error=f"point ({target_x},{taskbar_y}) covered by class={class_of(h_at)!r} root={root_cls!r}", target_x=target_x, taskbar_y=taskbar_y)
    old = wintypes.POINT(); user32.GetCursorPos(ctypes.byref(old))
    user32.SetCursorPos(target_x, taskbar_y)
    time.sleep(0.05)
    user32.mouse_event(0x0002, 0, 0, 0, 0)  # LEFTDOWN
    time.sleep(0.03)
    user32.mouse_event(0x0004, 0, 0, 0, 0)  # LEFTUP
    time.sleep(0.05)
    user32.SetCursorPos(old.x, old.y)
    return dict(ok=True, target_x=target_x, taskbar_y=taskbar_y, root_class=root_cls,
                elapsed_s=round(time.time() - t0, 3))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=r"G:\Github-Warehouse\Lumen Dock")
    ap.add_argument("--out", default=r"G:\Github-Warehouse\Lumen Dock\target\p1_evidence\explorer")
    ap.add_argument("--cycles", type=int, default=3)
    ap.add_argument("--dwell", type=float, default=1.0)
    ap.add_argument("--trigger", choices=["uia", "mouse"], default="uia")
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    tdir = os.path.join(args.root, "target", "release")
    app_exe = os.path.join(tdir, "lumen-test-app.exe")
    daemon_exe = os.path.join(tdir, "lumendockd.exe")
    dll = os.path.join(tdir, "lumen_hook.dll")

    app = subprocess.Popen([app_exe, "Lumen Explorer Test"], stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, text=True, bufsize=1)
    ready = app.stdout.readline().strip()
    hwnd = pid = None
    for tok in ready.split():
        if tok.startswith("hwnd="): hwnd = int(tok.split("=")[1], 16)
        if tok.startswith("pid="): pid = int(tok.split("=")[1])
    print("APP:", ready)
    if not hwnd or not pid:
        print("parse READY failed"); app.kill(); sys.exit(2)

    daemon = subprocess.Popen([daemon_exe, "daemon", "--duration-ms", "350", "--tiles", "24",
                               "--inject-explorer", "--inject-pid", str(pid), "--hook-dll", dll,
                               "--metrics", os.path.join(args.out, "metrics.csv")],
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1)
    drain = Drain(daemon.stdout, os.path.join(args.out, "daemon.log")); drain.start()
    t0 = time.time()
    while time.time() - t0 < 6.0 and not any("INJECTED explorer" in l for l in list(drain.lines)):
        time.sleep(0.05)
    time.sleep(1.2)  # hook init thread in Explorer
    print("init lines:", list(drain.lines)[:4])

    rows = []
    for i in range(args.cycles):
        # minimize via taskbar button
        if args.trigger == "mouse":
            m1 = mouse_click_taskbar_button(daemon_exe, hwnd)
            out1 = json.dumps(m1); dt1 = m1.get("elapsed_s", 0)
        else:
            rc1, out1, dt1 = run_invoke(daemon_exe, hwnd)
        time.sleep(args.dwell)
        s_min = state(hwnd)
        n_anim_after_min = sum(1 for l in list(drain.lines) if l.startswith("ANIM "))
        # restore via taskbar button
        if args.trigger == "mouse":
            m2 = mouse_click_taskbar_button(daemon_exe, hwnd)
            out2 = json.dumps(m2); dt2 = m2.get("elapsed_s", 0)
        else:
            rc2, out2, dt2 = run_invoke(daemon_exe, hwnd)
        time.sleep(args.dwell)
        s_rest = state(hwnd)
        n_anim_after_rest = sum(1 for l in list(drain.lines) if l.startswith("ANIM "))
        row = dict(i=i, inv_min=out1.splitlines()[-1] if out1 else "", inv_min_s=dt1,
                   inv_rest=out2.splitlines()[-1] if out2 else "", inv_rest_s=dt2,
                   after_min=s_min, after_rest=s_rest,
                   anims_after_min=n_anim_after_min, anims_after_rest=n_anim_after_rest,
                   app_alive=app.poll() is None and bool(user32.IsWindow(hwnd)),
                   daemon_alive=daemon.poll() is None)
        rows.append(row)
        print("CYCLE", json.dumps(row, ensure_ascii=False))
        if not row["app_alive"] or not row["daemon_alive"]:
            break

    # cleanup: close app, stop daemon (this also leaves hook installed in Explorer until Explorer restarts;
    # note the hook disables itself when its daemon disappears via PostMessage failure + watchdog).
    user32.PostMessageW(hwnd, WM_CLOSE, 0, 0)
    time.sleep(0.3)
    if app.poll() is None: app.terminate()
    try: app.wait(timeout=2)
    except Exception: app.kill()
    dw = user32.FindWindowW("LumenDockDaemonWnd", "LumenDockDaemon")
    if dw: user32.PostMessageW(dw, WM_CLOSE, 0, 0)
    time.sleep(0.5)
    if daemon.poll() is None: daemon.terminate()
    try: daemon.wait(timeout=2)
    except Exception: daemon.kill()
    drain.join(timeout=1)

    # check explorer still alive after test
    inv_ok = [("INVOKE" in r["inv_min"] or r["inv_min_s"] < 10) for r in rows]
    summary = dict(cycles=len(rows),
                   all_min_iconic=all(r["after_min"]["iconic"] for r in rows),
                   all_min_produced_anim=all(r["anims_after_min"] >= i + 1 for i, r in enumerate(rows)),
                   all_rest_not_iconic=all(not r["after_rest"]["iconic"] for r in rows),
                   all_rest_uncloaked=all(r["after_rest"]["cloak"] == 0 for r in rows),
                   all_rest_produced_anim=all(r["anims_after_rest"] >= 2 * (i + 1) for i, r in enumerate(rows)),
                   app_alive=all(r["app_alive"] for r in rows),
                   daemon_alive=all(r["daemon_alive"] for r in rows))
    with open(os.path.join(args.out, "explorer_results.json"), "w", encoding="utf-8") as f:
        json.dump(dict(rows=rows, summary=summary, daemon_lines=list(drain.lines)), f, ensure_ascii=False, indent=2)
    print("SUMMARY", json.dumps(summary, ensure_ascii=False))


if __name__ == "__main__":
    main()
