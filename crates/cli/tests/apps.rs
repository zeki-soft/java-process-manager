//! 本物のJavaを登録し、起動・停止・再起動を確かめる。JDK 11以降が必要。

use std::{
    env, fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::Once,
    thread,
    time::{Duration, Instant},
};

use java_manager_core::{apps::settings::SaveSettings, client::Client};
use serde_json::{Value, json};

/// 引数で振る舞いを変える。`ready` を書いてから待つ。
const APP: &str = r#"
import java.nio.file.*;
public class App {
    public static void main(String[] args) throws Exception {
        Path dir = Path.of("").toAbsolutePath();
        String mode = args.length > 0 ? args[0] : "";
        if (mode.equals("crash")) { System.err.println("設定が足りません"); System.exit(3); }
        if (mode.equals("quick")) { System.out.println("done"); return; }
        if (mode.equals("signal")) {
            while (!Files.exists(dir.resolve("exit.txt"))) Thread.sleep(30);
            System.exit(7);
        }
        if (mode.equals("busy")) {
            // 1スレッドを使い続ける。
            Files.writeString(dir.resolve("ready.txt"), "busy");
            long end = System.nanoTime() + 120_000_000_000L;
            while (System.nanoTime() < end) { }
            return;
        }
        if (mode.equals("late")) { Thread.sleep(3500); System.exit(7); }
        if (mode.equals("protected") && !"機密テスト用-8".equals(System.getenv("JPM_TEST_VALUE"))) { System.exit(43); }
        if (mode.equals("logs")) {
            System.out.println("stdout-before");
            System.err.println("stderr-before");
            while (!Files.exists(dir.resolve("emit.txt"))) Thread.sleep(30);
            String block = "x".repeat(65536);
            for (int i = 0; i < 161; i++) {
                System.out.print(block);
                System.err.print(block);
            }
            System.out.println();
            System.err.println();
            System.out.println("stdout-after");
            System.err.println("stderr-after");
            Thread.sleep(120_000);
            return;
        }
        if (mode.equals("listen")) {
            int port = Integer.parseInt(args[1]);
            try (var server = new java.net.ServerSocket(port, 0, java.net.InetAddress.getByName("127.0.0.1"))) {
                Files.writeString(dir.resolve("ready.txt"), "listening:" + server.getLocalPort());
                Thread.sleep(120_000);
            }
            return;
        }
        if (mode.equals("flaky")) {
            // 指定した回数まで落ちる。最初だけは、起動の見守りが終わってから落ちる。
            Path runs = dir.resolve("runs.txt");
            Files.writeString(runs, "x", StandardOpenOption.CREATE, StandardOpenOption.APPEND);
            long run = Files.size(runs);
            if (run <= Integer.parseInt(args[1])) {
                if (run == 1) Thread.sleep(2500);
                System.exit(7);
            }
            Thread.sleep(120_000);
        }
        if (mode.equals("env")) {
            Files.writeString(dir.resolve("ready.txt"),
                System.getenv("OS") + "|" + System.getenv("NUMBER_OF_PROCESSORS"));
            Thread.sleep(120_000);
        }
        if (mode.equals("web")) {
            var address = new java.net.InetSocketAddress("127.0.0.1", Integer.parseInt(args[1]));
            var server = com.sun.net.httpserver.HttpServer.create(address, 0);
            server.createContext("/health", exchange -> {
                exchange.sendResponseHeaders(Files.exists(dir.resolve("healthy.txt")) ? 200 : 503, -1);
                exchange.close();
            });
            server.start();
            Thread.sleep(120_000);
            return;
        }
        Runtime.getRuntime().addShutdownHook(new Thread(() -> {
            try {
                if (mode.equals("stubborn")) Thread.sleep(60_000);
                if (mode.equals("slow")) Thread.sleep(4000);
                Files.writeString(dir.resolve("hook.txt"), "ran");
            } catch (Exception e) { }
        }));
        String child = "";
        if (mode.equals("stubborn")) {
            Process p = new ProcessBuilder("ping", "-n", "120", "127.0.0.1")
                .redirectOutput(ProcessBuilder.Redirect.DISCARD).start();
            child = String.valueOf(p.pid());
        }
        Files.writeString(dir.resolve("ready.txt"),
            System.getenv("GREETING") + "|" + System.getProperty("mode") + "|" + child);
        Thread.sleep(120_000);
    }
}
"#;

struct Sandbox {
    pipe: String,
    home: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        static BUILD: Once = Once::new();
        BUILD.call_once(|| {
            let status = Command::new(env!("CARGO"))
                .args(["build", "--package", "java-managerd"])
                .status()
                .unwrap();
            assert!(status.success());
        });
        let id = format!("{}-{name}", std::process::id());
        let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("apps {id}"));
        // PIDは使い回されるので、前に同じPIDで動いたテストの残りを消す。
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join("work")).unwrap();
        fs::write(home.join("work/App.java"), APP).unwrap();
        Self {
            pipe: format!(r"\\.\pipe\java-manager-apps-test-{id}"),
            home,
        }
    }

    fn work(&self) -> PathBuf {
        self.home.join("work")
    }

    /// `App.java` を引数付きで動かす登録を書く。
    fn register(&self, apps: &[(&str, &[&str])]) {
        let compiled = self.work().join("App.class");
        if !compiled.exists() {
            let status = Command::new(jdk().join("bin/javac"))
                .args(["-encoding", "UTF-8", "App.java"])
                .current_dir(self.work())
                .status()
                .unwrap();
            assert!(status.success());
        }
        let apps: Vec<Value> = apps
            .iter()
            .map(|(id, args)| {
                json!({
                    "id": id, "name": format!("{id} app"), "jdk": jdk(),
                    "classpath": ["."], "mainClass": "App", "args": args,
                    "jvmOptions": [
                        "-Dmode=test",
                        "-Dstdout.encoding=UTF-8",
                        "-Dstderr.encoding=UTF-8",
                        "-Xmx64m"
                    ],
                    "workingDirectory": self.work(), "env": { "GREETING": "hello world" },
                })
            })
            .collect();
        fs::write(
            self.home.join("apps.json"),
            json!({ "apps": apps }).to_string(),
        )
        .unwrap();
    }

    /// 登録済みのアプリに、起動完了の確かめ方を加える。
    fn set_health_check(&self, id: &str, check: Value) {
        self.configure(id, "healthCheck", check);
    }

    fn configure(&self, id: &str, key: &str, value: Value) {
        let file = self.home.join("apps.json");
        let mut document: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let apps = document["apps"].as_array_mut().unwrap();
        let app = apps.iter_mut().find(|app| app["id"] == id).unwrap();
        app[key] = value;
        fs::write(file, document.to_string()).unwrap();
    }

    /// `flaky` が起動した回数。常駐プロセスには問い合わせない。
    fn runs(&self) -> usize {
        fs::read(self.work().join("runs.txt")).map_or(0, |runs| runs.len())
    }

    fn wait_restart(&self, id: &str, check: impl Fn(&Value) -> bool) -> Value {
        wait_until(|| {
            let status = self.json(&["status", id]);
            check(&status["autoRestart"]).then_some(status)
        })
    }

    fn set_healthy(&self) {
        fs::write(self.work().join("healthy.txt"), []).unwrap();
    }

    fn wait_readiness(&self, id: &str, expected: &str) -> Value {
        wait_until(|| {
            let status = self.json(&["status", id]);
            assert_eq!(status["state"], "running", "{status}");
            (status["readiness"] == expected).then_some(status)
        })
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_java-manager"));
        command
            .args(args)
            .env("JAVA_MANAGER_PIPE", &self.pipe)
            .env("JAVA_MANAGER_HOME", &self.home);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).stdin(Stdio::null()).output().unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(&[args, &["--json"]].concat());
        assert!(output.status.success(), "{args:?} {output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }

    #[track_caller]
    fn error(&self, args: &[&str], code: &str) -> String {
        let reply = self.failure(args, code);
        reply["error"]["message"].as_str().unwrap().to_owned()
    }

    #[track_caller]
    fn failure(&self, args: &[&str], code: &str) -> Value {
        let output = self.run(&[args, &["--json"]].concat());
        assert_eq!(output.status.code(), Some(1), "{args:?} {output:?}");
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["error"]["code"], code, "{reply}");
        reply
    }

    fn wait_ready(&self) -> String {
        let path = self.work().join("ready.txt");
        wait_until(|| {
            fs::read_to_string(&path)
                .ok()
                .filter(|text| !text.is_empty())
        })
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        for id in ["app", "other", "third"] {
            let _ = self.run(&["stop", id, "--force"]);
        }
        let _ = self.run(&["daemon", "stop"]);
    }
}

