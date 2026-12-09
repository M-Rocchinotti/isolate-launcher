//! Profiles: one folder per isolated identity.
//!
//! Windows apps (Electron/Chromium apps such as Discord or Claude included)
//! find AppData through the known-folder API, which expands `%USERPROFILE%`.
//! So a profile redirects USERPROFILE (plus APPDATA, LOCALAPPDATA, TEMP, TMP)
//! into its own folder, and links the user's real folders (Documents,
//! Desktop, Downloads, …) into it, so the app still sees all your files.
//! Only AppData — settings, cache and logins — is separate.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::junction; // from junction.rs: creates directory junctions
use crate::win; // from win.rs: asks Windows for the real home folder

/// Windows device names that can't be used as folder names.
const RESERVED_NAMES: [&str; 4] = ["con", "prn", "aux", "nul"];

/// Sub-path of a home folder where Windows keeps the Store apps' execution
/// aliases (`claude-desktop.exe`, `claude-ssh-askpass.exe`, ...).
const STORE_ALIASES: [&str; 4] = ["AppData", "Local", "Microsoft", "WindowsApps"];

/// The user's real home folder (e.g. `C:\Users\me`), also when isolate itself
/// runs inside a profile: Windows is asked first, `%USERPROFILE%` is only the
/// fallback, because a profile redirects it.
pub fn real_home() -> PathBuf {
    win::real_home_dir()
        .or_else(|| env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// True when this process itself was started in a profile (its
/// `%USERPROFILE%` is not the real home folder).
pub fn running_in_profile() -> bool {
    let current = env::var_os("USERPROFILE").map(PathBuf::from);
    current.is_some_and(|c| !same_path(&c, &real_home()))
}

/// Compares two paths the Windows way (case-insensitive, `\` = `/`).
fn same_path(a: &Path, b: &Path) -> bool {
    let normalize = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    normalize(a) == normalize(b)
}

/// Where all profiles live: `%ISOLATE_HOME%` or `<real home>\.isolate\profiles`.
pub fn root() -> PathBuf {
    match env::var_os("ISOLATE_HOME") {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => real_home().join(".isolate").join("profiles"),
    }
}

/// Folder of profile `name`. Names may only contain letters, digits, '-'
/// and '_', so a profile can never point outside the profiles folder.
pub fn dir(root: &Path, name: &str) -> Result<PathBuf, String> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        return Err(format!(
            "invalid profile name '{name}' (use letters, digits, '-' or '_', max 64)"
        ));
    }
    if name.eq_ignore_ascii_case("none") {
        return Err("'none' is reserved (it means: no isolation)".into());
    }
    if is_device_name(name) {
        return Err(format!("'{name}' is a Windows device name and can't be a folder"));
    }
    Ok(root.join(name))
}

/// True for CON, PRN, AUX, NUL, COM0–9 and LPT0–9 (any case).
fn is_device_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if RESERVED_NAMES.contains(&lower.as_str()) {
        return true;
    }
    let numbered = lower.strip_prefix("com").or_else(|| lower.strip_prefix("lpt"));
    numbered.is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
}

/// Names of all profiles in `root`, sorted A–Z (empty if there are none).
pub fn list(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(root)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| dir(root, n).is_ok())
                .collect()
        })
        .unwrap_or_default();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// Environment variables that point a program's home and AppData at `home`
/// (a profile folder, or the real home to undo a profile).
pub fn env_vars(home: &Path) -> Vec<(&'static str, PathBuf)> {
    let temp = home.join("AppData").join("Local").join("Temp");
    vec![
        ("USERPROFILE", home.to_path_buf()),
        ("APPDATA", home.join("AppData").join("Roaming")),
        ("LOCALAPPDATA", home.join("AppData").join("Local")),
        ("TEMP", temp.clone()),
        ("TMP", temp),
    ]
}

/// Gets profile `dir` ready for a launch: creates its AppData folders, links
/// the real home folders into it (new ones too) and removes links to real
/// folders that no longer exist. Safe to run before every launch.
pub fn prepare(dir: &Path, real_home: &Path) -> Result<(), String> {
    for (_, path) in env_vars(dir) {
        fs::create_dir_all(&path).map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    }
    remove_dangling_links(dir, real_home);
    for (link, target) in folders_to_link(dir, real_home) {
        if fs::symlink_metadata(&link).is_err() {
            junction::create(&link, &target)?;
        }
    }
    link_store_aliases(dir, real_home)
}

/// Home sub-path of the Store-alias folder (see `STORE_ALIASES`).
fn store_aliases(home: &Path) -> PathBuf {
    STORE_ALIASES.iter().fold(home.to_path_buf(), |path, part| path.join(part))
}

