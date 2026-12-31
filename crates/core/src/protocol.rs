//! 名前付きパイプ上でやり取りするメッセージ。1接続につき、JSON 1行の要求と応答を1回ずつ送る。

use crate::{
    apps::{LaunchOptions, settings::SaveSettings},
    logs::LogQuery,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 17;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "method",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Method {
    Ping,
    /// 実行中のJavaプロセスを調べる。
    List,
    /// 画面に出す内容をまとめて返す。
    Overview,
    /// 登録したアプリの状態だけを返す。ほかのプロセスは調べない。
    AppStates,
    /// 登録したアプリを操作する。
    Start {
        id: String,
        #[serde(flatten)]
        options: LaunchOptions,
    },
    Stop {
        id: String,
        force: bool,
    },
    Restart {
        id: String,
        #[serde(flatten)]
        options: LaunchOptions,
    },
    Status {
        id: String,
    },
    /// 最新の起動の標準出力と標準エラーの末尾を読む。
    Logs {
        id: String,
        lines: u16,
        /// 起動ではなく、最新のビルドの出力を読む。
        #[serde(default)]
        build: bool,
    },
    /// 最新の起動のログ全体から探す。
    SearchLogs {
        id: String,
        query: LogQuery,
    },
    /// 指定パスのGitワークツリー情報を調べる。
    InspectGit {
        path: String,
    },
    AppSettings {
        id: Option<String>,
    },
    SaveAppSettings {
        draft: Box<SaveSettings>,
    },
    DeleteAppSettings {
        id: String,
        revision: String,
    },
    /// 管理対象ではないJavaを強制終了する。起動時刻は、確認した相手と同じかの照合に使う。
    StopExternal {
        pid: u32,
        started_at: DateTime<Utc>,
    },
    /// 実行中のJavaプロセスに任意の名前を設定・変更・解除する。
    SetProcessName {
        pid: u32,
        name: Option<String>,
    },
    /// 更新前の常駐プロセスも止められるよう、バージョンが違っても受け付ける。
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub protocol: u32,
    #[serde(flatten)]
    pub method: Method,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonInfo {
    pub version: String,
    pub protocol: u32,
    pub pid: u32,
}

impl DaemonInfo {
    pub fn current() -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            protocol: PROTOCOL_VERSION,
            pid: std::process::id(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Response<T> {
    Ok(T),
    Error { code: String, message: String },
}