#[track_caller]
fn wait_until<T>(mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < deadline, "時間切れ");
        thread::sleep(Duration::from_millis(100));
    }
}

fn jdk() -> PathBuf {
    env::var_os("JAVA_HOME")
        .expect("テストにはJAVA_HOMEが必要")
        .into()
}

/// 今は使われていないポート。
fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn http_check(port: u16, timeout: u16) -> Value {
    json!({
        "type": "http",
        "url": format!("http://127.0.0.1:{port}/health"),
        "timeoutSeconds": timeout
    })
}

/// 終了コードも、もう誰にも読めないか。終了しても、ほかの常駐プロセスが `list` などで
/// 調べている間は読めるため、一覧から消えただけでは足りない。
fn is_gone(pid: u64) -> bool {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    let pid = u32::try_from(pid).unwrap();
    // SAFETY: 引数は値だけで、開けたハンドルはすぐに閉じる。
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return true;
        }
        CloseHandle(handle);
    }
    false
}

fn is_running(pid: u64) -> bool {
    let output = Command::new("tasklist")
        .args(["/NH", "/FO", "CSV", "/FI", &format!("PID eq {pid}")])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\""))
}

#[test]
fn starts_reports_and_stops_gracefully() {
    let sandbox = Sandbox::new("lifecycle");
    sandbox.register(&[("app", &[]), ("other", &[])]);
    let status = sandbox.json(&["status", "app"]);
    assert_eq!(status["state"], "stopped");
    assert_eq!(status["name"], "app app");
    assert_eq!(status["pid"], Value::Null);

    let started = sandbox.json(&["start", "app"]);
    assert_eq!(started["state"], "running");
    let pid = started["pid"].as_u64().unwrap();
    assert_eq!(sandbox.wait_ready(), "hello world|test|");
    assert_eq!(
        without_usage(&sandbox.json(&["status", "app"])),
        without_usage(&started)
    );
    assert_eq!(sandbox.json(&["status", "other"])["state"], "stopped");

    let list = sandbox.json(&["list"]);
    let processes = list["processes"].as_array().unwrap();
    let found = processes.iter().find(|p| p["pid"] == pid).unwrap();
    assert_eq!(found["managed"], true);
    assert_eq!(found["appId"], "app");

    let message = sandbox.error(&["start", "app"], "already_running");
    assert!(message.contains(&pid.to_string()), "{message}");

    let stopped = sandbox.json(&["stop", "app"]);
    assert_eq!(stopped["state"], "stopped");
    assert_eq!(stopped["stopReason"], "requested");
    assert_eq!(stopped["pid"], Value::Null);
    assert!(!is_running(pid));
    let hook = fs::read_to_string(sandbox.work().join("hook.txt"));
    assert_eq!(hook.unwrap(), "ran", "終了処理が動くこと");

    assert_eq!(sandbox.json(&["stop", "app"])["state"], "stopped");
}

#[test]
fn readiness_follows_health_check_and_survives_daemon_replacement() {
    let sandbox = Sandbox::new("readiness");
    let port = free_port();
    sandbox.register(&[("app", &["web", &port.to_string()]), ("other", &[])]);
    sandbox.set_health_check("app", http_check(port, 60));
    let stopped = sandbox.json(&["status", "app"]);
    assert_eq!(stopped.get("readiness"), None, "{stopped}");

    let started = sandbox.json(&["start", "app"]);
    assert_eq!(started["state"], "running");
    assert_eq!(started["readiness"], "starting");
    // 設定のないアプリの出力は変わらない。
    let other = sandbox.json(&["start", "other"]);
    assert_eq!(other.get("readiness"), None, "{other}");

    // 準備ができる前に常駐プロセスが入れ替わり、設定が消えても、確認を引き継ぐ。
    sandbox.json(&["daemon", "stop"]);
    sandbox.register(&[("app", &["web", &port.to_string()]), ("other", &[])]);
    assert_eq!(sandbox.json(&["status", "app"])["readiness"], "starting");
    sandbox.set_healthy();
    let ready = sandbox.wait_readiness("app", "ready");
    assert_eq!(ready["pid"], started["pid"]);
    let overview = overview(&sandbox);
    assert_eq!(overview["apps"][0]["readiness"], "ready");
    assert_eq!(overview["apps"][1].get("readiness"), None);

    // 一度準備ができたら、確認しない。
    fs::remove_file(sandbox.work().join("healthy.txt")).unwrap();
    thread::sleep(Duration::from_millis(2500));
    assert_eq!(sandbox.json(&["status", "app"])["readiness"], "ready");

    let stopped = sandbox.json(&["stop", "app", "--force"]);
    assert_eq!(stopped.get("readiness"), None, "{stopped}");
}

#[test]
fn readiness_times_out_without_stopping_the_app() {
    let sandbox = Sandbox::new("readiness-timeout");
    let port = free_port();
    // 別のプロセス（このテスト）が待ち受けるポートでは、準備完了にしない。
    let foreign = TcpListener::bind("127.0.0.1:0").unwrap();
    sandbox.register(&[("app", &["web", &port.to_string()]), ("other", &[])]);
    sandbox.set_health_check("app", http_check(port, 1));
    sandbox.set_health_check(
        "other",
        json!({ "type": "tcp", "port": foreign.local_addr().unwrap().port(), "timeoutSeconds": 1 }),
    );
    sandbox.json(&["start", "app"]);
    sandbox.json(&["start", "other"]);
    let timed_out = sandbox.wait_readiness("app", "timedOut");
    sandbox.wait_readiness("other", "timedOut");
    sandbox.set_healthy();
    assert_eq!(
        sandbox.wait_readiness("app", "ready")["pid"],
        timed_out["pid"]
    );
    assert_eq!(sandbox.json(&["status", "other"])["readiness"], "timedOut");

    sandbox.set_health_check(
        "app",
        json!({ "type": "http", "url": "https://localhost/" }),
    );
    let message = sandbox.error(&["restart", "app"], "config_invalid");
    assert!(message.contains("healthCheck.url"), "{message}");
    assert_eq!(sandbox.json(&["status", "app"])["state"], "running");
}

#[test]
fn wait_returns_when_ready_or_explains_the_timeout() {
    let sandbox = Sandbox::new("wait");
    let port = free_port().to_string();
    sandbox.register(&[("app", &["web", &port]), ("other", &[])]);
    sandbox.set_health_check("app", http_check(port.parse().unwrap(), 3));
    let message = sandbox.error(&["start", "app", "--wait"], "ready_timeout");
    assert!(message.contains("動いています"), "{message}");
    let status = sandbox.json(&["status", "app"]);
    assert_eq!(status["state"], "running");
    assert_eq!(status["readiness"], "timedOut");

    sandbox.set_healthy();
    let ready = sandbox.json(&["restart", "app", "--wait"]);
    assert_eq!(ready["readiness"], "ready");
    assert_ne!(ready["pid"], status["pid"]);

    // 確かめ方の設定がなければ、これまでの起動と同じ。
    let other = sandbox.json(&["start", "other", "--wait"]);
    assert_eq!(other["state"], "running");
    assert_eq!(other.get("readiness"), None);
}

