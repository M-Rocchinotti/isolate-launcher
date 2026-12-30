//! Starting a program: normally, in a profile, and/or as administrator.

use std::env;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command};

use crate::profile; // from profile.rs: profile folders and their environment
use crate::win; // from win.rs: elevation check and UAC start

/// A program to start, as a Start-menu shortcut describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub exe: PathBuf,
    /// Arguments as one Windows command-line string (as in a shortcut).
    pub args: String,
    pub cwd: Option<PathBuf>,
}

/// What to start and how.
pub struct Request<'a> {
    pub target: &'a Target,
    /// `None` = no isolation (the app uses your normal data and login).
    pub profile: Option<&'a str>,
    pub admin: bool,
}

/// Result of a launch.
pub enum Started {
    Process(Child),
    /// Handed to a new elevated copy of this launcher (UAC prompt).
    Elevated,
}

/// Starts `req`: directly, or through an elevated copy of isolate when
/// administrator rights are needed and this process doesn't have them.
pub fn launch(req: &Request) -> Result<Started, String> {
    if req.admin && !win::is_elevated() {
        // Elevate a copy of this launcher, which then sets up the profile and
        // starts the program. The program inherits the admin rights and the
        // profile environment, which a direct "runas" would not pass on.
        // `--admin` is left out so the copy can never ask for UAC again.
        let me = env::current_exe().map_err(|e| format!("cannot find launcher: {e}"))?;
        win::run_as_admin(&me, &command_line(req, false), None)?;
        return Ok(Started::Elevated);
    }
    let t = req.target;
    command(req)?
        .spawn()
        .map(Started::Process)
        .map_err(|e| spawn_error(t, &e))
}

/// The process to start for `req`, with the environment of its profile, or of
/// the real home when isolate itself runs inside a profile and `req` wants
/// the normal data ("Normal" must not inherit isolate's own profile).
fn command(req: &Request) -> Result<Command, String> {
    let t = req.target;
    let mut cmd = Command::new(&t.exe);
    if !t.args.trim().is_empty() {
        cmd.raw_arg(&t.args);
    }
    match req.profile {
        Some(name) => {
            let dir = profile::dir(&profile::root(), name)?;
            profile::prepare(&dir, &profile::real_home())?;
            cmd.envs(profile::env_vars(&dir));
        }
        None if profile::running_in_profile() => {
            cmd.envs(profile::env_vars(&profile::real_home()));
        }
        None => {}
    }
    let cwd = t
        .cwd
        .clone()
        .or_else(|| t.exe.parent().map(PathBuf::from))
        .filter(|d| d.is_dir());
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    Ok(cmd)
}

/// Readable message for a failed start, with a hint for the common cases.
fn spawn_error(t: &Target, e: &std::io::Error) -> String {
    let hint = match e.raw_os_error() {
        Some(2) | Some(3) => " — the program was moved or uninstalled",
        Some(193) => " — not a Windows program (pick an .exe or a shortcut)",
        Some(740) => " — it needs administrator rights: tick 'Run as administrator'",
        _ => "",
    };
    format!("cannot start {}: {e}{hint}", t.exe.display())
}

/// `isolate run …` arguments that repeat `req`: for the elevated copy of the
/// launcher and for Desktop shortcuts. `with_admin` adds `--admin`.
pub fn command_line(req: &Request, with_admin: bool) -> String {
    let t = req.target;
    let mut parts = vec!["run".to_string()];
    if with_admin && req.admin {
        parts.push("--admin".into());
    }
    if let Some(cwd) = &t.cwd {
        parts.push("--cwd".into());
        parts.push(quote(&cwd.display().to_string()));
    }
    if !t.args.is_empty() {
        parts.push("--args".into());
        parts.push(quote(&t.args));
    }
    // The elevated copy doesn't inherit %ISOLATE_HOME%: pass it on.
    if let Some(home) = env::var_os("ISOLATE_HOME").filter(|h| !h.is_empty() && req.profile.is_some()) {
        parts.push("--home".into());
        parts.push(quote(&profile::root_from(&home).display().to_string()));
    }
    parts.push(quote(req.profile.unwrap_or("none")));
    parts.push(quote(&t.exe.display().to_string()));
    parts.join(" ")
}

/// Quotes one argument so Windows (CommandLineToArgvW) reads it back unchanged.
pub fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// Test helper: splits the arguments of a command line exactly like Windows
/// does for the started program.
#[cfg(test)]
pub fn split(cmdline: &str) -> Vec<String> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::UI::Shell::CommandLineToArgvW;
    unsafe {
        let mut n = 0;
        let argv = CommandLineToArgvW(&HSTRING::from(format!("x.exe {cmdline}")), &mut n);
        let args = (1..n as usize)
            .map(|i| (*argv.add(i)).to_string().unwrap())
            .collect();
        let _ = LocalFree(Some(HLOCAL(argv as _)));
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_roundtrips_through_windows() {
        let cases = ["plain", "", "with space", "C:\\Program Files\\x\\", "say \"hi\"", "a\\\"b", "--processStart Discord.exe"];
        for case in cases {
            assert_eq!(split(&quote(case)), vec![case.to_string()], "case {case:?}");
        }
    }

    #[test]
    fn command_line_roundtrip() {
        let target = Target {
            exe: PathBuf::from("C:\\Users\\me\\AppData\\Local\\Discord\\Update.exe"),
            args: "--processStart \"Discord.exe\"".into(),
            cwd: Some(PathBuf::from("C:\\My Dir\\")),
        };
        let req = Request { target: &target, profile: Some("work"), admin: true };
        // `--home` is only there when ISOLATE_HOME is set for the test run.
        let mut words = split(&command_line(&req, false));
        if let Some(i) = words.iter().position(|w| w == "--home") {
            words.drain(i..i + 2);
        }
        assert_eq!(
            words,
            ["run", "--cwd", "C:\\My Dir\\", "--args", "--processStart \"Discord.exe\"", "work", "C:\\Users\\me\\AppData\\Local\\Discord\\Update.exe"]
        );
        assert_eq!(split(&command_line(&req, true))[1], "--admin");
        let req = Request { target: &target, profile: None, admin: true };
        assert!(split(&command_line(&req, false)).contains(&"none".to_string()));
    }

    #[test]
    fn missing_program_gives_a_hint() {
        let target = Target { exe: PathBuf::from("C:\\nowhere\\gone.exe"), args: String::new(), cwd: None };
        let Err(msg) = launch(&Request { target: &target, profile: None, admin: false }) else {
            panic!("started a missing program");
        };
        assert!(msg.contains("moved or uninstalled"), "{msg}");
    }
}
