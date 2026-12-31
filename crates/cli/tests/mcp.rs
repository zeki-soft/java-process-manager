//! 本物の `java-manager mcp` と本物の Java を使った stdio MCP 結合テスト。

use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    ptr,
    sync::Once,
    thread,
    time::Duration,
};

use serde_json::{Value, json};
use windows_sys::Win32::{
    System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    },
    UI::WindowsAndMessaging::GetShellWindow,
};

const APP: &str = r#"
public class McpApp {
    public static void main(String[] args) throws Exception {
        System.out.println("mcp-stdout-hello");
        System.err.println("mcp-stderr-hello");
        System.out.flush();
        System.err.flush();
        if (args.length > 0) {
            Thread.sleep(3000);
            new java.net.ServerSocket(Integer.parseInt(args[0]));
        }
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
        let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-{id}"));
        let work = home.join("work");
        // PIDは使い回されるので、前に同じPIDで動いたテストの残りを消す。
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("McpApp.java"), APP).unwrap();
        let status = Command::new(jdk().join("bin/javac"))
            .args(["-encoding", "UTF-8", "McpApp.java"])
            .current_dir(&work)
            .status()
            .unwrap();
        assert!(status.success());

        let config = json!({
            "apps": [
                {
                    "id": "app",
                    "name": "MCPテストアプリ",
                    "jdk": jdk(),
                    "classpath": ["."],
                    "mainClass": "McpApp",
                    "workingDirectory": work
                },
                {
                    "id": "other",
                    "name": "別アプリ",
                    "jdk": jdk(),
                    "classpath": ["."],
                    "mainClass": "McpApp",
                    "workingDirectory": work
                }
            ]
        });
        fs::write(home.join("apps.json"), config.to_string()).unwrap();

        Self {
            pipe: format!(r"\\.\pipe\java-manager-mcp-test-{id}"),
            home,
        }
    }

    fn cli_json(&self, args: &[&str]) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_java-manager"))
            .args(args)
            .arg("--json")
            .env("JAVA_MANAGER_PIPE", &self.pipe)
            .env("JAVA_MANAGER_HOME", &self.home)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "CLI {:?} failed: stdout={} stderr={}",
            args,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn spawn_mcp(&self, extra_args: &[&str], env_allow: Option<&str>) -> McpSession {
        let mut command = Command::new(env!("CARGO_BIN_EXE_java-manager"));
        command
            .arg("mcp")
            .args(extra_args)
            .env("JAVA_MANAGER_PIPE", &self.pipe)
            .env("JAVA_MANAGER_HOME", &self.home)
            .env_remove("JAVA_MANAGER_MCP_ALLOW_APPS")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(allow) = env_allow {
            command.env("JAVA_MANAGER_MCP_ALLOW_APPS", allow);
        }
        let mut child = command.spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        McpSession {
            child,
            stdin,
            stdout,
        }
    }
}

/// 閉じると中のプロセスを終了し、離脱も許さないジョブに入れる。Codexと同じ条件にする。
fn confine(child: &Child) -> OwnedHandle {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: ハンドルは有効で、構造体の大きさを正しく渡す。
    unsafe {
        let job = CreateJobObjectW(ptr::null(), ptr::null());
        assert!(!job.is_null());
        let job = OwnedHandle::from_raw_handle(job);
        let size = size_of_val(&limits) as u32;
        let set = SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size,
        );
        assert_ne!(set, 0);
        assert_ne!(
            AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()),
            0
        );
        job
    }
}

