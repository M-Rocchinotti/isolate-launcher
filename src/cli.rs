//! Command-line interface (also used by the elevated launcher copy and by
//! Desktop shortcuts).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, ExitStatus};

use crate::launch::{self, Request, Started, Target}; // from launch.rs: starts programs
use crate::profile; // from profile.rs: profile folders
use crate::shortcut; // from shortcut.rs: Desktop shortcuts
use crate::win; // from win.rs: message box for errors without a console

pub const USAGE: &str = "\
isolate — start programs with their own AppData, cache and login

USAGE:
  isolate                      open the launcher window
  isolate run [options] <profile|none> <program> [args...]
  isolate shortcut [options] <profile|none> <program> [args...]
  isolate list
  isolate path <profile>
  isolate remove <profile>

PROGRAM:
  A path to an .exe, or a shortcut: discord, discord-ptb, discord-canary

OPTIONS (run, shortcut):
  --admin        run as administrator (UAC prompt)
  --wait         wait for the program to exit and return its exit code (run only)
  --cwd <dir>    working directory
  --args <text>  extra arguments as one command-line string

'shortcut' puts a shortcut on your Desktop that does the same 'run'.
Profile 'none' starts the program normally (no isolation).
Profiles live in %ISOLATE_HOME% (default: %USERPROFILE%\\.isolate\\profiles).

EXAMPLES:
  isolate run work discord
  isolate run --admin alt \"C:\\Program Files\\App\\app.exe\" --some-flag
  isolate shortcut work discord";

/// Runs the command line `args`. Errors go to the console, or to a message
/// box when there is none (started from a shortcut or as the elevated copy).
pub fn run(args: &[OsString], has_console: bool) -> ExitCode {
    match dispatch(args) {
        Ok(code) => code,
        Err(msg) => {
            if has_console {
                eprintln!("error: {msg}");
            } else {
                win::show_error("isolate", &msg);
            }
            ExitCode::from(1)
        }
    }
}

/// Picks the sub-command and runs it.
fn dispatch(args: &[OsString]) -> Result<ExitCode, String> {
    let cmd = args.first().and_then(|a| a.to_str()).unwrap_or("");
    let rest = args.get(1..).unwrap_or(&[]);
    match cmd {
        "run" => cmd_run(rest),
        "shortcut" => cmd_shortcut(rest),
        "list" => {
            let root = profile::root();
            let names = profile::list(&root);
            if names.is_empty() {
                println!("no profiles yet ({})", root.display());
            }
            names.iter().for_each(|n| println!("{n}"));
            Ok(ExitCode::SUCCESS)
        }
        "path" => {
            println!("{}", profile::dir(&profile::root(), text(rest, 0, "profile")?)?.display());
            Ok(ExitCode::SUCCESS)
        }
        "remove" => {
            let name = text(rest, 0, "profile")?;
            profile::remove(&profile::root(), name)?;
            println!("removed profile '{name}' (its logins and cache are gone; your files are untouched)");
            Ok(ExitCode::SUCCESS)
        }
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown command '{other}'\n\n{USAGE}")),
    }
}

/// Argument `i` as text, or an error naming the missing `<name>`.
fn text<'a>(args: &'a [OsString], i: usize, name: &str) -> Result<&'a str, String> {
    args.get(i)
        .ok_or_else(|| format!("missing <{name}>\n\n{USAGE}"))?
        .to_str()
        .ok_or_else(|| format!("<{name}> is not valid text"))
}

/// Options and program of `run` / `shortcut`, parsed from the command line.
#[derive(Debug, PartialEq)]
struct RunOptions {
    /// Name for messages and shortcuts, e.g. "Discord" or "app" for app.exe.
    name: String,
    target: Target,
    profile: Option<String>,
    admin: bool,
    wait: bool,
}

impl RunOptions {
    /// The launch request these options describe.
    fn request(&self) -> Request<'_> {
        Request { target: &self.target, profile: self.profile.as_deref(), admin: self.admin }
    }
}

/// Parses `[options] <profile|none> <program> [args...]`.
fn parse_run(args: &[OsString], local_appdata: &Path) -> Result<RunOptions, String> {
    let (mut admin, mut wait) = (false, false);
    let (mut cwd, mut raw_args) = (None, String::new());
    let mut i = 0;
    while let Some(flag) = args.get(i).and_then(|a| a.to_str()) {
        match flag {
            "--admin" => admin = true,
            "--wait" => wait = true,
            "--cwd" => {
                i += 1;
                cwd = Some(PathBuf::from(text(args, i, "dir")?));
            }
            "--args" => {
                i += 1;
                raw_args = text(args, i, "text")?.to_string();
            }
            other if other.starts_with("--") => return Err(format!("unknown option '{other}'\n\n{USAGE}")),
            _ => break,
        }
        i += 1;
    }
    let profile_name = text(args, i, "profile")?;
    let program = text(args, i + 1, "program")?;
    let profile = (!profile_name.eq_ignore_ascii_case("none")).then(|| profile_name.to_string());
    if let Some(name) = &profile {
        profile::dir(Path::new("."), name)?; // reject bad names before anything starts
    }

    let (exe, shortcut_args, name) = resolve_program(program, local_appdata)?;
    let extra: Vec<String> = args[i + 2..]
        .iter()
        .map(|a| launch::quote(&a.to_string_lossy()))
        .collect();
    let all_args = [shortcut_args, raw_args, extra.join(" ")]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    Ok(RunOptions { name, target: Target { exe, args: all_args, cwd }, profile, admin, wait })
}

