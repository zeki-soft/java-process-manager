//! 常駐プロセスを操作するCLI。

mod mcp;
mod text;

use std::{
    env,
    io::{IsTerminal, Write, stderr, stdin, stdout},
    process::ExitCode,
};

use clap::{Args, Parser, Subcommand};
use java_manager_core::{
    apps::{AppStatus, LaunchOptions, is_valid_id},
    batch::{BatchResult, Operation, Options, Target},
    client::{Client, ClientError},
    java::JavaProcess,
    launch,
    logs::MAX_TAIL_LINES,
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
    List {
        /// 停止中を含む登録済みアプリと、外部起動のJavaを表示する
        #[arg(long)]
        all: bool,
    },
    /// 登録したアプリを起動する
    Start(LaunchArgs),
    /// アプリに正常終了を頼み、終わるまで待つ
    Stop(StopArgs),
    /// アプリを正常終了させてから起動する
    Restart(LaunchArgs),
    /// アプリの状態を表示する
    Status {
        #[arg(value_parser = parse_app_id)]
        app_id: String,
    },
    /// 登録したアプリの最新の起動のログを読む
    Logs {
        #[arg(value_parser = parse_app_id)]
        app_id: String,
        /// 標準出力と標準エラー、それぞれの末尾の行数
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u16).range(1..=i64::from(MAX_TAIL_LINES)))]
        tail: u16,
        /// 起動のログではなく、最新のビルドの出力を読む
        #[arg(long)]
        build: bool,
    },
    /// 常駐プロセスを操作する
    #[command(subcommand)]
    Daemon(DaemonCommand),
    /// ローカル専用の stdio MCP サーバーとして起動する
    Mcp(mcp::McpArgs),
}

