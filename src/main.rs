//! isolate — start any program with its own AppData, cache and temp folders.
//!
//! Each "profile" is a folder. The program is started with APPDATA,
//! LOCALAPPDATA, TEMP and TMP (and optionally USERPROFILE) pointing into that
//! folder, so it keeps its own settings, cache and login — e.g. two Discord
//! windows logged in to two different accounts.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "\
isolate — run a program with its own AppData, cache and login

USAGE:
  isolate run [--home] [--wait] <profile> <program> [args...]
  isolate list
  isolate path <profile>
  isolate remove <profile>

PROGRAM:
  A path to an .exe, or a built-in shortcut: discord, discord-ptb, discord-canary

OPTIONS:
  --home   also redirect USERPROFILE (for apps that write to your home folder)
  --wait   wait for the program to exit and return its exit code

PROFILES live in %ISOLATE_HOME% (default: %USERPROFILE%\\.isolate\\profiles).

EXAMPLES:
  isolate run work discord
  isolate run alt \"C:\\Program Files\\App\\app.exe\" --some-flag";

fn main() -> ExitCode {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    match run_cli(&args) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::from(1)
        }
    }
}

fn run_cli(args: &[OsString]) -> Result<ExitCode, String> {
    let cmd = args.first().and_then(|a| a.to_str()).unwrap_or("");
    let rest = args.get(1..).unwrap_or(&[]);
    match cmd {
        "run" => cmd_run(rest),
        "list" => cmd_list(),
        "path" => {
            let dir = profile_dir(&profiles_root()?, arg_str(rest, 0, "profile")?)?;
            println!("{}", dir.display());
            Ok(ExitCode::SUCCESS)
        }
        "remove" => cmd_remove(arg_str(rest, 0, "profile")?),
        "" | "-h" | "--help" | "help" => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown command '{other}'\n\n{USAGE}")),
    }
}

fn arg_str<'a>(args: &'a [OsString], i: usize, name: &str) -> Result<&'a str, String> {
    args.get(i)
        .ok_or_else(|| format!("missing <{name}>\n\n{USAGE}"))?
        .to_str()
        .ok_or_else(|| format!("<{name}> is not valid text"))
}

// ---------------------------------------------------------------- run

fn cmd_run(args: &[OsString]) -> Result<ExitCode, String> {
    let mut redirect_home = false;
    let mut wait = false;
    let mut i = 0;
    while let Some(flag) = args.get(i).and_then(|a| a.to_str()) {
        match flag {
            "--home" => redirect_home = true,
            "--wait" => wait = true,
            _ => break,
        }
        i += 1;
    }
    let profile = arg_str(args, i, "profile")?;
    let program = args
        .get(i + 1)
        .ok_or_else(|| format!("missing <program>\n\n{USAGE}"))?;
    let extra_args = &args[i + 2..];

    let dir = profile_dir(&profiles_root()?, profile)?;
    let env_vars = profile_env(&dir, redirect_home);
    for (_, path) in &env_vars {
        fs::create_dir_all(path)
            .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    }

    // Resolve shortcuts with the REAL environment, before it is redirected.
    let (exe, mut exe_args) = resolve_program(program, &real_local_appdata())?;
    exe_args.extend(extra_args.iter().cloned());

    let mut command = Command::new(&exe);
    command.args(&exe_args).envs(env_vars.iter().map(|(k, v)| (k, v)));
    if let Some(parent) = exe.parent().filter(|p| !p.as_os_str().is_empty()) {
        command.current_dir(parent);
    }

    let mut child = command
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", exe.display()))?;
    println!("started {} (pid {}) in profile '{profile}'", exe.display(), child.id());

    if wait {
        let status = child.wait().map_err(|e| format!("wait failed: {e}"))?;
        let code = status.code().unwrap_or(1).clamp(0, 255) as u8;
        return Ok(ExitCode::from(code));
    }
    Ok(ExitCode::SUCCESS)
}

/// Environment variables that redirect a program's data into `dir`.
fn profile_env(dir: &Path, redirect_home: bool) -> Vec<(&'static str, PathBuf)> {
    let temp = dir.join("Temp");
    let mut vars = vec![
        ("APPDATA", dir.join("AppData").join("Roaming")),
        ("LOCALAPPDATA", dir.join("AppData").join("Local")),
        ("TEMP", temp.clone()),
        ("TMP", temp),
    ];
    if redirect_home {
        vars.push(("USERPROFILE", dir.to_path_buf()));
    }
    vars
}

