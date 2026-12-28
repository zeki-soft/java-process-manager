//! 常駐プロセスを操作するCLI。

mod table;

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use java_manager_core::{
    client::{Client, ClientError},
    launch,
};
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
    /// 常駐プロセスを操作する
    #[command(subcommand)]
    Daemon(DaemonCommand),
}

#[derive(Subcommand)]
enum DaemonCommand {
    /// 常駐プロセスを停止する
    Stop,
}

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
        Err(e) => {
            if cli.json {
                println!(
                    "{}",
                    json!({ "error": { "code": e.code(), "message": e.to_string() } })
                );
            } else {
                eprintln!("エラー: {e}");
            }
            ExitCode::FAILURE
        }
    }
}

/// JSON用の値と、人向けの文を返す。
async fn run(command: Command) -> Result<(Value, String), ClientError> {
    let client = Client::for_current_user()?;
    match command {
        Command::Ping => {
            let info = launch::ensure_running(&client).await?;
            let text = format!(
                "常駐プロセスに接続しました（バージョン {}、PID {}）",
                info.version, info.pid
            );
            Ok((serde_json::to_value(info)?, text))
        }
        Command::List => {
            launch::ensure_running(&client).await?;
            let list = client.list().await?;
            let text = table::render(&list);
            Ok((serde_json::to_value(list)?, text))
        }
        Command::Daemon(DaemonCommand::Stop) => Ok(match launch::stop(&client).await? {
            Some(info) => (
                json!({ "stopped": true, "pid": info.pid }),
                format!("常駐プロセスを停止しました（PID {}）", info.pid),
            ),
            None => (
                json!({ "stopped": false }),
                "常駐プロセスは動いていません".to_owned(),
            ),
        }),
    }
}
