//! 実行中のJavaプロセスの検出。Windowsの情報だけを読み、対象のプロセスには触れない。

mod import;
mod mask;
mod windows;
pub use import::{ImportError, Imported, import};
pub(crate) use windows::{Listener, listeners, listening_ports};

use std::{collections::HashMap, io, path::Path};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::git::{self, GitInfo};
use windows::Jvm;

/// 実行中のJavaプロセス。取得できなかった項目は `None`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaProcess {
    pub pid: u32,
    pub name: String,
    pub executable: Option<String>,
    /// 秘密情報を伏せた起動コマンド。
    pub command: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    /// 起動からの秒数。
    pub uptime_seconds: Option<u64>,
    /// PC全体を100%としたCPU使用率。
    pub cpu_percent: Option<f64>,
    /// 使っている物理メモリ（ワーキングセット）。
    pub memory_bytes: Option<u64>,
    pub java_version: Option<String>,
    pub working_directory: Option<String>,
    /// 待ち受け中のTCPポート。
    pub ports: Option<Vec<u16>>,
    /// この管理ツールから起動したものか。
    pub managed: bool,
    /// 管理対象のアプリID。
    pub app_id: Option<String>,
    /// MCP等で付けた任意の表示名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// 作業フォルダから検出したGitワークツリー情報。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitInfo>,
    /// 取得した作業フォルダが既に削除されているか。
    #[serde(default)]
    pub working_directory_missing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessList {
    pub processes: Vec<JavaProcess>,
    /// 権限不足などで、Javaかどうか判別できなかったプロセスの数。
    pub unreadable_count: usize,
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Java,
    Other,
    Unknown,
}

/// 名前だけの判定は、中を読めない場合に限る。Oracleの中継用 `java.exe` のように、
/// 名前が同じでもJava本体ではないものがあるため。
fn classify(name: &str, jvm: &Jvm) -> Kind {
    match jvm {
        Jvm::Loaded(_) => Kind::Java,
        Jvm::NotLoaded => Kind::Other,
        Jvm::Unreadable if is_java_name(name) => Kind::Java,
        Jvm::Unreadable => Kind::Unknown,
    }
}

fn is_java_name(name: &str) -> bool {
    ["java.exe", "javaw.exe"]
        .iter()
        .any(|java| name.eq_ignore_ascii_case(java))
}

/// 名前で判断せざるを得ないものを除き、確かにJavaを実行しているか。
pub(crate) fn is_java(pid: u32) -> bool {
    matches!(windows::find_jvm(pid), Jvm::Loaded(_))
}

/// PIDごとの、待ち受け中のTCPポート。調べられなければ `None`。
pub type ListeningPorts = Option<HashMap<u32, Vec<u16>>>;

/// 現在のJavaプロセスを調べ、PIDの順に返す。Java以外も含む、待ち受け中のポートも返す。
pub fn list() -> io::Result<(ProcessList, ListeningPorts)> {
    let mut system = System::new().map_err(io::Error::other)?;
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());

    let mut unreadable_count = 0;
    let mut found: Vec<(Pid, Jvm)> = Vec::new();
    for (&pid, process) in system.processes() {
        // PID 0はWindowsの待機時間を表すだけで、プロセスではない。
        if pid.as_u32() == 0 {
            continue;
        }
        let jvm = windows::find_jvm(pid.as_u32());
        match classify(&process.name().to_string_lossy(), &jvm) {
            Kind::Java => found.push((pid, jvm)),
            Kind::Other => {}
            Kind::Unknown => unreadable_count += 1,
        }
    }
    found.sort_by_key(|(pid, _)| *pid);

    let pids: Vec<Pid> = found.iter().map(|(pid, _)| *pid).collect();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always)
            .with_cwd(UpdateKind::Always),
    );
    let ports = windows::listening_ports().ok();

    let processes = found
        .into_iter()
        // 調べている間に終了したものは除く。
        .filter_map(|(pid, jvm)| Some((system.process(pid)?, jvm)))
        .map(|(process, jvm)| {
            let pid = process.pid().as_u32();
            let java_version = match &jvm {
                Jvm::Loaded(path) => windows::product_version(path),
                _ => process.exe().and_then(windows::product_version),
            };
            let working_directory = process.cwd().and_then(path_text);
            let (git, working_directory_missing) = match working_directory.as_deref() {
                Some(dir) => {
                    let path = Path::new(dir);
                    if path.exists() {
                        (git::detect(path), false)
                    } else {
                        (None, true)
                    }
                }
                None => (None, false),
            };
            let started_at = match process.start_time() {
                0 => None,
                seconds => DateTime::from_timestamp(seconds as i64, 0),
            };
            JavaProcess {
                pid,
                name: process.name().to_string_lossy().into_owned(),
                executable: process.exe().and_then(path_text),
                command: command_text(process.cmd()),
                started_at,
                uptime_seconds: uptime(started_at),
                cpu_percent: None,
                memory_bytes: None,
                java_version,
                working_directory,
                ports: ports
                    .as_ref()
                    .map(|ports| ports.get(&pid).cloned().unwrap_or_default()),
                managed: false,
                app_id: None,
                display_name: None,
                git,
                working_directory_missing,
            }
        })
        .collect();
    let list = ProcessList {
        processes,
        unreadable_count,
    };
    Ok((list, ports))
}

