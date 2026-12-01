//! Thin wrappers around the Windows APIs the launcher needs.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use windows::core::{Interface, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, IShellItemImageFactory, IShellLinkW,
    SHCreateItemFromParsingName, ShellExecuteExW, ShellLink, SHELLEXECUTEINFOW, SIGDN_FILESYSPATH,
    SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SW_SHOWNORMAL,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// Initializes COM for the current thread (safe to call more than once).
pub fn com_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

/// True if this process already runs as administrator.
pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

/// Starts `exe` with the UAC prompt ("Run as administrator").
pub fn run_as_admin(exe: &Path, params: &str, cwd: Option<&Path>) -> Result<(), String> {
    let file = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(params);
    let dir = cwd.map(|d| HSTRING::from(d.as_os_str()));
    let verb = HSTRING::from("runas");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        lpDirectory: dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| {
        // 0x800704C7 = ERROR_CANCELLED: the user clicked "No" in the UAC prompt.
        if e.code().0 as u32 == 0x8007_04C7 {
            "administrator start was cancelled".to_string()
        } else {
            format!("cannot start as administrator: {}", e.message())
        }
    })
}

/// A Windows shortcut (.lnk) resolved to what it starts.
pub struct Shortcut {
    pub target: PathBuf,
    pub args: String,
    pub cwd: Option<PathBuf>,
}

pub fn read_shortcut(lnk: &Path) -> Result<Shortcut, String> {
    com_init();
    let err = |e: windows::core::Error| format!("cannot read shortcut {}: {}", lnk.display(), e.message());
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(err)?;
        link.cast::<IPersistFile>()
            .map_err(err)?
            .Load(&HSTRING::from(lnk.as_os_str()), STGM_READ)
            .map_err(err)?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).map_err(err)?;
        let target = from_wide(&buf);
        link.GetArguments(&mut buf).map_err(err)?;
        let args = from_wide(&buf);
        link.GetWorkingDirectory(&mut buf).map_err(err)?;
        let cwd = from_wide(&buf);
        if target.is_empty() {
            return Err(format!("{} does not point to a program", lnk.display()));
        }
        Ok(Shortcut {
            target: PathBuf::from(target),
            args,
            cwd: (!cwd.is_empty()).then(|| PathBuf::from(cwd)),
        })
    }
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Icon of a file, shortcut or `shell:AppsFolder\<AppID>` as RGBA
/// (premultiplied alpha), exactly as Explorer / the Start menu shows it.
pub fn icon_rgba(source: &str, size: i32) -> Option<(usize, usize, Vec<u8>)> {
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(source), None).ok()?;
        let bitmap = factory
            .GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
            .ok()?;
        let result = bitmap_rgba(bitmap);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        result
    }
}

unsafe fn bitmap_rgba(bitmap: HBITMAP) -> Option<(usize, usize, Vec<u8>)> {
    let mut bm = BITMAP::default();
    let got = unsafe {
        GetObjectW(
            HGDIOBJ(bitmap.0),
            size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut c_void),
        )
    };
    if got == 0 || bm.bmWidth <= 0 || bm.bmHeight == 0 {
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down rows
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let rows = unsafe {
        let dc = CreateCompatibleDC(None);
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            h as u32,
            Some(pixels.as_mut_ptr() as *mut c_void),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        rows
    };
    if rows == 0 {
        return None;
    }
    let has_alpha = pixels.chunks_exact(4).any(|p| p[3] != 0);
    for p in pixels.chunks_exact_mut(4) {
        p.swap(0, 2); // BGRA -> RGBA
        if !has_alpha {
            p[3] = 255;
        }
    }
    Some((w as usize, h as usize, pixels))
}

/// Windows "Open" dialog for picking any program or shortcut.
pub fn pick_program() -> Option<PathBuf> {
    com_init();
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let programs = HSTRING::from("Programs and shortcuts");
        let programs_spec = HSTRING::from("*.exe;*.lnk;*.bat;*.cmd");
        let all = HSTRING::from("All files");
        let all_spec = HSTRING::from("*.*");
        let filters = [
            COMDLG_FILTERSPEC { pszName: PCWSTR(programs.as_ptr()), pszSpec: PCWSTR(programs_spec.as_ptr()) },
            COMDLG_FILTERSPEC { pszName: PCWSTR(all.as_ptr()), pszSpec: PCWSTR(all_spec.as_ptr()) },
        ];
        dialog.SetFileTypes(&filters).ok()?;
        dialog.SetTitle(&HSTRING::from("Choose a program")).ok()?;
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        let name: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const c_void));
        path.map(PathBuf::from)
    }
}

/// Windows setting "Transparency effects" (Settings > Personalization > Colors).
pub fn transparency_enabled() -> bool {
    read_dword(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "EnableTransparency",
    )
    .is_none_or(|v| v != 0)
}

/// Windows setting "Animation effects" (Settings > Accessibility > Visual effects).
pub fn animations_enabled() -> bool {
    let mut enabled = 1i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut _ as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_err()
            || enabled != 0
    }
}

fn read_dword(key: &str, value: &str) -> Option<u32> {
    let mut data = 0u32;
    let mut len = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut _ as *mut c_void),
            Some(&mut len),
        )
    };
    status.is_ok().then_some(data)
}
