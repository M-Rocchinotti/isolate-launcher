//! Starting a program: normally, in a profile, and/or as administrator.

use std::env;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command};

use crate::{profile, win};

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub exe: PathBuf,
    /// Arguments as one Windows command-line string (as in a shortcut).
    pub args: String,
    pub cwd: Option<PathBuf>,
}

pub struct Request<'a> {
    pub target: &'a Target,
    /// `None` = no isolation (the app uses your normal data and login).
    pub profile: Option<&'a str>,
    pub admin: bool,
}

pub enum Started {
    Process(Child),
    /// Handed to a new elevated copy of this launcher (UAC prompt).
    Elevated,
}

pub fn launch(req: &Request) -> Result<Started, String> {
    if req.admin && !win::is_elevated() {
        // Elevate a copy of this launcher, which then sets up the profile and
        // starts the program. The program inherits the admin rights and the
        // profile environment, which a direct "runas" would not pass on.
        let me = env::current_exe().map_err(|e| format!("cannot find launcher: {e}"))?;
        win::run_as_admin(&me, &elevated_args(req), None)?;
        return Ok(Started::Elevated);
    }

    let t = req.target;
    let mut cmd = Command::new(&t.exe);
    if !t.args.trim().is_empty() {
        cmd.raw_arg(&t.args);
    }
    if let Some(name) = req.profile {
        let dir = profile::dir(&profile::root(), name)?;
        profile::prepare(&dir, &profile::real_home())?;
        cmd.envs(profile::env_vars(&dir));
    }
    let cwd = t
        .cwd
        .clone()
        .or_else(|| t.exe.parent().map(PathBuf::from))
        .filter(|d| d.is_dir());
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    cmd.spawn()
        .map(Started::Process)
        .map_err(|e| format!("cannot start {}: {e}", t.exe.display()))
}

/// Command line for the elevated launcher copy (see `cli`).
fn elevated_args(req: &Request) -> String {
    let t = req.target;
    let mut parts = vec!["run".to_string()];
    if let Some(cwd) = &t.cwd {
        parts.push("--cwd".into());
        parts.push(quote(&cwd.display().to_string()));
    }
    if !t.args.is_empty() {
        parts.push("--args".into());
        parts.push(quote(&t.args));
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::UI::Shell::CommandLineToArgvW;

    /// Splits a command line exactly like Windows does.
    fn split(cmdline: &str) -> Vec<String> {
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

    #[test]
    fn quote_roundtrips_through_windows() {
        let cases = ["plain", "", "with space", "C:\\Program Files\\x\\", "say \"hi\"", "a\\\"b", "--processStart Discord.exe"];
        for case in cases {
            assert_eq!(split(&quote(case)), vec![case.to_string()], "case {case:?}");
        }
    }

    #[test]
    fn elevated_args_roundtrip() {
        let target = Target {
            exe: PathBuf::from("C:\\Users\\me\\AppData\\Local\\Discord\\Update.exe"),
            args: "--processStart \"Discord.exe\"".into(),
            cwd: Some(PathBuf::from("C:\\My Dir\\")),
        };
        let req = Request { target: &target, profile: Some("work"), admin: true };
        assert_eq!(
            split(&elevated_args(&req)),
            ["run", "--cwd", "C:\\My Dir\\", "--args", "--processStart \"Discord.exe\"", "work", "C:\\Users\\me\\AppData\\Local\\Discord\\Update.exe"]
        );
        let req = Request { target: &target, profile: None, admin: true };
        assert!(split(&elevated_args(&req)).contains(&"none".to_string()));
    }
}
