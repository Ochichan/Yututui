/// Distinct from `io.github.ochi.yututui.tray` so media ownership and taskbar grouping stay separate.
pub const APP_USER_MODEL_ID: &str = "io.github.ochi.yututui";

#[cfg(windows)]
const DISPLAY_NAME: &str = "YuTuTui!";
#[cfg(windows)]
const ICON_FILE: &str = "yututui.ico";

/// Must run before any window or SMTC session exists.
#[cfg(windows)]
pub fn adopt_process_identity() {
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

    let id = wide(APP_USER_MODEL_ID);
    // SAFETY: `id` is NUL-terminated UTF-16 and lives for the Shell call; failure is
    // intentionally ignored because process identity is cosmetic.
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(id.as_ptr());
    }
}

#[cfg(windows)]
pub fn register_cli(args: &[String]) -> i32 {
    let mut icon: Option<std::path::PathBuf> = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("Usage: ytt register-media-identity [--icon <path-to-ico>]");
                println!();
                println!("Registers this app's AppUserModelId (HKCU only) so Windows media");
                println!(
                    "surfaces show \"{DISPLAY_NAME}\" and its icon instead of \"Unknown app\"."
                );
                println!("Idempotent; run automatically by install.ps1 and Scoop.");
                println!("Default icon: {ICON_FILE} next to ytt.exe, when present.");
                return 0;
            }
            "--icon" => match iter.next() {
                Some(path) => icon = Some(std::path::PathBuf::from(path)),
                None => {
                    eprintln!("--icon requires a path");
                    return 2;
                }
            },
            other => {
                eprintln!("unknown argument: {other}");
                return 2;
            }
        }
    }

    let icon = icon.or_else(exe_adjacent_icon);
    let icon = match icon {
        Some(path) if !path.is_file() => {
            eprintln!("icon not found: {}", path.display());
            return 2;
        }
        // Registry IconUri requires an absolute path.
        Some(path) => match std::path::absolute(&path) {
            Ok(absolute) => Some(absolute),
            Err(_) => Some(path),
        },
        None => None,
    };

    if let Err(message) = write_registration(icon.as_deref()) {
        eprintln!("media identity registration failed: {message}");
        return 1;
    }
    println!("Registered media identity: {DISPLAY_NAME} ({APP_USER_MODEL_ID})");
    match &icon {
        Some(path) => println!("  icon: {}", path.display()),
        None => println!("  icon: none ({ICON_FILE} not found next to ytt.exe)"),
    }

    // Start-Menu shortcut renames the SMTC flyout entry; HKCU key alone leaves "Unknown app".
    match write_start_menu_shortcut(icon.as_deref()) {
        Ok(path) => {
            println!("  shortcut: {} (AppUserModelID stamped)", path.display());
            0
        }
        Err(message) => {
            eprintln!("start-menu shortcut failed (flyout may show \"Unknown app\"): {message}");
            1
        }
    }
}

#[cfg(not(windows))]
pub fn register_cli(_args: &[String]) -> i32 {
    eprintln!("register-media-identity is a Windows-only maintenance command.");
    2
}

#[cfg(windows)]
fn exe_adjacent_icon() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join(ICON_FILE);
    path.is_file().then_some(path)
}

#[cfg(windows)]
fn write_registration(icon: Option<&std::path::Path>) -> Result<(), String> {
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegSetValueExW,
    };

    let key_path = format!(r"Software\Classes\AppUserModelId\{APP_USER_MODEL_ID}");
    let mut key: HKEY = null_mut();
    // SAFETY: `key_path` is provided as NUL-terminated UTF-16; `key` points to valid
    // output storage and the return code gates subsequent handle use.
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            wide(&key_path).as_ptr(),
            0,
            null_mut(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null_mut(),
            &mut key,
            null_mut(),
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(format!("could not open HKCU\\{key_path} (rc {rc})"));
    }

    let set = |name: &str, value: &str| -> Result<(), String> {
        let data = wide(value);
        let bytes =
            u32::try_from(data.len() * 2).map_err(|_| format!("value for {name} is too long"))?;
        // SAFETY: `key` is the open registration key; `name` and `data` are
        // NUL-terminated UTF-16 buffers valid for this call.
        let rc = unsafe {
            RegSetValueExW(
                key,
                wide(name).as_ptr(),
                0,
                REG_SZ,
                data.as_ptr().cast(),
                bytes,
            )
        };
        if rc == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("could not write {name} (rc {rc})"))
        }
    };

    let mut result = set("DisplayName", DISPLAY_NAME);
    if result.is_ok()
        && let Some(icon) = icon
    {
        result = set("IconUri", &icon.display().to_string());
    }
    // SAFETY: `key` is owned by this function after RegCreateKeyExW succeeds and is
    // closed exactly once after all value writes.
    unsafe {
        RegCloseKey(key);
    }
    result
}

