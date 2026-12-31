use std::{fs, io};

use java_manager_core::{
    logs::{self, Filter, FilteredPage, Found, Run, Stream},
    paths::Paths,
};
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

use crate::{CommandError, shell::open_folder};

fn log_error(error: impl std::fmt::Display) -> CommandError {
    CommandError {
        code: "log_io".to_owned(),
        message: error.to_string(),
    }
}

#[tauri::command]
pub async fn log_runs(id: String) -> Result<Vec<Run>, CommandError> {
    tauri::async_runtime::spawn_blocking(move || logs::runs(&Paths::for_current_user()?, &id))
        .await
        .map_err(log_error)?
        .map_err(log_error)
}

#[tauri::command]
pub async fn log_page(
    id: String,
    run: String,
    stream: Stream,
    part: Option<u32>,
    end: Option<u64>,
    filter: Filter,
) -> Result<FilteredPage, CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let paths = Paths::for_current_user()?;
        logs::filtered_page(&paths, &id, &run, stream, part, end, &filter)
    })
    .await
    .map_err(log_error)?
    .map_err(log_error)
}

/// 1回の起動のログ全体から探す。`known` のときから増えていなければ `null`。
#[tauri::command]
pub async fn search_log(
    id: String,
    run: String,
    stream: Stream,
    filter: Filter,
    known: Option<String>,
) -> Result<Option<Found>, CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let paths = Paths::for_current_user()?;
        logs::search(&paths, &id, &run, stream, &filter, known.as_deref())
    })
    .await
    .map_err(log_error)?
    .map_err(log_error)
}

#[tauri::command]
pub async fn open_log_folder(id: String, run: Option<String>) -> Result<(), CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        open_folder(&logs::folder(
            &Paths::for_current_user()?,
            &id,
            run.as_deref(),
        )?)
    })
    .await
    .map_err(log_error)?
    .map_err(log_error)
}

#[tauri::command]
pub async fn save_log_text(app: AppHandle, text: String) -> Result<bool, CommandError> {
    if text.len() > 2 * 1024 * 1024 {
        return Err(log_error("表示中のログが大きすぎます"));
    }
    tauri::async_runtime::spawn_blocking(move || -> io::Result<bool> {
        let Some(selection) = app
            .dialog()
            .file()
            .set_title("表示中のログを保存")
            .set_file_name("java-console.log")
            .add_filter("ログ", &["log", "txt"])
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let file = selection.into_path().map_err(io::Error::other)?;
        let parent = file
            .parent()
            .ok_or(io::ErrorKind::InvalidInput)?
            .canonicalize()?;
        let live_dir = Paths::for_current_user()?.logs_dir().canonicalize();
        if live_dir.is_ok_and(|dir| {
            parent.starts_with(&dir) || file.canonicalize().is_ok_and(|path| path.starts_with(dir))
        }) {
            return Err(io::Error::other("ログの収集フォルダ以外に保存してください"));
        }
        fs::write(file, text)?;
        Ok(true)
    })
    .await
    .map_err(log_error)?
    .map_err(log_error)
}
