#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use flate2::read::ZlibDecoder;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize, IPersistFile,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW,
};
use windows::Win32::UI::Controls::{
    TASKDIALOG_BUTTON, TASKDIALOG_COMMON_BUTTON_FLAGS, TASKDIALOGCONFIG, TASKDIALOGCONFIG_0,
    TASKDIALOGCONFIG_1, TDCBF_CANCEL_BUTTON, TDCBF_CLOSE_BUTTON, TDF_USE_COMMAND_LINKS,
    TaskDialogIndirect,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT,
    SHGetKnownFolderPath, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows_core::{HSTRING, Interface, PCWSTR};

const LUMEN_ZLIB_PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lumen_payload.zlib"));
const LUMEN_ICO: &[u8] = include_bytes!("../../src/assets/lumen.ico");

const APP_VERSION: &str = "0.1.0";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ID_INSTALL: i32 = 100;
const ID_UNINSTALL: i32 = 101;
const ID_LAUNCH: i32 = 102;
const IDCANCEL_VAL: i32 = 2;

const UNINSTALL_REG_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumen";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let silent = args.iter().any(|a| a == "--silent" || a == "/S");
    let uninstall = args.iter().any(|a| a == "--uninstall" || a == "/U");

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let res = if uninstall {
        run_uninstall(silent)
    } else if silent {
        install_lumen().map(|_| ())
    } else {
        run_interactive()
    };

    if let Err(err) = res {
        if silent {
            eprintln!("Lumen Setup error: {err}");
        } else {
            show_error(&err);
        }
        unsafe { CoUninitialize() };
        std::process::exit(1);
    }

    unsafe { CoUninitialize() };
}

fn run_interactive() -> Result<(), String> {
    let install_dir = app_install_dir()?;
    let installed_exe = install_dir.join("lumen.exe");
    let already_installed = installed_exe.exists();

    let action = show_welcome_dialog(&install_dir, already_installed)?;
    if action == IDCANCEL_VAL {
        return Ok(());
    }
    if action == ID_UNINSTALL {
        return run_uninstall(false);
    }

    let exe_path = install_lumen()?;
    if show_complete_dialog(&exe_path)? == ID_LAUNCH {
        let _ = Command::new(&exe_path).spawn();
    }
    Ok(())
}

fn run_uninstall(silent: bool) -> Result<(), String> {
    kill_running_browser();
    let install_dir = app_install_dir()?;
    let _ = fs::remove_file(install_dir.join("lumen.exe"));
    let _ = fs::remove_file(install_dir.join("lumen.ico"));

    if let Some(desktop) = known_folder(FOLDERID_Desktop) {
        let _ = fs::remove_file(desktop.join("Lumen.lnk"));
    }
    if let Some(programs) = known_folder(FOLDERID_Programs) {
        let _ = fs::remove_file(programs.join("Lumen.lnk"));
    }

    let sub = to_wide(UNINSTALL_REG_PATH);
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()));
    }

    // Best-effort cleanup of empty App directory (user profile data in %LOCALAPPDATA%\Lumen\ is kept or harmless).
    let _ = fs::remove_dir(&install_dir);

    if !silent {
        show_info_dialog(
            "Lumen Browser Uninstalled",
            "Lumen has been removed from your system.",
        )?;
    }
    Ok(())
}

fn install_lumen() -> Result<PathBuf, String> {
    kill_running_browser();

    let install_dir = app_install_dir()?;
    fs::create_dir_all(&install_dir)
        .map_err(|e| format!("Failed to create {}: {e}", install_dir.display()))?;

    let exe_path = install_dir.join("lumen.exe");
    let ico_path = install_dir.join("lumen.ico");
    let uninst_path = install_dir.join("lumen-uninstall.exe");

    // Decompress lumen.exe payload safely to a temp file then rename into place.
    let tmp_exe = install_dir.join("lumen.exe.tmp");
    {
        let mut decoder = ZlibDecoder::new(LUMEN_ZLIB_PAYLOAD);
        let mut out = File::create(&tmp_exe)
            .map_err(|e| format!("Failed to create {}: {e}", tmp_exe.display()))?;
        io::copy(&mut decoder, &mut out)
            .map_err(|e| format!("Failed to decompress Lumen payload: {e}"))?;
        out.flush().map_err(|e| format!("Flush error: {e}"))?;
    }
    if exe_path.exists() {
        fs::remove_file(&exe_path)
            .map_err(|e| format!("Cannot replace {}: {e}", exe_path.display()))?;
    }
    fs::rename(&tmp_exe, &exe_path)
        .map_err(|e| format!("Failed to finalize {}: {e}", exe_path.display()))?;

    fs::write(&ico_path, LUMEN_ICO).map_err(|e| format!("Failed to write icon: {e}"))?;

    if let Ok(self_exe) = std::env::current_exe() {
        if self_exe != uninst_path {
            let _ = fs::copy(&self_exe, &uninst_path);
        }
    }

    if let Some(desktop) = known_folder(FOLDERID_Desktop) {
        let _ = create_shortcut(&desktop.join("Lumen.lnk"), &exe_path, &ico_path);
    }
    if let Some(programs) = known_folder(FOLDERID_Programs) {
        let _ = fs::create_dir_all(&programs);
        let _ = create_shortcut(&programs.join("Lumen.lnk"), &exe_path, &ico_path);
    }

    register_uninstall_entry(&install_dir, &ico_path, &uninst_path, &exe_path)?;
    Ok(exe_path)
}

