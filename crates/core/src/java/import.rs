//! 外部起動のJavaの起動コマンドを、アプリ登録の項目に分ける。

use std::{fmt, path::Path};

use chrono::{DateTime, Utc};
use serde::Serialize;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use super::{classpath_exists, is_java_name, mask, path_text, windows::listening_ports};

/// Windowsがこれ以上の番号を自動で割り当てる。
const FIRST_DYNAMIC_PORT: u16 = 49152;

/// 値を次の引数で受け取る、`java` のオプション。
const VALUE_OPTIONS: [&str; 13] = [
    "--module-path",
    "-p",
    "--upgrade-module-path",
    "--add-modules",
    "--limit-modules",
    "--add-exports",
    "--add-opens",
    "--add-reads",
    "--patch-module",
    "--enable-native-access",
    "--describe-module",
    "-d",
    "--source",
];

/// 登録の初期値。秘密らしい値は伏せてある。
#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub jdk: Option<String>,
    pub working_directory: Option<String>,
    pub jar: Option<String>,
    pub classpath: Vec<String>,
    pub main_class: Option<String>,
    pub jvm_options: Vec<String>,
    pub args: Vec<String>,
    pub ports: Vec<u16>,
    /// 値を伏せた引数。
    pub masked: Vec<String>,
    /// IDEやデバッガーのためのもので、除いた引数。
    pub removed: Vec<String>,
    /// 実在しないので除いた、クラスパスの項目。
    pub missing_classpath: Vec<String>,
    /// 中身を取り込めない引数ファイル。
    pub argument_files: Vec<String>,
    /// 登録では使えない、モジュールでの起動。
    pub module: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ImportError {
    /// 確認したプロセスがもうない。
    Gone,
    /// `java.exe` ではない。
    NotJava,
    /// 起動コマンドを読めない。
    Unreadable,
}

impl fmt::Display for ImportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Gone => "確認したJavaプロセスはもうありません",
            Self::NotJava => "java.exe か javaw.exe で起動したものだけを登録できます",
            Self::Unreadable => "起動コマンドを読めません。別の権限で動いている可能性があります",
        })
    }
}

impl std::error::Error for ImportError {}

/// 起動時刻は、一覧で確認した相手と同じかの照合に使う。
pub fn import(pid: u32, started_at: DateTime<Utc>) -> Result<Imported, ImportError> {
    let target = Pid::from_u32(pid);
    let mut system = System::new().map_err(|_| ImportError::Unreadable)?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[target]),
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always)
            .with_cwd(UpdateKind::Always),
    );
    let process = system.process(target).ok_or(ImportError::Gone)?;
    if i64::try_from(process.start_time()) != Ok(started_at.timestamp()) {
        return Err(ImportError::Gone);
    }
    if !is_java_name(&process.name().to_string_lossy()) {
        return Err(ImportError::NotJava);
    }
    let args: Vec<String> = process
        .cmd()
        .iter()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if process.cmd().is_empty() {
        return Err(ImportError::Unreadable);
    }
    let mut result = parse(&args);
    result.jdk = process.exe().and_then(java_home);
    result.working_directory = process.cwd().and_then(path_text);
    if let Some(folder) = process.cwd() {
        drop_missing_classpath(&mut result, folder);
    }
    let debug_ports: Vec<u16> = result
        .removed
        .iter()
        .filter_map(|arg| debug_port(arg))
        .collect();
    let ports = listening_ports().unwrap_or_default();
    result.ports = ports
        .get(&pid)
        .into_iter()
        .flatten()
        .copied()
        .filter(|port| *port < FIRST_DYNAMIC_PORT && !debug_ports.contains(port))
        .collect();
    Ok(result)
}

/// Javaは実在しない項目を無視して動くが、登録では誤りになる。
fn drop_missing_classpath(result: &mut Imported, folder: &Path) {
    let (found, missing) = std::mem::take(&mut result.classpath)
        .into_iter()
        .partition(|item| item.contains(mask::MASK) || classpath_exists(folder, item));
    result.classpath = found;
    result.missing_classpath = missing;
}

fn java_home(exe: &Path) -> Option<String> {
    let bin = exe.parent()?;
    if !bin.file_name()?.eq_ignore_ascii_case("bin") {
        return None;
    }
    let home = bin.parent()?;
    // Java 8までのJDKは、内側にJREを持つ。
    let outer = home
        .file_name()
        .filter(|name| name.eq_ignore_ascii_case("jre"))
        .and_then(|_| home.parent())
        .filter(|outer| outer.join("bin").join("java.exe").is_file());
    path_text(outer.unwrap_or(home))
}

