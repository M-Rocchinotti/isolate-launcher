//! isolate — a launcher that starts any installed program normally, in its
//! own profile (separate AppData, cache and login, e.g. a second Discord
//! account) and/or as administrator.
//!
//! No arguments: opens the launcher window. With arguments: command line.

// A window app (no console window when opened from Explorer).
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod apps;
mod cli;
mod gui;
mod launch;
mod profile;
mod win;

use std::ffi::OsString;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.is_empty() {
        return gui::run();
    }
    // Started from a terminal: print to that terminal.
    unsafe {
        use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
    cli::run(&args)
}