fn kill_running_browser() {
    let _ = Command::new("taskkill.exe")
        .args(["/F", "/IM", "lumen.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    std::thread::sleep(std::time::Duration::from_millis(250));
}

fn app_install_dir() -> Result<PathBuf, String> {
    let local = known_folder(FOLDERID_LocalAppData)
        .ok_or_else(|| "Could not resolve LocalAppData directory".to_string())?;
    Ok(local.join("Lumen").join("App"))
}

fn known_folder(id: windows_core::GUID) -> Option<PathBuf> {
    unsafe {
        let pwstr = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None).ok()?;
        let text = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0.cast()));
        text.map(PathBuf::from)
    }
}

fn create_shortcut(lnk_path: &Path, target: &Path, icon: &Path) -> Result<(), String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("CoCreateInstance ShellLink: {e}"))?;
        let target_h = HSTRING::from(target.as_os_str());
        let dir_h = HSTRING::from(target.parent().unwrap_or(target).as_os_str());
        let icon_h = HSTRING::from(icon.as_os_str());
        let desc_h = HSTRING::from("Lumen Web Browser");

        link.SetPath(&target_h).map_err(|e| format!("SetPath: {e}"))?;
        link.SetWorkingDirectory(&dir_h)
            .map_err(|e| format!("SetWorkingDirectory: {e}"))?;
        link.SetIconLocation(&icon_h, 0)
            .map_err(|e| format!("SetIconLocation: {e}"))?;
        link.SetDescription(&desc_h)
            .map_err(|e| format!("SetDescription: {e}"))?;

        let file: IPersistFile = link.cast().map_err(|e| format!("IPersistFile: {e}"))?;
        let lnk_h = HSTRING::from(lnk_path.as_os_str());
        file.Save(&lnk_h, true)
            .map_err(|e| format!("IPersistFile::Save: {e}"))?;
    }
    Ok(())
}

fn register_uninstall_entry(
    install_dir: &Path,
    icon_path: &Path,
    uninst_exe: &Path,
    exe_path: &Path,
) -> Result<(), String> {
    let sub = to_wide(UNINSTALL_REG_PATH);
    let mut hkey = Default::default();
    let err = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
    };
    if err.0 != 0 {
        return Err(format!("RegCreateKeyExW failed: {}", err.0));
    }

    let size_kb = fs::metadata(exe_path)
        .map(|m| (m.len() / 1024) as u32)
        .unwrap_or(6200);
    let uninst_cmd = format!("\"{}\" --uninstall", uninst_exe.display());

    set_reg_sz(hkey, "DisplayName", "Lumen Browser");
    set_reg_sz(hkey, "DisplayVersion", APP_VERSION);
    set_reg_sz(hkey, "Publisher", "Lumen");
    set_reg_sz(hkey, "DisplayIcon", &icon_path.to_string_lossy());
    set_reg_sz(hkey, "InstallLocation", &install_dir.to_string_lossy());
    set_reg_sz(hkey, "UninstallString", &uninst_cmd);
    set_reg_dword(hkey, "EstimatedSize", size_kb);
    set_reg_dword(hkey, "NoModify", 1);
    set_reg_dword(hkey, "NoRepair", 1);

    unsafe {
        let _ = RegCloseKey(hkey);
    }
    Ok(())
}

fn set_reg_sz(hkey: windows::Win32::System::Registry::HKEY, name: &str, val: &str) {
    let name_w = to_wide(name);
    let val_w = to_wide(val);
    let bytes: &[u8] =
        unsafe { std::slice::from_raw_parts(val_w.as_ptr().cast(), val_w.len() * 2) };
    unsafe {
        let _ = RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), None, REG_SZ, Some(bytes));
    }
}