/// `isolate run`: starts the program, optionally waits for it.
fn cmd_run(args: &[OsString]) -> Result<ExitCode, String> {
    let options = parse_run(args, &real_local_appdata())?;
    match launch::launch(&options.request())? {
        Started::Elevated => {
            if options.wait {
                println!("note: --wait does not work with --admin");
            }
            println!("started as administrator (confirm the Windows prompt)");
            Ok(ExitCode::SUCCESS)
        }
        Started::Process(mut child) => {
            println!(
                "started {} (pid {}) in profile '{}'",
                options.target.exe.display(),
                child.id(),
                options.profile.as_deref().unwrap_or("none")
            );
            if !options.wait {
                return Ok(ExitCode::SUCCESS);
            }
            let status = child.wait().map_err(|e| format!("wait failed: {e}"))?;
            Ok(exit_code(status))
        }
    }
}

/// `isolate shortcut`: puts a shortcut for the same `run` on the Desktop.
fn cmd_shortcut(args: &[OsString]) -> Result<ExitCode, String> {
    let options = parse_run(args, &real_local_appdata())?;
    let path = shortcut::create_on_desktop(&options.name, &options.request())?;
    println!("created {}", path.display());
    Ok(ExitCode::SUCCESS)
}

/// The program's exit code passed on; codes that don't fit in 1–255 (e.g. a
/// crash, 0xC0000005) become 1, so a failure never looks like success.
fn exit_code(status: ExitStatus) -> ExitCode {
    match status.code() {
        Some(0) => ExitCode::SUCCESS,
        Some(code) => ExitCode::from(u8::try_from(code).ok().filter(|&c| c != 0).unwrap_or(1)),
        None => ExitCode::from(1),
    }
}

/// Turns `program` into (program file, its arguments, display name): a
/// shortcut like `discord` becomes Discord's updater with `--processStart`.
fn resolve_program(program: &str, local_appdata: &Path) -> Result<(PathBuf, String, String), String> {
    let folder = match program.to_ascii_lowercase().as_str() {
        "discord" => "Discord",
        "discord-ptb" => "DiscordPTB",
        "discord-canary" => "DiscordCanary",
        _ => {
            let exe = PathBuf::from(program);
            let name = exe.file_stem().map_or_else(|| program.to_string(), |s| s.to_string_lossy().into_owned());
            return Ok((exe, String::new(), name));
        }
    };
    let updater = local_appdata.join(folder).join("Update.exe");
    if !updater.is_file() {
        return Err(format!("{folder} not found at {}", updater.display()));
    }
    // Squirrel's Update.exe starts the newest installed version.
    Ok((updater, format!("--processStart {folder}.exe"), folder.to_string()))
}

/// The real `AppData\Local` (not a profile's, if isolate runs inside one).
fn real_local_appdata() -> PathBuf {
    profile::real_home().join("AppData").join("Local")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::windows::process::ExitStatusExt;

    /// Command-line words as the OS would hand them over.
    fn words(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn plain_path_is_passed_through() {
        let (exe, args, name) = resolve_program("C:\\x\\app.exe", Path::new("C:\\none")).unwrap();
        assert_eq!(exe, PathBuf::from("C:\\x\\app.exe"));
        assert!(args.is_empty());
        assert_eq!(name, "app");
    }

    #[test]
    fn discord_shortcut_uses_updater() {
        let tmp = std::env::temp_dir().join(format!("isolate-cli-{}", std::process::id()));
        fs::create_dir_all(tmp.join("Discord")).unwrap();
        fs::write(tmp.join("Discord").join("Update.exe"), b"").unwrap();
        let (exe, args, name) = resolve_program("Discord", &tmp).unwrap();
        assert_eq!(name, "Discord"); // not "Update", the updater's file name
        assert_eq!(exe, tmp.join("Discord").join("Update.exe"));
        assert_eq!(args, "--processStart Discord.exe");
        assert!(resolve_program("discord-canary", &tmp).is_err());
        fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn parses_options_profile_program_and_extra_args() {
        let parsed = parse_run(
            &words(&["--admin", "--cwd", "C:\\w", "--args", "-a b", "work", "C:\\app.exe", "x y", "z"]),
            Path::new("C:\\none"),
        )
        .unwrap();
        assert!(parsed.admin && !parsed.wait);
        assert_eq!(parsed.profile.as_deref(), Some("work"));
        assert_eq!(parsed.target.cwd, Some(PathBuf::from("C:\\w")));
        assert_eq!(parsed.target.args, "-a b \"x y\" z");

        let normal = parse_run(&words(&["NONE", "C:\\app.exe"]), Path::new("C:\\none")).unwrap();
        assert_eq!(normal.profile, None);
    }

    #[test]
    fn rejects_bad_input_before_starting_anything() {
        let none = Path::new("C:\\none");
        assert!(parse_run(&words(&["--admn", "work", "C:\\a.exe"]), none).unwrap_err().contains("unknown option"));
        assert!(parse_run(&words(&["bad name", "C:\\a.exe"]), none).is_err());
        assert!(parse_run(&words(&["work"]), none).unwrap_err().contains("missing <program>"));
    }

    #[test]
    fn crash_codes_are_failures() {
        assert_eq!(exit_code(ExitStatus::from_raw(0)), ExitCode::SUCCESS);
        assert_eq!(exit_code(ExitStatus::from_raw(3)), ExitCode::from(3));
        assert_eq!(exit_code(ExitStatus::from_raw(0xC000_0005)), ExitCode::from(1));
        assert_eq!(exit_code(ExitStatus::from_raw(256)), ExitCode::from(1));
    }
}
