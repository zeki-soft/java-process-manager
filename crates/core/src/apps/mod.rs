//! 登録したJavaアプリの起動・停止・再起動。

mod build;
mod config;
mod labels;
mod links;
mod output;
mod readiness;
mod restart;
mod secret;
pub mod settings;
mod state;

pub(crate) use build::MAX_TIMEOUT as MAX_BUILD_TIMEOUT;
pub use config::is_valid_id;
pub use links::Link;
pub use readiness::{HealthCheck, Readiness};
pub use restart::{AutoRestart, AutoRestartStatus};

use std::{
    collections::{BTreeMap, HashMap},
    env, fs, io,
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
    logs::{self, LogMatches, LogQuery},
    paths::Paths,
    process::ProcessHandle,
    usage::{Sampler, logical_processors},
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

/// 起動と再起動のしかた。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LaunchOptions {
    /// 予定ポートの重複を調べない。
    pub allow_port_conflict: bool,
    /// 起動の前に、設定されたビルドを行う。
    pub build: bool,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// 起動からの秒数。動いていなければ `None`。
    pub uptime_seconds: Option<u64>,
    /// PC全体を100%としたCPU使用率。一覧と状態の問い合わせでだけ測る。
    pub cpu_percent: Option<f64>,
    /// 使っている物理メモリ（ワーキングセット）。一覧と状態の問い合わせでだけ測る。
    pub memory_bytes: Option<u64>,
    pub exit_code: Option<u32>,
    pub exited_at: Option<DateTime<Utc>>,
    /// 一度も起動していなければ `None`。
    pub stop_reason: Option<StopReason>,
    /// 自動再起動の進み具合。関わっていなければ `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_restart: Option<AutoRestartStatus>,
    /// ビルドを始めた時刻。ビルドしている間だけ入る。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub building_since: Option<DateTime<Utc>>,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    /// 登録した順。登録を消しても動いているアプリは末尾に加える。
    pub apps: Vec<AppOverview>,
    /// 管理対象ではないJava。
    pub external: Vec<JavaProcess>,
    pub unreadable_count: usize,
    /// PC全体のスレッド数。`cpu_percent` が何スレッド分かを求めるのに使う。
    pub logical_processors: u32,
    pub apps_file: String,
    /// どのアプリのものか分からない、設定の誤り。
    pub config_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppOverview {
    #[serde(flatten)]
    pub status: AppStatus,
    pub registered: bool,
    /// 設定されているグループ。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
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
    /// ビルドしてから起動できるか。`config_error` もあれば、jarやクラスがまだないことを示す。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_build: bool,
    /// 管理画面からブラウザで開くURL。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_urls: Vec<Link>,
}

/// `port_conflict` の文の始まり。続けて、重複の相手を1行ずつ示す。
pub const PORT_CONFLICT_SUMMARY: &str = "起動前にポートの重複を検出しました";

/// アプリの管理。常駐プロセスに1つだけ置く。
///
/// 終了は、問い合わせのたびと `supervise` でハンドルを見て確かめる。ハンドルを持つ限り、
/// 終了した後でも終了コードを読める。
pub struct Manager {
    paths: Paths,
    inner: Mutex<Inner>,
    /// アプリごとに、起動・停止・再起動を1つずつ行うための鍵。
    operations: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// 今のサインイン。調べられなければ `None`。
    logon_session: Option<u64>,
    usage: Sampler,
}

#[derive(Default)]
struct Inner {
    records: Records,
    /// `Record::Running` のものだけを持つ。
    handles: HashMap<String, Arc<ProcessHandle>>,
    /// 起動完了を確かめるアプリの、最新の結果。
    readiness: HashMap<String, watch::Receiver<Readiness>>,
    /// 進行中のビルド。`BuildSlot` が消すまで残る。
    builds: HashMap<String, build::InProgress>,
    /// 強制停止を頼まれた回数。進行中の起動や再起動を取りやめるために使う。
    forced_stops: HashMap<String, u64>,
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
        let logon_session = crate::process::logon_session().ok();
        for (id, record) in &mut inner.records {
            // サインアウトやPCの再起動で落ちたアプリを、次のサインインで起動しない。
            if let Record::Exited {
                auto_restart,
                logon_session: planned,
                ..
            } = record
                && (planned.is_none() || *planned != logon_session)
                && auto_restart.as_ref().is_some_and(|plan| plan.is_waiting())
            {
                *auto_restart = None;
            }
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
                        auto_restart: None,
                        logon_session: None,
                    }
                }
            }
        }
        let manager = Self {
            paths,
            inner: Mutex::new(inner),
            operations: Mutex::default(),
            logon_session,
            usage: Sampler::default(),
        };
        drop(manager.refreshed());
        Ok(manager)
    }

    /// 使用量まで含めた状態。初めて測るときは、少し時間がかかる。
    pub async fn measured_status(&self, id: &str) -> Result<AppStatus, AppError> {
        let pid = self.refreshed().handles.get(id).map(|process| process.pid);
        let usages = match pid {
            Some(pid) => self.usage.measure(&[pid]).await,
            None => HashMap::new(),
        };
        // 測っている間に変わることがあるので、状態は後から読む。
        let mut status = self.status(id)?;
        if let Some(usage) = status.pid.and_then(|pid| usages.get(&pid)) {
            status.cpu_percent = usage.cpu_percent;
            status.memory_bytes = usage.memory_bytes;
        }
        Ok(status)
    }

    pub fn status(&self, id: &str) -> Result<AppStatus, AppError> {
        let configured = config::find(&self.paths.apps_file(), id).ok();
        let inner = self.refreshed();
        if let Some(record) = inner.records.get(id) {
            let mut status = self.describe(id, record);
            status.building_since = inner.building_since(id);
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
        let building_since = inner.building_since(id);
        drop(inner);
        let config = config::find(&self.paths.apps_file(), id)?;
        let git = git::resolve(&config.working_directory, config.git.as_ref());
        Ok(AppStatus {
            name: config.name.unwrap_or_else(|| id.to_owned()),
            working_directory: Some(config.working_directory.to_string_lossy().into_owned()),
            git,
            building_since,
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

    pub async fn logs(&self, id: &str, lines: u16, build: bool) -> Result<logs::LogTail, AppError> {
        if !is_valid_id(id) || !(1..=logs::MAX_TAIL_LINES).contains(&lines) {
            return Err(AppError::new(
                "invalid_arguments",
                format!(
                    "アプリIDと1〜{}の行数を指定してください",
                    logs::MAX_TAIL_LINES
                ),
            ));
        }
        let read = if build { logs::build_tail } else { logs::tail };
        self.read_logs(id, move |paths, id| read(paths, id, lines))
            .await
    }

    /// 最新の起動のログ全体から探す。
    pub async fn search_logs(&self, id: &str, query: LogQuery) -> Result<LogMatches, AppError> {
        query
            .check()
            .map_err(|message| AppError::new("invalid_arguments", message))?;
        self.read_logs(id, move |paths, id| logs::grep(paths, id, &query))
            .await
    }

    async fn read_logs<T: Send + 'static>(
        &self,
        id: &str,
        read: impl FnOnce(&Paths, &str) -> io::Result<T> + Send + 'static,
    ) -> Result<T, AppError> {
        self.status(id)?;
        let (paths, app_id) = (self.paths.clone(), id.to_owned());
        tokio::task::spawn_blocking(move || read(&paths, &app_id))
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

    /// 終了したアプリを確かめ、時刻が来た自動再起動を始める。定期的に呼ぶ。
    pub(crate) fn supervise(self: &Arc<Self>) {
        for id in self.due_restarts() {
            // ほかの操作の途中なら、次の機会に見直す。
            let Ok(guard) = self.operation(&id).try_lock_owned() else {
                continue;
            };
            let manager = self.clone();
            tokio::spawn(async move {
                let _guard = guard;
                manager.retry(&id).await;
            });
        }
    }

    /// 立ち直ったアプリの回数を戻し、不要になった予定を消してから、起動するものを返す。
    fn due_restarts(&self) -> Vec<String> {
        let mut guard = self.refreshed();
        let Inner {
            records, readiness, ..
        } = &mut *guard;
        let now = Utc::now();
        let mut due = Vec::new();
        let mut changed = false;
        for (id, record) in records.iter_mut() {
            match record {
                Record::Running {
                    created,
                    auto_restart: auto_restart @ Some(_),
                    ..
                } => {
                    let ready = readiness
                        .get(id)
                        .is_none_or(|receiver| *receiver.borrow() == Readiness::Ready);
                    if ready && ran_for(*created, now).is_some_and(|ran| ran >= restart::STABLE) {
                        *auto_restart = None;
                        changed = true;
                    }
                }
                Record::Exited { auto_restart, .. } => {
                    let Some(at) = auto_restart.as_ref().and_then(|plan| plan.next_retry_at) else {
                        continue;
                    };
                    let wanted = match config::find(&self.paths.apps_file(), id) {
                        Ok(config) => config.auto_restart.is_some(),
                        // 編集の途中などで読めないだけなら、予定は残す。
                        Err(error) => error.code != "app_not_found",
                    };
                    if !wanted {
                        *auto_restart = None;
                        changed = true;
                    } else if at <= now {
                        due.push(id.clone());
                    }
                }
                Record::Running { .. } => {}
            }
        }
        if changed {
            let _ = state::save(&self.paths.state_file(), records);
        }
        due
    }

    /// 予定していた再起動を行う。アプリの操作の鍵を取ってから呼ぶ。
    async fn retry(&self, id: &str) {
        let forced_stops = self.forced_stops(id);
        let Some(plan) = self.lock().waiting_restart(id).cloned() else {
            return;
        };
        let launched = self.launch(id, false, Some(plan.clone()), forced_stops);
        let Err(error) = launched.await else {
            return;
        };
        let policy = config::find(&self.paths.apps_file(), id)
            .ok()
            .and_then(|config| config.auto_restart)
            .unwrap_or(AutoRestart {
                max_retries: plan.max_retries,
                ..AutoRestart::default()
            });
        let mut guard = self.refreshed();
        let inner = &mut *guard;
        // 起動してから落ちたのなら次の予定は立て終わっており、取りやめたのなら予定はない。
        if inner.waiting_restart(id) != Some(&plan) {
            return;
        }
        if let Some(Record::Exited { auto_restart, .. }) = inner.records.get_mut(id) {
            *auto_restart = Some(AutoRestartStatus {
                last_error: Some(error.message),
                ..policy.after(plan.attempt, Utc::now())
            });
            let _ = state::save(&self.paths.state_file(), &inner.records);
        }
    }

    pub(crate) fn prune_logs(&self) {
        logs::prune(&self.paths);
    }

    pub async fn start(&self, id: &str, options: LaunchOptions) -> Result<AppStatus, AppError> {
        let slot = self.build_slot(id, options.build)?;
        let forced_stops = self.forced_stops(id);
        let operation = self.operation(id);
        let _guard = operation.lock().await;
        // 起動に失敗しても、待っていた自動再起動には戻さない。
        self.refreshed().cancel_restart(id, &self.paths);
        if let Some(slot) = slot {
            self.reject_running(id)?;
            let config = config::find(&self.paths.apps_file(), id)?;
            config.check_before_build()?;
            if !options.allow_port_conflict {
                self.check_port_conflicts(&config, None).await?;
            }
            self.build(slot, &config).await?;
        }
        self.launch(id, options.allow_port_conflict, None, forced_stops)
            .await
    }

    pub async fn stop(&self, id: &str, force: bool) -> Result<AppStatus, AppError> {
        // 操作の鍵はビルドが持っているので、先に中止を伝える。
        if let Some(build) = self.lock().builds.get(id) {
            build.cancel.send_replace(true);
        }
        if force {
            // 正常終了を待っている間でも割り込めるよう、鍵を取らない。
            return self.kill(id).await;
        }
        let operation = self.operation(id);
        let _guard = operation.lock().await;
        self.ask_to_exit(id).await
    }

    pub async fn restart(&self, id: &str, options: LaunchOptions) -> Result<AppStatus, AppError> {
        let slot = self.build_slot(id, options.build)?;
        let forced_stops = self.forced_stops(id);
        let operation = self.operation(id);
        let _guard = operation.lock().await;
        self.refreshed().cancel_restart(id, &self.paths);
        // 設定の誤りや他プロセスのポート重複で起動できないのに、動いているアプリを止めない。
        let config = config::find(&self.paths.apps_file(), id)?;
        if options.build {
            config.check_before_build()?;
        } else {
            config.command()?;
        }
        if !options.allow_port_conflict {
            let own_pid = self.refreshed().handles.get(id).map(|process| process.pid);
            self.check_port_conflicts(&config, own_pid).await?;
        }
        self.ask_to_exit(id).await?;
        if self.forced_stops(id) != forced_stops {
            return Err(start_cancelled(id));
        }
        // 動いている間はjarを差し替えられないため、止めてからビルドする。
        if let Some(slot) = slot {
            self.build(slot, &config).await?;
        }
        self.launch(id, options.allow_port_conflict, None, forced_stops)
            .await
    }

    fn forced_stops(&self, id: &str) -> u64 {
        self.lock().forced_stops.get(id).copied().unwrap_or(0)
    }

    /// ビルド中のアプリへの、二重の起動やビルドを断る。`build` なら、これからのビルドを登録する。
    fn build_slot(&self, id: &str, build: bool) -> Result<Option<BuildSlot<'_>>, AppError> {
        let mut inner = self.lock();
        if inner.builds.contains_key(id) {
            return Err(AppError::new(
                "build_in_progress",
                format!("アプリ「{id}」はビルド中です。`java-manager stop {id}` で中止できます"),
            ));
        }
        if !build {
            return Ok(None);
        }
        let (cancel, cancelled) = watch::channel(false);
        let progress = build::InProgress {
            since: None,
            cancel,
        };
        inner.builds.insert(id.to_owned(), progress);
        Ok(Some(BuildSlot {
            manager: self,
            id: id.to_owned(),
            cancelled,
        }))
    }

    /// 止まっているアプリをビルドする。操作の鍵を取ってから呼ぶ。
    async fn build(&self, slot: BuildSlot<'_>, config: &config::AppConfig) -> Result<(), AppError> {
        let id = &slot.id;
        let build = config.check_before_build()?;
        {
            let mut inner = self.refreshed();
            // ビルドの間や失敗した後に、自動再起動で古いものを起動しない。
            inner.cancel_restart(id, &self.paths);
            if let Some(progress) = inner.builds.get_mut(id) {
                progress.since = Some(Utc::now());
            }
        }
        let failed = |code, reason: String| {
            AppError::new(
                code,
                format!("アプリ「{id}」の{reason}。アプリは起動していません"),
            )
        };
        let broken = |e: io::Error| failed("build_failed", format!("ビルドを実行できません: {e}"));
        let log = self.paths.build_log(id);
        if let Some(folder) = log.parent() {
            fs::create_dir_all(folder).map_err(broken)?;
        }
        let output = fs::File::create(&log).map_err(broken)?;
        let limit = Duration::from_secs(build.timeout_seconds.into());
        let command = build.command(config);
        let outcome = build::run(command, output, limit, slot.cancelled.clone())
            .await
            .map_err(broken)?;
        let mut error = match outcome {
            // 終わったのと同時に、停止を頼まれていることがある。
            build::Outcome::Succeeded if !*slot.cancelled.borrow() => return Ok(()),
            build::Outcome::Succeeded | build::Outcome::Cancelled => {
                return Err(failed("build_cancelled", "ビルドを中止しました".to_owned()));
            }
            build::Outcome::Failed(code) => failed(
                "build_failed",
                format!("ビルドに失敗しました（終了コード {}）", code.cast_signed()),
            ),
            build::Outcome::TimedOut => failed(
                "build_timeout",
                format!(
                    "ビルドが{}秒で終わらないため中止しました",
                    build.timeout_seconds
                ),
            ),
        };
        let text = output::tail(&log, FAILURE_LINES);
        if !text.is_empty() {
            error
                .message
                .push_str(&format!("\n--- {}\n{text}", log.display()));
        }
        Err(error)
    }

    fn reject_running(&self, id: &str) -> Result<(), AppError> {
        match self.refreshed().handles.get(id) {
            Some(process) => Err(AppError::new(
                "already_running",
                format!("アプリ「{id}」は既に実行中です（PID {}）", process.pid),
            )),
            None => Ok(()),
        }
    }

    /// 実行中のJavaプロセスに、使用量と、管理対象かどうかを付けて返す。
    pub async fn list(&self) -> io::Result<ProcessList> {
        Ok(self.scan().await?.0)
    }

    async fn scan(&self) -> io::Result<(ProcessList, java::ListeningPorts)> {
        // 調べている間も、他の接続に応答できるようにする。
        let (mut list, ports) = tokio::task::spawn_blocking(java::list)
            .await
            .map_err(io::Error::other)??;
        let pids: Vec<u32> = list.processes.iter().map(|process| process.pid).collect();
        let usages = self.usage.measure(&pids).await;
        for process in &mut list.processes {
            if let Some(usage) = usages.get(&process.pid) {
                process.cpu_percent = usage.cpu_percent;
                process.memory_bytes = usage.memory_bytes;
            }
        }
        let inner = self.refreshed();
        for process in &mut list.processes {
            process.app_id = inner.managed_id(process.pid);
            process.managed = process.app_id.is_some();
            process.display_name = inner.label_for(process.pid);
        }
        Ok((list, ports))
    }

    pub async fn overview(&self) -> io::Result<Overview> {
        let (list, ports) = self.scan().await?;
        Ok(self.overview_of(list, &ports.unwrap_or_default()))
    }

    /// 登録したアプリの状態だけを返す。ほかのプロセスを調べないので、画面を閉じている間も
    /// 続けて呼べる。
    pub fn app_states(&self) -> Overview {
        self.overview_of(ProcessList::default(), &HashMap::new())
    }

    fn overview_of(&self, list: ProcessList, listeners: &HashMap<u32, Vec<u16>>) -> Overview {
        let (managed, external): (Vec<_>, Vec<_>) = list
            .processes
            .into_iter()
            .partition(|process| process.managed);
        let file = self.paths.apps_file();
        let (summaries, config_error) = match config::summaries(&file) {
            Ok(result) => result,
            Err(e) => (Vec::new(), Some(e.message)),
        };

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
            status.building_since = inner.building_since(&status.id);
            if status.state == AppState::Running {
                status.readiness = inner.readiness_of(&status.id);
                status.cpu_percent = process.and_then(|process| process.cpu_percent);
                status.memory_bytes = process.and_then(|process| process.memory_bytes);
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
                listeners,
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
                group: None,
                can_build: false,
                open_urls: Vec::new(),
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
                AppOverview {
                    group: summary.group,
                    can_build: summary.can_build,
                    open_urls: summary.open_urls,
                    ..entry(
                        status,
                        summary.working_directory,
                        summary.git.as_ref(),
                        summary.ports,
                        summary.error,
                        true,
                    )
                }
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
        Overview {
            apps,
            external,
            unreadable_count: list.unreadable_count,
            logical_processors: logical_processors(),
            apps_file: file.to_string_lossy().into_owned(),
            config_error,
        }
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
        tokio::task::spawn_blocking(java::list)
            .await
            .ok()?
            .ok()?
            .0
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
                format!("{PORT_CONFLICT_SUMMARY}:\n{}", conflicts.join("\n")),
            ))
        }
    }

    /// `retry` は、自動再起動で起動するときの予定。`forced_stops` は、操作を受け付けたときの
    /// 強制停止の回数で、増えていれば起動を取りやめる。
    async fn launch(
        &self,
        id: &str,
        allow_port_conflict: bool,
        retry: Option<AutoRestartStatus>,
        forced_stops: u64,
    ) -> Result<AppStatus, AppError> {
        let manual = retry.is_none();
        self.reject_running(id)?;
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
                auto_restart: retry.map(AutoRestartStatus::started),
            };
            self.remember(id, record, config.health_check, &process, forced_stops)
        });
        if let Err(e) = remembered {
            // 記録できないと、常駐プロセスが入れ替わったときに管理を引き継げない。
            let _ = process.terminate_tree();
            if e.kind() == io::ErrorKind::Interrupted {
                return Err(start_cancelled(id));
            }
            return Err(failed(format!("状態を保存できません: {e}")));
        }

        let _ = process.wait(STARTUP_WINDOW).await;
        let status = self.status(id)?;
        if status.state == AppState::Failed {
            if manual {
                // 見守りの終わり際に落ちても、エラーを返しながら再起動はしない。
                self.lock().cancel_restart(id, &self.paths);
            }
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
        forced_stops: u64,
    ) -> io::Result<()> {
        let mut inner = self.lock();
        let forced = inner.forced_stops.get(id).copied().unwrap_or(0) != forced_stops;
        let retry = matches!(
            &record,
            Record::Running {
                auto_restart: Some(_),
                ..
            }
        );
        if forced || retry && inner.waiting_restart(id).is_none() {
            // 起動の準備をしている間に、強制停止などで取りやめになった。
            return Err(io::ErrorKind::Interrupted.into());
        }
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
        let Some((process, previous)) = self.begin_stop(id, StopReason::Requested) else {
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
            self.undo_stop_request(id, previous);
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
        let Some((process, _)) = self.begin_stop(id, StopReason::Forced) else {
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

    /// 停止を頼んだことを記録し、対象のハンドルと、それまでの記録を返す。動いていなければ、
    /// 自動再起動の予定を取りやめて `None` を返す。
    fn begin_stop(
        &self,
        id: &str,
        reason: StopReason,
    ) -> Option<(Arc<ProcessHandle>, Option<StopReason>)> {
        let mut inner = self.refreshed();
        if reason == StopReason::Forced {
            *inner.forced_stops.entry(id.to_owned()).or_default() += 1;
        }
        let Some(process) = inner.handles.get(id).cloned() else {
            inner.cancel_restart(id, &self.paths);
            return None;
        };
        let mut previous = None;
        if let Some(Record::Running { stop_requested, .. }) = inner.records.get_mut(id) {
            previous = stop_requested.replace(reason);
        }
        // 保存できなくても停止は続ける。失われるのは、終了した理由の区別だけ。
        let _ = state::save(&self.paths.state_file(), &inner.records);
        Some((process, previous))
    }

    /// 終了を頼めなかったので、記録を元に戻す。後で落ちたときに、頼んで止めたとみなさない。
    fn undo_stop_request(&self, id: &str, previous: Option<StopReason>) {
        let mut inner = self.lock();
        if let Some(Record::Running { stop_requested, .. }) = inner.records.get_mut(id)
            // 割り込んだ強制停止の記録は残す。
            && *stop_requested == Some(StopReason::Requested)
        {
            *stop_requested = previous;
            let _ = state::save(&self.paths.state_file(), &inner.records);
        }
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
                    created,
                    stop_requested,
                    log_run,
                    auto_restart,
                    ..
                } = record
            {
                let reason = stop_requested.unwrap_or(StopReason::Exited);
                // 手動の起動の直後の失敗は、起動を頼んだ側にエラーとして返す。
                let early = auto_restart.is_none()
                    && exit
                        .at
                        .and_then(|at| ran_for(*created, at))
                        .is_some_and(|ran| ran < STARTUP_WINDOW);
                let auto_restart = (reason == StopReason::Exited && exit.code != 0 && !early)
                    .then(|| self.plan_restart(id, auto_restart.as_ref()))
                    .flatten();
                *record = Record::Exited {
                    name: std::mem::take(name),
                    exit_code: Some(exit.code),
                    exited_at: exit.at,
                    reason,
                    log_run: log_run.take(),
                    auto_restart,
                    logon_session: self.logon_session,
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

    /// 落ちたアプリの次の再起動を決める。設定がなければ `None`。
    fn plan_restart(
        &self,
        id: &str,
        previous: Option<&AutoRestartStatus>,
    ) -> Option<AutoRestartStatus> {
        let config = config::find(&self.paths.apps_file(), id).ok()?;
        let done = previous.map_or(0, |previous| previous.attempt);
        Some(config.auto_restart?.after(done, Utc::now()))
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
            uptime_seconds: None,
            cpu_percent: None,
            memory_bytes: None,
            exit_code: None,
            exited_at: None,
            stop_reason: None,
            auto_restart: None,
            building_since: None,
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
                auto_restart,
                ..
            } => {
                let wd_path = working_directory.as_deref().map(Path::new);
                let live_git = git
                    .as_ref()
                    .map(|recorded| git::refresh_recorded(recorded, wd_path))
                    .or_else(|| wd_path.and_then(git::detect));
                let started_at = crate::process::to_datetime(created);
                let orphaned_worktree = live_git.as_ref().is_some_and(|info| info.missing)
                    || wd_path.is_some_and(|path| !path.exists());
                AppStatus {
                    name,
                    state: AppState::Running,
                    pid: Some(pid),
                    started_at,
                    uptime_seconds: java::uptime(started_at),
                    working_directory,
                    git: live_git,
                    auto_restart,
                    orphaned_worktree,
                    ..blank
                }
            }
            Record::Exited {
                name,
                exit_code,
                exited_at,
                reason,
                auto_restart,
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
                auto_restart,
                ..blank
            },
        }
    }
}

/// ビルドの登録。起動へ進むときと、途中でやめたときに消す。
struct BuildSlot<'a> {
    manager: &'a Manager,
    id: String,
    cancelled: watch::Receiver<bool>,
}

impl Drop for BuildSlot<'_> {
    fn drop(&mut self) {
        self.manager.lock().builds.remove(&self.id);
    }
}