/// `java` コマンドと同じ規則で分ける。最初のオプションでない引数が、jarかメインクラスになる。
fn parse(args: &[String]) -> Imported {
    let safe = mask::mask_args(args);
    let mut result = Imported {
        masked: masked(args, &safe),
        ..Imported::default()
    };
    let mut jar = false;
    let mut classpath = None;
    let mut rest = safe.into_iter();
    while let Some(arg) = rest.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        match name {
            "-jar" => jar = true,
            "-cp" | "-classpath" | "--class-path" => classpath = inline.or_else(|| rest.next()),
            "-m" | "--module" => {
                result.module = inline.or_else(|| rest.next());
                result.args = rest.collect();
                break;
            }
            _ if is_ide_option(&arg) => result.removed.push(arg),
            _ if arg.starts_with('@') && !arg.starts_with("@@") => result.argument_files.push(arg),
            _ if VALUE_OPTIONS.contains(&name) && inline.is_none() => {
                result.jvm_options.push(arg);
                result.jvm_options.extend(rest.next());
            }
            _ if arg.starts_with('-') => result.jvm_options.push(arg),
            _ => {
                if jar {
                    result.jar = Some(arg);
                } else {
                    result.main_class = Some(arg);
                }
                result.args = rest.collect();
                break;
            }
        }
    }
    // jarで起動すると、クラスパスの指定は無視される。
    if !jar && result.module.is_none() {
        result.classpath = match classpath {
            Some(paths) => paths
                .split(';')
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
                .collect(),
            // 引数ファイルに書かれていることが多い。
            None if !result.argument_files.is_empty() => Vec::new(),
            None => vec![".".to_owned()],
        };
    }
    result
}

fn masked(args: &[String], safe: &[String]) -> Vec<String> {
    (0..args.len())
        .filter(|&index| args[index] != safe[index])
        .map(|index| match safe[index].as_str() {
            // `--password 値` は、名前も付けないと何の値か分からない。
            mask::MASK if index > 0 => format!("{} {}", safe[index - 1], mask::MASK),
            arg => arg.to_owned(),
        })
        .collect()
}

/// 残すと、IDEやデバッガーなしでは起動できないことがある。
fn is_ide_option(arg: &str) -> bool {
    let lower = arg.to_ascii_lowercase();
    lower == "-xdebug"
        || lower.starts_with("-agentlib:jdwp")
        || lower.starts_with("-xrunjdwp")
        || lower.starts_with("-javaagent:")
            && ["idea_rt.jar", "debugger-agent.jar"]
                .iter()
                .any(|agent| lower.contains(agent))
}

