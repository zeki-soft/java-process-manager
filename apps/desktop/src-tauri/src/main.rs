//! GUI。管理状態は持たず、常駐プロセスへの接続だけを画面に提供する。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use chrono::{DateTime, Utc};
use java_manager_core::{
    apps::{AppStatus, Overview, StoppedProcess},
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

// 以下は、常駐プロセスが動いていなくても起動しない。`daemon stop` で止めた後に、
// 画面の定期更新が起動し直してしまわないようにするため。

#[tauri::command]
async fn overview() -> Result<Overview, CommandError> {
    Ok(Client::for_current_user()?.overview().await?)
}

#[tauri::command]
async fn start_app(id: String) -> Result<AppStatus, CommandError> {
    Ok(Client::for_current_user()?.start(&id).await?)
}

#[tauri::command]
async fn stop_app(id: String, force: bool) -> Result<AppStatus, CommandError> {
    Ok(Client::for_current_user()?.stop(&id, force).await?)
}

#[tauri::command]
async fn restart_app(id: String) -> Result<AppStatus, CommandError> {
    Ok(Client::for_current_user()?.restart(&id).await?)
}

#[tauri::command]
async fn stop_external(
    pid: u32,
    started_at: DateTime<Utc>,
) -> Result<StoppedProcess, CommandError> {
    let client = Client::for_current_user()?;
    Ok(client.stop_external(pid, started_at).await?)
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            connect_backend,
            overview,
            start_app,
            stop_app,
            restart_app,
            stop_external,
        ])
        .run(tauri::generate_context!())
        .expect("GUIを起動できませんでした");
}
