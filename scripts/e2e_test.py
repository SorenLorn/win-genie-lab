#!/usr/bin/env python3
"""P1 E2/E1 smoke harness: start test-app + daemon (hook injected into test-app),
trigger minimize/restore via test-app messages, verify state and collect logs."""
import argparse, ctypes, os, subprocess, sys, threading, time, json, re, csv
from ctypes import wintypes

user32 = ctypes.WinDLL("user32", use_last_error=True)
dwmapi = ctypes.WinDLL("dwmapi", use_last_error=True)

WM_CLOSE = 0x0010
WM_SYSCOMMAND = 0x0112
SC_MINIMIZE = 0xF020
SC_RESTORE = 0xF120
WM_APP_MINIMIZE = 0x8001
WM_APP_RESTORE = 0x8002
DWMWA_CLOAKED = 14
DWMWA_TRANSITIONS_FORCEDISABLED = 3

user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.PostMessageW.restype = wintypes.BOOL
user32.SetCursorPos.argtypes = [ctypes.c_int, ctypes.c_int]
user32.SetCursorPos.restype = wintypes.BOOL
user32.IsIconic.argtypes = [wintypes.HWND]
user32.IsIconic.restype = wintypes.BOOL
user32.IsWindowVisible.argtypes = [wintypes.HWND]
user32.IsWindowVisible.restype = wintypes.BOOL
user32.IsWindow.argtypes = [wintypes.HWND]
user32.IsWindow.restype = wintypes.BOOL
user32.FindWindowW.argtypes = [wintypes.LPCWSTR, wintypes.LPCWSTR]
user32.FindWindowW.restype = wintypes.HWND
dwmapi.DwmGetWindowAttribute.argtypes = [wintypes.HWND, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD]
dwmapi.DwmGetWindowAttribute.restype = ctypes.c_long

def is_cloaked(hwnd):
    v = wintypes.DWORD(0)
    hr = dwmapi.DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, ctypes.byref(v), ctypes.sizeof(v))
    return v.value if hr == 0 else None

def transition_disabled(hwnd):
    # best effort query; may not be supported for get
    v = wintypes.DWORD(0)
    hr = dwmapi.DwmGetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, ctypes.byref(v), ctypes.sizeof(v))
    return v.value if hr == 0 else None

