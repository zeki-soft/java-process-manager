use std::{
    collections::HashSet,
    process::{Command, Output},
    sync::{
        Once,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

/// テストごとに別の常駐プロセスを使い、終了時に必ず停止する。
struct Sandbox {
    pipe: String,
}

impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        Self::with_pipe(format!(
            r"\\.\pipe\java-manager-cli-test-{}-{id}",
            std::process::id()
        ))
    }

    fn with_pipe(pipe: String) -> Self {
        static BUILD: Once = Once::new();
        // cargo testは別パッケージの実行ファイルを作らないため、ここで用意する。
        BUILD.call_once(|| {
            let status = Command::new(env!("CARGO"))
                .args(["build", "--package", "java-managerd"])
                .status()
                .unwrap();
            assert!(status.success());
        });
        Self { pipe }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_java-manager"));
        command
            .args(args)
            .env("JAVA_MANAGER_PIPE", &self.pipe)
            .env("JAVA_MANAGER_HOME", env!("CARGO_TARGET_TMPDIR"));
        command
    }

    /// 出力を取り込みながら実行する。常駐プロセスが出力の口を引き継ぐと、ここで止まる。
    fn run(&self, args: &[&str]) -> Output {
        let mut command = self.command(args);
        let (done, result) = mpsc::channel();
        thread::spawn(move || done.send(command.output()));
        result
            .recv_timeout(Duration::from_secs(20))
            .expect("CLI did not return")
            .unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = self.command(&["daemon", "stop"]).output();
    }
}

#[test]
fn first_ping_with_captured_output_returns() {
    let sandbox = Sandbox::new();
    let info = sandbox.json(&["ping", "--json"]);
    assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(info["protocol"], 17);
    assert!(info["pid"].as_u64().unwrap() > 0);
}

#[test]
fn daemon_start_status_stop_lifecycle() {
    let sandbox = Sandbox::new();
    let initial = sandbox.json(&["daemon", "status", "--json"]);
    assert_eq!(initial["running"], false);

    let started = sandbox.json(&["daemon", "start", "--json"]);
    let pid = started["pid"].as_u64().unwrap();
    assert!(pid > 0);

    let running = sandbox.json(&["daemon", "status", "--json"]);
    assert_eq!(running["running"], true);
    assert_eq!(running["pid"], pid);

    let stopped = sandbox.json(&["daemon", "stop", "--json"]);
    assert_eq!(stopped["stopped"], true);
    assert_eq!(stopped["pid"], pid);
    // 更新で実行ファイルを置き換えられるよう、プロセスが終わってから戻る。
    let filter = format!("PID eq {pid}");
    let tasks = Command::new("tasklist")
        .args(["/NH", "/FI", &filter])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&tasks.stdout).contains("java-managerd"));

    let after = sandbox.json(&["daemon", "status", "--json"]);
    assert_eq!(after["running"], false);
}

#[test]
fn concurrent_pings_share_one_daemon() {
    let sandbox = Sandbox::new();
    let pids: HashSet<u64> = thread::scope(|scope| {
        let runs: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| sandbox.json(&["ping", "--json"])["pid"].as_u64().unwrap()))
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    assert_eq!(pids.len(), 1, "{pids:?}");
}

/// 同時起動で負けた常駐プロセスが、停止後に後を継いではならない。
#[test]
fn stop_after_concurrent_start_stays_stopped() {
    let sandbox = Sandbox::new();
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| sandbox.json(&["ping", "--json"]));
        }
    });
    assert_eq!(sandbox.json(&["daemon", "stop", "--json"])["stopped"], true);
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        sandbox.json(&["daemon", "stop", "--json"])["stopped"],
        false
    );
}

/// 停止と起動が重なっても、どちらのコマンドも失敗しない。
#[test]
fn commands_succeed_while_daemon_is_restarting() {
    let sandbox = Sandbox::new();
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..15 {
                    sandbox.json(&["ping", "--json"]);
                }
            });
        }
        for _ in 0..15 {
            sandbox.json(&["daemon", "stop", "--json"]);
        }
    });
}

#[test]
fn daemon_survives_and_keeps_pid() {
    let sandbox = Sandbox::new();
    let first = sandbox.json(&["ping", "--json"]);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(first, sandbox.json(&["ping", "--json"]));
}

#[test]
fn stop_then_ping_starts_new_daemon() {
    let sandbox = Sandbox::new();
    let mut previous = sandbox.json(&["ping", "--json"])["pid"].clone();
    for _ in 0..5 {
        let stopped = sandbox.json(&["daemon", "stop", "--json"]);
        assert_eq!(stopped["stopped"], true);
        assert_eq!(stopped["pid"], previous);
        let next = sandbox.json(&["ping", "--json"])["pid"].clone();
        assert_ne!(next, previous);
        previous = next;
    }
}

#[test]
fn stop_when_not_running_does_not_start_daemon() {
    let sandbox = Sandbox::new();
    for _ in 0..2 {
        assert_eq!(
            sandbox.json(&["daemon", "stop", "--json"])["stopped"],
            false
        );
    }
}

#[test]
fn failure_is_reported_as_json_with_exit_code_1() {
    let sandbox = Sandbox::with_pipe(r"\\.\pipe\".to_owned() + &"x".repeat(300));
    let started = Instant::now();
    let output = sandbox.run(&["ping", "--json"]);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "すぐに失敗すること"
    );
    assert_eq!(output.status.code(), Some(1));
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["error"]["code"], "start_failed");
    assert!(!reply["error"]["message"].as_str().unwrap().is_empty());
}

#[test]
fn denied_pipe_access_is_reported_as_json() {
    let sandbox = Sandbox::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _runtime = runtime.enter();
    // クライアントから書き込み専用のパイプでは、双方向の接続が拒否される。
    let _pipe = tokio::net::windows::named_pipe::ServerOptions::new()
        .access_outbound(false)
        .first_pipe_instance(true)
        .create(&sandbox.pipe)
        .unwrap();
    let output = sandbox.run(&["ping", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["error"]["code"], "access_denied");
}

#[test]
fn invalid_argument_exits_2() {
    let output = Sandbox::new().run(&["unknown"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(!output.stderr.is_empty());
}

#[test]
fn json_usage_errors_are_parseable_and_do_not_start_the_daemon() {
    let sandbox = Sandbox::new();
    for args in [
        &["--json", "unknown"][..],
        &["logs", "app", "--tail", "0", "--json"],
        &["logs", "app", "--tail", "1001", "--json"],
        &["start", "../other", "--json"],
        &["stop", "--pid", "0", "--json"],
        &["stop", "--json"],
        &["start", "--json"],
        &["start", "app", "--all", "--json"],
        &["start", "--all", "--build", "--json"],
        &["restart", "--group", "backend", "--build", "--json"],
        &["restart", "--all", "--group", "backend", "--json"],
        &["stop", "--pid", "1", "--group", "backend", "--json"],
        &["stop", "app", "--yes", "--json"],
        &["stop", "--all", "--yes", "--json"],
        &["stop", "--pid", "1", "--force", "--json"],
    ] {
        let output = sandbox.run(args);
        assert_eq!(output.status.code(), Some(2), "{args:?} {output:?}");
        assert!(output.stderr.is_empty(), "{args:?} {output:?}");
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["error"]["code"], "invalid_arguments");
        assert!(!reply["error"]["message"].as_str().unwrap().is_empty());
    }
    assert_eq!(
        sandbox.json(&["daemon", "stop", "--json"])["stopped"],
        false
    );
    let help = sandbox.run(&["--json", "logs", "--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8(help.stdout).unwrap().contains("--tail"));
}