/// Turns a shortcut like `discord` into the real exe + args; any other value
/// is used as a path.
fn resolve_program(
    program: &OsString,
    local_appdata: &Path,
) -> Result<(PathBuf, Vec<OsString>), String> {
    let folder = match program.to_str().map(str::to_ascii_lowercase).as_deref() {
        Some("discord") => Some("Discord"),
        Some("discord-ptb") => Some("DiscordPTB"),
        Some("discord-canary") => Some("DiscordCanary"),
        _ => None,
    };
    let Some(folder) = folder else {
        return Ok((PathBuf::from(program), Vec::new()));
    };

    let base = local_appdata.join(folder);
    let updater = base.join("Update.exe");
    if !updater.is_file() {
        return Err(format!("{folder} not found at {}", base.display()));
    }
    // Squirrel's Update.exe starts the newest installed version.
    let target = format!("{folder}.exe");
    Ok((updater, vec!["--processStart".into(), target.into()]))
}

fn real_local_appdata() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join("AppData").join("Local"))
}

// ---------------------------------------------------------------- profiles

fn home_dir() -> PathBuf {
    env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn profiles_root() -> Result<PathBuf, String> {
    Ok(match env::var_os("ISOLATE_HOME") {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => home_dir().join(".isolate").join("profiles"),
    })
}

/// Profile names may only contain letters, digits, '-' and '_' so they can
/// never point outside the profiles folder.
fn profile_dir(root: &Path, name: &str) -> Result<PathBuf, String> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        return Err(format!(
            "invalid profile name '{name}' (use letters, digits, '-' or '_', max 64)"
        ));
    }
    Ok(root.join(name))
}

fn cmd_list() -> Result<ExitCode, String> {
    let root = profiles_root()?;
    let mut names: Vec<String> = match fs::read_dir(&root) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect(),
        Err(_) => Vec::new(),
    };
    names.sort();
    if names.is_empty() {
        println!("no profiles yet ({})", root.display());
    }
    for name in names {
        println!("{name}");
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_remove(name: &str) -> Result<ExitCode, String> {
    let dir = profile_dir(&profiles_root()?, name)?;
    if !dir.is_dir() {
        return Err(format!("profile '{name}' does not exist"));
    }
    fs::remove_dir_all(&dir).map_err(|e| {
        format!("cannot delete {}: {e} (is the program still running?)", dir.display())
    })?;
    println!("removed profile '{name}' (logins and cache in it are gone)");
    Ok(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_traversal_and_bad_names() {
        let root = Path::new("C:\\root");
        for bad in ["", "..", "a/b", "a\\b", "..\\x", "C:", "na me", &"x".repeat(65)] {
            assert!(profile_dir(root, bad).is_err(), "accepted {bad:?}");
        }
        assert_eq!(profile_dir(root, "work_2-alt").unwrap(), root.join("work_2-alt"));
    }

    #[test]
    fn env_points_into_profile() {
        let dir = Path::new("C:\\p\\work");
        let vars = profile_env(dir, false);
        let get = |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone());
        assert_eq!(get("APPDATA").unwrap(), dir.join("AppData\\Roaming"));
        assert_eq!(get("LOCALAPPDATA").unwrap(), dir.join("AppData\\Local"));
        assert_eq!(get("TEMP"), get("TMP"));
        assert!(get("USERPROFILE").is_none());
        assert_eq!(profile_env(dir, true).last().unwrap().1, dir);
        for (_, v) in &vars {
            assert!(v.starts_with(dir));
        }
    }

    #[test]
    fn plain_path_is_passed_through() {
        let (exe, args) = resolve_program(&"C:\\x\\app.exe".into(), Path::new("C:\\none")).unwrap();
        assert_eq!(exe, PathBuf::from("C:\\x\\app.exe"));
        assert!(args.is_empty());
    }

    #[test]
    fn discord_shortcut_uses_updater() {
        let tmp = env::temp_dir().join(format!("isolate-test-{}", std::process::id()));
        fs::create_dir_all(tmp.join("Discord")).unwrap();
        fs::write(tmp.join("Discord").join("Update.exe"), b"").unwrap();

        let (exe, args) = resolve_program(&"Discord".into(), &tmp).unwrap();
        assert_eq!(exe, tmp.join("Discord").join("Update.exe"));
        assert_eq!(args, vec![OsString::from("--processStart"), "Discord.exe".into()]);
        assert!(resolve_program(&"discord-canary".into(), &tmp).is_err());

        fs::remove_dir_all(&tmp).unwrap();
    }
}
