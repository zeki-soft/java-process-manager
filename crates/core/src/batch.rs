//! グループまたは全体の、一括の起動・停止・再起動。
//!
//! 常駐プロセスには、アプリごとの要求を並行して送る。1つの遅いアプリや失敗が、
//! ほかのアプリを待たせない。

use serde::{Deserialize, Serialize};

use crate::{
    apps::{AppOverview, AppState, AppStatus, LaunchOptions},
    client::{Client, ClientError},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Operation {
    Start,
    Stop,
    Restart,
}

impl Operation {
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "起動",
            Self::Stop => "停止",
            Self::Restart => "再起動",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// 登録したアプリすべて。停止では、登録を消しても動いているアプリも含む。
    All,
    Group(String),
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// 起動と再起動で、予定ポートの重複を調べない。
    pub allow_port_conflict: bool,
    /// 停止で、終了を頼まずに強制終了する。
    pub force: bool,
    /// 起動と再起動で、準備ができるまで待つ。
    pub wait: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchResult {
    pub operation: Operation,
    /// 全体への操作なら `None`。
    pub group: Option<String>,
    pub succeeded: usize,
    pub skipped: usize,
    pub failed: usize,
    /// 一覧と同じ順。
    pub results: Vec<AppResult>,
}

impl BatchResult {
    pub fn summary(&self) -> String {
        format!(
            "成功{}、対象外{}、失敗{}",
            self.succeeded, self.skipped, self.failed
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppResult {
    pub id: String,
    pub name: String,
    pub outcome: Outcome,
    /// 成功なら操作後、対象外なら操作前の状態。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<AppStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<AppFailure>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Succeeded,
    /// 既に実行中、または動いていないため、操作しなかった。
    Skipped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppFailure {
    pub code: String,
    pub message: String,
}

impl From<ClientError> for AppFailure {
    fn from(error: ClientError) -> Self {
        Self {
            code: error.code().to_owned(),
            message: error.to_string(),
        }
    }
}

impl Client {
    /// 対象のアプリをまとめて操作する。一部が失敗しても、残りは続ける。
    ///
    /// `Err` は、どのアプリも操作していないことを示す。
    pub async fn batch(
        &self,
        operation: Operation,
        target: &Target,
        options: Options,
    ) -> Result<BatchResult, ClientError> {
        let overview = self.overview().await?;
        let apps = select(overview.apps, operation, target, overview.config_error)?;
        let conflicts = if operation == Operation::Stop || options.allow_port_conflict {
            vec![None; apps.len()]
        } else {
            port_conflicts(&apps, operation)
        };

        // 先にすべて始めてから、一覧の順に結果を受け取る。
        let running: Vec<_> = apps
            .into_iter()
            .zip(conflicts)
            .map(|(app, conflict)| {
                let AppStatus { id, name, .. } = app.status.clone();
                let client = self.clone();
                let task = tokio::spawn(async move {
                    if !needs(operation, &app) {
                        return (Outcome::Skipped, Some(app.status), None);
                    }
                    if let Some(message) = conflict {
                        let code = "port_conflict".to_owned();
                        return (Outcome::Failed, None, Some(AppFailure { code, message }));
                    }
                    match client.operate(operation, &app.status.id, options).await {
                        Ok(status) => (Outcome::Succeeded, Some(status), None),
                        // 調べた後に、別の操作で起動やビルドを始めていた。
                        Err(error)
                            if operation == Operation::Start
                                && matches!(
                                    error.code(),
                                    "already_running" | "build_in_progress"
                                ) =>
                        {
                            (Outcome::Skipped, None, None)
                        }
                        Err(error) => (Outcome::Failed, None, Some(error.into())),
                    }
                });
                (id, name, task)
            })
            .collect();
        let mut results = Vec::with_capacity(running.len());
        for (id, name, task) in running {
            let (outcome, status, error) = task.await.map_err(std::io::Error::other)?;
            results.push(AppResult {
                id,
                name,
                outcome,
                status,
                error,
            });
        }
        let count = |outcome| results.iter().filter(|app| app.outcome == outcome).count();
        Ok(BatchResult {
            operation,
            group: match target {
                Target::All => None,
                Target::Group(name) => Some(name.clone()),
            },
            succeeded: count(Outcome::Succeeded),
            skipped: count(Outcome::Skipped),
            failed: count(Outcome::Failed),
            results,
        })
    }

    async fn operate(
        &self,
        operation: Operation,
        id: &str,
        options: Options,
    ) -> Result<AppStatus, ClientError> {
        let launch = LaunchOptions {
            allow_port_conflict: options.allow_port_conflict,
            build: false,
        };
        let status = match operation {
            Operation::Start => self.start(id, launch).await?,
            Operation::Restart => self.restart(id, launch).await?,
            Operation::Stop => return self.stop(id, options.force).await,
        };
        if options.wait {
            self.wait_until_ready(status).await
        } else {
            Ok(status)
        }
    }
}

fn select(
    apps: Vec<AppOverview>,
    operation: Operation,
    target: &Target,
    config_error: Option<String>,
) -> Result<Vec<AppOverview>, ClientError> {
    let mut groups: Vec<String> = Vec::new();
    for group in apps.iter().filter_map(|app| app.group.as_ref()) {
        if !groups.contains(group) {
            groups.push(group.clone());
        }
    }
    let selected: Vec<_> = apps
        .into_iter()
        .filter(|app| match target {
            Target::All => app.registered || operation == Operation::Stop,
            Target::Group(name) => app.group.as_ref() == Some(name),
        })
        .collect();
    if !selected.is_empty() {
        return Ok(selected);
    }
    // 設定を読めないために見つからないことを、対象なしと取り違えない。
    if let Some(message) = config_error {
        let code = "config_invalid".to_owned();
        return Err(ClientError::Daemon { code, message });
    }
    let Target::Group(name) = target else {
        return Ok(selected);
    };
    let known = if groups.is_empty() {
        "グループを設定したアプリはまだありません".to_owned()
    } else {
        format!("今あるグループ: {}", groups.join(", "))
    };
    Err(ClientError::Daemon {
        code: "group_not_found".to_owned(),
        message: format!("グループ「{name}」のアプリはありません（{known}）"),
    })
}

fn needs(operation: Operation, app: &AppOverview) -> bool {
    let running = app.status.state == AppState::Running;
    let building = app.status.building_since.is_some();
    match operation {
        Operation::Start => !running && !building,
        Operation::Restart => running,
        // ビルド中や自動再起動を待っているアプリは、止めないと後から起動してくる。
        Operation::Stop => {
            running
                || building
                || app
                    .status
                    .auto_restart
                    .as_ref()
                    .is_some_and(|plan| plan.is_waiting())
        }
    }
}

/// 同時に起動するアプリどうしの、予定ポートの重複。先に登録したほうを優先する。
///
/// 常駐プロセスは、待ち受けを始めたポートしか重複とみなせない。
fn port_conflicts(apps: &[AppOverview], operation: Operation) -> Vec<Option<String>> {
    let mut claimed: Vec<(u16, &str)> = Vec::new();
    apps.iter()
        .map(|app| {
            // 設定の誤りで起動できないアプリに、ポートを譲らない。
            if !needs(operation, app) || app.config_error.is_some() {
                return None;
            }
            let conflicts: Vec<String> = app
                .configured_ports
                .iter()
                .filter_map(|port| claimed.iter().find(|(other, _)| other == port))
                .map(|(port, owner)| {
                    format!("TCPポート {port} は、同時に起動するアプリ「{owner}」も使用予定です。")
                })
                .collect();
            if conflicts.is_empty() {
                let ports = app.configured_ports.iter();
                claimed.extend(ports.map(|port| (*port, app.status.id.as_str())));
                return None;
            }
            Some(format!(
                "起動前にポートの重複を検出しました:\n{}",
                conflicts.join("\n")
            ))
        })
        .collect()
}
