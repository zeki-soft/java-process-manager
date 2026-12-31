//! Tauri公式アップデーターによる署名検証付きの更新確認・適用。

use java_manager_core::{client::Client, launch};
use serde::Serialize;
use tauri::{AppHandle, Url};
use tauri_plugin_updater::UpdaterExt;

use crate::CommandError;

const UPDATE_ENDPOINT: &str =
    "https://github.com/zeki-soft/java-process-manager/releases/latest/download/latest.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "status"
)]
pub enum UpdateCheckResult {
    Available {
        current_version: String,
        version: String,
        date: Option<String>,
        body: Option<String>,
    },
    UpToDate {
        current_version: String,
    },
    Unconfigured {
        current_version: String,
        reason: String,
    },
}

pub(crate) fn configured_pubkey() -> Option<&'static str> {
    option_env!("JPM_UPDATER_PUBKEY")
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn current_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

fn build_updater(
    app: &AppHandle,
    pubkey: &str,
    endpoint: &str,
) -> Result<tauri_plugin_updater::Updater, CommandError> {
    let url = Url::parse(endpoint).map_err(|error| CommandError {
        code: "updater_invalid_config".to_owned(),
        message: format!("更新URLの形式が不正です: {error}"),
    })?;
    app.updater_builder()
        .pubkey(pubkey)
        .endpoints(vec![url])
        .and_then(|builder| builder.build())
        .map_err(|error| CommandError {
            code: "updater_invalid_config".to_owned(),
            message: format!("アップデーターを初期化できません: {error}"),
        })
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<UpdateCheckResult, CommandError> {
    let current = current_version();
    let Some(pubkey) = configured_pubkey() else {
        return Ok(UpdateCheckResult::Unconfigured {
            current_version: current,
            reason: "このビルドには署名検証用の公開鍵が埋め込まれていないため、アプリ内更新は無効です（公式リリース版で利用できます）。"
                .to_owned(),
        });
    };
    let updater = build_updater(&app, pubkey, UPDATE_ENDPOINT)?;
    let update = updater.check().await.map_err(|error| CommandError {
        code: "update_check_failed".to_owned(),
        message: format!("更新の確認に失敗しました: {error}"),
    })?;
    Ok(match update {
        Some(update) => UpdateCheckResult::Available {
            current_version: current,
            version: update.version,
            date: update.date.map(|date| date.to_string()),
            body: update.body.filter(|body| !body.trim().is_empty()),
        },
        None => UpdateCheckResult::UpToDate {
            current_version: current,
        },
    })
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), CommandError> {
    let Some(pubkey) = configured_pubkey() else {
        return Err(CommandError {
            code: "updater_unconfigured".to_owned(),
            message: "このビルドには署名検証用の公開鍵が設定されていないため、更新できません。"
                .to_owned(),
        });
    };
    let updater = build_updater(&app, pubkey, UPDATE_ENDPOINT)?;
    let Some(update) = updater.check().await.map_err(|error| CommandError {
        code: "update_check_failed".to_owned(),
        message: format!("更新の確認に失敗しました: {error}"),
    })?
    else {
        return Err(CommandError {
            code: "update_not_available".to_owned(),
            message: "利用可能な新しいバージョンはありません。".to_owned(),
        });
    };

    // 1. まずダウンロードと署名検証を完了する（検証失敗時は常駐プロセスを止めない）。
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(|error| CommandError {
            code: "update_download_failed".to_owned(),
            message: format!("更新パッケージの取得または署名検証に失敗しました: {error}"),
        })?;

    // 2. 更新適用直前に常駐プロセスを安全停止する（起動中のJavaアプリは動き続ける）。
    stop_daemon(&Client::for_current_user()?).await?;

    // 3. NSIS インストーラーを実行して更新する。
    update.install(bytes).map_err(|error| CommandError {
        code: "update_install_failed".to_owned(),
        message: format!("更新のインストールを開始できませんでした: {error}"),
    })?;

    app.restart();
}

/// 動いたままだと実行ファイルを置き換えられないので、止められなければ更新しない。
async fn stop_daemon(client: &Client) -> Result<(), CommandError> {
    launch::stop(client)
        .await
        .map(|_| ())
        .map_err(|error| CommandError {
            code: "daemon_stop_failed".to_owned(),
            message: format!("常駐プロセスを停止できないため、更新を中断しました: {error}"),
        })
}

#[cfg(test)]
mod tests {
    use tokio::{io::AsyncWriteExt, net::windows::named_pipe::ServerOptions};

    use super::*;

    #[tokio::test]
    async fn update_continues_only_when_the_daemon_is_not_running() {
        let name = format!(r"\\.\pipe\java-manager-updater-test-{}", std::process::id());
        let client = Client::new(name.as_str());
        assert!(stop_daemon(&client).await.is_ok());

        let mut server = ServerOptions::new().create(&name).unwrap();
        let refuse = tokio::spawn(async move {
            server.connect().await.unwrap();
            let reply = r#"{"error":{"code":"refused","message":"停止できません"}}"#;
            server.write_all(reply.as_bytes()).await.unwrap();
            server.write_all(b"\n").await.unwrap();
            server
        });
        let error = stop_daemon(&client).await.unwrap_err();
        assert_eq!(error.code, "daemon_stop_failed");
        assert!(
            error.message.contains("停止できません"),
            "{}",
            error.message
        );
        drop(refuse.await);
    }

    #[test]
    fn default_endpoint_is_valid_https_github_release_url() {
        let parsed = Url::parse(UPDATE_ENDPOINT).unwrap();
        assert_eq!(parsed.scheme(), "https");
        assert_eq!(parsed.host_str(), Some("github.com"));
        assert!(
            parsed
                .path()
                .ends_with("/releases/latest/download/latest.json")
        );
    }

    #[test]
    fn unconfigured_result_serializes_with_expected_shape() {
        let value = serde_json::to_value(UpdateCheckResult::Unconfigured {
            current_version: "0.1.0".to_owned(),
            reason: "未設定".to_owned(),
        })
        .unwrap();
        assert_eq!(value["status"], "unconfigured");
        assert_eq!(value["currentVersion"], "0.1.0");
        assert_eq!(value["reason"], "未設定");
    }
}
