//! lumendockd: P1 prototype daemon CLI.
mod capture;
mod daemon;
mod render;
mod uia_scheduler;
mod win;

use daemon::{cmd_capture_test, cmd_inject, cmd_probe, cmd_uia_test, run_daemon, DaemonConfig};

fn usage() {
    eprintln!(
        "lumendockd P1 prototype\n\
         Commands:\n\
           probe\n\
           capture-test --hwnd 0x... | --title <title> | --class <class> [--iters N] [--out file.bmp]\n\
           uia-test --hwnd 0x... | --title <title> | --class <class>\n\
           inject --pid <pid> | --explorer | --foreground --dll <path>\n\
           daemon [--inject-explorer] [--inject-pid <pid>]... [--auto-inject] [--hook-dll <path>] [--duration-ms N] [--tiles N] [--metrics <csv>] [--g2]\n"
    );
}

fn parse_u32(s: &str) -> Result<u32, String> {
    if let Some(r) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u32::from_str_radix(r, 16).map_err(|e| e.to_string())
    } else {
        s.parse::<u32>().map_err(|e| e.to_string())
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("daemon");
    let res = match cmd {
        "probe" => cmd_probe(),
        "inject" => {
            let mut pid = None;
            let mut explorer = false;
            let mut foreground = false;
            let mut dll = String::new();
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--pid" if i + 1 < args.len() => {
                        pid = parse_u32(&args[i + 1]).ok();
                        i += 2;
                    }
                    "--explorer" => {
                        explorer = true;
                        i += 1;
                    }
                    "--foreground" => {
                        foreground = true;
                        i += 1;
                    }
                    "--dll" if i + 1 < args.len() => {
                        dll = args[i + 1].clone();
                        i += 2;
                    }
                    _ => i += 1,
                }
            }
            cmd_inject(pid, explorer, foreground, &dll)
        }
        "capture-test" => {
            let mut hwnd = None;
            let mut title = None;
            let mut class = None;
            let mut iters = 1usize;
            let mut out = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--hwnd" if i + 1 < args.len() => {
                        hwnd = Some(args[i + 1].clone());
                        i += 2;
                    }
                    "--title" if i + 1 < args.len() => {
                        title = Some(args[i + 1].clone());
                        i += 2;
                    }
                    "--class" if i + 1 < args.len() => {
                        class = Some(args[i + 1].clone());
                        i += 2;
                    }
                    "--iters" if i + 1 < args.len() => {
                        iters = args[i + 1].parse().unwrap_or(1);
                        i += 2;
                    }
                    "--out" if i + 1 < args.len() => {
                        out = Some(args[i + 1].clone());
                        i += 2;
                    }
                    _ => i += 1,
                }
            }
            cmd_capture_test(
                hwnd.as_deref(),
                title.as_deref(),
                class.as_deref(),
                iters,
                out.as_deref(),
            )
        }
        "uia-test" => {
            let mut hwnd = None;
            let mut title = None;
            let mut class = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--hwnd" if i + 1 < args.len() => {
                        hwnd = Some(args[i + 1].clone());
                        i += 2;
                    }
                    "--title" if i + 1 < args.len() => {
                        title = Some(args[i + 1].clone());
                        i += 2;
                    }
                    "--class" if i + 1 < args.len() => {
                        class = Some(args[i + 1].clone());
                        i += 2;
                    }
                    _ => i += 1,
                }
            }
            cmd_uia_test(hwnd.as_deref(), title.as_deref(), class.as_deref())
        }
        "daemon" | "run" => {
            let mut cfg = DaemonConfig {
                inject_explorer: false,
                inject_pids: Vec::new(),
                auto_inject: false,
                hook_dll: None,
                duration_ms: 350.0,
                tiles: 28,
                metrics_path: None,
                g1_gate: true,
            };
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--inject-explorer" => {
                        cfg.inject_explorer = true;
                        i += 1;
                    }
                    "--inject-pid" if i + 1 < args.len() => {
                        if let Ok(p) = parse_u32(&args[i + 1]) {
                            cfg.inject_pids.push(p);
                        }
                        i += 2;
                    }
                    "--auto-inject" => {
                        cfg.auto_inject = true;
                        i += 1;
                    }
                    "--hook-dll" if i + 1 < args.len() => {
                        cfg.hook_dll = Some(args[i + 1].clone());
                        i += 2;
                    }
                    "--duration-ms" if i + 1 < args.len() => {
                        cfg.duration_ms = args[i + 1].parse().unwrap_or(350.0);
                        i += 2;
                    }
                    "--tiles" if i + 1 < args.len() => {
                        cfg.tiles = args[i + 1].parse().unwrap_or(28);
                        i += 2;
                    }
                    "--metrics" if i + 1 < args.len() => {
                        cfg.metrics_path = Some(args[i + 1].clone());
                        i += 2;
                    }
                    "--g2" => {
                        cfg.g1_gate = false;
                        i += 1;
                    }
                    _ => i += 1,
                }
            }
            run_daemon(cfg)
        }
        "--help" | "-h" | "help" => {
            usage();
            Ok(())
        }
        _ => {
            usage();
            Err(format!("unknown command: {cmd}"))
        }
    };
    if let Err(e) = res {
        eprintln!("ERROR: {e}");
        std::process::exit(1);
    }
}
