//! 管理画面とシステムトレイ。Javaアプリの管理は常駐プロセスに委ねる。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod log_commands;
mod mcp_commands;
mod settings_commands;
mod shell;
mod tray;
mod updater;

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use java_manager_core::{
    apps::{AppStatus, LaunchOptions, Overview, ProcessNameResult, StoppedProcess},
    batch::{BatchResult, Operation, Options, Target},
    client::{Client, ClientError},
    launch,
    pipe::PIPE_ENV,
    protocol::DaemonInfo,
};
use serde::Serialize;
use tauri::{
    AppHandle, RunEvent, State, WindowEvent,
    tray::{MouseButton, MouseButtonState, TrayIconEvent},
};
use uuid::Uuid;

#[derive(Clone, Serialize)]
struct CommandError {
    code: String,
    message: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DesktopOverview {
    #[serde(flatten)]
    overview: Overview,
    tray_errors: BTreeMap<String, CommandError>,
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

/// 画面が見えていなければ、PC全体のプロセスを調べずに `None` を返す。WebViewは、
/// 画面を閉じて通知領域に残っている間も、見えているつもりで定期更新を続ける。
#[tauri::command]
async fn overview(app: AppHandle) -> Result<Option<DesktopOverview>, CommandError> {
    if !tray::is_window_shown(&app) {
        return Ok(None);
    }
    let overview = tray::refresh(&app).await?;
    Ok(Some(DesktopOverview {
        overview,
        tray_errors: tray::errors(&app),
    }))
}

fn launch_options(allow_port_conflict: Option<bool>, build: Option<bool>) -> LaunchOptions {
    LaunchOptions {
        allow_port_conflict: allow_port_conflict.unwrap_or(false),
        build: build.unwrap_or(false),
    }
}

#[tauri::command]
async fn start_app(
    id: String,
    allow_port_conflict: Option<bool>,
    build: Option<bool>,
    tray: State<'_, tray::Shared>,
) -> Result<AppStatus, CommandError> {
    tray.clear_error(&id);
    Ok(Client::for_current_user()?
        .start(&id, launch_options(allow_port_conflict, build))
        .await?)
}

#[tauri::command]
async fn stop_app(
    id: String,
    force: bool,
    tray: State<'_, tray::Shared>,
) -> Result<AppStatus, CommandError> {
    tray.clear_error(&id);
    Ok(Client::for_current_user()?.stop(&id, force).await?)
}

#[tauri::command]
async fn restart_app(
    id: String,
    allow_port_conflict: Option<bool>,
    build: Option<bool>,
    tray: State<'_, tray::Shared>,
) -> Result<AppStatus, CommandError> {
    tray.clear_error(&id);
    Ok(Client::for_current_user()?
        .restart(&id, launch_options(allow_port_conflict, build))
        .await?)
}

/// グループまたは全体のアプリをまとめて操作する。
#[tauri::command]
async fn batch_apps(
    operation: Operation,
    group: Option<String>,
    tray: State<'_, tray::Shared>,
) -> Result<BatchResult, CommandError> {
    let target = group.map_or(Target::All, Target::Group);
    let result = Client::for_current_user()?
        .batch(operation, &target, Options::default())
        .await?;
    // 失敗の理由は画面が示すので、トレイで起きた前の失敗を残さない。
    tray.clear_batch_errors(&result);
    Ok(result)
}

#[tauri::command]
async fn stop_external(
    pid: u32,
    started_at: DateTime<Utc>,
) -> Result<StoppedProcess, CommandError> {
    let client = Client::for_current_user()?;
    Ok(client.stop_external(pid, started_at).await?)
}

/// 実行中のJavaに名前を付ける。`None` なら外す。
#[tauri::command]
async fn set_process_name(
    pid: u32,
    name: Option<String>,
) -> Result<ProcessNameResult, CommandError> {
    Ok(Client::for_current_user()?
        .set_process_name(pid, name)
        .await?)
}

#[tauri::command]
fn autostart_status() -> Result<bool, CommandError> {
    autostart::is_enabled().map_err(|error| CommandError {
        code: "autostart_error".to_owned(),
        message: format!("自動起動の設定を確認できません: {error}"),
    })
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Result<bool, CommandError> {
    let state = autostart::set_enabled(enabled).map_err(|error| CommandError {
        code: "autostart_error".to_owned(),
        message: format!("自動起動の設定を保存できません: {error}"),
    })?;
    let _ = app.run_on_main_thread(move || tray::set_autostart_checked(state));
    Ok(state)
}

fn main() {
    let mut context = tauri::generate_context!();
    // 明示的に分離した開発環境ごとに1つのGUIを許す。
    if let Ok(pipe) = std::env::var(PIPE_ENV)
        && !pipe.is_empty()
    {
        let id = Uuid::new_v5(&Uuid::NAMESPACE_URL, pipe.as_bytes());
        context
            .config_mut()
            .identifier
            .push_str(&format!(".{}", id.simple()));
    }

    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            tray::show_window(app)
        }))
        .plugin(tauri_plugin_dialog::init());
    if let Some(pubkey) = updater::configured_pubkey() {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().pubkey(pubkey).build());
    }
    builder
        .manage(tray::Shared::default())
        .setup(|app| {
            tray::setup(app.handle())?;
            let minimized = std::env::args().any(|arg| arg == autostart::MINIMIZED_ARG);
            if minimized {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    if let Ok(client) = Client::for_current_user() {
                        let _ = launch::ensure_running(&client).await;
                        tray::refresh_states(&handle).await;
                    }
                });
            } else {
                tray::show_window(app.handle());
            }
            Ok(())
        })
        .on_menu_event(|app, event| tray::menu_event(app, event.id().as_ref()))
        .on_tray_icon_event(|app, event| {
            if let TrayIconEvent::Click {
                id,
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
                && id.as_ref() == tray::ID
            {
                tray::show_window(app);
            }
        })
        .on_window_event(|window, event| {
            if window.label() == "main"
                && let WindowEvent::CloseRequested { api, .. } = event
                && window.hide().is_ok()
            {
                api.prevent_close();
                tray::notify_hidden();
            }
        })
        .invoke_handler(tauri::generate_handler![
            connect_backend,
            overview,
            start_app,
            stop_app,
            restart_app,
            batch_apps,
            stop_external,
            set_process_name,
            log_commands::log_runs,
            log_commands::log_page,
            log_commands::search_log,
            log_commands::open_log_folder,
            log_commands::save_log_text,
            mcp_commands::mcp_server_path,
            shell::open_url,
            settings_commands::app_settings,
            settings_commands::save_app_settings,
            settings_commands::delete_app_settings,
            settings_commands::pick_app_path,
            settings_commands::inspect_git,
            settings_commands::installed_jdks,
            settings_commands::import_process,
            autostart_status,
            set_autostart,
            updater::check_update,
            updater::install_update,
        ])
        .build(context)
        .expect("GUIを起動できませんでした")
        .run(|_, event| {
            if matches!(event, RunEvent::Exit) {
                tray::remove();
            }
        });
}
