# Changelog

## 1.0.1 — 2026-12-30
### Profiles
- Deleting a profile in use deleted half of it: now nothing is deleted, with a message to close the program first.
- An interrupted launch could leave an empty "Documents" folder in the profile, so new files went into the profile: now repaired.
- Home folders moved to another drive with a junction are linked; very long and unusual folder names work.
- A folder swapped for a link during a delete is never followed.

### Starting programs
- Holding or double-pressing Enter or Launch starts a program only once.
- Arguments for `.bat` and `.cmd` files are quoted safely.
- Programs given by name are searched only in Windows folders and `PATH`, never next to isolate.exe.
- Shortcut folders with variables such as `%HOMEDRIVE%` are kept.
- Two programs with the same name no longer overwrite each other's Desktop shortcut.

### Window
- Enter starts the best hit of the search; the list scrolls and ends correctly; all icons and errors appear.
- Programs with the same name are all listed; an unfinished search is reported.
- Deleting a profile names it, needs a real second click and does not freeze the window.

## 1.0.0 — 2026-12-09
### Security
- DLLs only from System32 (dependent-load flag, delay-load, SetDefaultDllDirectories); planted DLLs next to isolate.exe are ignored.
- PowerShell and Explorer started by full path.
- Static C runtime.
- Profiles whose folder or AppData is a link are refused; deleting such a profile removes only the link.
- Desktop shortcuts with commands over 1024 characters are refused (Windows would cut them).

### Fixed
- Two starts of the same new profile at the same time could fail ("file already exists").
- `ISOLATE_HOME` was lost when starting as administrator (the elevated copy doesn't inherit it): now passed as `--home`.
- Program search could hang forever: stopped after 60 s.
- A crash of the command line without a console (shortcut, admin copy) vanished silently: now shown in a message box.
- Launcher running as administrator: "Run as administrator" checkbox was hidden, so Desktop shortcuts could never ask for admin rights.

### Added
- `--version`, `--home <dir>` (run, shortcut, list, path, remove).
- `HOMEDRIVE` / `HOMEPATH` point into the profile too.
- Stress and fuzz tests (parallel starts, random names, command-line round trip).

## 0.3.0
- Native junctions, Desktop shortcuts, real home folder, error boxes.

## 0.2.1
- Store-app helpers (Claude SSH sign-in) work inside profiles.
