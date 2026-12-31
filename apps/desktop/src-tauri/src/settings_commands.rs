use chrono::{DateTime, Utc};
use java_manager_core::{
    apps::settings::{DeleteResult, SaveResult, SaveSettings, SettingsView},
    client::Client,
    git::GitInspection,
    java::{self, Imported},
    jdk::{self, Jdk},
};
use serde::Deserialize;
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

use crate::CommandError;

#[tauri::command]
pub async fn app_settings(id: Option<String>) -> Result<SettingsView, CommandError> {
    Ok(Client::for_current_user()?.app_settings(id).await?)
}

#[tauri::command]
pub async fn save_app_settings(draft: SaveSettings) -> Result<SaveResult, CommandError> {
    Ok(Client::for_current_user()?.save_app_settings(draft).await?)
}

#[tauri::command]
pub async fn delete_app_settings(
    id: String,
    revision: String,
) -> Result<DeleteResult, CommandError> {
    Ok(Client::for_current_user()?
        .delete_app_settings(id, revision)
        .await?)
}

#[tauri::command]
pub async fn inspect_git(path: String) -> Result<GitInspection, CommandError> {
    Ok(Client::for_current_user()?.inspect_git(path).await?)
}

/// PCに入っているJDKとJRE。
#[tauri::command]
pub async fn installed_jdks() -> Result<Vec<Jdk>, CommandError> {
    tauri::async_runtime::spawn_blocking(jdk::installed)
        .await
        .map_err(|error| CommandError {
            code: "jdk_search".to_owned(),
            message: error.to_string(),
        })
}

/// 外部起動のJavaの起動コマンドから、登録の初期値を作る。
#[tauri::command]
pub async fn import_process(pid: u32, started_at: DateTime<Utc>) -> Result<Imported, CommandError> {
    let error = |message: String| CommandError {
        code: "import_failed".to_owned(),
        message,
    };
    tauri::async_runtime::spawn_blocking(move || java::import(pid, started_at))
        .await
        .map_err(|e| error(e.to_string()))?
        .map_err(|e| error(e.to_string()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingPath {
    Jdk,
    Jar,
    WorkingDirectory,
    WorktreePath,
    BuildDirectory,
}

#[tauri::command]
pub async fn pick_app_path(
    app: AppHandle,
    field: SettingPath,
) -> Result<Option<String>, CommandError> {
    let error = |message: String| CommandError {
        code: "path_picker".to_owned(),
        message,
    };
    let selected = tauri::async_runtime::spawn_blocking(move || {
        let dialog = app.dialog().file();
        match field {
            SettingPath::Jdk => dialog
                .set_title("JDKのフォルダを選択")
                .blocking_pick_folder(),
            SettingPath::Jar => dialog
                .set_title("jarファイルを選択")
                .add_filter("Javaアーカイブ", &["jar"])
                .blocking_pick_file(),
            SettingPath::WorkingDirectory => dialog
                .set_title("作業フォルダを選択")
                .blocking_pick_folder(),
            SettingPath::WorktreePath => dialog
                .set_title("Gitワークツリーのフォルダを選択")
                .blocking_pick_folder(),
            SettingPath::BuildDirectory => dialog
                .set_title("ビルドを実行するフォルダを選択")
                .blocking_pick_folder(),
        }
    })
    .await
    .map_err(|e| error(e.to_string()))?;
    selected
        .map(|path| {
            path.into_path()
                .map(|path| path.to_string_lossy().into_owned())
                .map_err(|e| error(e.to_string()))
        })
        .transpose()
}
