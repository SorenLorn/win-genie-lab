#!/usr/bin/env python3
"""E5 resource sampler: measures lumendockd idle CPU/RAM/handles, during animations, and after."""
import argparse, ctypes, json, os, subprocess, sys, threading, time
from ctypes import wintypes

user32 = ctypes.WinDLL("user32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
psapi = ctypes.WinDLL("psapi", use_last_error=True)

PROCESS_QUERY_INFORMATION = 0x0400
PROCESS_VM_READ = 0x0010
WM_CLOSE = 0x0010
WM_APP_MINIMIZE = 0x8001
WM_APP_RESTORE = 0x8002

user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.PostMessageW.restype = wintypes.BOOL
user32.FindWindowW.argtypes = [wintypes.LPCWSTR, wintypes.LPCWSTR]; user32.FindWindowW.restype = wintypes.HWND
kernel32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]; kernel32.OpenProcess.restype = wintypes.HANDLE
kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
kernel32.GetProcessTimes.argtypes = [wintypes.HANDLE] + [ctypes.POINTER(wintypes.FILETIME)] * 4
kernel32.GetProcessHandleCount.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]


class PMC_EX(ctypes.Structure):
    _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD),
                ("PeakWorkingSetSize", ctypes.c_size_t), ("WorkingSetSize", ctypes.c_size_t),
                ("QuotaPeakPagedPoolUsage", ctypes.c_size_t), ("QuotaPagedPoolUsage", ctypes.c_size_t),
                ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t), ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                ("PagefileUsage", ctypes.c_size_t), ("PeakPagefileUsage", ctypes.c_size_t),
                ("PrivateUsage", ctypes.c_size_t)]


psapi.GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.POINTER(PMC_EX), wintypes.DWORD]
psapi.GetProcessMemoryInfo.restype = wintypes.BOOL


def ft_sec(ft):
    return (ft.dwHighDateTime << 32 | ft.dwLowDateTime) / 1e7


def sample(handle):
    c = PMC_EX(); c.cb = ctypes.sizeof(PMC_EX)
    psapi.GetProcessMemoryInfo(handle, ctypes.byref(c), c.cb)
    ct, et, kt, ut = (wintypes.FILETIME() for _ in range(4))
    kernel32.GetProcessTimes(handle, ctypes.byref(ct), ctypes.byref(et), ctypes.byref(kt), ctypes.byref(ut))
    hc = wintypes.DWORD(0)
    kernel32.GetProcessHandleCount(handle, ctypes.byref(hc))
    return dict(ws_mb=round(c.WorkingSetSize / 1048576.0, 2), peak_ws_mb=round(c.PeakWorkingSetSize / 1048576.0, 2),
                private_mb=round(c.PrivateUsage / 1048576.0, 2), pagefile_mb=round(c.PagefileUsage / 1048576.0, 2),
                cpu_s=ft_sec(kt) + ft_sec(ut), handles=hc.value)


