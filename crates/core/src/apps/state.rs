//! 起動したアプリの記録（`state.json`）。常駐プロセスが入れ替わっても管理を引き継ぐ。

use std::{collections::BTreeMap, fs, io, path::Path};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{AutoRestartStatus, HealthCheck, StopReason};
use crate::git::GitInfo;

pub type Records = BTreeMap<String, Record>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum Record {
    #[serde(rename_all = "camelCase")]
    Running {
        name: String,
        pid: u32,
        /// PIDの再利用を見分けるための、100ナノ秒単位の起動時刻。
        created: u64,
        /// 停止を頼んだか。頼んだ後の終了は、終了コードによらず異常ではない。
        stop_requested: Option<StopReason>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        log_run: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        working_directory: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        git: Option<GitInfo>,
        /// 起動したときの設定。常駐プロセスが入れ替わったら、これで確認し直す。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        health_check: Option<HealthCheck>,
        /// 自動再起動で起動したなら、何回目か。立ち直ったら消す。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auto_restart: Option<AutoRestartStatus>,
    },
    #[serde(rename_all = "camelCase")]
    Exited {
        name: String,
        exit_code: Option<u32>,
        exited_at: Option<DateTime<Utc>>,
        reason: StopReason,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        log_run: Option<String>,
        /// 自動再起動の予定か、上限に達した記録。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auto_restart: Option<AutoRestartStatus>,
        /// 予定を立てたサインイン。サインインし直した後に起動しないために使う。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        logon_session: Option<u64>,
    },
}

impl Record {
    pub fn log_run(&self) -> Option<&str> {
        match self {
            Self::Running { log_run, .. } | Self::Exited { log_run, .. } => log_run.as_deref(),
        }
    }
}

pub fn load(file: &Path) -> io::Result<Records> {
    let text = match fs::read(file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Records::new()),
        Err(e) => return Err(e),
    };
    match serde_json::from_slice(&text) {
        Ok(records) => Ok(records),
        Err(_) => {
            // 壊れた記録で常駐プロセスが起動できなくなるのを避ける。調べられるように残す。
            fs::rename(file, file.with_extension("broken.json"))?;
            Ok(Records::new())
        }
    }
}

/// 途中で止まっても壊れないよう、別のファイルに書いてから置き換える。
pub fn save(file: &Path, records: &Records) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = file.with_extension("tmp");
    fs::write(&temporary, serde_json::to_vec_pretty(records)?)?;
    fs::rename(temporary, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_survives_corruption() {
        let folder =
            std::env::temp_dir().join(format!("java-manager-state-{}", std::process::id()));
        let file = folder.join("state.json");
        let record = Record::Running {
            name: "App".to_owned(),
            pid: 7,
            created: u64::MAX,
            stop_requested: Some(StopReason::Requested),
            log_run: None,
            working_directory: Some(r"C:\work\app".to_owned()),
            git: None,
            health_check: Some(HealthCheck::Tcp {
                port: 8080,
                timeout_seconds: 60,
            }),
            auto_restart: None,
        };
        let records = Records::from([("app".to_owned(), record)]);
        save(&file, &records).unwrap();
        save(&file, &records).unwrap();
        assert_eq!(load(&file).unwrap(), records);

        fs::write(&file, "{ broken").unwrap();
        assert!(load(&file).unwrap().is_empty());
        assert!(folder.join("state.broken.json").exists());
        assert!(load(&file).unwrap().is_empty());
    }
}