/// MCPクライアントは、終わるときにMCPサーバーの子孫をまとめて止めることがある。
#[test]
fn apps_keep_running_after_the_client_kills_its_mcp_server() {
    // SAFETY: 引数はない。
    if unsafe { GetShellWindow() }.is_null() {
        eprintln!("Windowsのシェルが動いていないため、確かめられません");
        return;
    }
    let sandbox = Sandbox::new("outlive");
    let mut mcp = sandbox.spawn_mcp(&[], None);
    let job = confine(&mcp.child);
    let started = mcp.call_tool(1, "start_java_application", json!({ "appId": "app" }));
    let pid = &started["structuredContent"]["data"]["pid"];
    assert!(pid.is_u64(), "{started}");
    let daemon = sandbox.cli_json(&["daemon", "status"]);
    assert_eq!(daemon["running"], true);

    // Antigravityは親子関係をたどって止め、Codexはジョブを閉じて止める。
    let killed = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &mcp.child.id().to_string()])
        .output()
        .unwrap();
    assert!(killed.status.success(), "{killed:?}");
    drop(job);
    thread::sleep(Duration::from_secs(1));

    assert_eq!(sandbox.cli_json(&["daemon", "status"]), daemon);
    let status = sandbox.cli_json(&["status", "app"]);
    assert_eq!((&status["state"], &status["pid"]), (&json!("running"), pid));
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        for id in ["app", "other"] {
            let _ = Command::new(env!("CARGO_BIN_EXE_java-manager"))
                .args(["stop", id, "--force", "--json"])
                .env("JAVA_MANAGER_PIPE", &self.pipe)
                .env("JAVA_MANAGER_HOME", &self.home)
                .output();
        }
        let _ = Command::new(env!("CARGO_BIN_EXE_java-manager"))
            .args(["daemon", "stop", "--json"])
            .env("JAVA_MANAGER_PIPE", &self.pipe)
            .env("JAVA_MANAGER_HOME", &self.home)
            .output();
    }
}

struct McpSession {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl McpSession {
    fn send(&mut self, value: &Value) {
        writeln!(self.stdin, "{value}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn send_raw(&mut self, raw: &str) {
        writeln!(self.stdin, "{raw}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn recv(&mut self) -> Value {
        let mut line = String::new();
        let bytes = self.stdout.read_line(&mut line).unwrap();
        assert!(bytes > 0, "MCP server closed stdout unexpectedly");
        serde_json::from_str(&line).unwrap()
    }

    fn request(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }));
        let reply = self.recv();
        assert_eq!(reply["jsonrpc"], "2.0");
        assert_eq!(reply["id"], id);
        reply
    }

    fn call_tool(&mut self, id: u64, name: &str, arguments: Value) -> Value {
        let reply = self.request(
            id,
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        );
        assert!(
            reply.get("error").is_none(),
            "unexpected rpc error: {reply}"
        );
        reply["result"].clone()
    }

    fn close(mut self) {
        drop(self.stdin);
        let status = self.child.wait().unwrap();
        assert!(status.success(), "MCP server exited with {status}");
    }
}

fn jdk() -> PathBuf {
    PathBuf::from(env::var_os("JAVA_HOME").expect("テストにはJAVA_HOMEが必要です"))
}

