//! 管理状態の唯一の持ち主となる常駐プロセス。GUIやCLIから自動で起動される。
#![windows_subsystem = "windows"]

use std::io;

use java_manager_core::{pipe::default_pipe_name, server::serve};

#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<()> {
    // 既に別の常駐プロセスが動いている場合も、利用者はそちらに接続できるため正常終了とする。
    serve(&default_pipe_name()?).await.map(|_| ())
}
