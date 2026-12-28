//! 常駐プロセスを操作するCLI。

mod text;

use std::{
    io::{IsTerminal, Write, stderr, stdin},
    process::ExitCode,
};

use clap::{Args, Parser, Subcommand};
use java_manager_core::{
    client::{Client, ClientError},
    java::JavaProcess,
    launch,
};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Parser)]
#[command(name = "java-manager", version, about = "Javaプロセスを管理します")]
struct Cli {
    /// 結果とエラーをJSONで標準出力に出す
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 常駐プロセスへの接続を確認する（動いていなければ起動する）
    Ping,
    /// 実行中のJavaプロセスを一覧にする
    List,
    /// 登録したアプリを起動する
    Start { app_id: String },
    /// アプリに正常終了を頼み、終わるまで待つ
    Stop(StopArgs),
    /// アプリを正常終了させてから起動する
    Restart { app_id: String },
    /// アプリの状態を表示する
    Status { app_id: String },
    /// 常駐プロセスを操作する
    #[command(subcommand)]
    Daemon(DaemonCommand),
}

#[derive(Args)]
struct StopArgs {
    #[arg(required_unless_present = "pid")]
    app_id: Option<String>,
    /// 終了を頼まず、子プロセスごと強制終了する
    #[arg(long)]
    force: bool,
    /// 管理対象ではないJavaプロセスを強制終了する
    #[arg(long, conflicts_with_all = ["app_id", "force"])]
    pid: Option<u32>,
    /// --pidの確認を省く
    #[arg(long, requires = "pid", conflicts_with = "app_id")]
    yes: bool,
}

#[derive(Subcommand)]
enum DaemonCommand {
    /// 常駐プロセスを停止する（起動したアプリは動き続ける）
    Stop,
}

/// 利用者に示すエラー。
struct Failure {
    code: String,
    message: String,
}

impl Failure {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_owned(),
            message: message.into(),
        }
    }
}

impl From<ClientError> for Failure {
    fn from(error: ClientError) -> Self {
        Self::new(error.code(), error.to_string())
    }
}

/// JSON用の値と、人向けの文。
type Success = (Value, String);

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli.command).await {
        Ok((value, text)) => {
            if cli.json {
                println!("{value}");
            } else {
                println!("{text}");
            }
            ExitCode::SUCCESS
        }
        Err(Failure { code, message }) => {
            if cli.json {
                println!(
                    "{}",
                    json!({ "error": { "code": code, "message": message } })
                );
            } else {
                eprintln!("エラー: {message}");
            }
            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> Result<Success, Failure> {
    let client = Client::for_current_user()?;
    if let Command::Daemon(DaemonCommand::Stop) = command {
        return Ok(match launch::stop(&client).await? {
            Some(info) => (
                json!({ "stopped": true, "pid": info.pid }),
                format!("常駐プロセスを停止しました（PID {}）", info.pid),
            ),
            None => (
                json!({ "stopped": false }),
                "常駐プロセスは動いていません".to_owned(),
            ),
        });
    }

    let info = launch::ensure_running(&client).await?;
    match command {
        Command::Ping => {
            let text = format!(
                "常駐プロセスに接続しました（バージョン {}、PID {}）",
                info.version, info.pid
            );
            success(info, text)
        }
        Command::List => {
            let list = client.list().await?;
            let text = text::list(&list);
            success(list, text)
        }
        Command::Start { app_id } => app(client.start(&app_id).await?),
        Command::Restart { app_id } => app(client.restart(&app_id).await?),
        Command::Status { app_id } => app(client.status(&app_id).await?),
        Command::Stop(StopArgs {
            pid: Some(pid),
            yes,
            ..
        }) => stop_external(&client, pid, yes).await,
        Command::Stop(StopArgs { app_id, force, .. }) => {
            let app_id = app_id.expect("clapが、app_idかpidのどちらかを必須にしている");
            app(client.stop(&app_id, force).await?)
        }
        Command::Daemon(_) => unreachable!("上で処理済み"),
    }
}

fn success(value: impl Serialize, text: String) -> Result<Success, Failure> {
    let value = serde_json::to_value(value).map_err(ClientError::from)?;
    Ok((value, text))
}

fn app(status: java_manager_core::apps::AppStatus) -> Result<Success, Failure> {
    let text = text::status(&status);
    success(status, text)
}

async fn stop_external(client: &Client, pid: u32, yes: bool) -> Result<Success, Failure> {
    let processes = client.list().await?.processes;
    let Some(process) = processes.iter().find(|process| process.pid == pid) else {
        return Err(Failure::new(
            "process_not_found",
            format!("PID {pid} のJavaプロセスは見つかりません"),
        ));
    };
    let Some(started_at) = process.started_at else {
        return Err(Failure::new(
            "access_denied",
            format!("PID {pid} は起動時刻を確認できないため、停止できません"),
        ));
    };
    // 管理対象なら、確認を求めるまでもなく常駐プロセスが断る。
    if !yes && !process.managed {
        confirm(process)?;
    }
    let stopped = client.stop_external(pid, started_at).await?;
    success(stopped, format!("PID {pid} を強制終了しました"))
}

fn confirm(process: &JavaProcess) -> Result<(), Failure> {
    let details = text::process(process);
    if !stdin().is_terminal() {
        return Err(Failure::new(
            "confirmation_required",
            format!(
                "このツールで起動したものではないため、確認が必要です。強制終了してよければ --yes を付けてください\n{details}"
            ),
        ));
    }
    eprint!(
        "{details}\nこのツールで起動したものではありません。保存していないデータは失われます。強制終了しますか？ [y/N]: "
    );
    let _ = stderr().flush();
    let mut answer = String::new();
    let _ = stdin().read_line(&mut answer);
    if matches!(answer.trim(), "y" | "Y" | "yes") {
        Ok(())
    } else {
        Err(Failure::new("cancelled", "停止をやめました"))
    }
}
