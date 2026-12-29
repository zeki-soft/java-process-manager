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
        AppStatus, Overview, ProcessNameResult, StoppedProcess,
        settings::{DeleteResult, SaveResult, SaveSettings, SettingsView},
    },
    git::GitInspection,
    java::ProcessList,
    logs::LogTail,
    pipe::default_pipe_name,
    protocol::{DaemonInfo, Method, PROTOCOL_VERSION, Request, Response},
};

const BUSY_TIMEOUT: Duration = Duration::from_secs(2);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(10);
/// 停止の待ち時間に、同じアプリの先の操作が終わるのを待つ分を加えたもの。
const OPERATION_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("常駐プロセスが動いていません")]
    NotRunning,
    #[error(
        "常駐プロセスに接続する権限がありません。管理者として起動した常駐プロセスが残っている場合は、管理者のターミナルで `java-manager daemon stop` を実行してください"
    )]
    AccessDenied,
    #[error("常駐プロセスが時間内に応答しませんでした")]
    Timeout,
    #[error(
        "常駐プロセスのバージョンが合いません。`java-manager daemon stop` を実行してから、もう一度お試しください"
    )]
    ProtocolMismatch,
    #[error("{message}")]
    Daemon { code: String, message: String },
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
            Self::Timeout => "timeout",
            Self::ProtocolMismatch => "protocol_mismatch",
            Self::Daemon { code, .. } => code,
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

    pub async fn start(
        &self,
        id: &str,
        allow_port_conflict: bool,
    ) -> Result<AppStatus, ClientError> {
        self.request(Method::Start {
            id: id.to_owned(),
            allow_port_conflict,
        })
        .await
    }

    pub async fn stop(&self, id: &str, force: bool) -> Result<AppStatus, ClientError> {
        let id = id.to_owned();
        self.request(Method::Stop { id, force }).await
    }

    pub async fn restart(
        &self,
        id: &str,
        allow_port_conflict: bool,
    ) -> Result<AppStatus, ClientError> {
        self.request(Method::Restart {
            id: id.to_owned(),
            allow_port_conflict,
        })
        .await
    }

    pub async fn status(&self, id: &str) -> Result<AppStatus, ClientError> {
        self.request(Method::Status { id: id.to_owned() }).await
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
            Method::Start { .. } | Method::Stop { .. } | Method::Restart { .. } => {
                OPERATION_TIMEOUT
            }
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
                Ok(pipe) => return Ok(pipe),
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