/// Windows AppResolver maps an explicit AUMID to name/icon only via a Start-Menu `.lnk` shortcut.
#[cfg(windows)]
fn write_start_menu_shortcut(icon: Option<&std::path::Path>) -> Result<std::path::PathBuf, String> {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize, IPersistFile,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{GUID, Interface, PCWSTR};

    // propkey.h System.AppUserModel.ID
    const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
        pid: 5,
    };

    let appdata = std::env::var_os("APPDATA").ok_or("APPDATA is not set")?;
    let programs = std::path::PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs");
    let lnk = programs.join(format!("{DISPLAY_NAME}.lnk"));
    let exe = std::env::current_exe().map_err(|e| format!("could not resolve ytt.exe: {e}"))?;
    let tray = exe.with_file_name("yututray.exe");
    let (target, arguments) = if tray.is_file() {
        (tray, Some("--open-tui"))
    } else {
        (exe.clone(), None)
    };

    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            // SAFETY: this guard is constructed only after successful CoInitializeEx
            // on the current thread, so it balances that COM apartment initialization.
            unsafe { CoUninitialize() };
        }
    }
    // SAFETY: initializes COM for this thread before creating ShellLink COM objects;
    // failure is converted into an error and no COM APIs run before success.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(|e| format!("CoInitializeEx failed: {e}"))?;
    let _com = ComGuard;

    let result: windows::core::Result<()> = (|| {
        // SAFETY: COM is initialized on this thread and ShellLink is an in-proc COM
        // class; errors are propagated through the windows Result.
        let link: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }?;
        // SAFETY: the executable path buffer is NUL-terminated UTF-16 and lives until
        // SetPath returns; ShellLink copies the value.
        unsafe { link.SetPath(PCWSTR(wide(&target.display().to_string()).as_ptr())) }?;
        if let Some(arguments) = arguments {
            // SAFETY: the argument buffer is NUL-terminated UTF-16 and lives until
            // SetArguments returns; ShellLink copies the value.
            unsafe { link.SetArguments(PCWSTR(wide(arguments).as_ptr())) }?;
        }
        if let Some(parent) = target.parent() {
            // SAFETY: the working-directory buffer is NUL-terminated UTF-16 and lives until
            // SetWorkingDirectory returns; ShellLink copies the value.
            unsafe {
                link.SetWorkingDirectory(PCWSTR(wide(&parent.display().to_string()).as_ptr()))
            }?;
        }
        if let Some(icon) = icon {
            // SAFETY: the icon path buffer is NUL-terminated UTF-16 and lives until
            // SetIconLocation returns; ShellLink copies the value.
            unsafe { link.SetIconLocation(PCWSTR(wide(&icon.display().to_string()).as_ptr()), 0) }?;
        }

        let store: IPropertyStore = link.cast()?;
        let value = PROPVARIANT::from(APP_USER_MODEL_ID);
        // SAFETY: PKEY_AppUserModel_ID expects a string PROPVARIANT; `value` is kept
        // alive until SetValue returns and the HRESULT is checked.
        unsafe { store.SetValue(&PKEY_APP_USER_MODEL_ID, &value) }?;
        // SAFETY: commits the property store for the live ShellLink COM object; errors
        // are propagated to the caller.
        unsafe { store.Commit() }?;

        let file: IPersistFile = link.cast()?;
        // SAFETY: the shortcut path is NUL-terminated UTF-16 and lives until Save
        // returns; `true` permits overwrite and HRESULT is checked.
        unsafe { file.Save(PCWSTR(wide(&lnk.display().to_string()).as_ptr()), true) }?;

        // SAFETY: reads the same string property from the live property store; the
        // returned PROPVARIANT owns its data through the windows crate wrapper.
        let back = unsafe { store.GetValue(&PKEY_APP_USER_MODEL_ID) }?;
        let back = back.to_string();
        if back != APP_USER_MODEL_ID {
            return Err(windows::core::Error::new(
                windows::core::HRESULT(-1),
                format!("AUMID readback mismatch: {back:?}"),
            ));
        }
        Ok(())
    })();

    result.map_err(|e| format!("{e}"))?;
    Ok(lnk)
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
