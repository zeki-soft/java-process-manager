//! 起動・再起動の前に、頼まれたときだけ行うビルド。

use std::{
    borrow::Cow,
    env,
    fs::File,
    io,
    os::windows::{io::OwnedHandle, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::{KILL_TIMEOUT, config::AppConfig};
use crate::{paths::HOME_ENV, pipe::PIPE_ENV, process::ProcessHandle};

/// クライアントが応答を待つ長さを決めるため、上限を設ける。
pub(crate) const MAX_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// ビルドの設定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Build {
    /// `cmd.exe` で実行するコマンド。
    pub command: String,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u16,
    /// 実行するフォルダ。省略時はアプリの作業フォルダ。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_directory: Option<PathBuf>,
}

fn default_timeout() -> u16 {
    600
}

impl Build {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.command.trim().is_empty() || self.command.contains(['\r', '\n', '\0']) {
            return Err("build.commandには、1行のコマンドを入力してください".to_owned());
        }
        if !(1..=MAX_TIMEOUT.as_secs()).contains(&self.timeout_seconds.into()) {
            return Err("build.timeoutSecondsは1〜3600の整数にしてください".to_owned());
        }
        if let Some(folder) = &self.working_directory
            && (!folder.is_absolute() || !folder.is_dir())
        {
            return Err(format!(
                "build.workingDirectoryは、既にあるフォルダの絶対パスにしてください: {}",
                folder.display()
            ));
        }
        Ok(())
    }

    /// 出力は端末や画面に出るので、機密環境変数は渡さない。
    pub(super) fn command(&self, app: &AppConfig) -> Command {
        let system = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let mut command = Command::new(PathBuf::from(system).join(r"System32\cmd.exe"));
        let folder = self.working_directory.as_ref();
        command
            .args(["/D", "/S", "/C"])
            // `/S` を付けると、外側の引用符だけが外れ、残りは書いたとおりに解釈される。
            .raw_arg(format!("\"{}\"", windows_style(&self.command)))
            .current_dir(folder.unwrap_or(&app.working_directory))
            .env_remove(PIPE_ENV)
            .env_remove(HOME_ENV);
        // 同じ名前の変数がWindows側にあっても渡さない。
        for name in app.secret_env.keys() {
            command.env_remove(name);
        }
        if let Some(jdk) = &app.jdk {
            command.env("JAVA_HOME", jdk);
        }
        command.envs(&app.env);
        command
    }
}

/// `./gradlew` のような先頭の書き方を、`cmd.exe` が実行できる形に直す。
fn windows_style(command: &str) -> Cow<'_, str> {
    let command = command.trim();
    if !command.starts_with("./") && !command.starts_with("../") {
        return command.into();
    }
    let end = command.find(char::is_whitespace).unwrap_or(command.len());
    format!("{}{}", command[..end].replace('/', "\\"), &command[end..]).into()
}

/// 進行中のビルド。順番を待っている間は `since` がない。
pub(super) struct InProgress {
    pub since: Option<DateTime<Utc>>,
    pub cancel: watch::Sender<bool>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Succeeded,
    Failed(u32),
    TimedOut,
    Cancelled,
}

/// 途中で手放されたら、子プロセスごと止める。常駐プロセスの終了でもビルドを残さない。
struct Guard(ProcessHandle);

impl Drop for Guard {
    fn drop(&mut self) {
        if !matches!(self.0.exit(), Ok(Some(_))) {
            let _ = self.0.terminate_tree();
        }
    }
}

/// 出力は `log` へ直接書かせる。ビルドが残した補助プロセスの終了は待たない。
pub(super) async fn run(
    mut command: Command,
    log: File,
    limit: Duration,
    mut cancelled: watch::Receiver<bool>,
) -> io::Result<Outcome> {
    if *cancelled.borrow() {
        return Ok(Outcome::Cancelled);
    }
    let child = command
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()?;
    drop(command);
    let process = Guard(ProcessHandle::new(child.id(), OwnedHandle::from(child)));
    let outcome = tokio::select! {
        exit = process.0.wait(limit) => match exit? {
            Some(exit) if exit.code == 0 => Outcome::Succeeded,
            Some(exit) => Outcome::Failed(exit.code),
            None => Outcome::TimedOut,
        },
        // 送る側は、この関数が終わるまで残っている。
        _ = cancelled.wait_for(|cancelled| *cancelled) => Outcome::Cancelled,
    };
    if matches!(outcome, Outcome::TimedOut | Outcome::Cancelled) {
        process.0.terminate_tree()?;
        process.0.wait(KILL_TIMEOUT).await?;
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn converts_only_a_leading_relative_path() {
        for (from, to) in [
            ("./gradlew bootJar", r".\gradlew bootJar"),
            (
                " ../tools/build.bat -Pdir=a/b ",
                r"..\tools\build.bat -Pdir=a/b",
            ),
            ("./mvnw", r".\mvnw"),
            (
                "mvn package -Dfile=./a/b && ./x",
                "mvn package -Dfile=./a/b && ./x",
            ),
        ] {
            assert_eq!(windows_style(from), to);
        }
    }

    #[test]
    fn passes_app_environment_but_not_secrets() {
        let app: AppConfig = serde_json::from_value(json!({
            "id": "app", "workingDirectory": r"C:\work", "jdk": r"C:\jdk",
            "env": { "PROFILE": "dev" },
            "secretEnv": { "TOKEN": "encrypted", "java_home": "encrypted" },
            "build": { "command": "mvn package", "workingDirectory": r"C:\parent" }
        }))
        .unwrap();
        let build = app.build.as_ref().unwrap();
        assert_eq!(build.timeout_seconds, 600);
        let command = build.command(&app);
        let env = |name: &str| {
            command
                .get_envs()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .and_then(|(_, value)| value.map(|value| value.to_string_lossy().into_owned()))
        };
        assert_eq!(env("PROFILE").as_deref(), Some("dev"));
        assert_eq!(env("JAVA_HOME").as_deref(), Some(r"C:\jdk"));
        // 設定していないだけだと、Windows側にある同じ名前の変数が渡ってしまう。
        assert!(
            command
                .get_envs()
                .any(|(key, value)| key == "TOKEN" && value.is_none())
        );
        assert_eq!(
            command.get_current_dir(),
            Some(std::path::Path::new(r"C:\parent"))
        );
    }

    #[test]
    fn rejects_unusable_settings() {
        let build = |value| serde_json::from_value::<Build>(value).unwrap().validate();
        assert!(build(json!({ "command": "mvn package" })).is_ok());
        for value in [
            json!({ "command": " " }),
            json!({ "command": "a\nb" }),
            json!({ "command": "a", "timeoutSeconds": 0 }),
            json!({ "command": "a", "timeoutSeconds": 3601 }),
            json!({ "command": "a", "workingDirectory": "relative" }),
        ] {
            assert!(build(value.clone()).is_err(), "{value}");
        }
    }
}
