# isolate

Windows launcher that starts any installed program normally, in its own profile (separate AppData, cache and login — e.g. two Discord or Claude windows with two accounts), and/or as administrator.

## Features
- Launcher window with search, listing the same apps as the Start menu (shortcuts + Store apps like Claude), with icons
- Profiles: each profile has its own AppData, cache and login; your Documents, Desktop, Downloads and other home folders stay fully accessible
- Run as administrator (UAC prompt), also combined with a profile
- Browse… or drag & drop any `.exe` / `.lnk` onto the window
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
| `ISOLATE_HOME` | `%USERPROFILE%\.isolate\profiles` | where profiles are stored |

## Verwendung
**Window:** start `isolate.exe`, search the app, choose a profile (or create one, e.g. `work`), optionally tick *Run as administrator*, press **Launch**. The first start in a new profile shows the app's login screen — log in with the other account there.

**Command line:**
```powershell
isolate run work discord                       # second Discord in profile "work"
isolate run --admin none "C:\Path\App.exe"     # normal start, as administrator
isolate run --admin alt "C:\Path\App.exe" -x   # profile "alt" + administrator
isolate list | isolate path work | isolate remove work
```
Desktop shortcut for a fixed setup: target `C:\path\isolate.exe run work discord`.

## How it works
Windows apps (incl. Electron/Chromium apps like Discord and Claude) find AppData through `%USERPROFILE%`. A profile sets `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `TEMP`, `TMP` to its own folder and adds directory junctions there to your real home folders (everything except `AppData`), so only settings, cache and logins are separate. Electron's single-instance lock is per data folder, so a second instance can start.

- **Store apps** (e.g. Claude) can't be started directly from `WindowsApps`; the launcher uses the app's execution alias (e.g. `claude-desktop.exe`). Store apps without an alias start the normal Windows way only (no profiles/admin).
- **Store app helpers:** the profile's `AppData\Local\Microsoft\WindowsApps` is a link to your real one, so Store apps still find their own helper programs (e.g. Claude's SSH sign-in helper `claude-ssh-askpass.exe`).
- **Admin:** the launcher restarts itself elevated, which then sets up the profile and starts the app, so the app gets both admin rights and the profile.
- **Sharing one data folder on purpose:** replace a folder in the profile's AppData with a junction to the real one, e.g. Claude's session list: `mklink /J "<profile>/AppData/Roaming/Claude/claude-code-sessions" "<normal Claude data>/claude-code-sessions"`. Both Claude windows then list the same sessions; scheduled tasks live in that folder too, so they can fire in both windows.
- **Delete profile** removes all links (at any depth) as links first; your real folders are never touched (covered by a test).

## Projektstruktur
- `src/main.rs` — entry: window without arguments, command line with arguments
- `src/gui.rs` — launcher window (egui/eframe)
- `src/apps.rs` — finds installed apps (Start-menu shortcuts + `shell:AppsFolder`)
- `src/launch.rs` — starting programs, admin relaunch, argument quoting
- `src/profile.rs` — profile folders, environment, junctions, delete
- `src/win.rs` — Windows API: elevation, icons, file dialog, shortcuts, settings
- `src/cli.rs` — command line

## Troubleshooting
- **Second window doesn't open / focuses the first one:** the app uses a lock that isn't tied to its data folder; not fixable this way.
- **App ignores the profile:** it stores its login in the registry or the Windows Credential Manager (shared by all profiles).
- **"no profiles" next to an app:** Windows starts it itself (Store app without alias, system app); it only starts normally.
- **Claude: "this computer won't start Claude's SSH sign-in helper":** fixed in 0.2.1; start Claude through isolate 0.2.1 or newer once, the missing link is added to existing profiles.
- **Delete fails:** close the app running in that profile first.
- **Build error "file used by another process":** antivirus scanning `target\`; set `CARGO_TARGET_DIR` to a short path, e.g. `%TEMP%\isolate-target`.
- **`.gitconfig` and other files directly in your home folder** are not linked into profiles (only folders are).

## Version
0.2.1