#[test]
fn mcp_end_to_end_lifecycle_matches_cli_and_enforces_stop_confirmation() {
    let sandbox = Sandbox::new("e2e");
    let mut mcp = sandbox.spawn_mcp(&[], None);

    // 1. 初期化・通知・ping・ツール一覧
    let init = mcp.request(
        1,
        "initialize",
        json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "test-client", "version": "1.0.0" }
        }),
    );
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init["result"]["serverInfo"]["name"], "java-process-manager");

    // 通知には応答しない
    mcp.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));

    let ping = mcp.request(2, "ping", json!({}));
    assert_eq!(ping["result"], json!({}));

    let tools = mcp.request(3, "tools/list", json!({}));
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 8);

    // 2. 一覧取得と起動（CLIと状態一致を確認）
    let listed = mcp.call_tool(4, "list_java_processes", json!({}));
    assert_eq!(listed["isError"], false);
    assert_eq!(
        listed["structuredContent"]["data"]["apps"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let started = mcp.call_tool(5, "start_java_application", json!({ "appId": "app" }));
    assert_eq!(started["isError"], false);
    let pid = started["structuredContent"]["data"]["pid"]
        .as_u64()
        .unwrap();
    assert_eq!(started["structuredContent"]["data"]["state"], "running");

    let cli_status = sandbox.cli_json(&["status", "app"]);
    assert_eq!(cli_status["state"], "running");
    assert_eq!(cli_status["pid"], pid);

    let mcp_status = mcp.call_tool(6, "get_java_process_status", json!({ "appId": "app" }));
    assert_eq!(mcp_status["isError"], false);
    assert_eq!(mcp_status["structuredContent"]["data"]["pid"], pid);
    for key in ["cpuPercent", "memoryBytes", "uptimeSeconds"] {
        let value = &mcp_status["structuredContent"]["data"][key];
        assert!(value.is_number(), "{key}: {value}");
    }
    assert_eq!(
        mcp_status["structuredContent"]["data"]["workingDirectory"],
        cli_status["workingDirectory"]
    );

    // 3. ログ取得（untrustedOutput 付き、CLI出力と一致）
    let logs = mcp.call_tool(
        7,
        "get_java_application_logs",
        json!({ "appId": "app", "tail": 50 }),
    );
    assert_eq!(logs["isError"], false);
    assert_eq!(logs["structuredContent"]["data"]["untrustedOutput"], true);
    assert!(
        logs["structuredContent"]["data"]["stdout"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line == "mcp-stdout-hello")
    );
    assert!(
        logs["structuredContent"]["data"]["stderr"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line == "mcp-stderr-hello")
    );

    let searched = mcp.call_tool(
        70,
        "search_java_application_logs",
        json!({ "appId": "app", "query": "MCP-STDERR" }),
    );
    let data = &searched["structuredContent"]["data"];
    assert_eq!(data["runId"], logs["structuredContent"]["data"]["runId"]);
    assert_eq!(data["stdout"]["matchedLines"], 0);
    assert_eq!(data["stderr"]["blocks"][0]["lines"][0], "mcp-stderr-hello");

    // 4. 再起動（PIDが変わり、CLIと一致）
    let restarted = mcp.call_tool(8, "restart_java_application", json!({ "appId": "app" }));
    assert_eq!(restarted["isError"], false);
    let new_pid = restarted["structuredContent"]["data"]["pid"]
        .as_u64()
        .unwrap();
    assert_ne!(new_pid, pid);
    assert_eq!(sandbox.cli_json(&["status", "app"])["pid"], new_pid);

    // 5. 停止は confirm=true 必須（未確認時は停止されない）
    let unconfirmed = mcp.call_tool(
        9,
        "stop_java_application",
        json!({ "appId": "app", "confirm": false }),
    );
    assert_eq!(unconfirmed["isError"], true);
    assert_eq!(
        unconfirmed["structuredContent"]["error"]["code"],
        "confirmation_required"
    );
    assert_eq!(
        unconfirmed["structuredContent"]["error"]["details"]["status"]["pid"],
        new_pid
    );
    assert_eq!(sandbox.cli_json(&["status", "app"])["state"], "running");

    // confirm=true で停止できる
    let stopped = mcp.call_tool(
        10,
        "stop_java_application",
        json!({ "appId": "app", "confirm": true }),
    );
    assert_eq!(stopped["isError"], false);
    assert_eq!(stopped["structuredContent"]["data"]["state"], "stopped");
    assert_eq!(sandbox.cli_json(&["status", "app"])["state"], "stopped");

    // 6. 壊れたJSONや未知ツールでも落ちずにエラーを返す
    mcp.send_raw("{broken-json");
    let parse_err = mcp.recv();
    assert_eq!(parse_err["error"]["code"], -32700);

    let unknown = mcp.request(
        11,
        "tools/call",
        json!({ "name": "no_such_tool", "arguments": {} }),
    );
    assert_eq!(unknown["error"]["code"], -32602);

    mcp.close();
}

#[test]
fn mcp_waits_until_ready_only_when_asked() {
    let sandbox = Sandbox::new("ready");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .unwrap()
        .port();
    let file = sandbox.home.join("apps.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    config["apps"][0]["args"] = json!([port.to_string()]);
    config["apps"][0]["healthCheck"] = json!({ "type": "tcp", "port": port });
    config["apps"][1]["healthCheck"] = json!({ "type": "tcp", "port": port, "timeoutSeconds": 1 });
    fs::write(&file, config.to_string()).unwrap();

    let mut mcp = sandbox.spawn_mcp(&[], None);
    let started = mcp.call_tool(1, "start_java_application", json!({ "appId": "app" }));
    assert_eq!(
        started["structuredContent"]["data"]["readiness"],
        "starting"
    );
    let restarted = mcp.call_tool(
        2,
        "restart_java_application",
        json!({ "appId": "app", "waitUntilReady": true }),
    );
    assert_eq!(restarted["structuredContent"]["data"]["readiness"], "ready");
    let failed = mcp.call_tool(
        3,
        "start_java_application",
        json!({ "appId": "other", "waitUntilReady": true }),
    );
    assert_eq!(failed["isError"], true);
    assert_eq!(
        failed["structuredContent"]["error"]["code"],
        "ready_timeout"
    );
    mcp.close();
}

#[test]
fn mcp_builds_with_the_configured_command_only() {
    let sandbox = Sandbox::new("build");
    let file = sandbox.home.join("apps.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    config["apps"][0]["build"] = json!({ "command": "echo built>built.txt" });
    fs::write(&file, config.to_string()).unwrap();
    let built = sandbox.home.join("work/built.txt");

    let mut mcp = sandbox.spawn_mcp(&[], None);
    let started = mcp.call_tool(1, "start_java_application", json!({ "appId": "app" }));
    assert_eq!(started["structuredContent"]["data"]["state"], "running");
    assert!(!built.exists());
    let listed = mcp.call_tool(2, "list_java_processes", json!({}));
    assert_eq!(
        listed["structuredContent"]["data"]["apps"][0]["canBuild"],
        true
    );
    let restarted = mcp.call_tool(
        3,
        "restart_java_application",
        json!({ "appId": "app", "build": true }),
    );
    assert_eq!(restarted["structuredContent"]["data"]["state"], "running");
    assert!(built.exists());

    let missing = mcp.call_tool(
        4,
        "start_java_application",
        json!({ "appId": "other", "build": true }),
    );
    assert_eq!(
        missing["structuredContent"]["error"]["code"],
        "build_not_configured"
    );
    let injected = mcp.call_tool(
        5,
        "start_java_application",
        json!({ "appId": "other", "build": "echo x" }),
    );
    assert_eq!(
        injected["structuredContent"]["error"]["code"],
        "invalid_arguments"
    );
    mcp.close();
}

#[test]
fn mcp_searches_the_whole_log_of_the_latest_run() {
    let sandbox = Sandbox::new("search");
    let runs = sandbox.home.join("logs/runs/app");
    let (old, new) = (runs.join("0001890000000000"), runs.join("0001890000000001"));
    fs::create_dir_all(&old).unwrap();
    fs::create_dir_all(&new).unwrap();
    fs::write(old.join("stdout.log"), "ERROR previous run\n").unwrap();
    // 末尾の64KBには入らない位置に、エラーを置く。
    let filler = "INFO ok\n".repeat(20_000);
    let early = "INFO boot\nERROR 接続できません\njava.io.IOException: x\n\tat A.a(A.java:1)\n";
    fs::write(new.join("stdout-0000000001.log"), early).unwrap();
    fs::write(new.join("stdout.log"), filler + "WARN slow\n").unwrap();
    fs::write(new.join("stderr.log"), "ERROR on stderr\n").unwrap();

    let mut mcp = sandbox.spawn_mcp(&["--read-only"], Some("app"));
    let mut search = |arguments| {
        mcp.call_tool(1, "search_java_application_logs", arguments)["structuredContent"].clone()
    };
    let found = search(json!({ "appId": "app", "level": "ERROR", "contextLines": 2 }));
    let data = &found["data"];
    assert_eq!(data["untrustedOutput"], true);
    assert_eq!(data["runId"], "0001890000000001");
    assert_eq!(
        data["stdout"],
        json!({
            "matchedLines": 1,
            "truncated": false,
            "blocks": [{
                "startLine": 1,
                "matchLines": [2],
                "lines": early.lines().collect::<Vec<_>>()
            }]
        })
    );
    assert_eq!(data["stderr"]["matchedLines"], 1);

    let warn = search(json!({ "appId": "app", "level": "WARN", "stream": "stdout", "limit": 1 }));
    assert_eq!(warn["data"]["stdout"]["matchedLines"], 2);
    assert_eq!(warn["data"]["stdout"]["truncated"], true);
    assert_eq!(
        warn["data"]["stdout"]["blocks"][0]["matchLines"],
        json!([20_005])
    );
    assert!(warn["data"].get("stderr").is_none());

    for (arguments, code) in [
        (
            json!({ "appId": "other", "level": "ERROR" }),
            "app_not_allowed",
        ),
        (json!({ "appId": "app" }), "invalid_arguments"),
        (
            json!({ "appId": "app", "level": "LOUD" }),
            "invalid_arguments",
        ),
        (
            json!({ "appId": "app", "level": "ERROR", "limit": 0 }),
            "invalid_arguments",
        ),
        (
            json!({ "appId": "app", "query": "(a", "regex": true }),
            "invalid_arguments",
        ),
    ] {
        let denied = search(arguments);
        assert_eq!(denied["error"]["code"], code, "{denied}");
    }
    mcp.close();
}

#[test]
fn mcp_enforces_read_only_and_allow_list_access_control() {
    let sandbox = Sandbox::new("policy");
    let mut mcp = sandbox.spawn_mcp(&["--read-only"], Some("app"));

    let listed = mcp.call_tool(1, "list_java_processes", json!({}));
    assert_eq!(listed["isError"], false);
    let apps = listed["structuredContent"]["data"]["apps"]
        .as_array()
        .unwrap();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0]["id"], "app");

    let denied = mcp.call_tool(2, "get_java_process_status", json!({ "appId": "other" }));
    assert_eq!(denied["isError"], true);
    assert_eq!(
        denied["structuredContent"]["error"]["code"],
        "app_not_allowed"
    );

    let blocked = mcp.call_tool(3, "start_java_application", json!({ "appId": "app" }));
    assert_eq!(blocked["isError"], true);
    assert_eq!(
        blocked["structuredContent"]["error"]["code"],
        "read_only_mode"
    );

    let blocked_name = mcp.call_tool(
        4,
        "set_java_process_name",
        json!({ "pid": std::process::id(), "name": "blocked" }),
    );
    assert_eq!(blocked_name["isError"], true);
    assert_eq!(
        blocked_name["structuredContent"]["error"]["code"],
        "read_only_mode"
    );

    mcp.close();
}

/// 許可していないアプリのことは、警告やエラーの文からも分からないようにする。
#[test]
fn mcp_allow_list_hides_other_apps_in_warnings_and_errors() {
    let sandbox = Sandbox::new("hidden");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let file = sandbox.home.join("apps.json");
    let mut config: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    config["apps"][0]["ports"] = json!([port]);
    config["apps"][1]["ports"] = json!([port]);
    config["apps"][1]["id"] = json!("private-app");
    fs::write(&file, config.to_string()).unwrap();
    // このプロセスが使用中なので、PIDも警告に出る。
    let pid = format!("PID {}", std::process::id());

    let mut open = sandbox.spawn_mcp(&[], None);
    let listed = open
        .call_tool(1, "list_java_processes", json!({}))
        .to_string();
    assert!(listed.contains("private-app") && listed.contains(&pid));
    open.close();

    let mut mcp = sandbox.spawn_mcp(&["--allow-app", "app"], None);
    let listed = mcp.call_tool(1, "list_java_processes", json!({}));
    let app = &listed["structuredContent"]["data"]["apps"][0];
    assert_eq!(app["portWarnings"].as_array().unwrap().len(), 1, "{app}");
    let started = mcp.call_tool(2, "start_java_application", json!({ "appId": "app" }));
    let missing = mcp.call_tool(3, "get_java_process_status", json!({ "appId": "APP" }));
    let code = |result: &Value| result["structuredContent"]["error"]["code"].clone();
    assert_eq!(code(&started), "port_conflict");
    assert_eq!(code(&missing), "app_not_found");
    for result in [listed, started, missing] {
        let text = result.to_string();
        assert!(!text.contains("private-app"), "{text}");
        assert!(!text.contains(&pid), "{text}");
    }
    mcp.close();
}

#[test]
fn mcp_sets_updates_clears_and_prunes_custom_process_names() {
    let sandbox = Sandbox::new("process-name");
    let work = sandbox.home.join("work");
    let external = Command::new(jdk().join("bin/java"))
        .args(["-cp", ".", "McpApp"])
        .current_dir(&work)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    struct KillOnDrop(Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let ext_pid = external.id();
    // 外部JavaのJVMが読み込まれてlistに現れるまで待つ。
    let mut guard = KillOnDrop(external);
    let mut found = false;
    for _ in 0..50 {
        let list = sandbox.cli_json(&["list"]);
        if list["processes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["pid"] == ext_pid)
        {
            found = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(found, "外部Javaプロセスが一覧に現れませんでした");

    let mut mcp = sandbox.spawn_mcp(&[], None);

    // 1. 外部Javaへ任意の名前を設定し、MCP・CLIの両方で一致して表示されることを確認する。
    let set = mcp.call_tool(
        1,
        "set_java_process_name",
        json!({ "pid": ext_pid, "name": "受注API (Spring Boot)" }),
    );
    assert_eq!(set["isError"], false, "unexpected error: {set}");
    assert_eq!(
        set["structuredContent"]["data"]["displayName"],
        "受注API (Spring Boot)"
    );
    assert_eq!(set["structuredContent"]["data"]["managed"], false);

    let mcp_all = mcp.call_tool(2, "list_java_processes", json!({ "includeStopped": true }));
    let mcp_ext = mcp_all["structuredContent"]["data"]["external"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["pid"] == ext_pid)
        .unwrap();
    assert_eq!(mcp_ext["displayName"], "受注API (Spring Boot)");

    let cli_list = sandbox.cli_json(&["list"]);
    let cli_proc = cli_list["processes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["pid"] == ext_pid)
        .unwrap();
    assert_eq!(cli_proc["displayName"], "受注API (Spring Boot)");

    // 2. 常駐プロセスを再起動しても、動き続けているプロセスの名前が引き継がれる。
    sandbox.cli_json(&["daemon", "stop"]);
    let cli_all_after = sandbox.cli_json(&["list", "--all"]);
    let cli_ext_after = cli_all_after["external"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["pid"] == ext_pid)
        .unwrap();
    assert_eq!(cli_ext_after["displayName"], "受注API (Spring Boot)");

    // 3. 変更・不正入力拒否・解除を確認する。
    let updated = mcp.call_tool(
        3,
        "set_java_process_name",
        json!({ "pid": ext_pid, "name": "受注API v2" }),
    );
    assert_eq!(updated["isError"], false);
    assert_eq!(
        updated["structuredContent"]["data"]["displayName"],
        "受注API v2"
    );

    let invalid = mcp.call_tool(
        4,
        "set_java_process_name",
        json!({ "pid": ext_pid, "name": "bad\nname" }),
    );
    assert_eq!(invalid["isError"], true);
    assert_eq!(
        invalid["structuredContent"]["error"]["code"],
        "invalid_arguments"
    );

    let cleared = mcp.call_tool(
        5,
        "set_java_process_name",
        json!({ "pid": ext_pid, "name": null }),
    );
    assert_eq!(cleared["isError"], false);
    assert_eq!(
        cleared["structuredContent"]["data"]["displayName"],
        Value::Null
    );
    let cli_cleared = sandbox.cli_json(&["list"]);
    let proc_cleared = cli_cleared["processes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["pid"] == ext_pid)
        .unwrap();
    assert!(proc_cleared.get("displayName").is_none());

    // 4. 許可リスト指定時は外部PIDへの名付けを拒否する。
    let mut restricted = sandbox.spawn_mcp(&[], Some("app"));
    let denied = restricted.call_tool(
        1,
        "set_java_process_name",
        json!({ "pid": ext_pid, "name": "denied" }),
    );
    assert_eq!(denied["isError"], true);
    assert_eq!(
        denied["structuredContent"]["error"]["code"],
        "app_not_allowed"
    );
    restricted.close();

    // 5. 名前を再設定してから外部Javaを終了すると、ラベルが自動で整理される。
    let re_set = mcp.call_tool(
        6,
        "set_java_process_name",
        json!({ "pid": ext_pid, "name": "終了確認用" }),
    );
    assert_eq!(re_set["isError"], false);

    let _ = guard.0.kill();
    let _ = guard.0.wait();
    let _ = sandbox.cli_json(&["list"]);
    let labels_json: Value =
        serde_json::from_str(&fs::read_to_string(sandbox.home.join("process-names.json")).unwrap())
            .unwrap();
    assert!(
        labels_json.as_object().unwrap().is_empty(),
        "終了したプロセスのラベルが整理されていません: {labels_json}"
    );

    // Java以外（このテストプロセス自身）への名付けは拒否する。
    let non_java = mcp.call_tool(
        7,
        "set_java_process_name",
        json!({ "pid": std::process::id(), "name": "not-java" }),
    );
    assert_eq!(non_java["isError"], true);
    assert_eq!(
        non_java["structuredContent"]["error"]["code"],
        "process_not_found"
    );

    mcp.close();
}
