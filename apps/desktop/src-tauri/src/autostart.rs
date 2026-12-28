//! Windows ログオン時の自動起動（HKCU Run キー）を管理する。

use std::{env, io, os::windows::ffi::OsStrExt, path::Path, ptr};

use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
        RegSetValueExW,
    },
};

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "Java Process Manager";
pub(crate) const MINIMIZED_ARG: &str = "--minimized";

pub(crate) fn is_enabled() -> io::Result<bool> {
    is_enabled_in(RUN_SUBKEY, VALUE_NAME)
}

pub(crate) fn set_enabled(enabled: bool) -> io::Result<bool> {
    let exe = env::current_exe()?;
    set_enabled_in(RUN_SUBKEY, VALUE_NAME, &exe, enabled)
}

fn command_line(exe: &Path) -> String {
    format!("\"{}\" {MINIMIZED_ARG}", exe.display())
}

fn is_enabled_in(subkey: &str, name: &str) -> io::Result<bool> {
    let subkey = wide(subkey);
    let name = wide(name);
    let mut handle: HKEY = ptr::null_mut();
    // SAFETY: 文字列は NUL 終端で呼び出し中有効。
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut handle,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(false);
    }
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let _guard = KeyGuard(handle);

    let mut kind = 0u32;
    let mut size = 0u32;
    // SAFETY: handle は有効、バッファサイズのみ問い合わせる。
    let status = unsafe {
        RegQueryValueExW(
            handle,
            name.as_ptr(),
            ptr::null(),
            &mut kind,
            ptr::null_mut(),
            &mut size,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(false);
    }
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    Ok(kind == REG_SZ && size > 2)
}

fn set_enabled_in(subkey: &str, name: &str, exe: &Path, enabled: bool) -> io::Result<bool> {
    let subkey = wide(subkey);
    let name = wide(name);
    let mut handle: HKEY = ptr::null_mut();
    // SAFETY: 文字列は NUL 終端で呼び出し中有効。
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            ptr::null(),
            &mut handle,
            ptr::null_mut(),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let _guard = KeyGuard(handle);

    if enabled {
        let value = wide(&command_line(exe));
        let bytes = value.len() * size_of::<u16>();
        // SAFETY: value は NUL 終端 UTF-16 文字列。
        let status = unsafe {
            RegSetValueExW(
                handle,
                name.as_ptr(),
                0,
                REG_SZ,
                value.as_ptr().cast(),
                bytes as u32,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        Ok(true)
    } else {
        // SAFETY: handle は有効、name は NUL 終端。
        let status = unsafe { RegDeleteValueW(handle, name.as_ptr()) };
        if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        Ok(false)
    }
}

struct KeyGuard(HKEY);

impl Drop for KeyGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: RegOpenKeyExW / RegCreateKeyExW で取得した有効なハンドル。
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    std::ffi::OsStr::new(value)
        .encode_wide()
        .chain([0])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::RegDeleteKeyW;

    #[test]
    fn toggles_registry_autostart_value_in_isolated_key() {
        let key = format!(
            r"Software\JavaProcessManagerAutostartTest-{}",
            std::process::id()
        );
        let exe = Path::new(r"C:\Program Files\Java Process Manager\java-manager-desktop.exe");
        assert!(!is_enabled_in(&key, VALUE_NAME).unwrap());
        assert!(set_enabled_in(&key, VALUE_NAME, exe, true).unwrap());
        assert!(is_enabled_in(&key, VALUE_NAME).unwrap());
        assert!(!set_enabled_in(&key, VALUE_NAME, exe, false).unwrap());
        assert!(!is_enabled_in(&key, VALUE_NAME).unwrap());
        // 削除済みの値をもう一度消してもエラーにしない。
        assert!(!set_enabled_in(&key, VALUE_NAME, exe, false).unwrap());

        let wide_key = wide(&key);
        // SAFETY: テスト用に作成した空のサブキーを削除する。
        unsafe {
            RegDeleteKeyW(HKEY_CURRENT_USER, wide_key.as_ptr());
        }
    }
}
