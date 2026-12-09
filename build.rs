//! Build script: hardens how Windows loads isolate.exe's DLLs, so a fake DLL
//! dropped next to isolate.exe (e.g. in Downloads) never runs inside it,
//! possibly as administrator.
//!
//! 1. `/DEPENDENTLOADFLAG:0x800` (LOAD_LIBRARY_SEARCH_SYSTEM32): the DLLs
//!    isolate.exe imports itself come only from System32.
//! 2. That flag does not cover what those DLLs import in turn. Windows
//!    protects its common DLLs ("KnownDLLs") anyway; the rest are loaded
//!    late ("delay-load"), after `main` has called SetDefaultDllDirectories,
//!    so their own imports also come only from System32. Without this,
//!    uiautomationcore.dll loads propsys.dll from isolate's folder (found by
//!    the planted-DLL test, see README "Security").

/// Imports of isolate.exe that are not KnownDLLs on Windows 10/11.
const DELAY_LOADED: [&str; 5] = ["userenv.dll", "uiautomationcore.dll", "opengl32.dll", "dwmapi.dll", "uxtheme.dll"];

fn main() {
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc");
    if !msvc {
        return;
    }
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    for dll in DELAY_LOADED {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
}
