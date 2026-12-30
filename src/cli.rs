//! Command-line interface (also used by the elevated launcher copy and by
//! Desktop shortcuts).

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, ExitStatus};

use crate::launch::{self, Request, Started, Target}; // from launch.rs: starts programs
use crate::profile; // from profile.rs: profile folders
use crate::shortcut; // from shortcut.rs: Desktop shortcuts
use crate::win; // from win.rs: message box for errors without a console, Windows folder

pub const USAGE: &str = "\
isolate — start programs with their own AppData, cache and login

USAGE:
  isolate                      open the launcher window
  isolate run [options] <profile|none> <program> [args...]
  isolate shortcut [options] <profile|none> <program> [args...]
  isolate list [--home <dir>]
  isolate path [--home <dir>] <profile>
  isolate remove [--home <dir>] <profile>
  isolate --version

PROGRAM:
  A path to an .exe, or a shortcut: discord, discord-ptb, discord-canary

OPTIONS (run, shortcut):
  --admin        run as administrator (UAC prompt)
  --wait         wait for the program to exit and return its exit code (run only)
  --cwd <dir>    working directory
  --args <text>  extra arguments as one command-line string
  --home <dir>   profiles folder for this start (default: %ISOLATE_HOME%)

'shortcut' puts a shortcut on your Desktop that does the same 'run'.
Profile 'none' starts the program normally (no isolation).
Profiles live in %ISOLATE_HOME% (default: %USERPROFILE%\\.isolate\\profiles).

EXAMPLES:
  isolate run work discord
  isolate run --admin alt \"C:\\Program Files\\App\\app.exe\" --some-flag
  isolate shortcut work discord";

/// Prints a line like `println!`, but never crashes when nobody reads the
/// output any more: the program is already started and its exit code matters.
macro_rules! say {
    ($($text:tt)*) => {{ let _ = writeln!(std::io::stdout(), $($text)*); }};
}

