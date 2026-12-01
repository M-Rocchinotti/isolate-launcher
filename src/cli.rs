//! Command-line interface (also used by the elevated launcher copy).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::launch::{self, Request, Started, Target};
use crate::profile;

pub const USAGE: &str = "\
isolate — start programs with their own AppData, cache and login

USAGE:
  isolate                      open the launcher window
  isolate run [options] <profile|none> <program> [args...]
  isolate list
  isolate path <profile>
  isolate remove <profile>

PROGRAM:
  A path to an .exe, or a shortcut: discord, discord-ptb, discord-canary

OPTIONS (run):
  --admin        run as administrator (UAC prompt)
  --wait         wait for the program to exit and return its exit code
  --cwd <dir>    working directory
  --args <text>  extra arguments as one command-line string

Profile 'none' starts the program normally (no isolation).
Profiles live in %ISOLATE_HOME% (default: %USERPROFILE%\\.isolate\\profiles).

EXAMPLES:
  isolate run work discord
  isolate run --admin alt \"C:\\Program Files\\App\\app.exe\" --some-flag";

pub fn run(args: &[OsString]) -> ExitCode {
    match dispatch(args) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::from(1)
        }
    }
}

fn dispatch(args: &[OsString]) -> Result<ExitCode, String> {
    let cmd = args.first().and_then(|a| a.to_str()).unwrap_or("");
    let rest = args.get(1..).unwrap_or(&[]);
    match cmd {
        "run" => cmd_run(rest),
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

fn text<'a>(args: &'a [OsString], i: usize, name: &str) -> Result<&'a str, String> {
    args.get(i)
        .ok_or_else(|| format!("missing <{name}>\n\n{USAGE}"))?
        .to_str()
        .ok_or_else(|| format!("<{name}> is not valid text"))
}

fn cmd_run(args: &[OsString]) -> Result<ExitCode, String> {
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
            _ => break,
        }
        i += 1;
    }
    let profile_name = text(args, i, "profile")?;
    let program = text(args, i + 1, "program")?;
    let profile = (!profile_name.eq_ignore_ascii_case("none")).then_some(profile_name);

    let (exe, shortcut_args) = resolve_program(program, &real_local_appdata())?;
    let extra: Vec<String> = args[i + 2..]
        .iter()
        .map(|a| launch::quote(&a.to_string_lossy()))
        .collect();
    let all_args = [shortcut_args, raw_args, extra.join(" ")]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let target = Target { exe, args: all_args, cwd };

    match launch::launch(&Request { target: &target, profile, admin })? {
        Started::Elevated => {
            println!("started as administrator (confirm the Windows prompt)");
            Ok(ExitCode::SUCCESS)
        }
        Started::Process(mut child) => {
            println!(
                "started {} (pid {}) in profile '{}'",
                target.exe.display(),
                child.id(),
                profile.unwrap_or("none")
            );
            if !wait {
                return Ok(ExitCode::SUCCESS);
            }
            let status = child.wait().map_err(|e| format!("wait failed: {e}"))?;
            Ok(ExitCode::from(status.code().unwrap_or(1).clamp(0, 255) as u8))
        }
    }
}

/// Turns a shortcut like `discord` into the real program + arguments.
fn resolve_program(program: &str, local_appdata: &Path) -> Result<(PathBuf, String), String> {
    let folder = match program.to_ascii_lowercase().as_str() {
        "discord" => "Discord",
        "discord-ptb" => "DiscordPTB",
        "discord-canary" => "DiscordCanary",
        _ => return Ok((PathBuf::from(program), String::new())),
    };
    let updater = local_appdata.join(folder).join("Update.exe");
    if !updater.is_file() {
        return Err(format!("{folder} not found at {}", updater.display()));
    }
    // Squirrel's Update.exe starts the newest installed version.
    Ok((updater, format!("--processStart {folder}.exe")))
}

fn real_local_appdata() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| profile::real_home().join("AppData").join("Local"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn plain_path_is_passed_through() {
        let (exe, args) = resolve_program("C:\\x\\app.exe", Path::new("C:\\none")).unwrap();
        assert_eq!(exe, PathBuf::from("C:\\x\\app.exe"));
        assert!(args.is_empty());
    }

    #[test]
    fn discord_shortcut_uses_updater() {
        let tmp = std::env::temp_dir().join(format!("isolate-cli-{}", std::process::id()));
        fs::create_dir_all(tmp.join("Discord")).unwrap();
        fs::write(tmp.join("Discord").join("Update.exe"), b"").unwrap();
        let (exe, args) = resolve_program("Discord", &tmp).unwrap();
        assert_eq!(exe, tmp.join("Discord").join("Update.exe"));
        assert_eq!(args, "--processStart Discord.exe");
        assert!(resolve_program("discord-canary", &tmp).is_err());
        fs::remove_dir_all(&tmp).unwrap();
    }
}