/// デバッガーの接続を待つポート。`address=` は、番号だけか `ホスト:番号`。
fn debug_port(arg: &str) -> Option<u16> {
    let (_, address) = arg.split_once("address=")?;
    address.split(',').next()?.rsplit(':').next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs, path::PathBuf, process::Command};

    use crate::process::ProcessHandle;

    fn parsed(args: &[&str]) -> Imported {
        parse(&args.iter().map(|&arg| arg.to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn splits_jar_commands_like_the_launcher() {
        let found = parsed(&[
            "-Xmx1g", "-cp", "ignored", "-jar", "-Da=b", "app.jar", "-cp", "x", "-jar", "@y",
        ]);
        assert_eq!(found.jar.as_deref(), Some("app.jar"));
        assert_eq!(found.jvm_options, ["-Xmx1g", "-Da=b"]);
        assert_eq!(found.args, ["-cp", "x", "-jar", "@y"]);
        assert_eq!((found.main_class, found.classpath.len()), (None, 0));
        assert!(found.argument_files.is_empty());
    }

    #[test]
    fn splits_class_commands_and_removes_ide_options() {
        let found = parsed(&[
            "-agentlib:jdwp=transport=dt_socket,address=127.0.0.1:5005,server=n",
            r"-javaagent:C:\IDEA\lib\idea_rt.jar=60000",
            "-javaagent:apm.jar",
            "--add-opens",
            "java.base/java.lang=ALL-UNNAMED",
            "--add-modules=java.sql",
            "-classpath",
            r"C:\a b\classes;;lib\*",
            "com.example.Main",
            "--port",
            "80",
        ]);
        assert_eq!(found.removed.len(), 2);
        assert_eq!(
            found.jvm_options,
            [
                "-javaagent:apm.jar",
                "--add-opens",
                "java.base/java.lang=ALL-UNNAMED",
                "--add-modules=java.sql"
            ]
        );
        assert_eq!(found.classpath, [r"C:\a b\classes", r"lib\*"]);
        assert_eq!(found.main_class.as_deref(), Some("com.example.Main"));
        assert_eq!(found.args, ["--port", "80"]);

        assert_eq!(parsed(&["--class-path=a;b", "M"]).classpath, ["a", "b"]);
        assert_eq!(parsed(&["M"]).classpath, ["."]);
    }

    #[test]
    fn drops_classpath_items_that_do_not_exist() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("lib")).unwrap();
        let mut found = parsed(&["-cp", r".;lib\*;resources;none\*;token=x", "M"]);
        drop_missing_classpath(&mut found, temp.path());
        // 伏せた項目は、直してもらうために残す。
        assert_eq!(found.classpath, [".", r"lib\*", "token=***"]);
        assert_eq!(found.missing_classpath, ["resources", r"none\*"]);
    }

    #[test]
    fn finds_the_port_the_debugger_uses() {
        for arg in [
            "-agentlib:jdwp=transport=dt_socket,server=y,address=*:5005",
            "-Xrunjdwp:address=5005,server=y",
            "-agentlib:jdwp=address=[::1]:5005",
        ] {
            assert_eq!(debug_port(arg), Some(5005), "{arg}");
        }
        assert_eq!(debug_port("-Xdebug"), None);
        assert_eq!(debug_port("-agentlib:jdwp=address=name"), None);
    }

    #[test]
    fn reports_what_cannot_be_imported() {
        let file = parsed(&[r"@C:\tmp\args", "M"]);
        assert_eq!(file.argument_files, [r"@C:\tmp\args"]);
        assert_eq!(
            (file.main_class.as_deref(), file.classpath.len()),
            (Some("M"), 0)
        );
        let module = parsed(&["-p", "mods", "-m", "app/com.example.Main", "x"]);
        assert_eq!(module.module.as_deref(), Some("app/com.example.Main"));
        assert_eq!(module.jvm_options, ["-p", "mods"]);
        assert_eq!(
            (module.main_class, module.args),
            (None, vec!["x".to_owned()])
        );
        assert_eq!(parsed(&[]).main_class, None);
    }

    #[test]
    fn never_returns_masked_values() {
        let found = parsed(&[
            "-Ddb.password=hunter2",
            "-jar",
            "a.jar",
            "--api-key",
            "hunter2",
            "--url=jdbc:x://u:hunter2@h",
            "***",
        ]);
        assert_eq!(
            found.masked,
            [
                "-Ddb.password=***",
                "--api-key ***",
                "--url=jdbc:x://u:***@h"
            ]
        );
        assert_eq!(found.jvm_options, ["-Ddb.password=***"]);
        assert!(!format!("{found:?}").contains("hunter2"));
    }

    #[test]
    fn imports_a_running_java_only_when_it_is_the_same_process() {
        let home = PathBuf::from(env::var_os("JAVA_HOME").expect("テストにはJAVA_HOMEが必要です"));
        let temp = tempfile::tempdir().unwrap();
        let source = "class Wait { public static void main(String[] a) throws Exception { Thread.sleep(60000); } }";
        fs::write(temp.path().join("Wait.java"), source).unwrap();
        let mut java = Command::new(home.join("bin/java.exe"))
            .args(["-Dapp.token=hunter2", "Wait.java", "a b"])
            .current_dir(temp.path())
            .spawn()
            .unwrap();
        let started = ProcessHandle::open(java.id())
            .unwrap()
            .started_at()
            .unwrap();
        let found = import(java.id(), started);
        let other = import(java.id(), started - chrono::Duration::seconds(5));
        java.kill().unwrap();
        java.wait().unwrap();

        let found = found.unwrap();
        assert_eq!(found.jdk, path_text(&home));
        let folder = found.working_directory.map(fs::canonicalize).unwrap();
        assert_eq!(folder.unwrap(), fs::canonicalize(temp.path()).unwrap());
        assert_eq!(found.main_class.as_deref(), Some("Wait.java"));
        assert_eq!(
            (found.jvm_options, found.args),
            (vec!["-Dapp.token=***".to_owned()], vec!["a b".to_owned()])
        );
        assert_eq!(other, Err(ImportError::Gone));
    }
}
