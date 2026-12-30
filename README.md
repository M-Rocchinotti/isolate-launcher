# isolate

Windows launcher that starts any installed program normally, in its own profile (separate AppData, cache and login — e.g. two Discord or Claude windows with two accounts), and/or as administrator.

## Features
- Launcher window with search, listing the same apps as the Start menu (shortcuts + Store apps like Claude), with icons
- Profiles: each profile has its own AppData, cache and login; your Documents, Desktop, Downloads and other home folders stay fully accessible
- Run as administrator (UAC prompt), also combined with a profile
- Browse… or drag & drop any `.exe` / `.lnk` onto the window
- **Desktop shortcut** button: one double-click starts the app with the chosen profile and/or as administrator
- Works when isolate itself runs inside a profile: "Normal" still means your real data, profiles never nest
- Errors without a console (Desktop shortcut, elevated start, window failure) show in a message box
- Keyboard: type to search, ↑/↓ to select, Enter to launch, Esc to clear
- Command line for scripts and desktop shortcuts
- Liquid Glass look; respects Windows "Transparency effects" and "Animation effects" settings

## Voraussetzungen
- Windows 10/11
- Rust 1.94+ (`cargo`) and Visual Studio Build Tools to build

## Installation
```powershell
cargo build --release
```
Binary: `target\release\isolate.exe` — copy it anywhere and pin it to Start/taskbar.

## Konfiguration
| Variable | Default | Meaning |
|---|---|---|
| `ISOLATE_HOME` | `%USERPROFILE%\.isolate\profiles` | where profiles are stored (or `--home <full path>` per command) |

## Verwendung
**Window:** start `isolate.exe`, search the app, choose a profile (or create one, e.g. `work`), optionally tick *Run as administrator*, press **Launch**. The first start in a new profile shows the app's login screen — log in with the other account there.

**Command line:**
```powershell
isolate run work discord                       # second Discord in profile "work"
isolate run --admin none "C:\Path\App.exe"     # normal start, as administrator
isolate run --admin alt "C:\Path\App.exe" -x   # profile "alt" + administrator
isolate shortcut work discord                  # Desktop shortcut "Discord (work)"
isolate list | isolate path work | isolate remove work
isolate --version
```
With `--wait`, isolate returns the program's exit code; a crash code counts as failure (1).

## How it works
Windows apps (incl. Electron/Chromium apps like Discord and Claude) find AppData through `%USERPROFILE%`. A profile sets `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `TEMP`, `TMP`, `HOMEDRIVE`, `HOMEPATH` to its own folder and adds directory junctions there to your real home folders (everything except `AppData`), so only settings, cache and logins are separate. Electron's single-instance lock is per data folder, so a second instance can start.

- **Store apps** (e.g. Claude) can't be started directly from `WindowsApps`; the launcher uses the app's execution alias (e.g. `claude-desktop.exe`). Store apps without an alias start the normal Windows way only (no profiles/admin).
- **Store app helpers:** the profile's `AppData\Local\Microsoft\WindowsApps` is a link to your real one, so Store apps still find their own helper programs (e.g. Claude's SSH sign-in helper `claude-ssh-askpass.exe`).
- **Admin:** the launcher restarts itself elevated, which then sets up the profile and starts the app, so the app gets both admin rights and the profile.
- **Sharing one data folder on purpose:** replace a folder in the profile's AppData with a junction to the real one, e.g. Claude's session list: `mklink /J "<profile>/AppData/Roaming/Claude/claude-code-sessions" "<normal Claude data>/claude-code-sessions"`. Both Claude windows then list the same sessions; scheduled tasks live in that folder too, so they can fire in both windows.
- **Links** are directory junctions made with the Windows API (no admin rights, works for any folder name). Folders you add to your home later are linked at the next launch; links to folders you deleted are removed.
- **Real home folder** comes from Windows (`GetUserProfileDirectory`), not `%USERPROFILE%`, so isolate works the same when it is itself started inside a profile.
- **Delete profile** removes all links (at any depth) as links first; your real folders are never touched (covered by a test).
- **Several starts at once** of the same profile (e.g. a double-clicked shortcut) are safe: tested with 40 parallel starts.

## Security
- **No DLL planting:** isolate.exe loads its DLLs only from System32 (`/DEPENDENTLOADFLAG`, delay-loading of the non-protected DLLs, `SetDefaultDllDirectories`), so fake DLLs next to it (e.g. in Downloads) are ignored. Tested with 60 planted DLLs.
- **No program lookup by name:** PowerShell and Explorer are started by full path, never from isolate's folder.
- **C runtime built in** (`crt-static`): no Visual C++ Redistributable needed, no `vcruntime` DLL loaded.
- **Profiles that are links are refused:** if a profile folder or its AppData is a link to somewhere else, isolate won't use it (it might run as administrator and write there); deleting such a profile only removes the link.
- **Profile names** are restricted to letters, digits, `-`, `_` (no paths, no Windows device names): fuzz-tested.
- **Admin start** goes through the normal UAC prompt; the command passed to the elevated copy and to shortcuts is quoted exactly as Windows reads it back (fuzz-tested with 3000 random paths/arguments). Shortcuts whose command would be cut off by Windows (over 1024 characters) are refused.
- **Program search** (PowerShell) is stopped after 60 s.

## Projektstruktur
- `src/main.rs` — entry: window without arguments, command line with arguments
- `src/gui.rs` — launcher window (egui/eframe)
- `src/apps.rs` — finds installed apps (Start-menu shortcuts + `shell:AppsFolder`)
- `src/launch.rs` — starting programs, admin relaunch, argument quoting
- `src/profile.rs` — profile folders, environment, links, delete
- `src/junction.rs` — creating directory junctions (Windows API)
- `src/shortcut.rs` — reading `.lnk` files, creating Desktop shortcuts
- `src/win.rs` — Windows API: elevation, real home, Desktop, icons, file dialog, message box, settings
- `src/cli.rs` — command line
- `build.rs` — linker flags for safe DLL loading
- `.cargo/config.toml` — static C runtime

## Troubleshooting
- **Second window doesn't open / focuses the first one:** the app uses a lock that isn't tied to its data folder; not fixable this way.
- **App ignores the profile:** it stores its login in the registry or the Windows Credential Manager (shared by all profiles).
- **"no profiles" next to an app:** Windows starts it itself (Store app without alias, system app); it only starts normally.
- **Claude: "this computer won't start Claude's SSH sign-in helper":** fixed in 0.2.1; start Claude through isolate 0.2.1 or newer once, the missing link is added to existing profiles.
- **Delete fails:** close the app running in that profile first. Nothing is deleted until then.
- **Build error "file used by another process":** antivirus scanning `target\`; set `CARGO_TARGET_DIR` to a short path, e.g. `%TEMP%\isolate-target`.
- **`.gitconfig` and other files directly in your home folder** are not linked into profiles (only folders are).

## Version
1.0.1 — see `CHANGELOG.md`

## License
MIT, see `LICENSE`.
