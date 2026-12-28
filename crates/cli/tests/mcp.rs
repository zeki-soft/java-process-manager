//! 本物の `java-manager mcp` と本物の Java を使った stdio MCP 結合テスト。

use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::Once,
};

use serde_json::{Value, json};

const APP: &str = r#"
public class McpApp {
    public static void main(String[] args) throws Exception {
        System.out.println("mcp-stdout-hello");
        System.err.println("mcp-stderr-hello");
        System.out.flush();
        System.err.flush();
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
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 6);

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

    mcp.close();
}