/// 起動からの秒数。時計を戻されても負にはしない。
pub(crate) fn uptime(started_at: Option<DateTime<Utc>>) -> Option<u64> {
    let elapsed = Utc::now() - started_at?;
    Some(elapsed.num_seconds().max(0).unsigned_abs())
}

/// Windowsは作業フォルダを末尾の `\` 付きで持つため、`C:\` のような最上位以外は取り除く。
/// クラスパスの項目が指すものがあるか。`lib\*` は、フォルダがあるかを見る。
pub(crate) fn classpath_exists(working_directory: &Path, element: &str) -> bool {
    let path = working_directory.join(element);
    if path.file_name().is_some_and(|name| name == "*") {
        path.parent().is_some_and(Path::is_dir)
    } else {
        path.exists()
    }
}

fn path_text(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    let trimmed = match text.strip_suffix('\\') {
        Some(rest) if !rest.ends_with(':') => rest,
        _ => &text,
    };
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn command_text(args: &[std::ffi::OsString]) -> Option<String> {
    let args: Vec<String> = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let quoted: Vec<String> = mask::mask_args(&args)
        .iter()
        .map(|arg| quote(arg))
        .collect();
    (!quoted.is_empty()).then(|| quoted.join(" "))
}

/// 引数の区切りが分かるように、必要なものだけWindowsの規則で引用符を付ける。
fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '"']) {
        return arg.to_owned();
    }
    let mut quoted = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                quoted.push_str(&"\\".repeat(backslashes + 1));
                backslashes = 0;
            }
            _ => backslashes = 0,
        }
        quoted.push(c);
    }
    quoted.push_str(&"\\".repeat(backslashes));
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_by_loaded_jvm_first() {
        let loaded = Jvm::Loaded(r"C:\jdk\bin\server\jvm.dll".into());
        assert_eq!(classify("idea64.exe", &loaded), Kind::Java);
        assert_eq!(classify("java.exe", &Jvm::NotLoaded), Kind::Other);
        assert_eq!(classify("java.exe", &Jvm::Unreadable), Kind::Java);
        assert_eq!(classify("JAVAW.EXE", &Jvm::Unreadable), Kind::Java);
        assert_eq!(classify("lsass.exe", &Jvm::Unreadable), Kind::Unknown);
    }

    #[test]
    fn quotes_only_when_needed() {
        assert_eq!(quote(r"C:\a\b.jar"), r"C:\a\b.jar");
        assert_eq!(quote("arg two"), r#""arg two""#);
        assert_eq!(quote(""), r#""""#);
        assert_eq!(quote(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote(r"C:\my dir\"), r#""C:\my dir\\""#);
    }

    #[test]
    fn trims_trailing_separator_except_root() {
        assert_eq!(path_text(Path::new(r"C:\work\")).unwrap(), r"C:\work");
        assert_eq!(path_text(Path::new(r"C:\")).unwrap(), r"C:\");
        assert_eq!(path_text(Path::new("")), None);
    }

    #[test]
    fn list_does_not_include_this_process() {
        let started = std::time::Instant::now();
        let (list, _) = list().unwrap();
        println!(
            "{} java, {} unreadable, {:?}",
            list.processes.len(),
            list.unreadable_count,
            started.elapsed()
        );
        assert!(list.processes.iter().all(|p| p.pid != std::process::id()));
    }

    #[test]
    fn listening_port_is_attributed_to_its_process() {
        let v4 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let v6 = std::net::TcpListener::bind("[::1]:0").unwrap();
        let ports = windows::listening_ports().unwrap();
        let own = &ports[&std::process::id()];
        assert!(own.contains(&v4.local_addr().unwrap().port()));
        assert!(own.contains(&v6.local_addr().unwrap().port()));
    }
}
