//! 利用中のWindowsユーザーに結び付けて機密値を保護する。

use std::{io, ptr, slice};

use base64::{Engine, engine::general_purpose::STANDARD};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};
use zeroize::{Zeroize, Zeroizing};

struct DpapiOutput(CRYPT_INTEGER_BLOB);

impl DpapiOutput {
    fn bytes(&self) -> &[u8] {
        if self.0.cbData == 0 {
            return &[];
        }
        // SAFETY: DPAPIが確保した領域を所有し、Dropまで解放しない。
        unsafe { slice::from_raw_parts(self.0.pbData, self.0.cbData as usize) }
    }
}

impl Drop for DpapiOutput {
    fn drop(&mut self) {
        if !self.0.pbData.is_null() {
            // SAFETY: この領域はDPAPIの出力で、ほかに参照は残っていない。
            unsafe {
                slice::from_raw_parts_mut(self.0.pbData, self.0.cbData as usize).zeroize();
                LocalFree(self.0.pbData.cast());
            }
        }
    }
}

fn input(data: &[u8]) -> io::Result<CRYPT_INTEGER_BLOB> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).map_err(io::Error::other)?,
        pbData: data.as_ptr().cast_mut(),
    })
}

pub(super) fn protect(value: &str) -> io::Result<String> {
    let input = input(value.as_bytes())?;
    let mut protected = DpapiOutput(CRYPT_INTEGER_BLOB::default());
    // SAFETY: 入力は呼び出し中有効。出力の所有権はDpapiOutputが受け取る。
    let success = unsafe {
        CryptProtectData(
            &input,
            ptr::null(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut protected.0,
        )
    };
    if success == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(STANDARD.encode(protected.bytes()))
}

pub(super) fn unprotect(value: &str) -> io::Result<Zeroizing<String>> {
    let encrypted = STANDARD.decode(value).map_err(io::Error::other)?;
    let input = input(&encrypted)?;
    let mut plaintext = DpapiOutput(CRYPT_INTEGER_BLOB::default());
    // SAFETY: 入力は呼び出し中有効。DPAPIが確保した結果はDrop時に消去して解放する。
    let success = unsafe {
        CryptUnprotectData(
            &input,
            ptr::null_mut(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut plaintext.0,
        )
    };
    if success == 0 {
        return Err(io::Error::last_os_error());
    }
    let value = str::from_utf8(plaintext.bytes()).map_err(io::Error::other)?;
    Ok(Zeroizing::new(value.to_owned()))
}