fn set_reg_dword(hkey: windows::Win32::System::Registry::HKEY, name: &str, val: u32) {
    let name_w = to_wide(name);
    let bytes = val.to_le_bytes();
    unsafe {
        let _ = RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), None, REG_DWORD, Some(&bytes));
    }
}

fn show_welcome_dialog(install_dir: &Path, already_installed: bool) -> Result<i32, String> {
    let title = to_wide("Lumen Browser Setup");
    let main_instr = to_wide(if already_installed {
        "Update or Remove Lumen Browser"
    } else {
        "Install Lumen Browser"
    });
    let content_str = format!(
        "Fast, lightweight desktop browser with built-in ad & YouTube blocking.\n\nInstall folder: {}\nDesktop & Start Menu shortcuts will be created automatically.",
        install_dir.display()
    );
    let content = to_wide(&content_str);

    let install_txt = to_wide(if already_installed {
        "Update Lumen\nReinstall latest v0.1.0 build cleanly"
    } else {
        "Install Lumen\nSingle-click per-user install (no admin required)"
    });
    let uninst_txt = to_wide("Uninstall Lumen\nRemove application files and shortcuts");

    let mut buttons = vec![TASKDIALOG_BUTTON {
        nButtonID: ID_INSTALL,
        pszButtonText: PCWSTR(install_txt.as_ptr()),
    }];
    if already_installed {
        buttons.push(TASKDIALOG_BUTTON {
            nButtonID: ID_UNINSTALL,
            pszButtonText: PCWSTR(uninst_txt.as_ptr()),
        });
    }

    run_task_dialog(
        &title,
        &main_instr,
        &content,
        &buttons,
        TDCBF_CANCEL_BUTTON,
        TDF_USE_COMMAND_LINKS,
    )
}

fn show_complete_dialog(exe_path: &Path) -> Result<i32, String> {
    let title = to_wide("Lumen Browser Setup");
    let main_instr = to_wide("Lumen is Ready!");
    let content_str = format!(
        "Installed to:\n{}\n\nDesktop and Start Menu shortcuts have been added.",
        exe_path.display()
    );
    let content = to_wide(&content_str);
    let launch_txt = to_wide("Launch Lumen\nStart browsing now");
    let buttons = [TASKDIALOG_BUTTON {
        nButtonID: ID_LAUNCH,
        pszButtonText: PCWSTR(launch_txt.as_ptr()),
    }];

    run_task_dialog(
        &title,
        &main_instr,
        &content,
        &buttons,
        TDCBF_CLOSE_BUTTON,
        TDF_USE_COMMAND_LINKS,
    )
}

fn show_info_dialog(headline: &str, body: &str) -> Result<i32, String> {
    let title = to_wide("Lumen Browser Setup");
    let main_instr = to_wide(headline);
    let content = to_wide(body);
    run_task_dialog(
        &title,
        &main_instr,
        &content,
        &[],
        TDCBF_CLOSE_BUTTON,
        Default::default(),
    )
}

fn run_task_dialog(
    title: &[u16],
    main_instr: &[u16],
    content: &[u16],
    buttons: &[TASKDIALOG_BUTTON],
    common_buttons: TASKDIALOG_COMMON_BUTTON_FLAGS,
    flags: windows::Win32::UI::Controls::TASKDIALOG_FLAGS,
) -> Result<i32, String> {
    let hinst = unsafe { GetModuleHandleW(None) }
        .map(|h| h.into())
        .unwrap_or_default();
    let mut pressed = IDCANCEL_VAL;
    let cfg = TASKDIALOGCONFIG {
        cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: HWND::default(),
        hInstance: hinst,
        dwFlags: flags,
        dwCommonButtons: common_buttons,
        pszWindowTitle: PCWSTR(title.as_ptr()),
        Anonymous1: TASKDIALOGCONFIG_0 {
            pszMainIcon: PCWSTR::from_raw(1usize as *const u16),
        },
        pszMainInstruction: PCWSTR(main_instr.as_ptr()),
        pszContent: PCWSTR(content.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: if buttons.is_empty() {
            std::ptr::null()
        } else {
            buttons.as_ptr()
        },
        nDefaultButton: buttons.first().map(|b| b.nButtonID).unwrap_or(IDCANCEL_VAL),
        Anonymous2: TASKDIALOGCONFIG_1::default(),
        ..Default::default()
    };

    unsafe {
        TaskDialogIndirect(&cfg, Some(&mut pressed), None, None)
            .map_err(|e| format!("TaskDialogIndirect failed: {e}"))?;
    }
    Ok(pressed)
}

fn show_error(msg: &str) {
    let title = to_wide("Lumen Browser Setup — Error");
    let body = to_wide(msg);
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
