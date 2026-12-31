use std::{
    io,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use java_manager_core::{
    client::{Client, ClientError},
    paths::Paths,
    pipe::create_server,
    protocol::PROTOCOL_VERSION,
    server::{ServeOutcome, serve},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::windows::named_pipe::{ClientOptions, NamedPipeClient},
    task::JoinHandle,
    time::{sleep, timeout},
};

fn unique_pipe() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!(
        r"\\.\pipe\java-manager-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn paths() -> Paths {
    Paths::in_folder(std::env::temp_dir().join(format!("java-manager-test-{}", std::process::id())))
}

async fn start() -> (Client, String, JoinHandle<io::Result<ServeOutcome>>) {
    let name = unique_pipe();
    let server = tokio::spawn({
        let name = name.clone();
        async move { serve(&name, paths()).await }
    });
    let client = Client::new(name.clone());
    for _ in 0..100 {
        if client.ping().await.is_ok() {
            return (client, name, server);
        }
        sleep(Duration::from_millis(20)).await;
    }
    panic!("server did not start");
}

async fn open(name: &str) -> NamedPipeClient {
    for _ in 0..100 {
        if let Ok(pipe) = ClientOptions::new().open(name) {
            return pipe;
        }
        sleep(Duration::from_millis(20)).await;
    }
    panic!("could not open {name}");
}

async fn send_raw(name: &str, line: &str) -> serde_json::Value {
    let mut pipe = BufReader::new(open(name).await);
    pipe.write_all(line.as_bytes()).await.unwrap();
    let mut reply = String::new();
    timeout(Duration::from_secs(3), pipe.read_line(&mut reply))
        .await
        .expect("reply timed out")
        .unwrap();
    serde_json::from_str(&reply).unwrap()
}

#[tokio::test]
async fn ping_returns_current_pid() {
    let (client, _, _server) = start().await;
    let info = client.ping().await.unwrap();
    assert_eq!(info.pid, std::process::id());
    assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(info.protocol, PROTOCOL_VERSION);
}

#[tokio::test]
async fn list_excludes_non_java_processes() {
    let (client, name, _server) = start().await;
    let list = client.list().await.unwrap();
    assert!(list.processes.iter().all(|p| p.pid != std::process::id()));
    // 更新前の常駐プロセスや利用者とは、内容を取り違えないようエラーにする。
    let reply = send_raw(&name, "{\"protocol\":1,\"method\":\"list\"}\n").await;
    assert_eq!(reply["error"]["code"], "protocol_mismatch");
}

#[tokio::test]
async fn second_server_reports_already_running() {
    let (client, name, _server) = start().await;
    assert_eq!(
        serve(&name, paths()).await.unwrap(),
        ServeOutcome::AlreadyRunning
    );
    client.ping().await.unwrap();
}

#[tokio::test]
async fn malformed_request_does_not_stop_server() {
    let (client, name, _server) = start().await;
    let reply = send_raw(&name, "not json\n").await;
    assert_eq!(reply["error"]["code"], "invalid_request");
    let oversized = format!("{}\n", "x".repeat(70 * 1024));
    let reply = send_raw(&name, &oversized).await;
    assert_eq!(reply["error"]["code"], "invalid_request");
    client.ping().await.unwrap();
}

#[tokio::test]
async fn silent_client_does_not_block_others() {
    let (client, name, _server) = start().await;
    let _silent = open(&name).await;
    drop(open(&name).await);
    timeout(Duration::from_secs(2), client.ping())
        .await
        .expect("ping was blocked")
        .unwrap();
}

#[tokio::test]
async fn shutdown_stops_server() {
    let (client, _, server) = start().await;
    assert_eq!(client.shutdown().await.unwrap().pid, std::process::id());
    let outcome = timeout(Duration::from_secs(3), server).await.unwrap();
    assert_eq!(outcome.unwrap().unwrap(), ServeOutcome::Stopped);
    assert!(matches!(client.ping().await, Err(ClientError::NotRunning)));
}

#[tokio::test]
async fn shutdown_works_across_protocol_versions() {
    let (_, name, server) = start().await;
    let reply = send_raw(&name, "{\"protocol\":999,\"method\":\"ping\"}\n").await;
    assert_eq!(reply["error"]["code"], "protocol_mismatch");
    let reply = send_raw(&name, "{\"protocol\":999,\"method\":\"shutdown\"}\n").await;
    assert_eq!(reply["ok"]["pid"], std::process::id());
    timeout(Duration::from_secs(3), server)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn ping_without_server_is_not_running() {
    let error = Client::new(unique_pipe()).ping().await.unwrap_err();
    assert!(matches!(error, ClientError::NotRunning));
    assert_eq!(error.code(), "not_running");
}

/// ほかのユーザーが先に同じ名前のパイプを作っていても、要求を送らない。
#[tokio::test]
async fn refuses_a_pipe_owned_by_another_user() {
    // どのWindowsにもある、システムのパイプ。
    let client = Client::new(r"\\.\pipe\wkssvc");
    let error = client.ping().await.unwrap_err();
    assert_eq!(error.code(), "untrusted_daemon", "{error:?}");
}

/// 終了中の常駐プロセスにつながった場合は、起動し直せるよう「動いていない」と扱う。
#[tokio::test]
async fn connection_dropped_without_reply_is_not_running() {
    let name = unique_pipe();
    let dying = create_server(&name, true).unwrap();
    let client = Client::new(name);
    let (result, ()) = tokio::join!(client.ping(), async {
        dying.connect().await.unwrap();
        drop(dying);
    });
    assert!(matches!(result, Err(ClientError::NotRunning)), "{result:?}");
}
