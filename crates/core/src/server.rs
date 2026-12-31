//! 常駐プロセスの待ち受け処理。

use std::{io, sync::Arc, time::Duration};

use serde::Serialize;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::windows::named_pipe::NamedPipeServer,
    sync::mpsc,
    time::{Instant, sleep, timeout, timeout_at},
};
use zeroize::Zeroizing;

use crate::{
    apps::{AppError, Manager},
    client::{Client, ClientError},
    paths::Paths,
    pipe::create_server,
    protocol::{DaemonInfo, Method, PROTOCOL_VERSION, Request, Response},
};

const MAX_REQUEST_BYTES: u64 = 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
const CLAIM_TIMEOUT: Duration = Duration::from_secs(1);
const SUPERVISE_INTERVAL: Duration = Duration::from_secs(1);
const LOG_MAINTENANCE_INTERVAL: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServeOutcome {
    /// 停止要求を受けて終了した。
    Stopped,
    /// 別の常駐プロセスが既に動いていた。
    AlreadyRunning,
}

pub async fn serve(pipe_name: &str, paths: Paths) -> io::Result<ServeOutcome> {
    let Some(mut server) = claim(pipe_name).await? else {
        return Ok(ServeOutcome::AlreadyRunning);
    };
    // 前の常駐プロセスが確実に終わってから記録を読む。
    let manager = Arc::new(Manager::load(paths)?);
    let (stop, mut stopped) = mpsc::channel(1);
    let mut maintenance = tokio::time::interval(LOG_MAINTENANCE_INTERVAL);
    maintenance.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut supervision = tokio::time::interval(SUPERVISE_INTERVAL);
    supervision.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = supervision.tick() => manager.supervise(),
            _ = maintenance.tick() => {
                let manager = manager.clone();
                tokio::task::spawn_blocking(move || manager.prune_logs());
            }
            connected = server.connect() => {
                // 名前が一瞬でも消えないよう、次のパイプを作ってから現在の接続を手放す。
                let next = create_server(pipe_name, false)?;
                let connection = std::mem::replace(&mut server, next);
                // 接続直後に切断された場合はエラーになるが、待ち受けは続ける。
                if connected.is_ok() {
                    let (stop, manager) = (stop.clone(), manager.clone());
                    tokio::spawn(async move {
                        if handle(connection, &manager).await {
                            let _ = stop.send(()).await;
                        }
                    });
                }
            }
            _ = stopped.recv() => return Ok(ServeOutcome::Stopped),
        }
    }
}

/// 最初のパイプを作り、唯一の常駐プロセスになる。
///
/// 名前が使用中でも応答がなければ、直前のプロセスが終了中とみなして少し待つ。応答があれば
/// すぐに譲る。待ち続けると、相手が停止された直後に後を継いでしまう。
async fn claim(pipe_name: &str) -> io::Result<Option<NamedPipeServer>> {
    let deadline = Instant::now() + CLAIM_TIMEOUT;
    let existing = Client::new(pipe_name);
    loop {
        match create_server(pipe_name, true) {
            Ok(server) => return Ok(Some(server)),
            Err(e) if e.kind() != io::ErrorKind::PermissionDenied => return Err(e),
            Err(_) => {}
        }
        // 応答があれば、バージョン違いなどのエラーでも相手は動いている。
        match timeout_at(deadline, existing.ping()).await {
            Err(_)
            | Ok(
                Ok(_)
                | Err(
                    ClientError::ProtocolMismatch
                    | ClientError::AccessDenied
                    | ClientError::UntrustedDaemon,
                ),
            ) => return Ok(None),
            Ok(Err(_)) if Instant::now() >= deadline => return Ok(None),
            Ok(Err(_)) => sleep(Duration::from_millis(50)).await,
        }
    }
}

/// 1つの要求に応答する。停止要求なら `true` を返す。
async fn handle(pipe: NamedPipeServer, manager: &Manager) -> bool {
    let mut pipe = BufReader::new(pipe);
    let mut line = Zeroizing::new(Vec::new());
    let mut limited = (&mut pipe).take(MAX_REQUEST_BYTES);
    let read = limited.read_until(b'\n', &mut line);
    if !matches!(timeout(REQUEST_TIMEOUT, read).await, Ok(Ok(1..))) {
        return false;
    }

    let (mut reply, stop) = respond(manager, &line).await;
    drop(line);
    reply.push(b'\n');
    if timeout(REQUEST_TIMEOUT, pipe.write_all(&reply))
        .await
        .is_ok()
    {
        // 相手が応答を読み終えて切断するまで待つ。先に閉じると応答が失われることがある。
        let _ = timeout(
            CLOSE_TIMEOUT,
            tokio::io::copy(&mut pipe, &mut tokio::io::sink()),
        )
        .await;
    }
    stop
}

async fn respond(manager: &Manager, line: &[u8]) -> (Vec<u8>, bool) {
    let request = match serde_json::from_slice::<Request>(line) {
        Ok(request) => request,
        Err(e) => {
            return (
                failure("invalid_request", format!("要求を解釈できません: {e}")),
                false,
            );
        }
    };
    if request.method == Method::Shutdown {
        return (success(DaemonInfo::current()), true);
    }
    if request.protocol != PROTOCOL_VERSION {
        let message = format!(
            "通信バージョンが違います（要求: {}、常駐プロセス: {PROTOCOL_VERSION}）",
            request.protocol
        );
        return (failure("protocol_mismatch", message), false);
    }
    let reply = match request.method {
        Method::Ping | Method::Shutdown => success(DaemonInfo::current()),
        Method::List => match manager.list().await {
            Ok(list) => success(list),
            Err(e) => failure("list_failed", format!("プロセスを調べられません: {e}")),
        },
        Method::Overview => match manager.overview().await {
            Ok(overview) => success(overview),
            Err(e) => failure("list_failed", format!("プロセスを調べられません: {e}")),
        },
        Method::AppStates => success(manager.app_states()),
        Method::Start { id, options } => reply(manager.start(&id, options).await),
        Method::Stop { id, force } => reply(manager.stop(&id, force).await),
        Method::Restart { id, options } => reply(manager.restart(&id, options).await),
        Method::Status { id } => reply(manager.measured_status(&id).await),
        Method::Logs { id, lines, build } => reply(manager.logs(&id, lines, build).await),
        Method::SearchLogs { id, query } => reply(manager.search_logs(&id, query).await),
        Method::InspectGit { path } => reply(Ok(manager.inspect_git(path).await)),
        Method::AppSettings { id } => reply(manager.app_settings(id).await),
        Method::SaveAppSettings { draft } => reply(manager.save_app_settings(*draft).await),
        Method::DeleteAppSettings { id, revision } => {
            reply(manager.delete_app_settings(id, revision).await)
        }
        Method::StopExternal { pid, started_at } => {
            reply(manager.stop_external(pid, started_at).await)
        }
        Method::SetProcessName { pid, name } => reply(manager.set_process_name(pid, name).await),
    };
    (reply, false)
}

fn reply<T: Serialize>(result: Result<T, AppError>) -> Vec<u8> {
    match result {
        Ok(value) => success(value),
        Err(e) => failure(e.code, e.message),
    }
}

fn success<T: Serialize>(value: T) -> Vec<u8> {
    encode(&Response::Ok(value))
}

fn failure(code: &str, message: String) -> Vec<u8> {
    encode(&Response::<()>::Error {
        code: code.to_owned(),
        message,
    })
}

fn encode<T: Serialize>(response: &Response<T>) -> Vec<u8> {
    serde_json::to_vec(response).expect("応答は必ずJSONにできる")
}
