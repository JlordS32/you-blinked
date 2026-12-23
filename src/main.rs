#![cfg_attr(not(test), windows_subsystem = "windows")]

mod clock;
mod eye;
mod procs;
mod report;
mod system;
mod tasks;
mod tray;
mod view;
mod watch;
mod why;
mod window;

fn main() -> windows::core::Result<()> {
    window::run()
}