class LineReader(threading.Thread):
    def __init__(self, pipe, name, logf):
        super().__init__(daemon=True)
        self.pipe = pipe; self.name = name; self.logf = logf; self.lines = []
    def run(self):
        with open(self.logf, "w", encoding="utf-8", buffering=1) as f:
            for line in iter(self.pipe.readline, ""):
                f.write(line)
                self.lines.append(line.rstrip("\n"))

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=r"G:\Github-Warehouse\Lumen Dock")
    ap.add_argument("--cycles", type=int, default=10)
    ap.add_argument("--dwell", type=float, default=0.8)
    ap.add_argument("--out", default=r"G:\Github-Warehouse\Lumen Dock\target\p1_evidence")
    ap.add_argument("--tiles", type=int, default=24)
    ap.add_argument("--duration-ms", type=float, default=350.0)
    ap.add_argument("--no-inject", action="store_true")
    ap.add_argument("--trigger", choices=["appmsg", "syscommand"], default="appmsg")
    args = ap.parse_args()

    os.makedirs(args.out, exist_ok=True)
    target = os.path.join(args.root, "target", "release")
    daemon_exe = os.path.join(target, "lumendockd.exe")
    app_exe = os.path.join(target, "lumen-test-app.exe")
    dll = os.path.join(target, "lumen_hook.dll")
    for p in (daemon_exe, app_exe, dll):
        if not os.path.exists(p):
            print("MISSING", p); sys.exit(2)

    metrics = os.path.join(args.out, "e2_metrics.csv")
    if os.path.exists(metrics):
        os.remove(metrics)
    daemon_log = os.path.join(args.out, "daemon.log")
    app_log = os.path.join(args.out, "testapp.log")

    app = subprocess.Popen([app_exe, "Lumen Test App"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1)
    ready = app.stdout.readline().strip()
    print("APP:", ready)
    open(app_log, "w", encoding="utf-8").write(ready + "\n")
    # parse hwnd, pid
    hwnd = None; pid = None
    for tok in ready.split():
        if tok.startswith("hwnd="): hwnd = int(tok.split("=")[1], 16)
        if tok.startswith("pid="): pid = int(tok.split("=")[1])
    if not hwnd or not pid:
        print("failed to parse app READY"); app.kill(); sys.exit(2)

    daemon_cmd = [daemon_exe, "daemon", "--duration-ms", str(args.duration_ms), "--tiles", str(args.tiles), "--metrics", metrics]
    if not args.no_inject:
        daemon_cmd += ["--inject-pid", str(pid), "--hook-dll", dll]
    daemon = subprocess.Popen(daemon_cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1)
    reader = LineReader(daemon.stdout, "daemon", daemon_log)
    reader.start()
    # wait for DAEMON_READY / INJECTED
    t0 = time.time()
    while time.time() - t0 < 5.0:
        if any("DAEMON_READY" in l for l in list(reader.lines)):
            break
        time.sleep(0.05)
    time.sleep(0.8)  # hook init thread + MinHook install
    print("daemon lines:", [l for l in list(reader.lines)][:5])

    # Ensure the first non-taskbar trigger exercises the cache-miss/UIA-helper path
    # rather than the cursor fast path.
    user32.SetCursorPos(400, 300)
    time.sleep(0.15)

    results = []
    def send_min():
        if args.trigger == "syscommand":
            return user32.PostMessageW(hwnd, WM_SYSCOMMAND, SC_MINIMIZE, 0)
        return user32.PostMessageW(hwnd, WM_APP_MINIMIZE, 0, 0)

    def send_rest():
        if args.trigger == "syscommand":
            return user32.PostMessageW(hwnd, WM_SYSCOMMAND, SC_RESTORE, 0)
        return user32.PostMessageW(hwnd, WM_APP_RESTORE, 0, 0)

    for i in range(args.cycles):
        # minimize
        ok = send_min()
        time.sleep(args.dwell)
        iconic_after_min = bool(user32.IsIconic(hwnd))
        vis_after_min = bool(user32.IsWindowVisible(hwnd))
        cloak_after_min = is_cloaked(hwnd)
        # restore
        ok2 = send_rest()
        time.sleep(args.dwell)
        iconic_after_rest = bool(user32.IsIconic(hwnd))
        vis_after_rest = bool(user32.IsWindowVisible(hwnd))
        cloak_after_rest = is_cloaked(hwnd)
        trans_after_rest = transition_disabled(hwnd)
        alive_app = user32.IsWindow(hwnd) != 0 and app.poll() is None
        alive_daemon = daemon.poll() is None
        row = dict(i=i, post_min=bool(ok), iconic_min=iconic_after_min, vis_min=vis_after_min,
                   cloak_min=cloak_after_min, post_rest=bool(ok2), iconic_rest=iconic_after_rest,
                   vis_rest=vis_after_rest, cloak_rest=cloak_after_rest, trans_rest=trans_after_rest,
                   app_alive=alive_app, daemon_alive=alive_daemon)
        results.append(row)
        print("CYCLE", json.dumps(row, ensure_ascii=False))
        if not alive_app or not alive_daemon:
            print("PROCESS DIED"); break

    # shutdown
    user32.PostMessageW(hwnd, WM_CLOSE, 0, 0)
    time.sleep(0.4)
    if app.poll() is None: app.terminate()
    # stop daemon gracefully via WM_CLOSE to its message window
    dw = user32.FindWindowW("LumenDockDaemonWnd", "LumenDockDaemon")
    if dw:
        user32.PostMessageW(dw, WM_CLOSE, 0, 0)
    time.sleep(0.5)
    if daemon.poll() is None: daemon.terminate()
    try: daemon.wait(timeout=3)
    except Exception: daemon.kill()
    try: app.wait(timeout=3)
    except Exception: app.kill()
    reader.join(timeout=1)

    # Parse daemon log/metrics so 10/10 is a real assertion, not just state printing.
    log_lines = []
    if os.path.exists(daemon_log):
        log_lines = open(daemon_log, encoding="utf-8", errors="replace").read().splitlines()
    resolved = [l for l in log_lines if l.startswith("UIA_RESOLVED ")]
    anims = [l for l in log_lines if l.startswith("ANIM ")]
    target_fails = [l for l in log_lines if "target_for failed: target_unresolved" in l]
    helper_fails = [l for l in log_lines if "UIA_HELPER_FAIL" in l]

    def tx(line):
        m = re.search(r"\btarget_x=(-?\d+)", line)
        return int(m.group(1)) if m else None

    resolved_targets = [tx(l) for l in resolved]
    anim_targets = [tx(l) for l in anims]
    resolved_target = resolved_targets[-1] if resolved_targets else None
    metrics_rows = []
    if os.path.exists(metrics):
        with open(metrics, encoding="utf-8") as f:
            for row in csv.DictReader(f):
                metrics_rows.append(row)
    metrics_ok = sum(1 for r in metrics_rows if r.get("ok") == "1")
    metrics_target_fail = sum(1 for r in metrics_rows if "target_fail:target_unresolved" in (r.get("note") or ""))

    all_iconic_min = all(r["iconic_min"] for r in results)
    all_not_iconic_rest = all(not r["iconic_rest"] for r in results)
    all_visible_rest = all(r["vis_rest"] for r in results)
    all_uncloaked_rest = all(r["cloak_rest"] == 0 for r in results)
    app_alive = all(r["app_alive"] for r in results)
    daemon_alive = all(r["daemon_alive"] for r in results)
    all_anim_targets_match = resolved_target is not None and all(t == resolved_target for t in anim_targets)
    expected_anim_min = max(0, 2 * len(results) - 2)
    assertions_ok = (
        len(results) == args.cycles
        and all_iconic_min
        and all_not_iconic_rest
        and all_visible_rest
        and all_uncloaked_rest
        and app_alive
        and daemon_alive
        and len(resolved) >= 1
        and len(set(resolved_targets)) <= 1
        and resolved_target is not None
        and all_anim_targets_match
        and len(anim_targets) >= expected_anim_min
        and len(helper_fails) == 0
        and len(target_fails) <= 2
        and (resolved_target == 960 or all(t != 960 for t in anim_targets))
    )
    summary = dict(
        cycles=len(results),
        all_iconic_min=all_iconic_min,
        all_not_iconic_rest=all_not_iconic_rest,
        all_visible_rest=all_visible_rest,
        all_uncloaked_rest=all_uncloaked_rest,
        app_alive=app_alive,
        daemon_alive=daemon_alive,
        uia_resolved_count=len(resolved),
        resolved_target_x=resolved_target,
        anim_count=len(anim_targets),
        expected_anim_min=expected_anim_min,
        all_anim_targets_match=all_anim_targets_match,
        any_anim_960=any(t == 960 for t in anim_targets),
        target_fail_count=len(target_fails),
        helper_fail_count=len(helper_fails),
        metrics_lines=len(metrics_rows),
        metrics_ok_count=metrics_ok,
        metrics_target_fail_count=metrics_target_fail,
        assertions_ok=assertions_ok,
    )
    print("SUMMARY", json.dumps(summary, ensure_ascii=False))
    open(os.path.join(args.out, "e2_results.json"), "w", encoding="utf-8").write(json.dumps(dict(results=results, summary=summary), indent=2, ensure_ascii=False))
    if not assertions_ok:
        print("E2E_ASSERTIONS_FAILED")
        sys.exit(1)
    print("E2E_ASSERTIONS_OK")

if __name__ == "__main__":
    main()