impl Inner {
    fn building_since(&self, id: &str) -> Option<DateTime<Utc>> {
        self.builds.get(id)?.since
    }

    fn managed_id(&self, pid: u32) -> Option<String> {
        self.handles
            .iter()
            .find(|(_, process)| process.pid == pid)
            .map(|(id, _)| id.clone())
    }

    /// 時刻を待っている自動再起動の予定。
    fn waiting_restart(&self, id: &str) -> Option<&AutoRestartStatus> {
        match self.records.get(id)? {
            Record::Exited { auto_restart, .. } => {
                auto_restart.as_ref().filter(|plan| plan.is_waiting())
            }
            Record::Running { .. } => None,
        }
    }

    /// 止まっているアプリの、自動再起動の予定や記録を消す。
    fn cancel_restart(&mut self, id: &str, paths: &Paths) {
        if let Some(Record::Exited { auto_restart, .. }) = self.records.get_mut(id)
            && auto_restart.take().is_some()
        {
            let _ = state::save(&paths.state_file(), &self.records);
        }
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

/// `created`（Windowsの起動時刻）から `until` までの長さ。
fn ran_for(created: u64, until: DateTime<Utc>) -> Option<Duration> {
    let started = crate::process::to_datetime(created)?;
    (until - started).to_std().ok()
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

fn start_cancelled(id: &str) -> AppError {
    AppError::new(
        "start_cancelled",
        format!("強制停止を頼まれたため、アプリ「{id}」の起動を取りやめました"),
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "app";

    fn manager(folder: &tempfile::TempDir) -> Manager {
        let paths = Paths::in_folder(folder.path());
        std::fs::write(
            paths.apps_file(),
            r#"{"apps":[{"id":"app","workingDirectory":"C:\\","autoRestart":{}}]}"#,
        )
        .unwrap();
        Manager::load(paths).unwrap()
    }

    fn this_process() -> Arc<ProcessHandle> {
        Arc::new(ProcessHandle::open(std::process::id()).unwrap())
    }

    fn running(process: &ProcessHandle, age: Duration) -> Record {
        let created = process.created().unwrap();
        let now = (Utc::now() - process.started_at().unwrap())
            .to_std()
            .unwrap();
        // 100ナノ秒単位で、起動時刻をずらす。
        let shift = (age.as_nanos() as i128 - now.as_nanos() as i128) / 100;
        Record::Running {
            name: ID.to_owned(),
            pid: process.pid,
            created: u64::try_from(i128::from(created) - shift).unwrap(),
            stop_requested: None,
            log_run: None,
            working_directory: None,
            git: None,
            health_check: None,
            auto_restart: Some(AutoRestart::default().after(0, Utc::now()).started()),
        }
    }

    fn waiting() -> Record {
        Record::Exited {
            name: ID.to_owned(),
            exit_code: Some(1),
            exited_at: None,
            reason: StopReason::Exited,
            log_run: None,
            auto_restart: Some(AutoRestart::default().after(0, Utc::now())),
            logon_session: None,
        }
    }

    #[test]
    fn restart_cancelled_while_launching_is_not_recorded() {
        let folder = tempfile::tempdir().unwrap();
        let manager = manager(&folder);
        let process = this_process();
        let launched = |forced_stops| {
            let record = running(&process, Duration::ZERO);
            manager.remember(ID, record, None, &process, forced_stops)
        };

        manager.lock().records.insert(ID.to_owned(), waiting());
        // 強制停止は操作の鍵を取らないので、起動の準備中にも割り込む。
        assert!(manager.begin_stop(ID, StopReason::Forced).is_none());
        // 予定がなくなったことと、強制停止の回数の、どちらでも気づく。
        assert_eq!(launched(1).unwrap_err().kind(), io::ErrorKind::Interrupted);
        manager.lock().records.insert(ID.to_owned(), waiting());
        assert_eq!(launched(0).unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(manager.lock().handles.is_empty());

        launched(1).unwrap();
        assert!(manager.lock().handles.contains_key(ID));
    }

    #[tokio::test]
    async fn failed_manual_launch_still_cancels_the_waiting_restart() {
        let folder = tempfile::tempdir().unwrap();
        // jarもmainClassもないので、起動できない。
        let manager = manager(&folder);
        for restart in [false, true] {
            manager.lock().records.insert(ID.to_owned(), waiting());
            let options = LaunchOptions::default();
            let result = if restart {
                manager.restart(ID, options).await
            } else {
                manager.start(ID, options).await
            };
            assert_eq!(result.unwrap_err().code, "config_invalid");
            assert!(manager.lock().waiting_restart(ID).is_none());
        }
    }

    #[tokio::test]
    async fn crash_after_an_undelivered_stop_request_is_not_a_requested_stop() {
        let folder = tempfile::tempdir().unwrap();
        let manager = manager(&folder);
        let mut child = Command::new("cmd")
            .args(["/d", "/c", "ping -n 5 127.0.0.1 >nul & exit 7"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let process = Arc::new(ProcessHandle::open(child.id()).unwrap());
        let mut record = running(&process, Duration::ZERO);
        if let Record::Running {
            created,
            auto_restart,
            ..
        } = &mut record
        {
            *created = process.created().unwrap();
            *auto_restart = None;
        }
        manager.remember(ID, record, None, &process, 0).unwrap();
        // テストの実行ファイルは補助プロセスの引数を知らないので、依頼を送れない。
        assert_eq!(
            manager.stop(ID, false).await.unwrap_err().code,
            "stop_failed"
        );
        assert_eq!(child.wait().unwrap().code(), Some(7));
        let status = manager.status(ID).unwrap();
        assert_eq!(status.state, AppState::Failed);
        assert_eq!(status.stop_reason, Some(StopReason::Exited));
        assert!(status.auto_restart.is_some());
    }

    #[test]
    fn counter_resets_only_after_running_stably() {
        let folder = tempfile::tempdir().unwrap();
        let manager = manager(&folder);
        let process = this_process();
        let counting = |age: Duration| {
            let mut inner = manager.lock();
            inner.records.insert(ID.to_owned(), running(&process, age));
            inner.handles.insert(ID.to_owned(), process.clone());
            drop(inner);
            assert!(manager.due_restarts().is_empty());
            manager
                .describe(ID, &manager.lock().records[ID])
                .auto_restart
                .is_some()
        };
        let second = Duration::from_secs(1);
        assert!(counting(restart::STABLE - second * 5));
        assert!(!counting(restart::STABLE + second));

        // 準備ができていないうちは、長く動いていても立ち直ったとみなさない。
        let (sender, receiver) = watch::channel(Readiness::TimedOut);
        manager.lock().readiness.insert(ID.to_owned(), receiver);
        assert!(counting(restart::STABLE * 2));
        sender.send_replace(Readiness::Ready);
        assert!(!counting(restart::STABLE * 2));
    }
}