#[test]
fn wait_fails_as_soon_as_the_app_exits() {
    let sandbox = Sandbox::new("wait-exit");
    let check = json!({ "type": "tcp", "port": free_port() });
    sandbox.register(&[("app", &["late"]), ("other", &["quick"])]);
    sandbox.set_health_check("app", check.clone());
    sandbox.set_health_check("other", check.clone());
    let message = sandbox.error(&["start", "app", "--wait"], "app_start_failed");
    assert!(message.contains("終了コード 7"), "{message}");
    // 見守りの2秒の間に正常終了しても、準備ができたことにはしない。
    let message = sandbox.error(&["start", "other", "--wait"], "app_start_failed");
    assert!(message.contains("done"), "出力を示すこと: {message}");

    // 待っている間も、ほかの操作を受け付ける。
    sandbox.register(&[("app", &[])]);
    sandbox.set_health_check("app", check);
    let waiting = sandbox
        .command(&["start", "app", "--wait", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    sandbox.wait_ready();
    let started = Instant::now();
    assert_eq!(sandbox.json(&["stop", "app"])["stopReason"], "requested");
    let output = waiting.wait_with_output().unwrap();
    assert!(started.elapsed() < Duration::from_secs(15));
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["error"]["code"], "app_start_failed");
    let message = reply["error"]["message"].as_str().unwrap();
    assert!(message.contains("停止されました"), "{message}");
}

#[test]
fn crashed_app_is_restarted_without_any_client() {
    let sandbox = Sandbox::new("auto-restart");
    sandbox.register(&[("app", &["flaky", "1"])]);
    sandbox.configure("app", "autoRestart", json!({ "delaySeconds": 1 }));
    let first = sandbox.json(&["start", "app"]);
    assert_eq!(first.get("autoRestart"), None, "{first}");
    wait_until(|| (sandbox.runs() == 2).then_some(()));
    let second = sandbox.wait_restart("app", |restart| restart["nextRetryAt"].is_null());
    assert_eq!(second["state"], "running", "{second}");
    assert_ne!(second["pid"], first["pid"]);
    assert_eq!(
        second["autoRestart"],
        json!({ "attempt": 1, "maxRetries": 3, "nextRetryAt": null, "exhausted": false })
    );

    // 頼んだ停止では、再起動しない。
    let stopped = sandbox.json(&["stop", "app", "--force"]);
    assert_eq!(stopped["state"], "stopped");
    assert_eq!(stopped.get("autoRestart"), None);
    thread::sleep(Duration::from_millis(2500));
    assert_eq!(sandbox.runs(), 2);
}

#[test]
fn auto_restart_gives_up_at_the_limit_and_ignores_other_exits() {
    let sandbox = Sandbox::new("auto-restart-limit");
    let policy = json!({ "maxRetries": 2, "delaySeconds": 1 });
    sandbox.register(&[("app", &["flaky", "99"]), ("other", &["crash"])]);
    sandbox.configure("app", "autoRestart", policy.clone());
    sandbox.configure("other", "autoRestart", policy.clone());
    // 手動の起動の直後の失敗は、エラーを返すだけにする。
    sandbox.error(&["start", "other"], "app_start_failed");
    let failed = sandbox.json(&["status", "other"]);
    assert_eq!(failed["state"], "failed");
    assert_eq!(failed.get("autoRestart"), None, "{failed}");

    sandbox.json(&["start", "app"]);
    let waiting = sandbox.wait_restart("app", |restart| restart["attempt"] == 1);
    assert_eq!(waiting["state"], "failed");
    assert!(waiting["autoRestart"]["nextRetryAt"].is_string());
    let last = sandbox.wait_restart("app", |restart| restart["exhausted"] == true);
    assert_eq!(last["state"], "failed");
    assert_eq!(last["exitCode"], 7);
    assert_eq!(last["autoRestart"]["attempt"], 2);
    assert_eq!(last["autoRestart"]["nextRetryAt"], Value::Null);
    assert_eq!(sandbox.runs(), 3);
    thread::sleep(Duration::from_millis(2500));
    assert_eq!(sandbox.runs(), 3);

    // 正常終了では再起動しない。
    sandbox.register(&[("app", &["quick"])]);
    sandbox.configure("app", "autoRestart", policy);
    let finished = sandbox.json(&["start", "app"]);
    assert_eq!(finished["state"], "stopped");
    assert_eq!(finished.get("autoRestart"), None);
}

#[test]
fn waiting_restart_can_be_cancelled() {
    let sandbox = Sandbox::new("auto-restart-cancel");
    sandbox.register(&[("app", &["late"]), ("other", &["late"])]);
    for id in ["app", "other"] {
        sandbox.configure(id, "autoRestart", json!({ "delaySeconds": 4 }));
    }
    sandbox.json(&["start", "other"]);
    // 準備の前に落ちたら、再起動を待たずに知らせる。
    sandbox.set_health_check("app", json!({ "type": "tcp", "port": free_port() }));
    let message = sandbox.error(&["start", "app", "--wait"], "app_start_failed");
    assert!(message.contains("自動で再起動します（1/3）"), "{message}");
    let waiting = |restart: &Value| restart["nextRetryAt"].is_string();
    sandbox.wait_restart("app", waiting);
    let stopped = sandbox.json(&["stop", "app"]);
    assert_eq!(stopped["state"], "failed");
    assert_eq!(stopped.get("autoRestart"), None, "{stopped}");
    // 設定をOFFにしても取りやめる。
    sandbox.wait_restart("other", waiting);
    sandbox.configure("other", "autoRestart", Value::Null);
    sandbox.wait_restart("other", Value::is_null);
    thread::sleep(Duration::from_secs(5));
    for id in ["app", "other"] {
        assert_eq!(sandbox.json(&["status", id])["state"], "failed");
    }
}

#[test]
fn waiting_restart_continues_in_the_next_daemon_but_not_after_signing_in_again() {
    let sandbox = Sandbox::new("auto-restart-adopt");
    sandbox.register(&[("app", &["flaky", "1"]), ("other", &["late"])]);
    for id in ["app", "other"] {
        sandbox.configure(id, "autoRestart", json!({ "delaySeconds": 5 }));
        sandbox.json(&["start", id]);
    }
    let waiting = |restart: &Value| restart["nextRetryAt"].is_string();
    let before = sandbox.wait_restart("app", waiting);
    sandbox.wait_restart("other", waiting);
    sandbox.json(&["daemon", "stop"]);
    // 片方の予定だけを、別のサインインの間に立てたものにする。
    let file = sandbox.home.join("state.json");
    let mut state: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert!(state["other"]["logonSession"].is_u64(), "{state}");
    state["other"]["logonSession"] = json!(1);
    fs::write(&file, state.to_string()).unwrap();

    let after = sandbox.json(&["status", "app"]);
    assert_eq!(after["autoRestart"], before["autoRestart"]);
    let dropped = sandbox.json(&["status", "other"]);
    assert_eq!(dropped["state"], "failed");
    assert_eq!(dropped.get("autoRestart"), None, "{dropped}");
    wait_until(|| (sandbox.runs() == 2).then_some(()));
    assert_eq!(sandbox.json(&["status", "other"])["state"], "failed");
}

#[test]
fn restart_that_cannot_launch_counts_and_explains_why() {
    let sandbox = Sandbox::new("auto-restart-port");
    let port = free_port();
    sandbox.register(&[("app", &["flaky", "1"])]);
    sandbox.configure("app", "ports", json!([port]));
    sandbox.configure(
        "app",
        "autoRestart",
        json!({ "maxRetries": 2, "delaySeconds": 1 }),
    );
    sandbox.json(&["start", "app"]);
    let _taken = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let last = sandbox.wait_restart("app", |restart| restart["exhausted"] == true);
    let error = last["autoRestart"]["lastError"].as_str().unwrap();
    assert!(error.contains(&port.to_string()), "{error}");
    assert_eq!(sandbox.runs(), 1);
}

/// Codexなどは、MCPサーバーに一部の環境変数しか渡さない。
#[test]
fn the_daemon_fills_in_environment_variables_its_caller_lacks() {
    let sandbox = Sandbox::new("env");
    sandbox.register(&[("app", &["env"])]);
    let output = sandbox
        .command(&["start", "app"])
        .env_remove("OS")
        .env("NUMBER_OF_PROCESSORS", "caller")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let seen = fs::read_to_string(sandbox.work().join("ready.txt")).unwrap();
    assert_eq!(seen, "Windows_NT|caller");
}

fn is_building(status: &Value) -> bool {
    status["buildingSince"].is_string()
}

#[test]
fn builds_only_when_asked_and_replaces_the_running_jar() {
    let sandbox = Sandbox::new("build");
    sandbox.register(&[("app", &[]), ("other", &[])]);
    // ビルドするまでjarはない。動いている間は、削除も差し替えもできない。
    let script = "@echo off\r\n\
        echo built %GREETING% [%JPM_SECRET%] %JAVA_HOME%\r\n\
        if exist app.jar del app.jar\r\n\
        if exist app.jar exit /b 5\r\n\
        \"%JAVA_HOME%\\bin\\jar\" cfe app.jar App App*.class\r\n";
    fs::write(sandbox.work().join("build.bat"), script).unwrap();
    sandbox.configure("app", "jar", json!("app.jar"));
    sandbox.configure("app", "classpath", json!([]));
    sandbox.configure("app", "mainClass", Value::Null);
    let message = sandbox.error(&["start", "app"], "config_invalid");
    assert!(message.contains("jarが見つかりません"), "{message}");
    sandbox.error(&["start", "app", "--build"], "build_not_configured");

    sandbox.configure("app", "build", json!({ "command": "./build all" }));
    let listed = overview(&sandbox);
    assert_eq!(listed["apps"][0]["canBuild"], true);
    assert!(listed["apps"][0]["configError"].is_string());
    assert_eq!(listed["apps"][1].get("canBuild"), None);
    assert_eq!(listed["apps"][1].get("openUrls"), None);
    let urls = json!([{ "name": "API", "url": "/docs" }, { "url": "https://localhost/" }]);
    sandbox.configure("other", "openUrls", urls.clone());
    assert_eq!(overview(&sandbox)["apps"][1]["openUrls"], urls);
    sandbox.configure(
        "other",
        "openUrls",
        json!([{ "url": "http://example.com/" }]),
    );
    let message = overview(&sandbox)["apps"][1]["configError"].to_string();
    assert!(message.contains("openUrls"), "{message}");
    sandbox.configure("other", "openUrls", json!([]));
    sandbox.error(&["start", "app"], "config_invalid");

    let first = sandbox.json(&["start", "app", "--build"]);
    assert_eq!(first["state"], "running");
    assert_eq!(first.get("buildingSince"), None, "{first}");
    let log = sandbox.json(&["logs", "app", "--build"]);
    assert_eq!(log["runId"], "build");
    let built = log["stdout"]["lines"][0].as_str().unwrap();
    let jdk = jdk().display().to_string();
    assert_eq!(built, format!("built hello world [] {jdk}"));

    sandbox.error(&["start", "app", "--build"], "already_running");
    let second = sandbox.json(&["restart", "app", "--build", "--wait"]);
    assert_eq!(second["state"], "running");
    assert_ne!(second["pid"], first["pid"]);

    // 頼まなければビルドしない。最新の起動のログにも、ビルドの出力を混ぜない。
    fs::write(sandbox.work().join("build.bat"), "exit /b 1").unwrap();
    assert_eq!(sandbox.json(&["restart", "app"])["state"], "running");
    assert_ne!(sandbox.json(&["logs", "app"])["runId"], "build");
}

#[test]
fn apps_can_be_saved_before_the_first_build_only_with_a_build_command() {
    let sandbox = Sandbox::new("build-settings");
    sandbox.register(&[]);
    sandbox.json(&["ping"]);
    let client = Client::new(sandbox.pipe.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let save = |id: &str, target: Value, build: Value| {
        let view = runtime.block_on(client.app_settings(None)).unwrap();
        let mut draft = json!({
            "revision": view.revision, "originalId": null, "config": view.config,
            "protectedEnv": {}, "acceptPortWarnings": false
        });
        let config = draft["config"].as_object_mut().unwrap();
        config.insert("id".to_owned(), json!(id));
        config.insert("jdk".to_owned(), json!(jdk()));
        config.insert("workingDirectory".to_owned(), json!(sandbox.work()));
        config.insert("build".to_owned(), build);
        config.extend(target.as_object().unwrap().clone());
        let draft: SaveSettings = serde_json::from_value(draft).unwrap();
        runtime
            .block_on(client.save_app_settings(draft))
            .map(|result| result.saved)
            .map_err(|error| error.code().to_owned())
    };
    let build = json!({ "command": "mvn package" });
    let jar = json!({ "jar": "target/app.jar" });
    let classes = json!({ "classpath": ["target/classes"], "mainClass": "App" });
    for target in [&jar, &classes] {
        let error = save("none", target.clone(), Value::Null).unwrap_err();
        assert_eq!(error, "config_invalid");
    }
    assert_eq!(save("jar", jar.clone(), build.clone()), Ok(true));
    assert_eq!(save("classes", classes, build), Ok(true));
    let error = save("bad", jar, json!({ "command": " " })).unwrap_err();
    assert_eq!(error, "config_invalid");
}

#[test]
fn failed_build_keeps_the_app_stopped_and_explains_why() {
    let sandbox = Sandbox::new("build-failure");
    sandbox.register(&[("app", &[]), ("other", &["late"])]);
    let build =
        |command: &str, timeout: u16| json!({ "command": command, "timeoutSeconds": timeout });
    // `echo` の日本語は、Windowsの言語によっては「?」になる。
    fs::write(sandbox.work().join("error.txt"), "記号が足りません").unwrap();
    sandbox.configure("app", "build", build("type error.txt& exit /b 3", 60));
    let first = sandbox.json(&["start", "app"]);

    // アプリを止める前に、設定の誤りを見つける。
    sandbox.configure("app", "logRetentionDays", json!(0));
    sandbox.error(&["restart", "app", "--build"], "config_invalid");
    sandbox.configure("app", "logRetentionDays", Value::Null);
    assert_eq!(sandbox.json(&["status", "app"])["pid"], first["pid"]);

    let message = sandbox.error(&["restart", "app", "--build"], "build_failed");
    assert!(message.contains("終了コード 3"), "{message}");
    assert!(message.contains("記号が足りません"), "{message}");
    let status = sandbox.json(&["status", "app"]);
    assert_eq!(status["state"], "stopped");
    assert_eq!(status.get("buildingSince"), None, "{status}");

    sandbox.configure("app", "build", build("ping -n 60 127.0.0.1", 1));
    let started = Instant::now();
    let message = sandbox.error(&["start", "app", "--build"], "build_timeout");
    assert!(message.contains("1秒"), "{message}");
    assert!(started.elapsed() < Duration::from_secs(20));

    // 自動再起動を待っているアプリも、ビルドに失敗したら起動しない。
    sandbox.configure("other", "autoRestart", json!({ "delaySeconds": 5 }));
    sandbox.configure("other", "build", build("exit 1", 60));
    sandbox.json(&["start", "other"]);
    sandbox.wait_restart("other", |restart| restart["nextRetryAt"].is_string());
    sandbox.error(&["start", "other", "--build"], "build_failed");
    thread::sleep(Duration::from_secs(6));
    let other = sandbox.json(&["status", "other"]);
    assert_eq!(other["state"], "failed");
    assert_eq!(other.get("autoRestart"), None, "{other}");
}

#[test]
fn build_can_be_cancelled_and_never_runs_twice() {
    let sandbox = Sandbox::new("build-cancel");
    sandbox.register(&[("app", &[])]);
    // 終わらないビルドの子プロセスのPIDを残す。
    let command = r#"powershell -NoProfile -Command "[IO.File]::WriteAllText('pid.txt', $PID); Start-Sleep 60""#;
    sandbox.configure("app", "build", json!({ "command": command }));
    let pid_file = sandbox.work().join("pid.txt");
    let begin = || {
        let _ = fs::remove_file(&pid_file);
        let child = sandbox
            .command(&["start", "app", "--build", "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let pid: u64 = wait_until(|| fs::read_to_string(&pid_file).ok()?.parse().ok());
        (child, pid)
    };
    let code = |child: Child| {
        let output = child.wait_with_output().unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        reply["error"]["code"].as_str().unwrap().to_owned()
    };

    for args in [
        &["stop", "app"][..],
        &["stop", "--all"],
        &["stop", "app", "--force"],
    ] {
        let (child, pid) = begin();
        assert!(is_building(&sandbox.json(&["status", "app"])));
        assert!(is_building(&overview(&sandbox)["apps"][0]));
        for args in [
            &["start", "app"][..],
            &["start", "app", "--build"],
            &["restart", "app"],
        ] {
            sandbox.error(args, "build_in_progress");
        }
        let skipped = sandbox.json(&["start", "--all"]);
        assert_eq!(outcomes(&skipped), ["app:skipped"]);
        sandbox.json(args);
        assert_eq!(code(child), "build_cancelled");
        wait_until(|| (!is_running(pid)).then_some(()));
        let status = sandbox.json(&["status", "app"]);
        assert_eq!(status["state"], "stopped");
        assert!(!is_building(&status), "{status}");
    }

    // 常駐プロセスを止めると、ビルドも残さない。
    let (child, pid) = begin();
    sandbox.json(&["daemon", "stop"]);
    assert_eq!(code(child), "not_running");
    wait_until(|| (!is_running(pid)).then_some(()));
    assert_eq!(sandbox.json(&["status", "app"])["state"], "stopped");
}

/// 一括操作の結果を `ID:結果` の並びにする。
fn outcomes(result: &Value) -> Vec<String> {
    let results = result["results"].as_array().unwrap();
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    results
        .iter()
        .map(|app| format!("{}:{}", text(&app["id"]), text(&app["outcome"])))
        .collect()
}

#[test]
fn group_operations_touch_only_the_group_and_skip_what_needs_nothing() {
    let sandbox = Sandbox::new("group");
    sandbox.register(&[("app", &[]), ("other", &[]), ("third", &[])]);
    for id in ["app", "other"] {
        sandbox.configure(id, "group", json!("backend"));
    }
    let first = sandbox.json(&["start", "app"]);
    let listed = overview(&sandbox);
    assert_eq!(listed["apps"][0]["group"], "backend");
    assert_eq!(listed["apps"][2].get("group"), None);

    let started = sandbox.json(&["start", "--group", "backend"]);
    assert_eq!(outcomes(&started), ["app:skipped", "other:succeeded"]);
    assert_eq!(started["operation"], "start");
    assert_eq!(started["group"], "backend");
    assert_eq!(started["succeeded"], 1);
    assert_eq!(started["skipped"], 1);
    assert_eq!(started["failed"], 0);
    assert_eq!(started["results"][0]["status"]["pid"], first["pid"]);
    assert_eq!(started["results"][1]["status"]["state"], "running");
    assert_eq!(sandbox.json(&["status", "third"])["state"], "stopped");

    // 止まっているアプリは、再起動で起動しない。
    sandbox.json(&["stop", "other"]);
    let restarted = sandbox.json(&["restart", "--group", "backend"]);
    assert_eq!(outcomes(&restarted), ["app:succeeded", "other:skipped"]);
    assert_ne!(restarted["results"][0]["status"]["pid"], first["pid"]);

    let message = sandbox.error(&["stop", "--group", "Backend"], "group_not_found");
    assert!(message.contains("backend"), "{message}");
    assert_eq!(sandbox.json(&["status", "app"])["state"], "running");

    // 登録を消した後も動いているアプリは、全体の停止に含める。
    sandbox.json(&["start", "third"]);
    sandbox.register(&[("app", &[]), ("other", &[])]);
    let output = sandbox.run(&["stop", "--all"]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("成功2、対象外1、失敗0"), "{text}");
    for id in ["app", "third"] {
        assert_eq!(sandbox.json(&["status", id])["state"], "stopped");
    }
}

#[test]
fn group_start_reports_each_failure_and_starts_the_rest() {
    let sandbox = Sandbox::new("group-failure");
    sandbox.register(&[("app", &["crash"]), ("other", &[]), ("third", &[])]);
    let port = free_port();
    for id in ["app", "other", "third"] {
        sandbox.configure(id, "group", json!("backend"));
    }
    for id in ["other", "third"] {
        sandbox.configure(id, "ports", json!([port]));
    }
    let reply = sandbox.failure(&["start", "--group", "backend"], "partial_failure");
    assert_eq!(
        outcomes(&reply),
        ["app:failed", "other:succeeded", "third:failed"]
    );
    assert_eq!(reply["failed"], 2);
    let error = |index: usize| &reply["results"][index]["error"];
    assert_eq!(error(0)["code"], "app_start_failed");
    assert!(
        error(0)["message"]
            .as_str()
            .unwrap()
            .contains("設定が足りません")
    );
    // 予定ポートが重なったら、先に登録したほうだけを起動する。
    assert_eq!(error(2)["code"], "port_conflict");
    let message = error(2)["message"].as_str().unwrap();
    assert!(
        message.contains(&port.to_string()) && message.contains("other"),
        "{message}"
    );
    assert_eq!(sandbox.json(&["status", "third"])["state"], "stopped");

    let output = sandbox.run(&["start", "--all"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(text.contains("設定が足りません"), "{text}");
    assert!(text.contains("成功1、対象外1、失敗1"), "{text}");
    // otherは予定ポートで待ち受けていないので、thirdも起動できる。
    assert_eq!(sandbox.json(&["status", "third"])["state"], "running");

    sandbox.json(&["stop", "--all", "--force"]);
    let reply = sandbox.failure(
        &["start", "--all", "--allow-port-conflict"],
        "partial_failure",
    );
    assert_eq!(
        outcomes(&reply),
        ["app:failed", "other:succeeded", "third:succeeded"]
    );
}

#[test]
fn group_waits_for_readiness_and_stop_cancels_waiting_restarts() {
    let sandbox = Sandbox::new("group-wait");
    let port = free_port();
    sandbox.register(&[("app", &["web", &port.to_string()]), ("other", &["late"])]);
    sandbox.set_health_check("app", http_check(port, 1));
    sandbox.configure("other", "autoRestart", json!({ "delaySeconds": 3 }));
    let reply = sandbox.failure(&["start", "--all", "--wait"], "partial_failure");
    assert_eq!(outcomes(&reply), ["app:failed", "other:succeeded"]);
    assert_eq!(reply["results"][0]["error"]["code"], "ready_timeout");

    sandbox.wait_restart("other", |restart| restart["nextRetryAt"].is_string());
    let stopped = sandbox.json(&["stop", "--all"]);
    assert_eq!(outcomes(&stopped), ["app:succeeded", "other:succeeded"]);
    thread::sleep(Duration::from_secs(4));
    let other = sandbox.json(&["status", "other"]);
    assert_eq!(other["state"], "failed");
    assert_eq!(other.get("autoRestart"), None, "{other}");

    // 設定ファイルを読めないときは、対象なしとはせず、誤りを示す。
    fs::write(sandbox.home.join("apps.json"), "{").unwrap();
    for args in [&["start", "--all"][..], &["start", "--group", "backend"]] {
        sandbox.error(args, "config_invalid");
    }
}

#[test]
fn restart_replaces_process() {
    let sandbox = Sandbox::new("restart");
    sandbox.register(&[("app", &[])]);
    let first = sandbox.json(&["restart", "app"])["pid"].as_u64().unwrap();
    sandbox.wait_ready();
    let second = sandbox.json(&["restart", "app"])["pid"].as_u64().unwrap();
    assert_ne!(first, second);
    assert!(!is_running(first));
    assert!(is_running(second));
}

#[test]
fn forced_stop_also_cancels_the_restart_in_progress() {
    let sandbox = Sandbox::new("restart-forced");
    sandbox.register(&[("app", &["slow"])]);
    let pid = sandbox.json(&["start", "app"])["pid"].as_u64().unwrap();
    sandbox.wait_ready();
    let restart = sandbox
        .command(&["restart", "app", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // 再起動が、正常終了を待っているところへ割り込む。
    thread::sleep(Duration::from_millis(1500));
    assert!(is_running(pid));
    assert_eq!(
        sandbox.json(&["stop", "app", "--force"])["stopReason"],
        "forced"
    );
    let output = restart.wait_with_output().unwrap();
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["error"]["code"], "start_cancelled", "{reply}");
    assert_eq!(sandbox.json(&["status", "app"])["state"], "stopped");
    // 取りやめた後は、また起動できる。
    sandbox.json(&["start", "app"]);
}

#[test]
fn restart_keeps_the_app_running_when_the_new_settings_cannot_launch() {
    let sandbox = Sandbox::new("restart-invalid");
    sandbox.register(&[("app", &[])]);
    let pid = sandbox.json(&["start", "app"])["pid"].as_u64().unwrap();
    for (key, bad, good) in [
        ("env", json!({ "A=B": "x" }), json!({})),
        ("env", json!({ "A": "x\0" }), json!({})),
        ("args", json!(["x\0"]), json!([])),
        ("jvmOptions", json!(["-Dx=\0"]), json!([])),
        ("classpath", json!([".", "x\0"]), json!(["."])),
        ("mainClass", json!(" "), json!("App")),
        ("ports", json!([0]), json!([])),
    ] {
        sandbox.configure("app", key, bad);
        let listed = &overview(&sandbox)["apps"][0];
        assert!(listed["configError"].is_string(), "{key}: {listed}");
        sandbox.error(&["restart", "app"], "config_invalid");
        assert!(is_running(pid), "{key}");
        sandbox.configure("app", key, good);
    }
    assert_ne!(sandbox.json(&["restart", "app"])["pid"], pid);
}

#[test]
fn app_survives_daemon_and_is_adopted() {
    let sandbox = Sandbox::new("adopt");
    sandbox.register(&[("app", &[]), ("other", &["signal"])]);
    let started = sandbox.json(&["start", "app"]);
    sandbox.wait_ready();
    let other = sandbox.json(&["start", "other"])["pid"].as_u64().unwrap();
    sandbox.json(&["daemon", "stop"]);
    assert!(is_running(started["pid"].as_u64().unwrap()));
    fs::write(sandbox.work().join("exit.txt"), []).unwrap();
    wait_until(|| is_gone(other).then_some(()));

    assert_eq!(
        without_usage(&sandbox.json(&["status", "app"])),
        without_usage(&started)
    );
    sandbox.error(&["start", "app"], "already_running");
    let vanished = sandbox.json(&["status", "other"]);
    assert_eq!(vanished["state"], "stopped");
    assert_eq!(vanished["stopReason"], "unknown");
    // 登録を消しても、動いている間は止められる。
    fs::write(sandbox.home.join("apps.json"), r#"{"apps":[]}"#).unwrap();
    assert_eq!(sandbox.json(&["stop", "app"])["stopReason"], "requested");
    assert!(sandbox.work().join("hook.txt").exists());
}

#[test]
fn rotates_both_streams_while_daemon_is_stopped_and_keeps_previous_run() {
    let sandbox = Sandbox::new("log-rotation");
    sandbox.register(&[("app", &["logs"])]);
    let first = sandbox.json(&["start", "app"]);
    let output = PathBuf::from(first["stdoutLog"].as_str().unwrap());
    let errors = PathBuf::from(first["stderrLog"].as_str().unwrap());
    assert!(
        fs::read_to_string(&output)
            .unwrap()
            .contains("stdout-before")
    );
    assert!(
        fs::read_to_string(&errors)
            .unwrap()
            .contains("stderr-before")
    );

    let daemon = sandbox.json(&["daemon", "stop"])["pid"].as_u64().unwrap();
    fs::write(sandbox.work().join("emit.txt"), []).unwrap();
    for (active, stream) in [(&output, "stdout"), (&errors, "stderr")] {
        wait_until(|| {
            fs::read_to_string(active)
                .ok()
                .filter(|log| log.ends_with(&format!("{stream}-after\r\n")))
        });
        let sealed = active.with_file_name(format!("{stream}-0000000000.log"));
        let bytes = fs::read(sealed).unwrap();
        assert_eq!(bytes.len(), 10 * 1024 * 1024);
        assert!(bytes.starts_with(format!("{stream}-before\r\n").as_bytes()));
    }
    assert!(!is_running(daemon));
    let tail = sandbox.json(&["logs", "app", "--tail", "1"]);
    assert_eq!(tail["appId"], "app");
    assert_eq!(tail["stdout"]["lines"], json!(["stdout-after"]));
    assert_eq!(tail["stderr"]["lines"], json!(["stderr-after"]));
    assert_eq!(tail["stdout"]["truncated"], true);
    assert_eq!(tail["stderr"]["truncated"], true);
    assert_eq!(sandbox.json(&["status", "app"])["pid"], first["pid"]);
    sandbox.json(&["stop", "app", "--force"]);
    sandbox.register(&[("app", &["quick"])]);
    let second = sandbox.json(&["start", "app"]);
    assert_ne!(first["stdoutLog"], second["stdoutLog"]);
    assert!(fs::read_to_string(output).unwrap().contains("stdout-after"));
    let current = PathBuf::from(second["stdoutLog"].as_str().unwrap());
    wait_until(|| {
        fs::read_to_string(&current)
            .ok()
            .filter(|text| text.contains("done"))
    });
    let next = sandbox.json(&["logs", "app", "--tail", "1"]);
    assert_ne!(next["runId"], tail["runId"]);
    assert_eq!(next["stdout"]["lines"], json!(["done"]));
    assert_eq!(next["stderr"]["lines"], json!([]));
}

#[test]
fn concurrent_starts_launch_once() {
    let sandbox = Sandbox::new("concurrent");
    sandbox.register(&[("app", &[])]);
    let outputs: Vec<Output> = thread::scope(|scope| {
        let runs: Vec<_> = (0..6)
            .map(|_| scope.spawn(|| sandbox.run(&["start", "app", "--json"])))
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    let succeeded = outputs.iter().filter(|o| o.status.success()).count();
    assert_eq!(succeeded, 1, "{outputs:?}");
    for failed in outputs.iter().filter(|o| !o.status.success()) {
        let body: Value = serde_json::from_slice(&failed.stdout).unwrap();
        assert_eq!(body["error"]["code"], "already_running", "{body}");
    }
}

#[test]
fn reports_startup_failure_with_output() {
    let sandbox = Sandbox::new("crash");
    sandbox.register(&[("app", &["crash"]), ("other", &["quick"])]);
    let message = sandbox.error(&["start", "app"], "app_start_failed");
    assert!(message.contains("終了コード 3"), "{message}");
    assert!(message.contains("設定が足りません"), "{message}");
    let status = sandbox.json(&["status", "app"]);
    assert_eq!(status["state"], "failed");
    assert_eq!(status["exitCode"], 3);

    // すぐに正常終了するものは失敗ではない。
    let quick = sandbox.json(&["start", "other"]);
    assert_eq!(quick["state"], "stopped");
    assert_eq!(quick["exitCode"], 0);
    assert_eq!(quick["stopReason"], "exited");
}

#[test]
fn detects_crash_after_startup() {
    let sandbox = Sandbox::new("late");
    sandbox.register(&[("app", &["late"])]);
    assert_eq!(sandbox.json(&["start", "app"])["state"], "running");
    let failed = wait_until(|| {
        let status = sandbox.json(&["status", "app"]);
        (status["state"] != "running").then_some(status)
    });
    assert_eq!(failed["state"], "failed");
    assert_eq!(failed["exitCode"], 7);
    assert!(failed["exitedAt"].is_string());
}

#[test]
fn stubborn_app_is_killed_only_when_forced() {
    let sandbox = Sandbox::new("stubborn");
    sandbox.register(&[("app", &["stubborn"])]);
    let pid = sandbox.json(&["start", "app"])["pid"].as_u64().unwrap();
    let ready = sandbox.wait_ready();
    let child: u64 = ready.rsplit('|').next().unwrap().parse().unwrap();

    let message = sandbox.error(&["stop", "app"], "stop_timeout");
    assert!(message.contains("--force"), "{message}");
    assert!(is_running(pid));

    let stopped = sandbox.json(&["stop", "app", "--force"]);
    assert_eq!(stopped["state"], "stopped");
    assert_eq!(stopped["stopReason"], "forced");
    assert!(!is_running(pid));
    assert!(!is_running(child), "子プロセスも止まること");
}

#[test]
fn explains_configuration_mistakes() {
    let sandbox = Sandbox::new("config");
    let message = sandbox.error(&["start", "app"], "app_not_found");
    assert!(message.contains("apps.json"), "{message}");
    fs::write(sandbox.home.join("apps.json"), "{ broken").unwrap();
    sandbox.error(&["start", "app"], "config_invalid");
    let apps = json!({ "apps": [
        { "id": "app", "jar": "missing.jar", "jdk": jdk(), "workingDirectory": sandbox.work() },
        { "id": "typo", "jra": "x.jar", "workingDirectory": sandbox.work() },
    ]});
    fs::write(sandbox.home.join("apps.json"), format!("\u{feff}{apps}")).unwrap();
    let message = sandbox.error(&["start", "app"], "config_invalid");
    assert!(message.contains("missing.jar"), "{message}");
    let message = sandbox.error(&["start", "typo"], "config_invalid");
    assert!(message.contains("jra"), "{message}");
    let message = sandbox.error(&["start", "none"], "app_not_found");
    assert!(message.contains("app"), "{message}");
}

/// 測るたびに変わる値を除く。
fn without_usage(status: &Value) -> Value {
    let mut status = status.clone();
    for key in ["cpuPercent", "memoryBytes", "uptimeSeconds"] {
        let removed = status.as_object_mut().unwrap().remove(key);
        assert!(removed.is_some(), "{key}: {status}");
    }
    status
}

#[test]
fn reports_cpu_memory_and_uptime_of_running_java() {
    let sandbox = Sandbox::new("usage");
    sandbox.register(&[("app", &["busy"]), ("other", &[])]);
    let stopped = sandbox.json(&["status", "app"]);
    for key in ["cpuPercent", "memoryBytes", "uptimeSeconds"] {
        assert_eq!(stopped[key], Value::Null, "{key}");
    }

    let pid = sandbox.json(&["start", "app"])["pid"].clone();
    // 最初の問い合わせから値が出る。
    let status = sandbox.json(&["status", "app"]);
    let one_thread = 100.0 / overview(&sandbox)["logicalProcessors"].as_f64().unwrap();
    let cpu = |value: &Value| value["cpuPercent"].as_f64().unwrap();
    // ほかのテストとCPUを取り合うので、下限は緩くする。
    let busy = |value: &Value| (one_thread * 0.2..=100.0).contains(&cpu(value));
    assert!(busy(&status), "{status}");
    assert!(status["memoryBytes"].as_u64().unwrap() > 10 * 1024 * 1024);
    // 起動を2秒見守った後なので、少なくとも1秒はたっている。
    assert!((1..60).contains(&status["uptimeSeconds"].as_u64().unwrap()));

    // 続けて求めても、短すぎる間隔で計算しない。
    for _ in 0..3 {
        let list = sandbox.json(&["list"]);
        let processes = list["processes"].as_array().unwrap();
        let found = processes.iter().find(|p| p["pid"] == pid).unwrap();
        assert!(busy(found), "{found}");
        assert!(found["memoryBytes"].is_u64() && found["uptimeSeconds"].is_u64());
    }
    let listed = overview(&sandbox);
    assert!(busy(&listed["apps"][0]), "{listed}");
    assert_eq!(listed["apps"][1]["cpuPercent"], Value::Null);

    sandbox.json(&["start", "other"]);
    wait_until(|| (cpu(&sandbox.json(&["status", "other"])) < one_thread * 0.2).then_some(()));
    let text = sandbox.run(&["status", "app"]);
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("CPU ") && text.contains("稼働"), "{text}");
}

fn overview(sandbox: &Sandbox) -> Value {
    let client = java_manager_core::client::Client::new(sandbox.pipe.as_str());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    serde_json::to_value(runtime.block_on(client.overview()).unwrap()).unwrap()
}

#[test]
fn settings_round_trip_with_dpapi_and_do_not_stop_a_deleted_app() {
    let sandbox = Sandbox::new("settings");
    sandbox.register(&[("app", &[])]);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let config_file = sandbox.home.join("apps.json");
    let original = fs::read_to_string(&config_file).unwrap();
    let mut document: Value = serde_json::from_str(&original).unwrap();
    document["$schema"] = json!("apps.schema.json");
    document["apps"][0]["ports"] = json!([port]);
    fs::write(&config_file, document.to_string()).unwrap();
    let pid = sandbox.json(&["ping"])["pid"].clone();
    assert!(pid.is_number());

    let client = Client::new(sandbox.pipe.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let read = |id: &str| {
        runtime
            .block_on(client.app_settings(Some(id.to_owned())))
            .unwrap()
    };
    let save = |draft: &Value| {
        let draft: SaveSettings = serde_json::from_value(draft.clone()).unwrap();
        runtime.block_on(client.save_app_settings(draft))
    };
    let before = serde_json::to_value(read("app")).unwrap();
    let mut config = before["config"].clone();
    config["id"] = json!("other");
    config["args"] = json!(["protected"]);
    let mut draft = json!({
        "revision": before["revision"], "originalId": null, "config": config,
        "protectedEnv": { "JPM_TEST_VALUE": "機密テスト用-8" }, "acceptPortWarnings": false
    });
    let warning = save(&draft).unwrap();
    assert!(!warning.saved);
    assert!(
        warning
            .warnings
            .iter()
            .any(|warning| warning.contains("アプリ「app」"))
    );
    assert!(
        warning
            .warnings
            .iter()
            .any(|warning| warning.contains("PID"))
    );
    assert_eq!(
        serde_json::from_str::<Value>(&fs::read_to_string(&config_file).unwrap()).unwrap(),
        document
    );

    draft["acceptPortWarnings"] = json!(true);
    assert!(save(&draft).unwrap().saved);
    assert_eq!(save(&draft).err().unwrap().code(), "settings_changed");
    let saved = fs::read_to_string(&config_file).unwrap();
    assert!(!saved.contains("機密テスト用-8"));
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["apps"][0], document["apps"][0]);
    assert_eq!(saved["$schema"], document["$schema"]);
    assert_eq!(saved["apps"][1]["name"], saved["apps"][0]["name"]);
    let ciphertext = &saved["apps"][1]["secretEnv"]["JPM_TEST_VALUE"];
    assert!(ciphertext.is_string());
    let stored = serde_json::to_value(read("other")).unwrap();
    assert_eq!(stored["protectedEnv"], json!(["JPM_TEST_VALUE"]));
    assert!(stored["config"].get("secretEnv").is_none());

    let mut change = json!({ "revision": stored["revision"], "originalId": "other", "config": stored["config"],
        "protectedEnv": { "JPM_TEST_VALUE": null }, "acceptPortWarnings": true });
    let mut duplicate = change.clone();
    duplicate["originalId"] = Value::Null;
    duplicate["config"]["id"] = json!("APP");
    assert_eq!(save(&duplicate).err().unwrap().code(), "duplicate_app_id");
    let mut invalid_path = change.clone();
    invalid_path["config"]["workingDirectory"] = json!(sandbox.work().join("missing"));
    assert_eq!(save(&invalid_path).err().unwrap().code(), "config_invalid");
    // 機密の指定だけを外しても、保存済みの値を空にしない。
    let mut exposed = change.clone();
    exposed["protectedEnv"] = json!({});
    exposed["config"]["env"]["jpm_test_value"] = json!("");
    let error = save(&exposed).err().unwrap();
    assert_eq!(error.code(), "config_invalid");
    assert!(error.to_string().contains("JPM_TEST_VALUE"), "{error}");
    change["config"]["name"] = json!("変更後");
    assert!(save(&change).unwrap().saved);
    let updated: Value = serde_json::from_str(&fs::read_to_string(&config_file).unwrap()).unwrap();
    assert_eq!(
        &updated["apps"][1]["secretEnv"]["JPM_TEST_VALUE"],
        ciphertext
    );

    drop(listener);
    let started = sandbox.json(&["start", "other"]);
    assert_eq!(started["name"], "変更後");
    assert_eq!(sandbox.wait_ready(), "hello world|test|");
    let current = read("other");
    assert!(
        runtime
            .block_on(client.delete_app_settings("other".to_owned(), current.revision))
            .unwrap()
            .deleted
    );
    let overview = sandbox.json(&["list", "--all"]);
    let active = overview["apps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "other")
        .unwrap();
    assert_eq!(active["registered"], false);
    assert_eq!(active["pid"], started["pid"]);
    assert_eq!(sandbox.json(&["stop", "other"])["state"], "stopped");
    assert_eq!(
        sandbox.json(&["list", "--all"])["apps"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn manages_git_worktrees_detects_port_conflicts_and_orphaned_processes() {
    let sandbox = Sandbox::new("worktrees");
    let main_repo = sandbox.home.join("demo-repo");
    let feature_wt = sandbox.home.join("demo-repo-feature");
    fs::create_dir_all(&main_repo).unwrap();

    let run_git = |dir: &Path, args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("gitコマンドが必要です");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
    };

    run_git(&main_repo, &["init", "-b", "main"]);
    run_git(&main_repo, &["config", "user.email", "test@example.com"]);
    run_git(&main_repo, &["config", "user.name", "Test"]);
    fs::write(main_repo.join("App.java"), APP).unwrap();
    run_git(&main_repo, &["add", "App.java"]);
    run_git(&main_repo, &["commit", "-m", "initial"]);
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "feature/wt",
            feature_wt.to_str().unwrap(),
        ],
    );

    for dir in [&main_repo, &feature_wt] {
        let status = Command::new(jdk().join("bin/javac"))
            .args(["-encoding", "UTF-8", "App.java"])
            .current_dir(dir)
            .status()
            .unwrap();
        assert!(status.success());
    }

    // 競合テスト用の空きポートを2つ確保する。
    let main_port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let feature_port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };

    let config = json!({
        "apps": [
            {
                "id": "wt-main",
                "name": "Demo API",
                "jdk": jdk(),
                "classpath": ["."],
                "mainClass": "App",
                "args": ["listen", main_port.to_string()],
                "workingDirectory": main_repo,
                "ports": [main_port],
                "git": {
                    "repository": "demo-repo",
                    "worktreePath": main_repo,
                    "branch": "main"
                }
            },
            {
                "id": "wt-feature",
                "name": "Demo API",
                "jdk": jdk(),
                "classpath": ["."],
                "mainClass": "App",
                "args": ["listen", feature_port.to_string()],
                "workingDirectory": feature_wt,
                "ports": [feature_port]
            },
            {
                "id": "wt-conflict",
                "name": "Demo Conflict",
                "jdk": jdk(),
                "classpath": ["."],
                "mainClass": "App",
                "args": ["quiet"],
                "workingDirectory": feature_wt,
                "ports": [main_port]
            }
        ]
    });
    fs::write(sandbox.home.join("apps.json"), config.to_string()).unwrap();

    // 1. 複数ワークツリーから独立起動し、所属ワークツリーと作業ディレクトリを確認する。
    let main_started = sandbox.json(&["start", "wt-main"]);
    assert_eq!(main_started["state"], "running");
    assert_eq!(main_started["git"]["repository"], "demo-repo");
    assert_eq!(main_started["git"]["branch"], "main");
    assert_eq!(main_started["orphanedWorktree"], false);
    assert!(
        main_started["workingDirectory"]
            .as_str()
            .unwrap()
            .ends_with("demo-repo")
    );

    let feature_started = sandbox.json(&["start", "wt-feature"]);
    assert_eq!(feature_started["state"], "running");
    assert_eq!(feature_started["git"]["repository"], "demo-repo");
    assert_eq!(feature_started["git"]["branch"], "feature/wt");
    assert_eq!(feature_started["git"]["linkedWorktree"], true);
    assert_ne!(main_started["pid"], feature_started["pid"]);

    // 2. 起動前のポート重複検出と一覧での警告、および --allow-port-conflict での起動を確認する。
    let overview_before = sandbox.json(&["list", "--all"]);
    let conflict_entry = overview_before["apps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|app| app["id"] == "wt-conflict")
        .unwrap();
    assert!(
        conflict_entry["portWarnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning.as_str().unwrap().contains("wt-main"))
    );

    let conflict_error = sandbox.error(&["start", "wt-conflict"], "port_conflict");
    assert!(conflict_error.contains("wt-main"));
    assert!(conflict_error.contains("demo-repo @ main"));

    let forced_start = sandbox.json(&["start", "wt-conflict", "--allow-port-conflict"]);
    assert_eq!(forced_start["state"], "running");
    assert_eq!(sandbox.json(&["stop", "wt-conflict"])["state"], "stopped");

    // 3. wt-main を停止しても別ワークツリー（wt-feature）を誤停止しない。
    assert_eq!(sandbox.json(&["stop", "wt-main"])["state"], "stopped");
    let feature_still_running = sandbox.json(&["status", "wt-feature"]);
    assert_eq!(feature_still_running["state"], "running");
    assert_eq!(feature_still_running["pid"], feature_started["pid"]);

    // 4. ワークツリーを削除すると残存プロセスとして検出され、そのまま停止できる。
    // Windowsでは実行中の作業フォルダ自体はロックされることがあるため、.git の削除と worktree prune で削除済み状態を再現する。
    let _ = Command::new("git")
        .args([
            "worktree",
            "remove",
            "--force",
            feature_wt.to_str().unwrap(),
        ])
        .current_dir(&main_repo)
        .output();
    let _ = fs::remove_file(feature_wt.join(".git"));
    let _ = Command::new("git")
        .args(["worktree", "prune"])
        .current_dir(&main_repo)
        .output();

    let orphaned = sandbox.json(&["status", "wt-feature"]);
    assert_eq!(orphaned["state"], "running");
    assert_eq!(orphaned["orphanedWorktree"], true);
    assert_eq!(orphaned["git"]["missing"], true);

    let overview_orphaned = sandbox.json(&["list", "--all"]);
    let orphaned_entry = overview_orphaned["apps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|app| app["id"] == "wt-feature")
        .unwrap();
    assert_eq!(orphaned_entry["orphanedWorktree"], true);

    assert_eq!(sandbox.json(&["stop", "wt-feature"])["state"], "stopped");
}

#[test]
fn overview_covers_registered_and_external() {
    let sandbox = Sandbox::new("overview");
    sandbox.register(&[("other", &[]), ("app", &[])]);
    let file = sandbox.home.join("apps.json");
    let mut config: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    let apps = config["apps"].as_array_mut().unwrap();
    apps.push(json!({ "id": "typo", "name": "誤字", "jra": "x.jar" }));
    apps.push(json!({ "name": "idなし" }));
    fs::write(&file, config.to_string()).unwrap();

    let pid = sandbox.json(&["start", "app"])["pid"].clone();
    sandbox.wait_ready();
    let child = Command::new(jdk().join("bin/java"))
        .args(["-cp", ".", "App", "outside"])
        .current_dir(sandbox.work())
        .spawn()
        .unwrap();
    let external = External(child);
    let seen = wait_until(|| {
        let seen = overview(&sandbox);
        let processes = seen["external"].as_array().unwrap();
        let found = processes.iter().any(|p| p["pid"] == external.0.id());
        found.then_some(seen)
    });

    let apps = seen["apps"].as_array().unwrap();
    let cli = sandbox.json(&["list", "--all"]);
    let settled = |list: &Value| -> Vec<Value> {
        let apps = list["apps"].as_array().unwrap();
        apps.iter().map(without_usage).collect()
    };
    assert_eq!(settled(&cli), settled(&seen));
    assert_eq!(cli["configError"], seen["configError"]);
    assert!(
        cli["external"]
            .as_array()
            .unwrap()
            .iter()
            .any(|process| process["pid"] == external.0.id())
    );
    let empty_log = sandbox.json(&["logs", "other"]);
    assert_eq!(empty_log["runId"], Value::Null);
    assert_eq!(empty_log["stdout"]["lines"], json!([]));
    sandbox.error(&["logs", "missing"], "app_not_found");
    let ids: Vec<_> = apps.iter().map(|app| app["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["other", "app", "typo"], "登録した順");
    assert_eq!(apps[0]["state"], "stopped");
    assert_eq!(apps[0]["ports"], json!([]));
    assert_eq!(apps[0]["configError"], Value::Null);
    assert_eq!(apps[1]["state"], "running");
    assert_eq!(apps[1]["pid"], pid);
    assert_eq!(
        Path::new(apps[1]["workingDirectory"].as_str().unwrap()),
        sandbox.work()
    );
    assert_eq!(apps[2]["name"], "誤字");
    assert!(apps[2]["configError"].as_str().unwrap().contains("jra"));
    assert!(seen["configError"].as_str().unwrap().contains("id"));
    assert_eq!(seen["appsFile"].as_str().unwrap(), file.to_str().unwrap());
    // 管理対象は、そのほかのJavaには出さない。
    let processes = seen["external"].as_array().unwrap();
    assert!(processes.iter().all(|p| p["pid"] != pid));

    // ファイル全体が読めなくても、動いているアプリは見えて止められる。
    fs::write(&file, "{ broken").unwrap();
    let seen = overview(&sandbox);
    assert!(seen["configError"].as_str().unwrap().contains("apps.json"));
    let apps = seen["apps"].as_array().unwrap();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0]["pid"], pid);
    sandbox.json(&["stop", "app"]);
}

struct External(Child);

impl Drop for External {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn external_java_needs_confirmation() {
    let sandbox = Sandbox::new("external");
    sandbox.register(&[("app", &[])]);
    let child = Command::new(jdk().join("bin/java"))
        .args(["-cp", ".", "App"])
        .current_dir(sandbox.work())
        .spawn()
        .unwrap();
    let mut external = External(child);
    sandbox.wait_ready();
    let pid = external.0.id().to_string();

    let message = sandbox.error(&["stop", "--pid", &pid], "confirmation_required");
    assert!(
        message.contains(&pid) && message.contains("--yes"),
        "{message}"
    );
    assert!(external.0.try_wait().unwrap().is_none());

    let own = std::process::id().to_string();
    sandbox.error(&["stop", "--pid", &own, "--yes"], "process_not_found");

    // 確認した後にPIDが使い回されていたら、別のプロセスなので止めない。
    let client = Client::new(sandbox.pipe.as_str());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let process = runtime.block_on(client.list()).unwrap().processes;
    let process = process
        .into_iter()
        .find(|process| process.pid == external.0.id())
        .unwrap();
    let earlier = process.started_at.unwrap() - chrono::Duration::seconds(5);
    let error = runtime
        .block_on(client.stop_external(process.pid, earlier))
        .unwrap_err();
    assert_eq!(error.code(), "process_not_found");
    assert!(external.0.try_wait().unwrap().is_none());

    // 画面を閉じている間の更新では、登録したアプリだけを調べる。
    let states = runtime.block_on(client.app_states()).unwrap();
    assert!(states.external.is_empty());
    assert_eq!(states.apps[0].status.id, "app");

    let stopped = sandbox.json(&["stop", "--pid", &pid, "--yes"]);
    assert_eq!(stopped["stopped"], true);
    assert!(external.0.try_wait().unwrap().is_some());

    // 管理対象は、アプリIDで止めるよう促す。
    let managed = sandbox.json(&["start", "app"])["pid"].to_string();
    let message = sandbox.error(&["stop", "--pid", &managed, "--yes"], "managed_process");
    assert!(message.contains("stop app"), "{message}");
}
