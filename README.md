# isolate

Start any Windows program as a separate instance with its own AppData, cache and login — e.g. two Discord windows logged in to two different accounts.

## Features
- One folder per profile; each profile keeps its own settings, cache and login
- Built-in shortcuts: `discord`, `discord-ptb`, `discord-canary`
- Works with any `.exe` (Electron apps, browsers, most apps that store data in AppData)
- No dependencies, single small binary

## Voraussetzungen
- Windows 10/11
- Rust toolchain (`cargo`) to build

## Installation
```powershell
cargo build --release
```
Binary: `target\release\isolate.exe` — copy it anywhere (e.g. into a folder on your `PATH`).

## Konfiguration
| Variable | Default | Meaning |
|---|---|---|
| `ISOLATE_HOME` | `%USERPROFILE%\.isolate\profiles` | where profiles are stored |

## Verwendung
```powershell
isolate run work discord          # second Discord, log in with account 2
isolate run gaming discord        # third Discord, account 3
isolate run alt "C:\Path\App.exe" --some-flag
isolate run --home alt "C:\Path\App.exe"   # also redirect USERPROFILE
isolate run --wait test cmd       # wait and return the exit code
isolate list
isolate path work                 # show the profile folder
isolate remove work               # delete the profile (logs that instance out)
```
Your normal Discord keeps running as usual; each profile is an extra, independent instance. First start of a profile shows the login screen.

Desktop shortcut: target `C:\path\isolate.exe run work discord`.

## How it works
The program is started with `APPDATA`, `LOCALAPPDATA`, `TEMP` and `TMP` (optionally `USERPROFILE`) pointing into the profile folder. Apps that store data there (Discord and other Electron apps, most others) get a fresh, separate data folder, and Electron's single-instance lock is per data folder, so a second instance can start.

## Projektstruktur
- `src/main.rs` — CLI, profile handling, launcher, tests
- `Cargo.toml` — package manifest

## Troubleshooting
- **Second window doesn't open / focuses the first one:** the app uses a global lock (not AppData-based). Not fixable by env redirection.
- **App ignores the profile:** it stores data in the registry or an absolute path. Try `--home`.
- **`remove` fails:** close the program running in that profile first.
- **`discord not found`:** Discord isn't installed in `%LOCALAPPDATA%\Discord`; pass the full path to `Discord.exe` instead.

## Version
0.1.0
