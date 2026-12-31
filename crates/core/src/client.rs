//! 常駐プロセスへの接続。ここでは自動起動しない。

use std::{io, path::PathBuf, time::Duration};

use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::windows::named_pipe::{ClientOptions, NamedPipeClient},
    time::{Instant, sleep, timeout},
};
use windows_sys::Win32::Foundation::{ERROR_PIPE_BUSY, ERROR_PIPE_NOT_CONNECTED};
use zeroize::Zeroizing;

use crate::{
    apps::{
        AppState, AppStatus, LaunchOptions, MAX_BUILD_TIMEOUT, Overview, ProcessNameResult,
        Readiness, StopReason, StoppedProcess,
        settings::{DeleteResult, SaveResult, SaveSettings, SettingsView},
    },
    git::GitInspection,
    java::ProcessList,
    logs::{LogMatches, LogQuery, LogTail},
    pipe::{default_pipe_name, is_owned_by_current_user},
    protocol::{DaemonInfo, Method, PROTOCOL_VERSION, Request, Response},
};

const BUSY_TIMEOUT: Duration = Duration::from_secs(2);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(10);
/// 停止の待ち時間に、同じアプリの先の操作が終わるのを待つ分を加えたもの。
const OPERATION_TIMEOUT: Duration = Duration::from_secs(60);
const READINESS_INTERVAL: Duration = Duration::from_millis(300);
/// 準備ができる前に終了したときに示す、出力の行数。
const FAILURE_LINES: u16 = 20;
const MAX_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("常駐プロセスが動いていません")]
    NotRunning,
    #[error(
        "常駐プロセスに接続する権限がありません。管理者として起動した常駐プロセスが残っている場合は、管理者のターミナルで `java-manager daemon stop` を実行してください"
    )]
    AccessDenied,
    /// ほかのユーザーが同じ名前で待ち受けていると、要求に含まれる機密値を渡してしまう。
    #[error(
        "接続先が現在のユーザーの常駐プロセスだと確かめられないため、何も送らずに中止しました。管理者として起動した以前の版の常駐プロセスが残っている場合は、タスクマネージャーで java-managerd.exe を終了してください"
    )]
    UntrustedDaemon,
    #[error("常駐プロセスが時間内に応答しませんでした")]
    Timeout,
    #[error(
        "常駐プロセスのバージョンが合いません。`java-manager daemon stop` を実行してから、もう一度お試しください"
    )]
    ProtocolMismatch,
    #[error("{message}")]
    Daemon { code: String, message: String },
    /// 起動はできたが、準備ができたことを確認できなかった。
    #[error("{message}")]
    NotReady { code: &'static str, message: String },
    #[error("常駐プロセスの応答を解釈できません: {0}")]
    InvalidResponse(#[from] serde_json::Error),
    #[error("常駐プロセスの実行ファイルが見つかりません: {}", .0.display())]
    DaemonNotFound(PathBuf),
    #[error("常駐プロセスを起動できません: {0}")]
    StartFailed(io::Error),
    #[error("常駐プロセスとの通信に失敗しました: {0}")]
    Io(#[from] io::Error),
}

impl ClientError {
    /// 文言が変わっても判別できる、機械向けの識別子。
    pub fn code(&self) -> &str {
        match self {
            Self::NotRunning => "not_running",
            Self::AccessDenied => "access_denied",
            Self::UntrustedDaemon => "untrusted_daemon",
            Self::Timeout => "timeout",
            Self::ProtocolMismatch => "protocol_mismatch",
            Self::Daemon { code, .. } => code,
            Self::NotReady { code, .. } => code,
            Self::InvalidResponse(_) => "invalid_response",
            Self::DaemonNotFound(_) => "daemon_not_found",
            Self::StartFailed(_) => "start_failed",
            Self::Io(_) => "io_error",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Client {
    pipe_name: String,
}

impl Client {
    pub fn new(pipe_name: impl Into<String>) -> Self {
        Self {
            pipe_name: pipe_name.into(),
        }
    }

    /// 現在のユーザーの常駐プロセスに接続するクライアント。
    pub fn for_current_user() -> Result<Self, ClientError> {
        Ok(Self::new(default_pipe_name()?))
    }

    pub async fn ping(&self) -> Result<DaemonInfo, ClientError> {
        self.request(Method::Ping).await
    }

    /// 実行中のJavaプロセスを調べる。
    pub async fn list(&self) -> Result<ProcessList, ClientError> {
        self.request(Method::List).await
    }

    /// 登録したアプリと、管理対象ではないJavaをまとめて調べる。
    pub async fn overview(&self) -> Result<Overview, ClientError> {
        self.request(Method::Overview).await
    }

    /// `overview` から、プロセスを調べないと分からないもの（外部起動のJava、使用量、
    /// 使用中のポート）を除いたもの。
    pub async fn app_states(&self) -> Result<Overview, ClientError> {
        self.request(Method::AppStates).await
    }

    pub async fn start(&self, id: &str, options: LaunchOptions) -> Result<AppStatus, ClientError> {
        let id = id.to_owned();
        self.request(Method::Start { id, options }).await
    }

    pub async fn stop(&self, id: &str, force: bool) -> Result<AppStatus, ClientError> {
        let id = id.to_owned();
        self.request(Method::Stop { id, force }).await
    }

    pub async fn restart(
        &self,
        id: &str,
        options: LaunchOptions,
    ) -> Result<AppStatus, ClientError> {
        let id = id.to_owned();
        self.request(Method::Restart { id, options }).await
    }

    pub async fn status(&self, id: &str) -> Result<AppStatus, ClientError> {
        self.request(Method::Status { id: id.to_owned() }).await
    }

    /// `start` や `restart` で起動したアプリの準備ができるまで待つ。
    ///
    /// 常駐プロセスを待たせず、状態を読み直す。待っている間も、ほかの操作を受け付けられる。
    /// 起動完了の確かめ方が設定されていなければ、すぐに返す。
    pub async fn wait_until_ready(&self, started: AppStatus) -> Result<AppStatus, ClientError> {
        let pid = started.pid;
        let mut status = started;
        if status.readiness.is_none()
            && (status.state == AppState::Running || !self.has_health_check(&status.id).await)
        {
            return Ok(status);
        }
        loop {
            if status.state != AppState::Running || status.pid != pid {
                return Err(self.exited_before_ready(&status).await);
            }
            match status.readiness {
                Some(Readiness::Starting) => {}
                Some(Readiness::TimedOut) => {
                    return Err(ClientError::NotReady {
                        code: "ready_timeout",
                        message: format!(
                            "アプリ「{}」（PID {}）の準備が時間内に完了しませんでした。アプリは動いています。`java-manager status {}` と `java-manager logs {}` で確認できます",
                            status.id,
                            pid.unwrap_or_default(),
                            status.id,
                            status.id
                        ),
                    });
                }
                Some(Readiness::Ready) | None => return Ok(status),
            }
            sleep(READINESS_INTERVAL).await;
            status = self.status(&status.id).await?;
        }
    }

    async fn has_health_check(&self, id: &str) -> bool {
        self.app_settings(Some(id.to_owned()))
            .await
            .ok()
            .and_then(|view| view.config)
            .is_some_and(|config| config.health_check.is_some())
    }

    async fn exited_before_ready(&self, status: &AppStatus) -> ClientError {
        let stopped = matches!(
            status.stop_reason,
            Some(StopReason::Requested | StopReason::Forced)
        );
        let reason = if status.state == AppState::Running {
            "準備を待つ間に起動し直されました".to_owned()
        } else if stopped {
            "準備が完了する前に停止されました".to_owned()
        } else {
            match status.exit_code {
                Some(code) => format!(
                    "準備が完了する前に終了しました（終了コード {}）",
                    code.cast_signed()
                ),
                None => "準備が完了する前に終了しました".to_owned(),
            }
        };
        let mut message = format!("アプリ「{}」は、{reason}", status.id);
        if let Some(plan) = status
            .auto_restart
            .as_ref()
            .filter(|plan| plan.is_waiting())
        {
            message.push_str(&format!(
                "。自動で再起動します（{}/{}）",
                plan.attempt, plan.max_retries
            ));
        }
        if status.state != AppState::Running
            && !stopped
            && let Ok(logs) = self.logs(&status.id, FAILURE_LINES).await
        {
            for (name, stream) in [("stderr", logs.stderr), ("stdout", logs.stdout)] {
                if !stream.lines.is_empty() {
                    message.push_str(&format!("\n--- {name}\n{}", stream.lines.join("\n")));
                }
            }
        }
        ClientError::NotReady {
            code: "app_start_failed",
            message,
        }
    }

    pub async fn inspect_git(&self, path: String) -> Result<GitInspection, ClientError> {
        self.request(Method::InspectGit { path }).await
    }

    pub async fn app_settings(&self, id: Option<String>) -> Result<SettingsView, ClientError> {
        self.request(Method::AppSettings { id }).await
    }

    pub async fn save_app_settings(&self, draft: SaveSettings) -> Result<SaveResult, ClientError> {
        self.request(Method::SaveAppSettings {
            draft: Box::new(draft),
        })
        .await
    }

    pub async fn delete_app_settings(
        &self,
        id: String,
        revision: String,
    ) -> Result<DeleteResult, ClientError> {
        self.request(Method::DeleteAppSettings { id, revision })
            .await
    }

    pub async fn logs(&self, id: &str, lines: u16) -> Result<LogTail, ClientError> {
        self.request(Method::Logs {
            id: id.to_owned(),
            lines,
            build: false,
        })
        .await
    }

    /// 最新のビルドの出力。標準エラーも `stdout` にまとめて入る。
    pub async fn build_log(&self, id: &str, lines: u16) -> Result<LogTail, ClientError> {
        self.request(Method::Logs {
            id: id.to_owned(),
            lines,
            build: true,
        })
        .await
    }

    /// 最新の起動のログ全体から探す。
    pub async fn search_logs(&self, id: &str, query: LogQuery) -> Result<LogMatches, ClientError> {
        self.request(Method::SearchLogs {
            id: id.to_owned(),
            query,
        })
        .await
    }

    /// 管理対象ではないJavaを強制終了する。`started_at` は一覧で確認した値を渡す。
    pub async fn stop_external(
        &self,
        pid: u32,
        started_at: DateTime<Utc>,
    ) -> Result<StoppedProcess, ClientError> {
        self.request(Method::StopExternal { pid, started_at }).await
    }

    pub async fn set_process_name(
        &self,
        pid: u32,
        name: Option<String>,
    ) -> Result<ProcessNameResult, ClientError> {
        self.request(Method::SetProcessName { pid, name }).await
    }

    pub async fn shutdown(&self) -> Result<DaemonInfo, ClientError> {
        self.request(Method::Shutdown).await
    }

    async fn request<T: DeserializeOwned>(&self, method: Method) -> Result<T, ClientError> {
        let pipe = self.open().await?;
        let limit = match method {
            Method::Start { options, .. } | Method::Restart { options, .. } if options.build => {
                OPERATION_TIMEOUT + MAX_BUILD_TIMEOUT
            }
            // ログの検索は、遅いディスクでは時間がかかる。
            Method::Start { .. }
            | Method::Stop { .. }
            | Method::Restart { .. }
            | Method::SearchLogs { .. } => OPERATION_TIMEOUT,
            _ => RESPONSE_TIMEOUT,
        };
        match timeout(limit, exchange(pipe, method)).await {
            // 応答の前に切れたのは、相手が終了したため。
            Ok(Err(ClientError::Io(e))) if is_disconnect(&e) => Err(ClientError::NotRunning),
            Ok(result) => result,
            Err(_) => Err(ClientError::Timeout),
        }
    }

    async fn open(&self) -> Result<NamedPipeClient, ClientError> {
        let deadline = Instant::now() + BUSY_TIMEOUT;
        loop {
            match ClientOptions::new().open(&self.pipe_name) {
                Ok(pipe) => {
                    return match is_owned_by_current_user(&pipe) {
                        Ok(true) => Ok(pipe),
                        // 調べている間に、相手が終了した。
                        Err(e) if is_disconnect(&e) => Err(ClientError::NotRunning),
                        Ok(false) | Err(_) => Err(ClientError::UntrustedDaemon),
                    };
                }
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                    if Instant::now() >= deadline {
                        return Err(ClientError::Timeout);
                    }
                    sleep(Duration::from_millis(20)).await;
                }
                Err(e) => {
                    return Err(match e.kind() {
                        io::ErrorKind::NotFound => ClientError::NotRunning,
                        io::ErrorKind::PermissionDenied => ClientError::AccessDenied,
                        _ => ClientError::Io(e),
                    });
                }
            }
        }
    }
}

fn is_disconnect(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe
    ) || error.raw_os_error() == Some(ERROR_PIPE_NOT_CONNECTED as i32)
}

async fn exchange<T: DeserializeOwned>(
    pipe: NamedPipeClient,
    method: Method,
) -> Result<T, ClientError> {
    let mut pipe = BufReader::new(pipe);
    let line = Zeroizing::new(serde_json::to_vec(&Request {
        protocol: PROTOCOL_VERSION,
        method,
    })?);
    pipe.write_all(&line).await?;
    pipe.write_all(b"\n").await?;
    drop(line);

    let mut reply = Vec::new();
    pipe.take(MAX_RESPONSE_BYTES)
        .read_until(b'\n', &mut reply)
        .await?;
    if reply.is_empty() {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
    }
    match serde_json::from_slice(&reply)? {
        Response::Ok(value) => Ok(value),
        Response::Error { code, .. } if code == "protocol_mismatch" => {
            Err(ClientError::ProtocolMismatch)
        }
        Response::Error { code, message } => Err(ClientError::Daemon { code, message }),
    }
}
