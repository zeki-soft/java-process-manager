//! Windowsの既定の動作で、フォルダやURLを開く。

use std::{
    ffi::OsStr,
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr,
};

use java_manager_core::local_url::is_openable;
use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

use crate::CommandError;

pub fn open_folder(folder: &Path) -> io::Result<()> {
    // `/` が混じると、エクスプローラーが別の場所を開くことがある。
    let folder: PathBuf = folder.components().collect();
    // `explore` はフォルダだけを開く。
    if execute("explore", folder.as_os_str()) {
        Ok(())
    } else {
        Err(io::Error::other("ログのフォルダを開けませんでした"))
    }
}

/// 既定のブラウザで開く。`open` はファイルやプログラムも開けるので、URLを必ず確かめる。
#[tauri::command]
pub async fn open_url(url: String) -> Result<(), CommandError> {
    let error = |message: String| CommandError {
        code: "open_url".to_owned(),
        message,
    };
    if !is_openable(&url) {
        return Err(error(format!(
            "このPCのhttp・httpsのURLだけを開けます: {}",
            url.escape_debug()
        )));
    }
    let opened = tauri::async_runtime::spawn_blocking(move || execute("open", url.as_ref()))
        .await
        .map_err(|e| error(e.to_string()))?;
    if opened {
        Ok(())
    } else {
        Err(error("既定のブラウザで開けませんでした".to_owned()))
    }
}

fn execute(verb: &str, target: &OsStr) -> bool {
    let wide = |text: &OsStr| text.encode_wide().chain([0]).collect::<Vec<u16>>();
    let (verb, target) = (wide(verb.as_ref()), wide(target));
    // SAFETY: 文字列はNUL終端で、呼び出し中有効。
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // 32以下は失敗を表す。
    result as usize > 32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_anything_but_local_web_pages_before_opening() {
        for url in ["calc.exe", "file:///C:/Windows", "https://example.com/"] {
            let result = tauri::async_runtime::block_on(open_url(url.to_owned()));
            assert_eq!(result.unwrap_err().code, "open_url", "{url}");
        }
    }
}
