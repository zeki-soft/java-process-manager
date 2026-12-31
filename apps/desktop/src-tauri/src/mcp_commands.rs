//! MCPクライアントの設定に書く、`java-manager.exe` の場所。

use std::{env, path::Path};

use crate::CommandError;

const CLI_EXE: &str = "java-manager.exe";

/// 管理画面と同じフォルダにある実行ファイルを使う。
#[tauri::command]
pub fn mcp_server_path() -> Result<String, CommandError> {
    let exe = env::current_exe().map_err(|error| CommandError {
        code: "cli_not_found".to_owned(),
        message: format!("管理画面の場所を調べられません: {error}"),
    })?;
    beside(&exe)
}

fn beside(exe: &Path) -> Result<String, CommandError> {
    let path = exe.with_file_name(CLI_EXE);
    if path.is_file() {
        return Ok(path.display().to_string());
    }
    Err(CommandError {
        code: "cli_not_found".to_owned(),
        message: format!(
            "{CLI_EXE} が見つかりません。管理画面と同じフォルダに置いてください: {}",
            path.display()
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn finds_the_cli_only_beside_the_desktop_app() {
        let folder = env::temp_dir().join(format!("java manager mcp {}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let desktop = folder.join("java-manager-desktop.exe");
        let missing = beside(&desktop).unwrap_err();
        assert_eq!(missing.code, "cli_not_found");
        fs::write(folder.join(CLI_EXE), "").unwrap();
        let found = beside(&desktop);
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(found.ok(), Some(folder.join(CLI_EXE).display().to_string()));
    }
}