/// Links the real Store-alias folder into the profile. Store apps look their
/// own helper programs up there through `%LOCALAPPDATA%`; without the link
/// they fall back to the package path, which other programs may not start
/// (Claude: "this computer won't start Claude's SSH sign-in helper").
fn link_store_aliases(dir: &Path, real_home: &Path) -> Result<(), String> {
    let target = store_aliases(real_home);
    let link = store_aliases(dir);
    if !target.is_dir() || fs::symlink_metadata(&link).is_ok() {
        return Ok(());
    }
    let parent = link.parent().unwrap_or(dir);
    fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    junction::create(&link, &target)
}

/// Real home sub-folders that get a link inside the profile: everything
/// except AppData (that is what we isolate), existing links (Windows' legacy
/// "My Documents"-style junctions) and the folder holding the profiles.
fn folders_to_link(dir: &Path, real_home: &Path) -> Vec<(PathBuf, PathBuf)> {
    let Ok(entries) = fs::read_dir(real_home) else {
        return Vec::new();
    };
    let profiles = dir.parent().unwrap_or(dir);
    entries
        .filter_map(Result::ok)
        .filter(|e| {
            let Ok(meta) = fs::symlink_metadata(e.path()) else { return false };
            meta.is_dir()
                && !meta.file_type().is_symlink()
                && !e.file_name().eq_ignore_ascii_case("AppData")
                && !profiles.starts_with(e.path())
        })
        .map(|e| (dir.join(e.file_name()), e.path()))
        .collect()
}

/// Removes links at the top of the profile whose real folder in `real_home`
/// was deleted or renamed, so the app doesn't see broken folders.
/// Best effort: a link that can't be removed now is tried again next launch.
fn remove_dangling_links(dir: &Path, real_home: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for path in entries.filter_map(Result::ok).map(|e| e.path()) {
        let is_link = fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink());
        let points_home = fs::read_link(&path).is_ok_and(|t| t.starts_with(real_home));
        if is_link && points_home && !path.exists() {
            let _ = fs::remove_dir(&path);
        }
    }
}

/// Deletes a profile. Links are removed as links: the real folders they
/// point to (Documents, Desktop, …) are never touched.
pub fn remove(root: &Path, name: &str) -> Result<(), String> {
    let dir = dir(root, name)?;
    if !dir.is_dir() {
        return Err(format!("profile '{name}' does not exist"));
    }
    // Remove the links first, explicitly, so nothing can ever follow them.
    remove_links(&dir)?;
    fs::remove_dir_all(&dir).map_err(|e| {
        format!("cannot delete {}: {e} (is a program still running in it?)", dir.display())
    })
}

