//! 本物のJavaを起動して検出を確かめる。JDK 11以降の `java` が `JAVA_HOME` かPATHに必要。

use std::{
    env, fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Once,
    thread::sleep,
    time::{Duration, Instant, SystemTime},
};

use serde_json::Value;

const PROBE: &str = r#"
import java.net.*;
public class Probe {
    public static void main(String[] args) throws Exception {
        var socket = new ServerSocket(0, 1, InetAddress.getLoopbackAddress());
        System.out.println(socket.getLocalPort());
        Thread.sleep(120_000);
    }
}
"#;

struct Sandbox {
    pipe: String,
    directory: PathBuf,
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
        let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("list {name}"));
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("Probe.java"), PROBE).unwrap();
        Self {
            pipe: format!(
                r"\\.\pipe\java-manager-list-test-{}-{name}",
                std::process::id()
            ),
            directory,
        }
    }

    fn cli(&self, args: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_java-manager"))
            .args(args)
            .env("JAVA_MANAGER_PIPE", &self.pipe)
            .env("JAVA_MANAGER_HOME", &self.directory)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn find(&self, pid: u32) -> Option<Value> {
        let list: Value = serde_json::from_str(&self.cli(&["list", "--json"])).unwrap();
        assert!(list["unreadableCount"].is_u64());
        let processes = list["processes"].as_array().unwrap();
        processes.iter().find(|p| p["pid"] == pid).cloned()
    }

    /// Javaを起動し、待ち受けを始めるまで待つ。
    fn start_java(&self, options: &[&str], args: &[&str]) -> (Running, u16) {
        let mut child = Command::new(java())
            .args(options)
            .arg("Probe.java")
            .args(args)
            .current_dir(&self.directory)
            .stdout(Stdio::piped())
            .spawn()
            .expect("テストにはJDK 11以降のjavaが必要");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        (Running(child), line.trim().parse().unwrap())
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = Command::new(env!("CARGO_BIN_EXE_java-manager"))
            .args(["daemon", "stop"])
            .env("JAVA_MANAGER_PIPE", &self.pipe)
            .env("JAVA_MANAGER_HOME", &self.directory)
            .output();
    }
}

struct Running(Child);

impl Running {
    fn pid(&self) -> u32 {
        self.0.id()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn java() -> PathBuf {
    env::var_os("JAVA_HOME").map_or_else(
        || "java".into(),
        |home| Path::new(&home).join("bin").join("java.exe"),
    )
}

#[test]
fn reports_details_of_external_java() {
    let sandbox = Sandbox::new("details");
    let (java, port) = sandbox.start_java(
        &["-Xmx64m", "-Ddb.password=hunter2"],
        &["arg two", "--token", "hunter3", "line\nbreak"],
    );
    let found = sandbox.find(java.pid()).expect("検出されること");

    assert_eq!(found["name"], "java.exe");
    assert!(
        found["executable"]
            .as_str()
            .unwrap()
            .ends_with(r"\bin\java.exe")
    );
    let command = found["command"].as_str().unwrap();
    assert!(
        command.contains(r#"-Xmx64m -Ddb.password=*** Probe.java "arg two" --token ***"#),
        "{command}"
    );
    assert!(!command.contains("hunter"));
    assert_eq!(
        found["workingDirectory"].as_str().unwrap().to_lowercase(),
        sandbox
            .directory
            .to_str()
            .unwrap()
            .replace('/', r"\")
            .to_lowercase()
    );
    assert_eq!(found["ports"], serde_json::json!([port]));
    assert_eq!(found["managed"], false);
    let version = found["javaVersion"].as_str().unwrap();
    assert!(version.split('.').next().unwrap().parse::<u32>().unwrap() >= 11);
    let started = found["startedAt"].as_str().unwrap();
    let now = chrono::DateTime::<chrono::Utc>::from(SystemTime::now());
    let age = now - started.parse::<chrono::DateTime<chrono::Utc>>().unwrap();
    assert!((-1..60).contains(&age.num_seconds()), "{started}");

    let text = sandbox.cli(&["list"]);
    let row = text
        .lines()
        .find(|line| line.starts_with(&java.pid().to_string()))
        .unwrap();
    assert!(
        row.contains("java.exe") && row.contains(&port.to_string()),
        "{row}"
    );
    assert!(row.contains("外部起動"), "{row}");
    assert!(!text.contains("hunter"));
    // 引数の改行で表示を崩さない。
    assert!(
        !text.lines().any(|line| line.starts_with("break")),
        "{text}"
    );
}

#[test]
fn finds_java_hidden_from_jps() {
    let sandbox = Sandbox::new("hidden");
    let (java, _) = sandbox.start_java(&["-XX:-UsePerfData"], &[]);
    assert!(sandbox.find(java.pid()).is_some());
}

#[test]
fn exited_java_disappears() {
    let sandbox = Sandbox::new("exit");
    let (java, _) = sandbox.start_java(&[], &[]);
    let pid = java.pid();
    assert!(sandbox.find(pid).is_some());
    drop(java);
    assert!(sandbox.find(pid).is_none());
}

#[test]
fn ignores_other_program_named_java() {
    let sandbox = Sandbox::new("impostor");
    // 待ち続けるだけのプログラムとして、常駐プロセスを別名で使う。
    let daemon = Path::new(env!("CARGO_BIN_EXE_java-manager")).with_file_name("java-managerd.exe");
    let impostor = sandbox.directory.join("java.exe");
    fs::copy(daemon, &impostor).unwrap();
    let child = Command::new(impostor)
        .env("JAVA_MANAGER_PIPE", format!("{}-impostor", sandbox.pipe))
        .spawn()
        .unwrap();
    let mut running = Running(child);
    sleep(Duration::from_millis(500));
    assert!(
        running.0.try_wait().unwrap().is_none(),
        "動き続けていること"
    );
    assert!(sandbox.find(running.pid()).is_none());
}

#[test]
fn finds_program_embedding_java() {
    let sandbox = Sandbox::new("embedded");
    let (java, _) = sandbox.start_java(&[], &[]);
    let executable = sandbox.find(java.pid()).unwrap()["executable"].clone();
    let jshell = Path::new(executable.as_str().unwrap()).with_file_name("jshell.exe");
    let child = Command::new(jshell)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let running = Running(child);
    let deadline = Instant::now() + Duration::from_secs(20);
    let found = loop {
        if let Some(found) = sandbox.find(running.pid()) {
            break found;
        }
        assert!(Instant::now() < deadline, "検出されること");
        sleep(Duration::from_millis(200));
    };
    assert_eq!(found["name"], "jshell.exe");
}
