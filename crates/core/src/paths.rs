//! 設定・状態・出力の置き場所。

use std::{env, io, path::PathBuf};

/// すべての置き場所をまとめて変える環境変数。テストや並行した開発環境の分離に使う。
pub const HOME_ENV: &str = "JAVA_MANAGER_HOME";
const FOLDER: &str = "java-manager";

#[derive(Debug, Clone)]
pub struct Paths {
    config: PathBuf,
    data: PathBuf,
}

impl Paths {
    /// 設定は利用者が編集するためRoaming、状態と出力はこのPC固有のためLocalに置く。
    pub fn for_current_user() -> io::Result<Self> {
        if let Some(home) = env::var_os(HOME_ENV).filter(|home| !home.is_empty()) {
            return Ok(Self::in_folder(home));
        }
        let folder = |name: &str| {
            env::var_os(name)
                .map(|base| PathBuf::from(base).join(FOLDER))
                .ok_or_else(|| io::Error::other(format!("環境変数 {name} がありません")))
        };
        Ok(Self {
            config: folder("APPDATA")?,
            data: folder("LOCALAPPDATA")?,
        })
    }

    pub fn in_folder(home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        Self {
            config: home.clone(),
            data: home,
        }
    }

    pub fn apps_file(&self) -> PathBuf {
        self.config.join("apps.json")
    }

    pub fn state_file(&self) -> PathBuf {
        self.data.join("state.json")
    }

    pub fn process_names_file(&self) -> PathBuf {
        self.data.join("process-names.json")
    }

    /// アプリの標準出力と標準エラー出力。
    pub fn logs(&self, id: &str) -> (PathBuf, PathBuf) {
        let logs = self.logs_dir();
        (
            logs.join(format!("{id}.out.log")),
            logs.join(format!("{id}.err.log")),
        )
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.data.join("logs")
    }

    /// 最新のビルドの出力。標準エラーも同じファイルにまとめる。
    pub(crate) fn build_log(&self, id: &str) -> PathBuf {
        self.logs_dir().join("builds").join(format!("{id}.log"))
    }

    pub(crate) fn log_workers(&self) -> PathBuf {
        self.data.join("log-workers")
    }
}
