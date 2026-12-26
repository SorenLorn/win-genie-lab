#!/usr/bin/env python3
"""Check Lumen UIA helper deployment layout and optional diagnostic spawn.

Verifies that debug/release build directories contain both lumendockd.exe and
lumen-uia-helper.exe (same directory), and optionally runs `lumendockd uia-test`
from a temporary directory whose path contains spaces and Unicode characters.
This is a fast layout/path check; it does not run animations or a full matrix.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys

ROOT = r"G:\Github-Warehouse\Lumen Dock"


def check_profile(root, profile):
    d = os.path.join(root, "target", profile)
    daemon = os.path.join(d, "lumendockd.exe")
    helper = os.path.join(d, "lumen-uia-helper.exe")
    hook = os.path.join(d, "lumen_hook.dll")
    info = {
        "profile": profile,
        "dir": d,
        "daemon": os.path.isfile(daemon),
        "helper": os.path.isfile(helper),
        "hook": os.path.isfile(hook),
        "ok": os.path.isfile(daemon) and os.path.isfile(helper) and os.path.isfile(hook),
    }
    return info


def run_diag_from_spaced_unicode_dir(root, profile, out_dir):
    src_dir = os.path.join(root, "target", profile)
    daemon_src = os.path.join(src_dir, "lumendockd.exe")
    helper_src = os.path.join(src_dir, "lumen-uia-helper.exe")
    if not (os.path.isfile(daemon_src) and os.path.isfile(helper_src)):
        return {"ran": False, "ok": False, "error": "daemon/helper missing for profile"}
    os.makedirs(out_dir, exist_ok=True)
    copy_dir = os.path.join(out_dir, "路径 with space 测试")
    if os.path.isdir(copy_dir):
        shutil.rmtree(copy_dir)
    os.makedirs(copy_dir)
    daemon = os.path.join(copy_dir, "lumendockd.exe")
    helper = os.path.join(copy_dir, "lumen-uia-helper.exe")
    shutil.copy2(daemon_src, daemon)
    shutil.copy2(helper_src, helper)
    log_path = os.path.join(out_dir, "uia_test_spaced_unicode.log")
    try:
        cp = subprocess.run(
            [daemon, "uia-test", "--class", "Shell_TrayWnd"],
            cwd=copy_dir,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=15,
        )
        with open(log_path, "w", encoding="utf-8") as f:
            f.write(cp.stdout)
            if cp.stderr:
                f.write("\n--- stderr ---\n")
                f.write(cp.stderr)
        ok = (
            cp.returncode == 0
            and "UIA target_x=" in cp.stdout
            and "UIA_WARM" in cp.stdout
        )
        return {
            "ran": True,
            "ok": ok,
            "returncode": cp.returncode,
            "log": log_path,
            "copy_dir": copy_dir,
            "has_uia_target": "UIA target_x=" in cp.stdout,
            "has_uia_warm": "UIA_WARM" in cp.stdout,
        }
    except Exception as e:
        return {"ran": True, "ok": False, "error": str(e), "log": log_path}
    finally:
        # Keep the log; remove copied binaries to avoid stale copies.
        shutil.rmtree(copy_dir, ignore_errors=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=ROOT)
    ap.add_argument("--profiles", default="debug,release")
    ap.add_argument("--diag", action="store_true",
                    help="run lumendockd uia-test from a path with spaces and Unicode")
    ap.add_argument("--diag-profile", default="release", choices=["debug", "release"])
    ap.add_argument("--out-dir", default=os.path.join(ROOT, "target", "p2c0_2_final", "layout_check"))
    args = ap.parse_args()

    profiles = [p.strip() for p in args.profiles.split(",") if p.strip()]
    results = [check_profile(args.root, p) for p in profiles]
    out = {"profiles": results, "ok": all(r["ok"] for r in results)}
    if args.diag:
        diag = run_diag_from_spaced_unicode_dir(args.root, args.diag_profile, args.out_dir)
        out["diag"] = diag
        out["ok"] = out["ok"] and bool(diag.get("ok"))
    os.makedirs(args.out_dir, exist_ok=True)
    with open(os.path.join(args.out_dir, "layout_check.json"), "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, indent=2)
    print(json.dumps(out, ensure_ascii=False, indent=2))
    sys.exit(0 if out["ok"] else 1)


if __name__ == "__main__":
    main()