class LineDrain(threading.Thread):
    def __init__(self, pipe, lines):
        super().__init__(daemon=True); self.pipe = pipe; self.lines = lines
    def run(self):
        for line in iter(self.pipe.readline, ""):
            self.lines.append(line.rstrip("\n"))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=r"G:\Github-Warehouse\Lumen Dock")
    ap.add_argument("--out", default=r"G:\Github-Warehouse\Lumen Dock\target\p1_evidence\resources")
    ap.add_argument("--idle-s", type=float, default=8.0)
    ap.add_argument("--post-s", type=float, default=8.0)
    ap.add_argument("--cycles", type=int, default=6)
    ap.add_argument("--duration-ms", type=float, default=350.0)
    ap.add_argument("--tiles", type=int, default=24)
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    tdir = os.path.join(args.root, "target", "release")
    app_exe = os.path.join(tdir, "lumen-test-app.exe")
    daemon_exe = os.path.join(tdir, "lumendockd.exe")
    dll = os.path.join(tdir, "lumen_hook.dll")

    app = subprocess.Popen([app_exe, "Lumen Resource Test"], stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, text=True, bufsize=1)
    ready = app.stdout.readline().strip()
    hwnd = pid = None
    for tok in ready.split():
        if tok.startswith("hwnd="): hwnd = int(tok.split("=")[1], 16)
        if tok.startswith("pid="): pid = int(tok.split("=")[1])
    if not hwnd or not pid:
        print("parse READY failed:", ready); app.kill(); sys.exit(2)

    daemon = subprocess.Popen([daemon_exe, "daemon", "--duration-ms", str(args.duration_ms),
                               "--tiles", str(args.tiles), "--inject-pid", str(pid), "--hook-dll", dll,
                               "--metrics", os.path.join(args.out, "metrics.csv")],
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1)
    lines = []
    drain = LineDrain(daemon.stdout, lines); drain.start()
    t0 = time.time()
    while time.time() - t0 < 5 and not any("DAEMON_READY" in l for l in lines):
        time.sleep(0.05)
    time.sleep(1.0)
    # refresh daemon pid (it is the launched process)
    h = kernel32.OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, False, daemon.pid)
    if not h:
        print("OpenProcess failed", ctypes.get_last_error()); sys.exit(2)

    samples = []  # (phase, t, sample)
    stop = threading.Event()
    phase = ["idle"]
    def sampler():
        while not stop.is_set():
            s = sample(h); s["phase"] = phase[0]; s["t"] = round(time.time() - t0, 3)
            samples.append(s)
            time.sleep(0.05)
    th = threading.Thread(target=sampler, daemon=True); th.start()

    time.sleep(args.idle_s)
    phase[0] = "active"
    for i in range(args.cycles):
        user32.PostMessageW(hwnd, WM_APP_MINIMIZE, 0, 0)
        time.sleep(0.75)
        user32.PostMessageW(hwnd, WM_APP_RESTORE, 0, 0)
        time.sleep(0.75)
    phase[0] = "post"
    time.sleep(args.post_s)
    stop.set(); th.join(timeout=2)
    kernel32.CloseHandle(h)

    # cleanup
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
    drain.join(timeout=1)

    def stats(rows):
        if not rows: return None
        ws = [r["ws_mb"] for r in rows]; pv = [r["private_mb"] for r in rows]
        return dict(n=len(rows), ws_avg=round(sum(ws) / len(ws), 2), ws_max=max(ws),
                    private_avg=round(sum(pv) / len(pv), 2), private_max=max(pv),
                    handles_max=max(r["handles"] for r in rows))

    def cpu(rows):
        if len(rows) < 2: return None
        dt = rows[-1]["t"] - rows[0]["t"]
        dc = rows[-1]["cpu_s"] - rows[0]["cpu_s"]
        return dict(window_s=round(dt, 2), cpu_ms=round(dc * 1000, 1),
                    cpu_ms_per_s=round(dc * 1000 / dt, 2) if dt > 0 else 0,
                    one_core_percent=round(dc / dt * 100, 2) if dt > 0 else 0)

    by = {p: [r for r in samples if r["phase"] == p] for p in ("idle", "active", "post")}
    # split post into first half / last 3s
    post = by["post"]
    post_tail = [r for r in post if r["t"] >= post[-1]["t"] - 3.0] if post else []
    summary = dict(
        pid=daemon.pid, samples=len(samples), idle=stats(by["idle"]), idle_cpu=cpu(by["idle"]),
        active=stats(by["active"]), active_cpu=cpu(by["active"]),
        post=stats(post), post_tail_3s=stats(post_tail), post_cpu=cpu(post),
        active_peak_ws_mb=max(r["ws_mb"] for r in by["active"]) if by["active"] else None,
        active_peak_private_mb=max(r["private_mb"] for r in by["active"]) if by["active"] else None,
        anim_events=sum(1 for l in lines if l.startswith("ANIM ")),
        anim_lines=[l for l in lines if l.startswith("ANIM ")][:4],
    )
    with open(os.path.join(args.out, "samples.csv"), "w", encoding="utf-8") as f:
        f.write("t,phase,ws_mb,peak_ws_mb,private_mb,pagefile_mb,handles,cpu_s\n")
        for r in samples:
            f.write(f"{r['t']},{r['phase']},{r['ws_mb']},{r['peak_ws_mb']},{r['private_mb']},{r['pagefile_mb']},{r['handles']},{r['cpu_s']:.4f}\n")
    with open(os.path.join(args.out, "daemon.log"), "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    with open(os.path.join(args.out, "resources.json"), "w", encoding="utf-8") as f:
        json.dump(summary, f, ensure_ascii=False, indent=2)
    print(json.dumps(summary, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
