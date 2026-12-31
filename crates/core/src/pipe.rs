//! 現在のユーザーだけが使える名前付きパイプ。

use std::{ffi::c_void, io, os::windows::io::AsRawHandle, ptr};

use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, LocalFree},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT,
            },
            GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
            SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    },
    core::PWSTR,
};

/// パイプ名を差し替える環境変数。テストや並行した開発環境の分離に使う。
pub const PIPE_ENV: &str = "JAVA_MANAGER_PIPE";

pub fn default_pipe_name() -> io::Result<String> {
    match std::env::var(PIPE_ENV) {
        Ok(name) if !name.is_empty() => Ok(name),
        _ => Ok(format!(r"\\.\pipe\java-manager-{}", current_user_sid()?)),
    }
}

/// `first` が真なら、同じ名前のパイプが既にある場合に `PermissionDenied` を返す。
pub fn create_server(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    let descriptor = SecurityDescriptor::current_user_only()?;
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    // SAFETY: attributesとdescriptorは呼び出しが終わるまで有効。
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, (&raw mut attributes).cast::<c_void>())
    }
}

/// 接続先のパイプを、現在のユーザーが作ったか。
///
/// 所有者を他人の名義にするには管理者の権限が要るので、同じ名前のパイプを先に作った
/// ほかのユーザーを見分けられる。
pub(crate) fn is_owned_by_current_user(pipe: &impl AsRawHandle) -> io::Result<bool> {
    let mut owner: PSID = ptr::null_mut();
    let mut descriptor = ptr::null_mut();
    // SAFETY: ハンドルは有効で、出力先はこの関数内の変数。
    let status = unsafe {
        GetSecurityInfo(
            pipe.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status.cast_signed()));
    }
    // ownerはこの中を指すので、読み終えるまで残す。
    let _descriptor = SecurityDescriptor(descriptor);
    if owner.is_null() {
        return Ok(false);
    }
    // SAFETY: 成功時、ownerは有効なSIDを指す。
    Ok(unsafe { sid_to_string(owner) }? == current_user_sid()?)
}

struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

impl SecurityDescriptor {
    /// 継承なしのDACLで、現在のユーザーだけにフルアクセスを許可する。
    ///
    /// 管理者として動かすと、既定の所有者はユーザー本人にならないので、明示する。
    fn current_user_only() -> io::Result<Self> {
        let user = current_user_sid()?;
        let sddl: Vec<u16> = format!("O:{user}D:P(A;;GA;;;{user})")
            .encode_utf16()
            .chain([0])
            .collect();
        let mut descriptor = ptr::null_mut();
        // SAFETY: sddlはNUL終端で、出力先は有効。
        check(unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        })?;
        Ok(Self(descriptor))
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: 変換APIがLocalAllocで確保した領域を一度だけ解放する。
        unsafe { LocalFree(self.0) };
    }
}

fn current_user_sid() -> io::Result<String> {
    // SAFETY: 自分自身を表す疑似ハンドルは、いつも有効。
    unsafe { user_sid(GetCurrentProcess()) }
}

/// プロセスを動かしているユーザーのSID。
///
/// # Safety
/// `process` は、`PROCESS_QUERY_LIMITED_INFORMATION` を持つ有効なハンドルであること。
pub(crate) unsafe fn user_sid(process: HANDLE) -> io::Result<String> {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: 出力先は有効で、取得したトークンは下で閉じる。
    check(unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) })?;
    // TOKEN_USERの整列を満たすため、u64の配列で受け取る。SIDは最大68バイト。
    let mut buffer = [0u64; 16];
    let mut length = 0;
    // SAFETY: bufferの大きさを正しく渡している。
    let result = check(unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut length,
        )
    });
    // SAFETY: tokenは有効で、以後使わない。
    unsafe { CloseHandle(token) };
    result?;
    // SAFETY: 成功時、bufferの先頭にはTOKEN_USERがあり、SIDもbuffer内を指す。
    unsafe { sid_to_string((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid) }
}

/// # Safety
/// `sid` は有効なSIDを指していること。
unsafe fn sid_to_string(sid: PSID) -> io::Result<String> {
    let mut text: PWSTR = ptr::null_mut();
    // SAFETY: 成功時、textはNUL終端の文字列を指し、LocalFreeで解放する。
    unsafe {
        check(ConvertSidToStringSidW(sid, &mut text))?;
        let length = (0..).take_while(|&i| *text.add(i) != 0).count();
        let result = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        LocalFree(text.cast());
        Ok(result)
    }
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION, GetAce,
    };

    #[tokio::test]
    async fn pipe_grants_access_only_to_current_user() {
        let name = format!(r"\\.\pipe\java-manager-acl-{}", std::process::id());
        let server = create_server(&name, true).unwrap();
        assert!(is_owned_by_current_user(&server).unwrap());

        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut descriptor = std::ptr::null_mut();
        // SAFETY: ハンドルは有効で、出力先はすべてこの関数内の変数。
        unsafe {
            let status = GetSecurityInfo(
                server.as_raw_handle(),
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut descriptor,
            );
            assert_eq!(status, 0);
            assert!(!dacl.is_null());
            assert_eq!((*dacl).AceCount, 1);

            let mut ace = std::ptr::null_mut();
            assert_ne!(GetAce(dacl, 0, &mut ace), 0);
            let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
            assert_eq!((*ace).Header.AceType, 0, "許可のACEであること");
            let sid = (&raw mut (*ace).SidStart).cast();
            assert_eq!(sid_to_string(sid).unwrap(), current_user_sid().unwrap());
            LocalFree(descriptor);
        }
    }
}
