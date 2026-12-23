#![cfg_attr(not(test), windows_subsystem = "windows")]

mod access;
mod clock;
mod decode;
mod explain;
mod eye;
mod keeper;
mod procs;
mod report;
mod script;
mod settings;
mod signature;
mod startup;
mod system;
mod tasks;
mod tray;
mod view;
mod watch;
mod why;
mod window;

fn main() -> windows::core::Result<()> {
    if let Some(code) = explain::switch_task_from_arguments() {
        std::process::exit(code);
    }
    window::run()
}