/// Removes every link below `dir` as a link, at any depth, without entering
/// it. Besides the links made by `prepare` this covers links added by hand,
/// e.g. a profile's `Claude\claude-code-sessions` pointing at the normal one.
fn remove_links(dir: &Path) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for path in entries.filter_map(Result::ok).map(|e| e.path()) {
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if meta.file_type().is_symlink() {
            fs::remove_dir(&path)
                .or_else(|_| fs::remove_file(&path))
                .map_err(|e| format!("cannot remove link {}: {e}", path.display()))?;
        } else if meta.is_dir() {
            remove_links(&path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fresh, empty temporary folder for one test.
    fn temp(name: &str) -> PathBuf {
        let p = env::temp_dir().join(format!("isolate-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn rejects_bad_names() {
        let root = Path::new("C:\\root");
        for bad in ["", "..", "a/b", "a\\b", "..\\x", "C:", "na me", "none", "NONE", "con", "Nul", "COM1", "lpt9", &"x".repeat(65)] {
            assert!(dir(root, bad).is_err(), "accepted {bad:?}");
        }
        for good in ["work_2-alt", "console", "com10", "lpt"] {
            assert_eq!(dir(root, good).unwrap(), root.join(good));
        }
    }

    #[test]
    fn env_points_into_profile() {
        let d = Path::new("C:\\p\\work");
        let vars = env_vars(d);
        for key in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"] {
            let v = &vars.iter().find(|(k, _)| *k == key).unwrap().1;
            assert!(v.starts_with(d), "{key} outside profile");
        }
    }

    #[test]
    fn real_home_ignores_redirected_userprofile() {
        // Tests may run inside a profile (USERPROFILE redirected): the real
        // home must still be the real one, never a folder inside `.isolate`.
        let home = real_home();
        assert!(home.is_dir(), "{} missing", home.display());
        assert!(!home.to_string_lossy().contains(".isolate"), "got {}", home.display());
        assert!(root().starts_with(&home) || env::var_os("ISOLATE_HOME").is_some());
    }

    #[test]
    fn same_path_ignores_case_and_slashes() {
        assert!(same_path(Path::new("C:\\Users\\Me\\"), Path::new("c:/users/me")));
        assert!(!same_path(Path::new("C:\\Users\\Me"), Path::new("C:\\Users\\Me2")));
    }

    #[test]
    fn links_real_folders_and_remove_keeps_them() {
        let base = temp("links");
        let home = base.join("home");
        fs::create_dir_all(home.join("Documents")).unwrap();
        fs::create_dir_all(home.join("AppData").join("Roaming")).unwrap();
        fs::write(home.join("Documents").join("keep.txt"), b"precious").unwrap();
        fs::write(home.join("file.txt"), b"x").unwrap();
        let root = base.join("profiles");
        let profile = dir(&root, "p1").unwrap();

        prepare(&profile, &home).unwrap();
        prepare(&profile, &home).unwrap(); // second launch: links already exist
        // App sees the real document through the link …
        assert_eq!(fs::read(profile.join("Documents").join("keep.txt")).unwrap(), b"precious");
        // … but gets its own, empty AppData.
        assert!(!profile.join("AppData").join("Roaming").join("x").exists());
        assert!(fs::symlink_metadata(profile.join("AppData")).unwrap().is_dir());
        assert!(!fs::symlink_metadata(profile.join("AppData")).unwrap().file_type().is_symlink());
        assert_eq!(list(&root), vec!["p1".to_string()]);

        remove(&root, "p1").unwrap();
        assert!(!profile.exists());
        assert_eq!(fs::read(home.join("Documents").join("keep.txt")).unwrap(), b"precious");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn deleted_and_new_home_folders_are_followed() {
        let base = temp("follow");
        let home = base.join("home");
        fs::create_dir_all(home.join("Old")).unwrap();
        let root = base.join("profiles");
        let profile = dir(&root, "p1").unwrap();
        prepare(&profile, &home).unwrap();
        assert!(profile.join("Old").exists());

        fs::remove_dir(home.join("Old")).unwrap();
        fs::create_dir_all(home.join("New")).unwrap();
        prepare(&profile, &home).unwrap();
        assert!(fs::symlink_metadata(profile.join("Old")).is_err(), "dangling link kept");
        assert!(profile.join("New").is_dir(), "new folder not linked");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn store_aliases_are_linked_and_remove_keeps_them() {
        let base = temp("aliases");
        let home = base.join("home");
        let real_aliases = store_aliases(&home);
        fs::create_dir_all(&real_aliases).unwrap();
        fs::write(real_aliases.join("app-helper.exe"), b"alias").unwrap();
        let root = base.join("profiles");
        let profile = dir(&root, "p1").unwrap();

        prepare(&profile, &home).unwrap();
        prepare(&profile, &home).unwrap(); // second launch: link already exists
        // The app finds its helper through the profile's LOCALAPPDATA ...
        let local = env_vars(&profile).into_iter().find(|(k, _)| *k == "LOCALAPPDATA").unwrap().1;
        let seen = local.join("Microsoft").join("WindowsApps").join("app-helper.exe");
        assert_eq!(fs::read(seen).unwrap(), b"alias");
        // ... while the rest of the profile's AppData stays its own.
        assert!(!fs::symlink_metadata(local.join("Microsoft")).unwrap().file_type().is_symlink());

        remove(&root, "p1").unwrap();
        assert!(!profile.exists());
        assert_eq!(fs::read(real_aliases.join("app-helper.exe")).unwrap(), b"alias");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn remove_keeps_targets_of_links_added_by_hand() {
        let base = temp("deep-link");
        let home = base.join("home");
        let shared = base.join("shared-sessions");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&shared).unwrap();
        fs::write(shared.join("session.json"), b"chat").unwrap();
        let root = base.join("profiles");
        let profile = dir(&root, "p1").unwrap();
        prepare(&profile, &home).unwrap();
        let app_data = profile.join("AppData").join("Roaming").join("App");
        fs::create_dir_all(&app_data).unwrap();
        junction::create(&app_data.join("sessions"), &shared).unwrap();

        remove(&root, "p1").unwrap();
        assert!(!profile.exists());
        assert_eq!(fs::read(shared.join("session.json")).unwrap(), b"chat");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn profiles_folder_inside_home_is_not_linked() {
        let base = temp("nested");
        let home = base.clone();
        fs::create_dir_all(home.join("Music")).unwrap();
        let root = home.join(".isolate").join("profiles");
        let profile = dir(&root, "p").unwrap();
        let linked: Vec<_> = folders_to_link(&profile, &home).into_iter().map(|(_, t)| t).collect();
        assert!(linked.contains(&home.join("Music")));
        assert!(!linked.iter().any(|t| t.ends_with(".isolate")));
        fs::remove_dir_all(&base).unwrap();
    }
}
