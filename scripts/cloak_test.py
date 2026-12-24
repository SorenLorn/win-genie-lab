import ctypes, subprocess, time, sys, os
from ctypes import wintypes
root = r"G:\Github-Warehouse\Lumen Dock"
exe = os.path.join(root, "target", "release", "lumen-test-app.exe")
user32 = ctypes.WinDLL("user32", use_last_error=True)
dwmapi = ctypes.WinDLL("dwmapi", use_last_error=True)
dwmapi.DwmSetWindowAttribute.argtypes = [wintypes.HWND, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD]
dwmapi.DwmSetWindowAttribute.restype = ctypes.c_long
dwmapi.DwmGetWindowAttribute.argtypes = [wintypes.HWND, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD]
dwmapi.DwmGetWindowAttribute.restype = ctypes.c_long
user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.PostMessageW.restype = wintypes.BOOL

def get_cloak(hwnd):
    v = wintypes.DWORD(0)
    hr = dwmapi.DwmGetWindowAttribute(hwnd, 14, ctypes.byref(v), 4)
    return hr, v.value

p = subprocess.Popen([exe, "Lumen Test App"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
line = p.stdout.readline().strip()
print("APP:", line)
hwnd = int([t for t in line.split() if t.startswith("hwnd=")][0].split("=")[1], 16)
time.sleep(0.3)
print("initial", get_cloak(hwnd))
for attr, val in ((13, 1), (13, 0), (3, 1), (3, 0)):
    v = wintypes.DWORD(val)
    hr = dwmapi.DwmSetWindowAttribute(hwnd, attr, ctypes.byref(v), 4)
    print("set attr", attr, "val", val, "hr=0x%08X" % (hr & 0xffffffff), "get_cloak=", get_cloak(hwnd))
    time.sleep(0.2)
user32.PostMessageW(hwnd, 0x10, 0, 0)
time.sleep(0.3)
if p.poll() is None: p.terminate()
