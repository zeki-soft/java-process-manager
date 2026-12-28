//! GUI。管理状態は持たず、常駐プロセスへの接続だけを画面に提供する。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use java_manager_core::{
    client::{Client, ClientError},
    launch,
    protocol::DaemonInfo,
};
use serde::Serialize;

#[derive(Serialize)]
struct CommandError {
    code: String,
    message: String,
}

impl From<ClientError> for CommandError {
    fn from(error: ClientError) -> Self {
        Self {
            code: error.code().to_owned(),
            message: error.to_string(),
        }
    }
}

/// 常駐プロセスに接続する。動いていなければ起動する。
#[tauri::command]
async fn connect_backend() -> Result<DaemonInfo, CommandError> {
    Ok(launch::ensure_running(&Client::for_current_user()?).await?)
}

/// 接続を確認する。動いていなくても起動しない。
#[tauri::command]
async fn backend_status() -> Result<DaemonInfo, CommandError> {
    Ok(Client::for_current_user()?.ping().await?)
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![connect_backend, backend_status])
        .run(tauri::generate_context!())
        .expect("GUIを起動できませんでした");
}
