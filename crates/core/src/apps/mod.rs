//! 登録したJavaアプリの起動・停止・再起動。

mod config;
mod labels;
mod output;
mod readiness;
mod restart;
mod secret;
pub mod settings;
mod state;

pub use config::is_valid_id;
pub use readiness::{HealthCheck, Readiness};
pub use restart::{AutoRestart, AutoRestartStatus};

use std::{
    collections::{BTreeMap, HashMap},
    env, io,
    os::windows::{io::OwnedHandle, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::{
    git::{self, GitInfo, GitInspection},
    java::{self, JavaProcess, ProcessList},
    logs,
    paths::Paths,
    process::ProcessHandle,
};
use labels::{ProcessLabel, ProcessLabels};
use state::{Record, Records};

/// 補助プロセスとして呼ばれたことを示す、常駐プロセスの引数。
pub const SEND_CTRL_C_ARG: &str = "--send-ctrl-c";
/// この間に0以外で終了したら、起動の失敗とみなす。
const STARTUP_WINDOW: Duration = Duration::from_secs(2);
const GRACEFUL_TIMEOUT: Duration = Duration::from_secs(10);
const KILL_TIMEOUT: Duration = Duration::from_secs(5);
const HELPER_TIMEOUT: Duration = Duration::from_secs(5);
const FAILURE_LINES: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppError {
    pub code: &'static str,
    pub message: String,
}

impl AppError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AppState {
    Running,
    Stopped,
    /// 停止を頼んでいないのに、0以外で終了した。
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StopReason {
    /// 正常終了を頼んだ。
    Requested,
    /// 強制終了した。
    Forced,
    /// 自分で終了した。
    Exited,
    /// 常駐プロセスが動いていない間に終了した。
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub state: AppState,
    /// 起動完了の確認結果。確かめ方の設定がないか、動いていなければ `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readiness: Option<Readiness>,
    pub pid: Option<u32>,
    pub started_at: Option<DateTime<Utc>>,
    pub exit_code: Option<u32>,
    pub exited_at: Option<DateTime<Utc>>,
    /// 一度も起動していなければ `None`。
    pub stop_reason: Option<StopReason>,
    pub stdout_log: String,
    pub stderr_log: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_directory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitInfo>,
    /// 実行中プロセスのワークツリーまたは作業フォルダが削除されているか。
    #[serde(default)]
    pub orphaned_worktree: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoppedProcess {
    pub stopped: bool,
    pub pid: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessNameResult {
    pub pid: u32,
    pub display_name: Option<String>,
    pub process_name: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub working_directory: Option<String>,
    pub managed: bool,
    pub app_id: Option<String>,
}

/// 画面に出す内容。1回の調査の結果なので、互いに食い違わない。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    /// 登録した順。登録を消しても動いているアプリは末尾に加える。
    pub apps: Vec<AppOverview>,
    /// 管理対象ではないJava。
    pub external: Vec<JavaProcess>,
    pub unreadable_count: usize,
    pub apps_file: String,
    /// どのアプリのものか分からない、設定の誤り。
    pub config_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppOverview {
    #[serde(flatten)]
    pub status: AppStatus,
    pub registered: bool,
    /// 待ち受け中のTCPポート。調べられなければ `None`。
    pub ports: Option<Vec<u16>>,
    /// 設定されている予定TCPポート。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub configured_ports: Vec<u16>,
    /// 他アプリや他プロセスとの予定ポート重複警告。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub port_warnings: Vec<String>,
    /// この登録では起動できない理由。
    pub config_error: Option<String>,
}

/// アプリの管理。常駐プロセスに1つだけ置く。
///
/// 終了の監視はせず、問い合わせのたびにハンドルで確かめる。ハンドルを持つ限り、
/// 終了した後でも終了コードを読める。
pub struct Manager {
    paths: Paths,
    inner: Mutex<Inner>,
    /// アプリごとに、起動・停止・再起動を1つずつ行うための鍵。
    operations: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

#[derive(Default)]
struct Inner {
    records: Records,
    /// `Record::Running` のものだけを持つ。
    handles: HashMap<String, Arc<ProcessHandle>>,
    /// 起動完了を確かめるアプリの、最新の結果。
    readiness: HashMap<String, watch::Receiver<Readiness>>,
    /// 実行中のJavaプロセスに付けた任意の名前。
    labels: ProcessLabels,
}

impl Manager {
    /// 前の常駐プロセスの記録を読み、動き続けているアプリの管理を引き継ぐ。
    pub fn load(paths: Paths) -> io::Result<Self> {
        let mut inner = Inner {
            records: state::load(&paths.state_file())?,
            labels: labels::load(&paths.process_names_file())?,
            ..Default::default()
        };
        for (id, record) in &mut inner.records {
            let Record::Running {
                name,
                pid,
                created,
                log_run,
                health_check,
                ..
            } = record
            else {
                continue;
            };
            let same = ProcessHandle::open(*pid)
                .ok()
                .filter(|process| process.created().ok() == Some(*created));
            match same {
                Some(process) => {
                    let process = Arc::new(process);
                    if let Some(check) = health_check {
                        let receiver = readiness::watch(check.clone(), process.clone());
                        inner.readiness.insert(id.clone(), receiver);
                    }
                    inner.handles.insert(id.clone(), process);
                }
                None => {
                    *record = Record::Exited {
                        name: std::mem::take(name),
                        exit_code: None,
                        exited_at: None,
                        reason: StopReason::Unknown,
                        log_run: log_run.take(),
                    }
                }
            }
        }
        let manager = Self {
            paths,
            inner: Mutex::new(inner),
            operations: Mutex::default(),
        };
        drop(manager.refreshed());
        Ok(manager)
    }

    pub fn status(&self, id: &str) -> Result<AppStatus, AppError> {
        let configured = config::find(&self.paths.apps_file(), id).ok();
        let inner = self.refreshed();
        if let Some(record) = inner.records.get(id) {
            let mut status = self.describe(id, record);
            status.readiness = inner.readiness_of(id);
            if let Some(pid) = status.pid {
                status.display_name = inner.label_for(pid);
            }
            if status.state != AppState::Running
                && let Some(config) = configured
            {
                status.working_directory =
                    Some(config.working_directory.to_string_lossy().into_owned());
                status.git = git::resolve(&config.working_directory, config.git.as_ref());
            } else if status.state == AppState::Running
                && status.working_directory.is_none()
                && let Some(config) = configured
            {
                let wd = config.working_directory.to_string_lossy().into_owned();
                status.git = git::resolve(&config.working_directory, config.git.as_ref());
                status.orphaned_worktree = !config.working_directory.exists()
                    || status.git.as_ref().is_some_and(|git| git.missing);
                status.working_directory = Some(wd);
            }
            return Ok(status);
        }
        drop(inner);
        let config = config::find(&self.paths.apps_file(), id)?;
        let git = git::resolve(&config.working_directory, config.git.as_ref());
        Ok(AppStatus {
            name: config.name.unwrap_or_else(|| id.to_owned()),
            working_directory: Some(config.working_directory.to_string_lossy().into_owned()),
            git,
            ..self.blank_status(id)
        })
    }

    pub async fn inspect_git(&self, path: String) -> GitInspection {
        tokio::task::spawn_blocking(move || git::inspect(Path::new(&path)))
            .await
            .unwrap_or_default()
    }

    pub async fn app_settings(
        &self,
        id: Option<String>,
    ) -> Result<settings::SettingsView, AppError> {
        let file = self.paths.apps_file();
        tokio::task::spawn_blocking(move || settings::read(&file, id.as_deref()))
            .await
            .map_err(|error| AppError::new("settings_io", error.to_string()))?
    }

    pub async fn save_app_settings(
        &self,
        draft: settings::SaveSettings,
    ) -> Result<settings::SaveResult, AppError> {
        let file = self.paths.apps_file();
        let processes = {
            let inner = self.refreshed();
            inner
                .records
                .iter()
                .map(|(id, record)| {
                    let pid = inner.handles.get(id).map(|process| process.pid);
                    let git = match record {
                        Record::Running { git, .. } => git.clone(),
                        Record::Exited { .. } => None,
                    };
                    (id.clone(), settings::RunningInfo { pid, git })
                })
                .collect()
        };
        tokio::task::spawn_blocking(move || settings::save(&file, draft, &processes))
            .await
            .map_err(|error| AppError::new("settings_io", error.to_string()))?
    }

    pub async fn delete_app_settings(
        &self,
        id: String,
        revision: String,
    ) -> Result<settings::DeleteResult, AppError> {
        let file = self.paths.apps_file();
        tokio::task::spawn_blocking(move || settings::delete(&file, &revision, &id))
            .await
            .map_err(|error| AppError::new("settings_io", error.to_string()))?
    }

    pub async fn logs(&self, id: &str, lines: u16) -> Result<logs::LogTail, AppError> {
        if !is_valid_id(id) || !(1..=logs::MAX_TAIL_LINES).contains(&lines) {
            return Err(AppError::new(
                "invalid_arguments",
                format!(
                    "アプリIDと1〜{}の行数を指定してください",
                    logs::MAX_TAIL_LINES
                ),
            ));
        }
        self.status(id)?;
        let (paths, app_id) = (self.paths.clone(), id.to_owned());
        tokio::task::spawn_blocking(move || logs::tail(&paths, &app_id, lines))
            .await
            .map_err(|error| AppError::new("log_read_failed", error.to_string()))?
            .map_err(|error| {
                let code = if error.kind() == io::ErrorKind::PermissionDenied {
                    "access_denied"
                } else {
                    "log_read_failed"
                };
                AppError::new(code, format!("アプリ「{id}」のログを読めません: {error}"))
            })
    }

    pub(crate) fn prune_logs(&self) {
        logs::prune(&self.paths);
    }

    pub async fn start(&self, id: &str, allow_port_conflict: bool) -> Result<AppStatus, AppError> {
        let operation = self.operation(id);
        let _guard = operation.lock().await;
        self.launch(id, allow_port_conflict).await
    }

    pub async fn stop(&self, id: &str, force: bool) -> Result<AppStatus, AppError> {
        if force {
            // 正常終了を待っている間でも割り込めるよう、鍵を取らない。
            return self.kill(id).await;
        }
        let operation = self.operation(id);
        let _guard = operation.lock().await;
        self.ask_to_exit(id).await
    }

    pub async fn restart(
        &self,
        id: &str,
        allow_port_conflict: bool,
    ) -> Result<AppStatus, AppError> {
        let operation = self.operation(id);
        let _guard = operation.lock().await;
        // 設定の誤りや他プロセスのポート重複で起動できないのに、動いているアプリを止めない。
        let config = config::find(&self.paths.apps_file(), id)?;
        config.command()?;
        if !allow_port_conflict {
            let own_pid = self.refreshed().handles.get(id).map(|process| process.pid);
            self.check_port_conflicts(&config, own_pid).await?;
        }
        self.ask_to_exit(id).await?;
        self.launch(id, allow_port_conflict).await
    }

    /// 実行中のJavaプロセスに、管理対象かどうかを付けて返す。
    pub async fn list(&self) -> io::Result<ProcessList> {
        // 調べている間も、他の接続に応答できるようにする。
        let mut list = tokio::task::spawn_blocking(java::list)
            .await
            .map_err(io::Error::other)??;
        let inner = self.refreshed();
        for process in &mut list.processes {
            process.app_id = inner.managed_id(process.pid);
            process.managed = process.app_id.is_some();
            process.display_name = inner.label_for(process.pid);
        }
        Ok(list)
    }

    pub async fn overview(&self) -> io::Result<Overview> {
        let list = self.list().await?;
        let (managed, external): (Vec<_>, Vec<_>) = list
            .processes
            .into_iter()
            .partition(|process| process.managed);
        let file = self.paths.apps_file();
        let (summaries, config_error) = match config::summaries(&file) {
            Ok(result) => result,
            Err(e) => (Vec::new(), Some(e.message)),
        };

        let listeners = tokio::task::spawn_blocking(java::listening_ports)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let inner = self.refreshed();
        let running_owners: BTreeMap<u32, (String, Option<GitInfo>)> = inner
            .handles
            .iter()
            .map(|(id, process)| {
                let git = match inner.records.get(id) {
                    Some(Record::Running { git, .. }) => git.clone(),
                    _ => None,
                };
                (process.pid, (id.clone(), git))
            })
            .collect();
        let summary_ports: Vec<(String, Vec<u16>)> = summaries
            .iter()
            .map(|summary| (summary.id.clone(), summary.ports.clone()))
            .collect();

        let entry = |mut status: AppStatus,
                     configured_wd: Option<String>,
                     configured_git: Option<&crate::git::GitConfig>,
                     configured_ports: Vec<u16>,
                     config_error: Option<String>,
                     registered: bool| {
            let process = managed
                .iter()
                .find(|process| Some(process.pid) == status.pid);
            if status.state == AppState::Running {
                status.readiness = inner.readiness_of(&status.id);
                if let Some(pid) = status.pid {
                    status.display_name = inner.label_for(pid);
                }
                if status.working_directory.is_none() {
                    status.working_directory = process
                        .and_then(|process| process.working_directory.clone())
                        .or(configured_wd);
                }
                if status.git.is_none()
                    && let Some(wd) = status.working_directory.as_deref()
                {
                    status.git = git::resolve(Path::new(wd), configured_git);
                }
                if let Some(wd) = status.working_directory.as_deref()
                    && !Path::new(wd).exists()
                {
                    status.orphaned_worktree = true;
                    if let Some(git) = status.git.as_mut() {
                        git.missing = true;
                    }
                }
            } else {
                status.working_directory = configured_wd;
                status.git = status
                    .working_directory
                    .as_deref()
                    .and_then(|wd| git::resolve(Path::new(wd), configured_git));
                status.orphaned_worktree = false;
            }

            let port_warnings = collect_port_warnings(
                &status.id,
                &configured_ports,
                status.pid,
                &summary_ports,
                &listeners,
                &running_owners,
            );
            AppOverview {
                ports: match (process, status.state) {
                    (Some(process), _) => process.ports.clone(),
                    // 起動した直後で、まだJavaとして見つからない。
                    (None, AppState::Running) => None,
                    (None, _) => Some(Vec::new()),
                },
                configured_ports,
                port_warnings,
                config_error,
                status,
                registered,
            }
        };
        let mut apps: Vec<AppOverview> = summaries
            .into_iter()
            .map(|summary| {
                let mut status = match inner.records.get(&summary.id) {
                    Some(record) => self.describe(&summary.id, record),
                    None => self.blank_status(&summary.id),
                };
                // 動いていない間に名前を変えたら、すぐに反映する。
                if status.state != AppState::Running {
                    status.name = summary.name.unwrap_or(summary.id);
                }
                entry(
                    status,
                    summary.working_directory,
                    summary.git.as_ref(),
                    summary.ports,
                    summary.error,
                    true,
                )
            })
            .collect();
        for (id, record) in &inner.records {
            if inner.handles.contains_key(id) && apps.iter().all(|app| app.status.id != *id) {
                apps.push(entry(
                    self.describe(id, record),
                    None,
                    None,
                    Vec::new(),
                    None,
                    false,
                ));
            }
        }
        Ok(Overview {
            apps,
            external,
            unreadable_count: list.unreadable_count,
            apps_file: file.to_string_lossy().into_owned(),
            config_error,
        })
    }

    /// 管理対象ではないJavaを強制終了する。PIDの再利用で別のプロセスを止めないよう、
    /// 利用者が確認した起動時刻と照合し、確認したハンドルのまま止める。
    pub async fn stop_external(
        &self,
        pid: u32,
        started_at: DateTime<Utc>,
    ) -> Result<StoppedProcess, AppError> {
        if let Some(id) = self.refreshed().managed_id(pid) {
            return Err(AppError::new(
                "managed_process",
                format!("PID {pid} は管理対象です。`java-manager stop {id}` で停止してください"),
            ));
        }
        let failed = |e: io::Error| match e.kind() {
            io::ErrorKind::PermissionDenied => AppError::new(
                "access_denied",
                format!("PID {pid} を停止する権限がありません"),
            ),
            _ => AppError::new("stop_failed", format!("PID {pid} を停止できません: {e}")),
        };
        let gone = || {
            AppError::new(
                "process_not_found",
                format!("PID {pid} の、確認したJavaプロセスはもうありません"),
            )
        };
        let process = ProcessHandle::open(pid).map_err(|e| match e.kind() {
            io::ErrorKind::PermissionDenied => failed(e),
            _ => gone(),
        })?;
        let same = process.started_at().map_err(failed)?.timestamp() == started_at.timestamp();
        if !same || process.exit().map_err(failed)?.is_some() || !java::is_java(pid) {
            return Err(gone());
        }
        process.terminate().map_err(failed)?;
        match process.wait(KILL_TIMEOUT).await.map_err(failed)? {
            Some(_) => Ok(StoppedProcess { stopped: true, pid }),
            None => Err(failed(io::ErrorKind::TimedOut.into())),
        }
    }

    /// 実行中のJavaプロセスに任意の名前を設定・変更・解除する。
    /// PIDの再利用で無関係なプロセスに名前が残らないよう、起動時刻と紐付けて保存する。
    pub async fn set_process_name(
        &self,
        pid: u32,
        name: Option<String>,
    ) -> Result<ProcessNameResult, AppError> {
        if pid == 0 {
            return Err(AppError::new(
                "invalid_arguments",
                "PIDは1以上の整数で指定してください",
            ));
        }
        let normalized = labels::normalize_name(name)?;
        let inspected = tokio::task::spawn_blocking(move || inspect_running_java(pid))
            .await
            .map_err(|error| AppError::new("process_name_failed", error.to_string()))??;

        let (display_name, app_id, fallback_created) = {
            let mut inner = self.refreshed();
            match (normalized, inspected) {
                (Some(label_name), Some(created)) => {
                    let previous = inner.labels.insert(
                        pid,
                        ProcessLabel {
                            created,
                            name: label_name.clone(),
                        },
                    );
                    if let Err(error) =
                        labels::save(&self.paths.process_names_file(), &inner.labels)
                    {
                        match previous {
                            Some(previous) => inner.labels.insert(pid, previous),
                            None => inner.labels.remove(&pid),
                        };
                        return Err(AppError::new(
                            "process_name_io",
                            format!("プロセス名を保存できません: {error}"),
                        ));
                    }
                    let app_id = inner.managed_id(pid);
                    (Some(label_name), app_id, Some(created))
                }
                (Some(_), None) => {
                    return Err(AppError::new(
                        "process_not_found",
                        format!("PID {pid} の実行中のJavaプロセスは見つかりません"),
                    ));
                }
                (None, inspected) => {
                    let existed = inner.labels.remove(&pid).is_some();
                    if !existed && inspected.is_none() {
                        return Err(AppError::new(
                            "process_not_found",
                            format!("PID {pid} の実行中のJavaプロセスは見つかりません"),
                        ));
                    }
                    if existed
                        && let Err(error) =
                            labels::save(&self.paths.process_names_file(), &inner.labels)
                    {
                        return Err(AppError::new(
                            "process_name_io",
                            format!("プロセス名を更新できません: {error}"),
                        ));
                    }
                    let app_id = inner.managed_id(pid);
                    (None, app_id, inspected)
                }
            }
        };

        let live = self.find_live_process(pid).await;
        Ok(ProcessNameResult {
            pid,
            display_name,
            process_name: live.as_ref().map(|p| p.name.clone()),
            started_at: live
                .as_ref()
                .and_then(|p| p.started_at)
                .or_else(|| fallback_created.and_then(crate::process::to_datetime)),
            working_directory: live.and_then(|p| p.working_directory),
            managed: app_id.is_some(),
            app_id,
        })
    }

    async fn find_live_process(&self, pid: u32) -> Option<JavaProcess> {
        self.list()
            .await
            .ok()?
            .processes
            .into_iter()
            .find(|process| process.pid == pid)
    }

    async fn check_port_conflicts(
        &self,
        config: &config::AppConfig,
        own_pid: Option<u32>,
    ) -> Result<(), AppError> {
        if config.ports.is_empty() {
            return Ok(());
        }
        let listeners = tokio::task::spawn_blocking(java::listening_ports)
            .await
            .map_err(|error| AppError::new("port_check_failed", error.to_string()))?
            .unwrap_or_default();
        let running_owners: BTreeMap<u32, (String, Option<GitInfo>)> = {
            let inner = self.refreshed();
            inner
                .handles
                .iter()
                .map(|(id, process)| {
                    let git = match inner.records.get(id) {
                        Some(Record::Running { git, .. }) => git.clone(),
                        _ => None,
                    };
                    (process.pid, (id.clone(), git))
                })
                .collect()
        };
        let mut conflicts = Vec::new();
        for &port in &config.ports {
            let mut pids: Vec<u32> = listeners
                .iter()
                .filter(|(pid, ports)| Some(**pid) != own_pid && ports.contains(&port))
                .map(|(pid, _)| *pid)
                .collect();
            pids.sort_unstable();
            for pid in pids {
                let owner = format_pid_owner(pid, &running_owners);
                conflicts.push(format!("TCPポート {port} は{owner}が使用中です。"));
            }
        }
        if conflicts.is_empty() {
            Ok(())
        } else {
            Err(AppError::new(
                "port_conflict",
                format!(
                    "起動前にポートの重複を検出しました:\n{}",
                    conflicts.join("\n")
                ),
            ))
        }
    }

    async fn launch(&self, id: &str, allow_port_conflict: bool) -> Result<AppStatus, AppError> {
        if let Some(process) = self.refreshed().handles.get(id) {
            return Err(AppError::new(
                "already_running",
                format!("アプリ「{id}」は既に実行中です（PID {}）", process.pid),
            ));
        }
        let config = config::find(&self.paths.apps_file(), id)?;
        let mut command = config.command()?;
        if !allow_port_conflict {
            self.check_port_conflicts(&config, None).await?;
        }
        let working_directory = config.working_directory.to_string_lossy().into_owned();
        let git_info = git::resolve(&config.working_directory, config.git.as_ref());
        let failed = |message: String| {
            let message = format!("アプリ「{id}」を起動できません: {message}");
            AppError::new("app_start_failed", message)
        };
        let (paths, app_id) = (self.paths.clone(), id.to_owned());
        let days = config.log_retention_days.unwrap_or(logs::DEFAULT_DAYS);
        let capture =
            tokio::task::spawn_blocking(move || logs::launch_collector(&paths, &app_id, days))
                .await
                .map_err(|e| failed(e.to_string()))?
                .map_err(|e| failed(format!("ログの収集を始められません: {e}")))?;
        let (stdout, stderr) = capture.files;
        // 専用の隠しコンソールを持たせ、停止のときにそこへCtrl+Cを送る。
        let child = command
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(capture.stdout)
            .stderr(capture.stderr)
            .spawn()
            .map_err(|e| failed(e.to_string()))?;
        // Javaの終了時に収集プロセスへEOFが届くよう、親側の書き口を手放す。
        drop(command);
        let process = Arc::new(ProcessHandle::new(child.id(), OwnedHandle::from(child)));

        let remembered = process.created().and_then(|created| {
            let record = Record::Running {
                name: config.name.unwrap_or_else(|| id.to_owned()),
                pid: process.pid,
                created,
                stop_requested: None,
                log_run: Some(capture.run),
                working_directory: Some(working_directory),
                git: git_info,
                health_check: config.health_check.clone(),
            };
            self.remember(id, record, config.health_check, &process)
        });
        if let Err(e) = remembered {
            // 記録できないと、常駐プロセスが入れ替わったときに管理を引き継げない。
            let _ = process.terminate_tree();
            return Err(failed(format!("状態を保存できません: {e}")));
        }

        let _ = process.wait(STARTUP_WINDOW).await;
        let status = self.status(id)?;
        if status.state == AppState::Failed {
            let _ = capture.worker.wait(Duration::from_secs(1)).await;
            let code = status.exit_code.unwrap_or_default();
            let mut message = format!("すぐに終了しました（終了コード {}）", code.cast_signed());
            for file in [&stderr, &stdout] {
                let text = output::tail(file, FAILURE_LINES);
                if !text.is_empty() {
                    message.push_str(&format!("\n--- {}\n{text}", file.display()));
                }
            }
            return Err(failed(message));
        }
        Ok(status)
    }

    fn remember(
        &self,
        id: &str,
        record: Record,
        health_check: Option<HealthCheck>,
        process: &Arc<ProcessHandle>,
    ) -> io::Result<()> {
        let mut inner = self.lock();
        let previous = inner.records.insert(id.to_owned(), record);
        if let Err(e) = state::save(&self.paths.state_file(), &inner.records) {
            match previous {
                Some(previous) => inner.records.insert(id.to_owned(), previous),
                None => inner.records.remove(id),
            };
            return Err(e);
        }
        inner.handles.insert(id.to_owned(), process.clone());
        if let Some(check) = health_check {
            let receiver = readiness::watch(check, process.clone());
            inner.readiness.insert(id.to_owned(), receiver);
        }
        Ok(())
    }

    async fn ask_to_exit(&self, id: &str) -> Result<AppStatus, AppError> {
        let Some(process) = self.begin_stop(id, StopReason::Requested) else {
            return self.status(id);
        };
        let failed = |e: io::Error| {
            AppError::new(
                "stop_failed",
                format!("アプリ「{id}」に終了を頼めません: {e}。`--force` で強制終了できます"),
            )
        };
        if let Err(e) = send_ctrl_c(process.pid).await
            && process.exit().map_err(failed)?.is_none()
        {
            return Err(failed(e));
        }
        match process.wait(GRACEFUL_TIMEOUT).await.map_err(failed)? {
            Some(_) => self.status(id),
            None => Err(AppError::new(
                "stop_timeout",
                format!(
                    "アプリ「{id}」（PID {}）は{}秒待っても終了しません。まだ動いています。`java-manager stop {id} --force` で強制終了できます",
                    process.pid,
                    GRACEFUL_TIMEOUT.as_secs()
                ),
            )),
        }
    }

    async fn kill(&self, id: &str) -> Result<AppStatus, AppError> {
        let Some(process) = self.begin_stop(id, StopReason::Forced) else {
            return self.status(id);
        };
        let failed = |e: io::Error| {
            AppError::new(
                "stop_failed",
                format!("アプリ「{id}」を強制終了できません: {e}"),
            )
        };
        process.terminate_tree().map_err(failed)?;
        match process.wait(KILL_TIMEOUT).await.map_err(failed)? {
            Some(_) => self.status(id),
            None => Err(failed(io::ErrorKind::TimedOut.into())),
        }
    }

    /// 停止を頼んだことを記録し、対象のハンドルを返す。動いていなければ `None`。
    fn begin_stop(&self, id: &str, reason: StopReason) -> Option<Arc<ProcessHandle>> {
        let mut inner = self.refreshed();
        let process = inner.handles.get(id)?.clone();
        if let Some(Record::Running { stop_requested, .. }) = inner.records.get_mut(id) {
            *stop_requested = Some(reason);
        }
        // 保存できなくても停止は続ける。失われるのは、終了した理由の区別だけ。
        let _ = state::save(&self.paths.state_file(), &inner.records);
        Some(process)
    }

    /// 終了したアプリの記録を更新してから返す。
    fn refreshed(&self) -> MutexGuard<'_, Inner> {
        let mut guard = self.lock();
        let inner = &mut *guard;
        let before = inner.handles.len();
        inner.handles.retain(|id, process| {
            let Ok(Some(exit)) = process.exit() else {
                return true;
            };
            if let Some(record) = inner.records.get_mut(id)
                && let Record::Running {
                    name,
                    stop_requested,
                    log_run,
                    ..
                } = record
            {
                *record = Record::Exited {
                    name: std::mem::take(name),
                    exit_code: Some(exit.code),
                    exited_at: exit.at,
                    reason: stop_requested.unwrap_or(StopReason::Exited),
                    log_run: log_run.take(),
                };
            }
            false
        });
        if inner.handles.len() != before {
            let handles = &inner.handles;
            inner.readiness.retain(|id, _| handles.contains_key(id));
            // 保存できなくても、動いている間の答えは正しい。
            let _ = state::save(&self.paths.state_file(), &inner.records);
        }
        inner.prune_labels(&self.paths);
        guard
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn operation(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut operations = self
            .operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        operations.entry(id.to_owned()).or_default().clone()
    }

    fn blank_status(&self, id: &str) -> AppStatus {
        let (stdout, stderr) = self.paths.logs(id);
        AppStatus {
            id: id.to_owned(),
            name: id.to_owned(),
            display_name: None,
            state: AppState::Stopped,
            readiness: None,
            pid: None,
            started_at: None,
            exit_code: None,
            exited_at: None,
            stop_reason: None,
            stdout_log: stdout.to_string_lossy().into_owned(),
            stderr_log: stderr.to_string_lossy().into_owned(),
            working_directory: None,
            git: None,
            orphaned_worktree: false,
        }
    }

    fn describe(&self, id: &str, record: &Record) -> AppStatus {
        let (stdout, stderr) = logs::status_files(&self.paths, id, record.log_run());
        let blank = AppStatus {
            stdout_log: stdout.to_string_lossy().into_owned(),
            stderr_log: stderr.to_string_lossy().into_owned(),
            ..self.blank_status(id)
        };
        match record.clone() {
            Record::Running {
                name,
                pid,
                created,
                working_directory,
                git,
                ..
            } => {
                let wd_path = working_directory.as_deref().map(Path::new);
                let live_git = git
                    .as_ref()
                    .map(|recorded| git::refresh_recorded(recorded, wd_path))
                    .or_else(|| wd_path.and_then(git::detect));
                let orphaned_worktree = live_git.as_ref().is_some_and(|info| info.missing)
                    || wd_path.is_some_and(|path| !path.exists());
                AppStatus {
                    name,
                    state: AppState::Running,
                    pid: Some(pid),
                    started_at: crate::process::to_datetime(created),
                    working_directory,
                    git: live_git,
                    orphaned_worktree,
                    ..blank
                }
            }
            Record::Exited {
                name,
                exit_code,
                exited_at,
                reason,
                ..
            } => AppStatus {
                name,
                state: match (reason, exit_code) {
                    (StopReason::Exited, Some(code)) if code != 0 => AppState::Failed,
                    _ => AppState::Stopped,
                },
                exit_code,
                exited_at,
                stop_reason: Some(reason),
                ..blank
            },
        }
    }
}

impl Inner {
    fn managed_id(&self, pid: u32) -> Option<String> {
        self.handles
            .iter()
            .find(|(_, process)| process.pid == pid)
            .map(|(id, _)| id.clone())
    }

    fn readiness_of(&self, id: &str) -> Option<Readiness> {
        self.readiness.get(id).map(|receiver| *receiver.borrow())
    }

    fn label_for(&self, pid: u32) -> Option<String> {
        self.labels.get(&pid).map(|label| label.name.clone())
    }

    /// 終了したプロセスや起動時刻が変わったPIDのラベルを自動で整理する。
    fn prune_labels(&mut self, paths: &Paths) {
        if self.labels.is_empty() {
            return;
        }
        let before = self.labels.len();
        self.labels.retain(|&pid, label| {
            let Ok(process) = ProcessHandle::open(pid) else {
                return false;
            };
            process.exit().ok() == Some(None) && process.created().ok() == Some(label.created)
        });
        if self.labels.len() != before {
            let _ = labels::save(&paths.process_names_file(), &self.labels);
        }
    }
}

fn inspect_running_java(pid: u32) -> Result<Option<u64>, AppError> {
    let process = match ProcessHandle::open(pid) {
        Ok(process) => process,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            return Err(AppError::new(
                "access_denied",
                format!("PID {pid} を確認する権限がありません"),
            ));
        }
        Err(_) => return Ok(None),
    };
    let alive = process.exit().ok() == Some(None);
    if !alive || !java::is_java(pid) {
        return Ok(None);
    }
    process
        .created()
        .map(Some)
        .map_err(|error| AppError::new("process_name_failed", error.to_string()))
}

fn format_pid_owner(pid: u32, running_owners: &BTreeMap<u32, (String, Option<GitInfo>)>) -> String {
    running_owners
        .get(&pid)
        .map(|(id, git)| match git {
            Some(git) => format!("アプリ「{id}」（{} / PID {pid}）", git.label()),
            None => format!("アプリ「{id}」（PID {pid}）"),
        })
        .unwrap_or_else(|| format!("PID {pid}"))
}

fn collect_port_warnings(
    id: &str,
    configured_ports: &[u16],
    own_pid: Option<u32>,
    all_apps: &[(String, Vec<u16>)],
    listeners: &HashMap<u32, Vec<u16>>,
    running_owners: &BTreeMap<u32, (String, Option<GitInfo>)>,
) -> Vec<String> {
    if configured_ports.is_empty() {
        return Vec::new();
    }
    let mut warnings = Vec::new();
    for &port in configured_ports {
        for (other_id, other_ports) in all_apps {
            if !other_id.eq_ignore_ascii_case(id) && other_ports.contains(&port) {
                warnings.push(format!(
                    "TCPポート {port} はアプリ「{other_id}」でも使用予定です。"
                ));
            }
        }
        let mut pids: Vec<u32> = listeners
            .iter()
            .filter(|(pid, ports)| Some(**pid) != own_pid && ports.contains(&port))
            .map(|(pid, _)| *pid)
            .collect();
        pids.sort_unstable();
        for pid in pids {
            let owner = format_pid_owner(pid, running_owners);
            warnings.push(format!("TCPポート {port} は{owner}が使用中です。"));
        }
    }
    warnings
}

/// コンソールの切り替えは呼び出したプロセス全体に影響するため、補助プロセスに任せる。
async fn send_ctrl_c(pid: u32) -> io::Result<()> {
    let helper = Command::new(env::current_exe()?)
        .args([SEND_CTRL_C_ARG, &pid.to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let helper = ProcessHandle::new(helper.id(), OwnedHandle::from(helper));
    match helper.wait(HELPER_TIMEOUT).await? {
        Some(exit) if exit.code == 0 => Ok(()),
        Some(exit) => Err(io::Error::from_raw_os_error(exit.code.cast_signed())),
        None => {
            helper.terminate()?;
            Err(io::ErrorKind::TimedOut.into())
        }
    }
}
