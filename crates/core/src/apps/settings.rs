//! 管理画面から設定を読み書きする。既存ファイルの他の登録は保持する。

use std::{
    collections::{BTreeMap, HashSet},
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
use zeroize::Zeroize;

use super::{
    AppError,
    config::{AppDocument, id_of, invalid, is_valid_id, lookup, parse_document},
    secret,
};
use crate::{
    git::{GitConfig, GitInfo},
    java::{classpath_exists, listening_ports},
};

pub use super::config::AppConfig;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub revision: String,
    pub config: Option<AppConfig>,
    pub protected_env: Vec<String>,
    pub config_error: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveSettings {
    pub revision: String,
    pub original_id: Option<String>,
    pub config: AppConfig,
    /// null は保存済みの値を維持する。キー自体を外すとその設定を削除する。
    pub protected_env: BTreeMap<String, Option<SecretValue>>,
    pub accept_port_warnings: bool,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct SecretValue(String);

impl fmt::Debug for SecretValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("[protected value]")
    }
}

impl Drop for SecretValue {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Deserialize, Serialize)]
pub struct SaveResult {
    pub saved: bool,
    pub warnings: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub struct DeleteResult {
    pub deleted: bool,
}

pub(super) struct RunningInfo {
    pub pid: Option<u32>,
    pub git: Option<GitInfo>,
}

type RegisteredProcesses = BTreeMap<String, RunningInfo>;

pub(super) fn read(file: &Path, id: Option<&str>) -> Result<SettingsView, AppError> {
    let (document, revision) = read_document(file)?;
    let mut view = SettingsView {
        revision,
        config: Some(AppConfig::default()),
        protected_env: Vec::new(),
        config_error: None,
    };
    if let Some(id) = id {
        match lookup(file, &document.apps, id) {
            Ok(mut config) => {
                view.protected_env = config.secret_env.keys().cloned().collect();
                config.secret_env.clear();
                view.config = Some(config);
            }
            Err(error) if error.code == "config_invalid" => {
                view.config = None;
                view.config_error = Some(error.message);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(view)
}

pub(super) fn save(
    file: &Path,
    draft: SaveSettings,
    processes: &RegisteredProcesses,
) -> Result<SaveResult, AppError> {
    let SaveSettings {
        revision,
        original_id,
        mut config,
        protected_env,
        accept_port_warnings,
    } = draft;
    if !is_valid_id(&config.id) {
        return Err(invalid(
            "アプリIDは英数字で始め、半角英数字・-・_・. で64文字以内にしてください".to_owned(),
        ));
    }
    if original_id.as_ref().is_some_and(|id| *id != config.id) {
        return Err(invalid("登録済みアプリのIDは変更できません".to_owned()));
    }
    if !config.secret_env.is_empty() {
        return Err(invalid("機密環境変数の指定方法に誤りがあります".to_owned()));
    }
    let _lock = lock(file)?;
    let (mut document, current) = read_document(file)?;
    check_revision(&revision, &current)?;
    let (index, retained) = if let Some(id) = &original_id {
        let original = lookup(file, &document.apps, id)?;
        (Some(app_index(&document, id)?), original.secret_env)
    } else {
        let registered = document
            .apps
            .iter()
            .filter_map(id_of)
            .any(|id| id.eq_ignore_ascii_case(&config.id));
        let case_collision = processes
            .keys()
            .any(|id| id != &config.id && id.eq_ignore_ascii_case(&config.id));
        if registered || case_collision {
            return Err(AppError::new(
                "duplicate_app_id",
                format!("アプリID「{}」はすでに使われています", config.id),
            ));
        }
        (None, BTreeMap::new())
    };

    // 保存済みの値は画面に渡していない。機密の指定だけを外した要求で、空の値に置き換えない。
    if let Some(name) = retained.keys().find(|name| {
        config
            .env
            .iter()
            .any(|(other, value)| other.eq_ignore_ascii_case(name) && value.is_empty())
    }) {
        return Err(invalid(format!(
            "機密環境変数「{name}」を通常の環境変数に変えるには、値を入力してください"
        )));
    }

    config.git = config.git.and_then(GitConfig::normalized);
    config.secret_env = protected_env
        .keys()
        .map(|name| (name.clone(), String::new()))
        .collect();
    config.validate_environment()?;
    config.prepare_command(config.build.is_some())?;
    validate_paths_and_args(&config)?;
    let warnings = port_warnings(&document, &config, processes)?;
    if !warnings.is_empty() && !accept_port_warnings {
        return Ok(SaveResult {
            saved: false,
            warnings,
        });
    }

    for (name, value) in protected_env {
        let encrypted = match value {
            Some(value) if !value.0.is_empty() && !value.0.contains('\0') => {
                secret::protect(&value.0).map_err(|_| {
                    AppError::new(
                        "secret_write_failed",
                        format!("機密環境変数「{name}」を暗号化できません"),
                    )
                })?
            }
            Some(_) => {
                return Err(invalid(format!(
                    "機密環境変数「{name}」に値を入力してください"
                )));
            }
            None => retained
                .get(&name)
                .cloned()
                .ok_or_else(|| invalid(format!("機密環境変数「{name}」に値を入力してください")))?,
        };
        config.secret_env.insert(name, encrypted);
    }

    let entry = serde_json::to_value(&config)
        .map_err(|_| AppError::new("settings_io", "設定をJSONに変換できません"))?;
    match index {
        Some(index) => document.apps[index] = entry,
        None => document.apps.push(entry),
    }
    write_document(file, &revision, &document)?;
    Ok(SaveResult {
        saved: true,
        warnings,
    })
}

pub(super) fn delete(file: &Path, revision: &str, id: &str) -> Result<DeleteResult, AppError> {
    let _lock = lock(file)?;
    let (mut document, current) = read_document(file)?;
    check_revision(revision, &current)?;
    let index = app_index(&document, id)?;
    if document
        .apps
        .iter()
        .filter_map(id_of)
        .filter(|other| other.eq_ignore_ascii_case(id))
        .count()
        > 1
    {
        return Err(invalid(
            "このIDの登録が重複しています。apps.jsonで対象を確認してください".to_owned(),
        ));
    }
    document.apps.remove(index);
    write_document(file, revision, &document)?;
    Ok(DeleteResult { deleted: true })
}

fn app_index(document: &AppDocument, id: &str) -> Result<usize, AppError> {
    document
        .apps
        .iter()
        .position(|entry| id_of(entry) == Some(id))
        .ok_or_else(|| {
            AppError::new(
                "app_not_found",
                format!("アプリ「{id}」は登録されていません"),
            )
        })
}

fn validate_paths_and_args(config: &AppConfig) -> Result<(), AppError> {
    if config
        .args
        .iter()
        .chain(&config.jvm_options)
        .any(|argument| argument.contains('\0'))
    {
        return Err(invalid(
            "引数やJVMオプションにヌル文字は使えません".to_owned(),
        ));
    }
    if config
        .main_class
        .as_ref()
        .is_some_and(|value| value.trim().is_empty() || value.contains('\0'))
    {
        return Err(invalid("メインクラスを入力してください".to_owned()));
    }
    for element in config.classpath.iter().flat_map(|part| part.split(';')) {
        // ビルドで作るクラスのフォルダなどは、まだなくてもよい。
        let missing =
            config.build.is_none() && !classpath_exists(&config.working_directory, element);
        if missing || element.trim().is_empty() {
            return Err(invalid(format!(
                "クラスパスの項目が見つかりません（{}）",
                config.working_directory.join(element).display()
            )));
        }
    }
    Ok(())
}

fn port_warnings(
    document: &AppDocument,
    config: &AppConfig,
    processes: &RegisteredProcesses,
) -> Result<Vec<String>, AppError> {
    let mut used = HashSet::new();
    if config
        .ports
        .iter()
        .any(|&port| port == 0 || !used.insert(port))
    {
        return Err(invalid(
            "予定TCPポートには、重複のない1〜65535の番号を指定してください".to_owned(),
        ));
    }
    if config.ports.is_empty() {
        return Ok(Vec::new());
    }

    let mut warnings = Vec::new();
    let own_pid = processes.get(&config.id).and_then(|info| info.pid);
    let listeners = match listening_ports() {
        Ok(listeners) => listeners,
        Err(_) => {
            warnings.push("使用中のTCPポートを確認できませんでした。".to_owned());
            Default::default()
        }
    };
    for &port in &config.ports {
        for (id, entry) in document
            .apps
            .iter()
            .filter_map(|entry| id_of(entry).map(|id| (id, entry)))
        {
            if !id.eq_ignore_ascii_case(&config.id)
                && entry["ports"].as_array().is_some_and(|ports| {
                    ports
                        .iter()
                        .any(|value| value.as_u64() == Some(u64::from(port)))
                })
            {
                warnings.push(format!(
                    "TCPポート {port} はアプリ「{id}」でも使用予定です。"
                ));
            }
        }
        let mut pids = listeners
            .iter()
            .filter(|(pid, ports)| Some(**pid) != own_pid && ports.contains(&port))
            .map(|(pid, _)| *pid)
            .collect::<Vec<_>>();
        pids.sort_unstable();
        for pid in pids {
            let owner = processes
                .iter()
                .find(|(_, info)| info.pid == Some(pid))
                .map(|(id, info)| match &info.git {
                    Some(git) => format!("アプリ「{id}」（{} / PID {pid}）", git.label()),
                    None => format!("アプリ「{id}」（PID {pid}）"),
                })
                .unwrap_or_else(|| format!("PID {pid}"));
            warnings.push(format!("TCPポート {port} は{owner}が使用中です。"));
        }
    }
    Ok(warnings)
}

fn read_document(file: &Path) -> Result<(AppDocument, String), AppError> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((AppDocument::default(), "missing".to_owned()));
        }
        Err(error) => return Err(file_error(error)),
    };
    let revision = Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((parse_document(file, &text)?, revision))
}

fn lock(file: &Path) -> Result<File, AppError> {
    let folder = file
        .parent()
        .ok_or_else(|| invalid("設定のフォルダを確認できません".to_owned()))?;
    fs::create_dir_all(folder).map_err(file_error)?;
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .share_mode(0)
        .open(folder.join("apps.lock"))
        .map_err(|error| {
            if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) {
                AppError::new(
                    "settings_busy",
                    "別の設定変更を保存しています。少し待ってからやり直してください",
                )
            } else {
                file_error(error)
            }
        })
}

fn check_revision(expected: &str, current: &str) -> Result<(), AppError> {
    if expected == current {
        Ok(())
    } else {
        Err(AppError::new(
            "settings_changed",
            "編集中に設定ファイルが更新されました。読み直してからやり直してください",
        ))
    }
}

fn write_document(file: &Path, revision: &str, document: &AppDocument) -> Result<(), AppError> {
    let folder = file
        .parent()
        .ok_or_else(|| invalid("設定のフォルダを確認できません".to_owned()))?;
    let mut temporary = tempfile::NamedTempFile::new_in(folder).map_err(file_error)?;
    serde_json::to_writer_pretty(temporary.as_file_mut(), document)
        .map_err(io::Error::other)
        .map_err(file_error)?;
    temporary.write_all(b"\n").map_err(file_error)?;
    temporary.as_file().sync_all().map_err(file_error)?;
    check_revision(revision, &read_document(file)?.1)?;
    temporary
        .persist(file)
        .map_err(|error| file_error(error.error))?;
    Ok(())
}

fn file_error(error: io::Error) -> AppError {
    AppError::new(
        "settings_io",
        format!("設定ファイルを読み書きできません: {error}"),
    )
}
