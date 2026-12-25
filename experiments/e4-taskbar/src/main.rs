//! E4 taskbar localization experiment: entry point.

#![allow(non_snake_case)]

mod controller;
mod taskbar;
mod test_window;
mod uia;

fn main() {
    controller::run();
}
