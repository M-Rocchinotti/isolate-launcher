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
mod junction;
mod launch;
mod profile;
mod shortcut;
mod win;

use std::ffi::OsString;
use std::process::ExitCode;

/// Entry point: the window without arguments, the command line with them.
fn main() -> ExitCode {
    win::harden_dll_search(); // from win.rs: DLLs only from System32
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.is_empty() {
        show_panics_in_message_box();
        return gui::run(); // from gui.rs: launcher window
    }
    let has_console = attach_parent_console();
    if !has_console {
        show_panics_in_message_box(); // shortcut or elevated copy: no console to print to
    }
    cli::run(&args, has_console) // from cli.rs: command line
}

/// Uses the console of the terminal isolate was started from, so `println!`
/// shows up there. False when there is none (shortcut, elevated copy).
fn attach_parent_console() -> bool {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS).is_ok() }
}

/// A window app has no console, so a crash would vanish silently: show it.
fn show_panics_in_message_box() {
    std::panic::set_hook(Box::new(|info| {
        win::show_error("Isolate Launcher crashed", &info.to_string()); // from win.rs
    }));
}
