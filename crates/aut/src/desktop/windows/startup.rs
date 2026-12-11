use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_ANY,
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows_sys::core::w;

use crate::i18n::{Locale, Message};

const RUN_KEY: *const u16 = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE: *const u16 = w!("Android USB Tray");

pub(super) fn registered() -> io::Result<bool> {
    let mut size = 0;
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE,
            RRF_RT_ANY,
            null_mut(),
            null_mut(),
            &mut size,
        )
    };
    match code {
        ERROR_SUCCESS => Ok(true),
        ERROR_FILE_NOT_FOUND => Ok(false),
        _ => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

pub(super) fn register(config_path: &Path, locale: Locale) -> io::Result<()> {
    let command = login_command(&std::env::current_exe()?, config_path, locale)?;
    let mut key = null_mut();
    let code = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut key,
            null_mut(),
        )
    };
    check(code)?;
    let key = RegistryKey(key);
    check(unsafe {
        RegSetValueExW(
            key.0,
            VALUE,
            0,
            REG_SZ,
            command.as_ptr().cast(),
            (command.len() * size_of::<u16>()) as u32,
        )
    })
}

pub(super) fn unregister() -> io::Result<()> {
    let mut key = null_mut();
    let code = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_SET_VALUE, &mut key) };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    check(code)?;
    let key = RegistryKey(key);
    let code = unsafe { RegDeleteValueW(key.0, VALUE) };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    check(code)
}

fn login_command(exe: &Path, config: &Path, locale: Locale) -> io::Result<Vec<u16>> {
    // Both arguments are file paths. Windows file names cannot end in a path
    // separator or contain a quote, so quoting the complete path is sufficient.
    let mut command = vec![b'"' as u16];
    command.extend(exe.as_os_str().encode_wide());
    command.extend("\" --config \"".encode_utf16());
    command.extend(config.as_os_str().encode_wide());
    command.push(b'"' as u16);
    if command.len() > 260 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            Message::StartupCommandTooLong.localized(locale),
        ));
    }
    command.push(0);
    Ok(command)
}

fn check(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

struct RegistryKey(HKEY);

impl Drop for RegistryKey {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}
