//! 管理状態の唯一の持ち主となる常駐プロセス。GUIやCLIから自動で起動される。
#![windows_subsystem = "windows"]

use std::{env, io, process::ExitCode};

use java_manager_core::{
    apps::SEND_CTRL_C_ARG,
    logs::{COLLECT_ARG, collect},
    paths::Paths,
    pipe::default_pipe_name,
    process::{accept_ctrl_c_in_children, send_ctrl_c},
    server::serve,
};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let result = match args.as_slice() {
        [flag, pid] if flag == SEND_CTRL_C_ARG => {
            pid.parse().map_err(io::Error::other).and_then(send_ctrl_c)
        }
        [flag, id, run, days] if flag == COLLECT_ARG => days
            .parse()
            .map_err(io::Error::other)
            .and_then(|days| collect(&Paths::for_current_user()?, id, run, days)),
        _ => run(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // 呼び出し元が理由を示せるよう、Windowsのエラー番号を返す。
            let code = e.raw_os_error().and_then(|code| u8::try_from(code).ok());
            ExitCode::from(code.filter(|&code| code != 0).unwrap_or(1))
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn run() -> io::Result<()> {
    accept_ctrl_c_in_children();
    // 既に別の常駐プロセスが動いている場合も、利用者はそちらに接続できるため正常終了とする。
    serve(&default_pipe_name()?, Paths::for_current_user()?)
        .await
        .map(|_| ())
}
