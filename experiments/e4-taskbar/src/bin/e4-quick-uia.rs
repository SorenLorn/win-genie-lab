//! Quick one-shot UIA taskbar probe (diagnostic helper for P1-E4.1 follow-up).
#![allow(non_snake_case)]

#[path = "../taskbar.rs"]
mod taskbar;
#[path = "../uia.rs"]
mod uia;

use std::time::Duration;

fn main() {
    let tb = taskbar::find_main_taskbar();
    println!("taskbar={:?}", tb.map(|h| format!("0x{:X}", h as usize)));
    if let Some(tb) = tb {
        println!(
            "rect={:?} visible={} al={:?} state={:?}",
            taskbar::get_window_rect(tb).map(|r| (r.left, r.top, r.right, r.bottom)),
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(tb) != 0 },
            taskbar::get_taskbar_alignment(),
            taskbar::get_taskbar_state(tb)
        );
        let w = uia::UiaWorker::start().expect("worker");
        println!("worker init={:.3}ms", w.init_ms);
        for round in 1..=3 {
            match w.query(tb as usize, Duration::from_millis(2500)) {
                Ok(o) => {
                    println!(
                        "--- round {round}: total={:.1}ms find={:.1}ms read={:.1}ms n={} err={:?}",
                        o.total_ms,
                        o.find_all_ms,
                        o.read_fields_ms,
                        o.buttons.len(),
                        o.error
                    );
                    for (i, b) in o.buttons.iter().enumerate() {
                        println!(
                            "  [{i}] name='{}' aid='{}' class='{}' type={} offscreen={} rect={},{}..{},{}",
                            b.name, b.automation_id, b.class_name, b.control_type, b.is_offscreen,
                            b.left, b.top, b.right, b.bottom
                        );
                    }
                }
                Err(e) => println!("round {round}: ERR {e}"),
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        w.shutdown();
    }
}