#[derive(Args)]
struct LaunchArgs {
    #[command(flatten)]
    target: LaunchTarget,
    /// 予定TCPポートの重複警告を無視して起動する
    #[arg(long)]
    allow_port_conflict: bool,
    /// healthCheckで準備ができたと確認できるまで待つ
    #[arg(long)]
    wait: bool,
    /// 設定したビルドが終わってから起動する（動いていれば、止めてからビルドする）
    #[arg(long, conflicts_with_all = ["group", "all"])]
    build: bool,
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct LaunchTarget {
    #[arg(value_parser = parse_app_id)]
    app_id: Option<String>,
    /// このグループのアプリをまとめて操作する
    #[arg(long, value_name = "NAME")]
    group: Option<String>,
    /// 登録したアプリすべてを操作する
    #[arg(long)]
    all: bool,
}

#[derive(Args)]
struct StopArgs {
    #[command(flatten)]
    target: StopTarget,
    /// 終了を頼まず、子プロセスごと強制終了する
    #[arg(long, conflicts_with = "pid")]
    force: bool,
    /// --pidの確認を省く
    #[arg(long, requires = "pid", conflicts_with_all = ["app_id", "group", "all"])]
    yes: bool,
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct StopTarget {
    #[arg(value_parser = parse_app_id)]
    app_id: Option<String>,
    /// このグループのアプリをまとめて停止する
    #[arg(long, value_name = "NAME")]
    group: Option<String>,
    /// 管理しているアプリすべてを停止する（登録を消した後も動いているものを含む）
    #[arg(long)]
    all: bool,
    /// 管理対象ではないJavaプロセスを強制終了する
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    pid: Option<u32>,
}

fn batch_target(group: Option<String>) -> Target {
    group.map_or(Target::All, Target::Group)
}

#[derive(Subcommand)]
enum DaemonCommand {
    /// 常駐プロセスを起動する（既に動いていればそのまま接続情報を返す）
    Start,
    /// 常駐プロセスが動いているか確認する（動いていなくても起動しない）
    Status,
    /// 常駐プロセスを停止する（起動したアプリは動き続ける）
    Stop,
}

/// 利用者に示すエラー。
struct Failure {
    code: String,
    message: String,
    /// 一部のアプリが失敗した、一括操作の結果。
    batch: Option<Box<BatchResult>>,
}

impl Failure {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_owned(),
            message: message.into(),
            batch: None,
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

fn parse_app_id(id: &str) -> Result<String, &'static str> {
    if is_valid_id(id) {
        Ok(id.to_owned())
    } else {
        Err("アプリIDは半角英数字と - _ . を使い、半角英数字から始めて64文字以内にしてください")
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args = env::args_os().collect::<Vec<_>>();
    let cli = match Cli::try_parse_from(&args) {
        Ok(cli) => cli,
        Err(error) => {
            let code = error.exit_code() as u8;
            // 構文解析に失敗したときも、オプションとしての --json を尊重する。
            let json = args
                .iter()
                .skip(1)
                .take_while(|arg| *arg != "--")
                .any(|arg| arg == "--json");
            if json && error.use_stderr() {
                let _ = write_error_json("invalid_arguments", &error.to_string());
            } else {
                let _ = error.print();
            }
            return ExitCode::from(code);
        }
    };
    if let Command::Mcp(mcp_args) = cli.command {
        return mcp::serve(mcp_args).await;
    }
    match run(cli.command, cli.json).await {
        Ok((value, text)) => {
            let written = if cli.json {
                writeln!(stdout().lock(), "{value}")
            } else {
                writeln!(stdout().lock(), "{text}")
            };
            if written.is_ok() {
                ExitCode::SUCCESS
            } else {
                let _ = writeln!(stderr().lock(), "結果を標準出力に書き込めませんでした");
                ExitCode::FAILURE
            }
        }
        Err(Failure {
            code,
            message,
            batch,
        }) => {
            if cli.json {
                let mut value = batch.map_or_else(|| json!({}), |batch| json!(batch));
                value["error"] = json!({ "code": code, "message": message });
                let _ = writeln!(stdout().lock(), "{value}");
            } else {
                let mut stderr = stderr().lock();
                let _ = writeln!(stderr, "エラー: {}", text::message(&message));
                if let Some(batch) = batch {
                    let _ = writeln!(stderr, "{}", text::batch(&batch));
                }
            }
            ExitCode::FAILURE
        }
    }
}

fn write_error_json(code: &str, message: &str) -> std::io::Result<()> {
    writeln!(
        stdout().lock(),
        "{}",
        json!({ "error": { "code": code, "message": message } })
    )
}

async fn run(command: Command, json: bool) -> Result<Success, Failure> {
    let client = Client::for_current_user()?;
    if let Command::Daemon(daemon) = command {
        return match daemon {
            DaemonCommand::Start => {
                let info = launch::ensure_running(&client).await?;
                let text = format!(
                    "常駐プロセスを起動しました（バージョン {}、PID {}）",
                    info.version, info.pid
                );
                success(info, text)
            }
            DaemonCommand::Status => match client.ping().await {
                Ok(info) => Ok((
                    json!({
                        "running": true,
                        "pid": info.pid,
                        "version": info.version,
                        "protocol": info.protocol
                    }),
                    format!(
                        "常駐プロセスは実行中です（バージョン {}、PID {}）",
                        info.version, info.pid
                    ),
                )),
                Err(ClientError::NotRunning) => Ok((
                    json!({ "running": false }),
                    "常駐プロセスは動いていません".to_owned(),
                )),
                Err(error) => Err(error.into()),
            },
            DaemonCommand::Stop => Ok(match launch::stop(&client).await? {
                Some(info) => (
                    json!({ "stopped": true, "pid": info.pid }),
                    format!("常駐プロセスを停止しました（PID {}）", info.pid),
                ),
                None => (
                    json!({ "stopped": false }),
                    "常駐プロセスは動いていません".to_owned(),
                ),
            }),
        };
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
        Command::List { all: true } => {
            let overview = client.overview().await?;
            let text = text::overview(&overview);
            success(overview, text)
        }
        Command::List { all: false } => {
            let list = client.list().await?;
            let text = text::list(&list);
            success(list, text)
        }
        Command::Start(args) => launch_apps(&client, Operation::Start, args, !json).await,
        Command::Restart(args) => launch_apps(&client, Operation::Restart, args, !json).await,
        Command::Status { app_id } => app(client.status(&app_id).await?),
        Command::Logs {
            app_id,
            tail,
            build,
        } => {
            let logs = if build {
                client.build_log(&app_id, tail).await?
            } else {
                client.logs(&app_id, tail).await?
            };
            let text = text::logs(&logs);
            success(logs, text)
        }
        Command::Stop(StopArgs { target, force, yes }) => {
            if let Some(pid) = target.pid {
                return stop_external(&client, pid, yes, !json).await;
            }
            if let Some(app_id) = target.app_id {
                return app(client.stop(&app_id, force).await?);
            }
            let options = Options {
                force,
                ..Options::default()
            };
            let target = batch_target(target.group);
            batch(client.batch(Operation::Stop, &target, options).await?)
        }
        Command::Daemon(_) | Command::Mcp(_) => unreachable!("上で処理済み"),
    }
}

fn success(value: impl Serialize, text: String) -> Result<Success, Failure> {
    let value = serde_json::to_value(value).map_err(ClientError::from)?;
    Ok((value, text))
}

fn app(status: AppStatus) -> Result<Success, Failure> {
    let text = text::status(&status);
    success(status, text)
}

async fn launch_apps(
    client: &Client,
    operation: Operation,
    args: LaunchArgs,
    interactive: bool,
) -> Result<Success, Failure> {
    let LaunchArgs {
        target,
        allow_port_conflict,
        wait,
        build,
    } = args;
    let Some(app_id) = target.app_id else {
        let options = Options {
            allow_port_conflict,
            wait,
            ..Options::default()
        };
        let target = batch_target(target.group);
        return batch(client.batch(operation, &target, options).await?);
    };
    if build && interactive {
        eprintln!(
            "ビルドが終わるまで待ちます。中止するには、別のターミナルで `java-manager stop {app_id}` を実行してください"
        );
    }
    let options = LaunchOptions {
        allow_port_conflict,
        build,
    };
    let status = match operation {
        Operation::Restart => client.restart(&app_id, options).await?,
        _ => client.start(&app_id, options).await?,
    };
    app(if wait {
        client.wait_until_ready(status).await?
    } else {
        status
    })
}

fn batch(result: BatchResult) -> Result<Success, Failure> {
    if result.failed == 0 {
        let text = text::batch(&result);
        return success(result, text);
    }
    Err(Failure {
        code: "partial_failure".to_owned(),
        message: format!(
            "{}個のアプリを{}できませんでした（{}）",
            result.failed,
            result.operation.label(),
            result.summary()
        ),
        batch: Some(Box::new(result)),
    })
}

async fn stop_external(
    client: &Client,
    pid: u32,
    yes: bool,
    interactive: bool,
) -> Result<Success, Failure> {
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
        confirm(process, interactive)?;
    }
    let stopped = client.stop_external(pid, started_at).await?;
    success(stopped, format!("PID {pid} を強制終了しました"))
}

fn confirm(process: &JavaProcess, interactive: bool) -> Result<(), Failure> {
    let details = text::process(process);
    if !interactive || !stdin().is_terminal() {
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
