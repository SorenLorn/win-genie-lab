//! E3 Capture experiment: PrintWindow vs WGC comparison.
//! Standalone experiment — NOT part of the product workspace.
#![allow(non_snake_case)]

mod capture;
mod test_window;
mod controller;

fn main() {
    controller::run();
}