/// Runs the command line `args`. Errors go to the console, or to a message
/// box when there is none (started from a shortcut or as the elevated copy).
pub fn run(args: &[OsString], has_console: bool) -> ExitCode {
    match dispatch(args) {
        Ok(code) => code,
        Err(msg) => {
            if has_console {
                let _ = writeln!(std::io::stderr(), "error: {msg}");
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
            let (root, _) = profiles_root(rest)?;
            let names = profile::list(&root);
            if names.is_empty() {
                say!("no profiles yet ({})", root.display());
            }
            names.iter().for_each(|n| say!("{n}"));
            Ok(ExitCode::SUCCESS)
        }
        "path" => {
            let (root, rest) = profiles_root(rest)?;
            say!("{}", profile::dir(&root, text(rest, 0, "profile")?)?.display());
            Ok(ExitCode::SUCCESS)
        }
        "remove" => {
            let (root, rest) = profiles_root(rest)?;
            let name = text(rest, 0, "profile")?;
            profile::remove(&root, name)?;
            say!("removed profile '{name}' (its logins and cache are gone; your files are untouched)");
            Ok(ExitCode::SUCCESS)
        }
        "-V" | "--version" | "version" => {
            say!("isolate {}", env!("CARGO_PKG_VERSION"));
            Ok(ExitCode::SUCCESS)
        }
        "-h" | "--help" | "help" => {
            say!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown command '{other}'\n\n{USAGE}")),
    }
}

/// The profiles folder for list/path/remove: from a leading `--home <dir>`
/// (returned together with the remaining arguments) or the default.
fn profiles_root(args: &[OsString]) -> Result<(PathBuf, &[OsString]), String> {
    if args.first().is_some_and(|a| a == "--home") {
        return Ok((absolute_home(text(args, 1, "dir")?)?, &args[2..]));
    }
    Ok((profile::root(), args))
}

/// A `--home` value, which must be a full path (the elevated copy and
/// shortcuts start in other folders, so a relative one would move).
fn absolute_home(value: &str) -> Result<PathBuf, String> {
    let home = PathBuf::from(value);
    if home.is_absolute() { Ok(home) } else { Err(format!("--home needs a full path, got '{value}'")) }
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
    /// `--home`: the profiles folder to use instead of the default.
    profiles_home: Option<PathBuf>,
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
    let (mut cwd, mut raw_args, mut profiles_home) = (None, String::new(), None);
    let mut i = 0;
    while let Some(flag) = args.get(i).and_then(|a| a.to_str()) {
        match flag {
            "--admin" => admin = true,
            "--wait" => wait = true,
            "--cwd" => {
                i += 1;
                cwd = Some(full_path(text(args, i, "dir")?)?);
            }
            "--args" => {
                i += 1;
                raw_args = text(args, i, "text")?.to_string();
            }
            "--home" => {
                i += 1;
                profiles_home = Some(absolute_home(text(args, i, "dir")?)?);
            }
            "--" => {
                i += 1; // end of the options: a profile name may start with "--"
                break;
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
    let quote = if launch::is_batch_file(&exe) { launch::quote_for_batch } else { launch::quote };
    let extra: Vec<String> = args[i + 2..].iter().map(|a| quote(&a.to_string_lossy())).collect();
    let all_args = [shortcut_args, raw_args, extra.join(" ")]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    Ok(RunOptions { name, target: Target { exe, args: all_args, cwd }, profile, admin, wait, profiles_home })
}

/// Applies `--home` for the rest of this process: profile.rs reads the
/// profiles folder from %ISOLATE_HOME%, and the elevated copy of isolate does
/// not inherit environment variables, so `--home` carries it there.
fn use_profiles_home(options: &RunOptions) {
    if let Some(home) = &options.profiles_home {
        // SAFETY: called once at start-up, before isolate starts any thread.
        unsafe { std::env::set_var("ISOLATE_HOME", home) };
    }
}

/// `isolate run`: starts the program, optionally waits for it.
fn cmd_run(args: &[OsString]) -> Result<ExitCode, String> {
    let options = parse_run(args, &real_local_appdata())?;
    use_profiles_home(&options);
    match launch::launch(&options.request())? {
        Started::Elevated => {
            if options.wait {
                say!("note: --wait does not work with --admin");
            }
            say!("started as administrator (confirm the Windows prompt)");
            Ok(ExitCode::SUCCESS)
        }
        Started::Process(mut child) => {
            say!(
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
    use_profiles_home(&options);
    let path = shortcut::create_on_desktop(&options.name, &options.request())?;
    say!("created {}", path.display());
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
            let is_bare_name = Path::new(program).file_name() == Some(program.as_ref());
            let exe = if is_bare_name { find_program(program, &std::env::var_os("PATH").unwrap_or_default())? } else { full_path(program)? };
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

/// `path` as a full path: the elevated copy and shortcuts start in other
/// folders, where a relative one would mean something else.
fn full_path(path: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(path);
    let starts_with_variable = path.to_string_lossy().starts_with('%'); // from a shortcut, expanded at the start
    if path.is_absolute() || starts_with_variable {
        return Ok(path);
    }
    std::path::absolute(&path).map_err(|e| format!("cannot use the path {}: {e}", path.display()))
}

/// Finds a program given by name only (e.g. `notepad`) in the Windows folders
/// and %PATH%. Windows itself would look in isolate's own folder first (e.g.
/// Downloads), where a fake could be planted.
fn find_program(name: &str, path_variable: &OsStr) -> Result<PathBuf, String> {
    let extension = Path::new(name).extension().unwrap_or_default().to_ascii_lowercase();
    let is_complete = ["exe", "com", "bat", "cmd"].iter().any(|e| extension == *e);
    let file = if is_complete { name.to_string() } else { format!("{name}.exe") };
    [win::windows_program("System32"), win::windows_program("")]
        .into_iter()
        .chain(std::env::split_paths(path_variable).filter(|folder| folder.is_absolute()))
        .map(|folder| folder.join(&file))
        // Not `is_file`: Store apps' execution aliases can't be opened like files.
        .find(|path| std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_dir()))
        .ok_or_else(|| format!("program '{name}' not found; give its full path"))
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
        assert!(parse_run(&words(&["--home", r"rel\dir", "work", r"C:\a.exe"]), none).unwrap_err().contains("full path"));
        assert!(parse_run(&words(&["--cwd"]), none).unwrap_err().contains("missing <dir>"));
    }

    #[test]
    fn fuzz_command_line_round_trip_keeps_every_detail() {
        // What a shortcut or the elevated copy is told to start must arrive
        // exactly: same program, arguments, folder, profile and admin flag.
        let pieces = ["a", " ", "\\", "\"", "\\\"", "x y", "%PATH%", "&", "^", "é", "日本", "--admin", "none", "'"];
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..3000 {
            let mut text = |max: u64| -> String {
                let n = next() % max;
                (0..n).map(|_| pieces[(next() % pieces.len() as u64) as usize]).collect()
            };
            let exe = PathBuf::from(format!(r"C:\Program Files\{}\app.exe", text(4)));
            let args = text(6);
            let cwd = (round % 2 == 0).then(|| PathBuf::from(format!(r"D:\{}", text(4))));
            let target = Target { exe, args: args.clone(), cwd };
            let profile = ["work", "a-b_9", "Z"][round % 3];
            let req = Request { target: &target, profile: Some(profile), admin: round % 4 == 0 };
            let line = launch::command_line(&req, true);
            let words: Vec<OsString> = launch::split(&line).into_iter().map(OsString::from).collect();
            assert_eq!(words[0], "run", "{line}");
            let parsed = parse_run(&words[1..], Path::new(r"C:\none")).unwrap();
            assert_eq!(parsed.target, target, "line: {line}");
            assert_eq!(parsed.profile.as_deref(), Some(profile));
            assert_eq!(parsed.admin, req.admin);
        }
    }

    #[test]
    fn crash_codes_are_failures() {
        assert_eq!(exit_code(ExitStatus::from_raw(0)), ExitCode::SUCCESS);
        assert_eq!(exit_code(ExitStatus::from_raw(3)), ExitCode::from(3));
        assert_eq!(exit_code(ExitStatus::from_raw(0xC000_0005)), ExitCode::from(1));
        assert_eq!(exit_code(ExitStatus::from_raw(256)), ExitCode::from(1));
    }

    #[test]
    fn relative_paths_become_full_paths() {
        let parsed = parse_run(&words(&["--cwd", "sub", "none", r".\app.exe"]), Path::new("C:\\none")).unwrap();
        let here = std::env::current_dir().unwrap();
        assert_eq!(parsed.target.exe, here.join("app.exe"));
        assert_eq!(parsed.target.cwd, Some(here.join("sub")));
        // Shortcut folders with variables arrive unchanged in the elevated copy.
        let parsed = parse_run(&words(&["--cwd", "%HOMEDRIVE%%HOMEPATH%", "none", r"C:\a.exe"]), Path::new("C:\\none")).unwrap();
        assert_eq!(parsed.target.cwd, Some(PathBuf::from("%HOMEDRIVE%%HOMEPATH%")));
    }

    #[test]
    fn program_names_are_never_looked_up_next_to_isolate() {
        let none = Path::new("C:\\none");
        let (exe, _, name) = resolve_program("whoami", none).unwrap();
        assert_eq!(exe, win::windows_program("System32").join("whoami.exe"));
        assert_eq!(name, "whoami");
        assert_eq!(find_program("CMD.exe", OsStr::new("")).unwrap(), win::windows_program("System32").join("CMD.exe"));
        // The test program itself lies in the "own folder" of the process.
        let me = std::env::current_exe().unwrap();
        let own_name = me.file_name().unwrap().to_str().unwrap();
        assert!(find_program(own_name, OsStr::new("")).unwrap_err().contains("not found"));
    }

    #[test]
    fn profile_names_like_options_survive_the_elevated_copy() {
        let target = Target { exe: PathBuf::from(r"C:\a.exe"), args: String::new(), cwd: None };
        for name in ["--admin", "--wait", "-x", "--"] {
            let req = Request { target: &target, profile: Some(name), admin: false };
            let line: Vec<OsString> = launch::split(&launch::command_line(&req, true)).into_iter().map(OsString::from).collect();
            let parsed = parse_run(&line[1..], Path::new(r"C:\none")).unwrap();
            assert_eq!((parsed.profile.as_deref(), parsed.admin, parsed.wait), (Some(name), false, false));
            assert_eq!(parsed.target, target);
        }
    }
}
