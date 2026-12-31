//! アプリの登録（`apps.json`）。

use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    AppError, build::Build, links::Link, readiness::HealthCheck, restart::AutoRestart, secret,
};
use crate::{git::GitConfig, java::classpath_exists, paths::HOME_ENV, pipe::PIPE_ENV};

const MAX_GROUP_CHARS: usize = 40;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppConfig {
    pub id: String,
    pub name: Option<String>,
    /// 一覧でまとめて表示し、一括で操作するためのグループ。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub log_retention_days: Option<u32>,
    /// JDKまたはJREのフォルダ。省略時は `JAVA_HOME`、PATHの順に探す。
    pub(super) jdk: Option<PathBuf>,
    pub(super) jar: Option<PathBuf>,
    #[serde(default)]
    pub(super) classpath: Vec<String>,
    pub(super) main_class: Option<String>,
    #[serde(default)]
    pub(super) jvm_options: Vec<String>,
    #[serde(default)]
    pub(super) args: Vec<String>,
    pub(super) working_directory: PathBuf,
    #[serde(default)]
    pub(super) env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) secret_env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) ports: Vec<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) git: Option<GitConfig>,
    /// 起動完了の確かめ方。省略時は確かめない。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_check: Option<HealthCheck>,
    /// 異常終了したときの自動再起動。省略時は再起動しない。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_restart: Option<AutoRestart>,
    /// 頼まれたときに、起動の前に行うビルド。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<Build>,
    /// 管理画面からブラウザで開くURL。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_urls: Vec<Link>,
}

impl AppConfig {
    /// 起動直前にだけ、保護された値を子プロセスの環境変数へ設定する。
    pub fn command(&self) -> Result<Command, AppError> {
        self.with_secrets(self.prepare_command(false)?)
    }

    /// ビルドの後で起動できるはずかを、アプリを止める前に確かめる。
    pub(super) fn check_before_build(&self) -> Result<&Build, AppError> {
        let build = self.build.as_ref().ok_or_else(|| {
            AppError::new(
                "build_not_configured",
                format!(
                    "アプリ「{}」にはビルドのコマンドが設定されていません",
                    self.id
                ),
            )
        })?;
        self.with_secrets(self.prepare_command(true)?)?;
        Ok(build)
    }

    fn with_secrets(&self, mut command: Command) -> Result<Command, AppError> {
        for (key, encrypted) in &self.secret_env {
            let error = || {
                AppError::new(
                    "secret_unavailable",
                    format!(
                        "アプリ「{}」の機密環境変数「{key}」を復元できません。設定画面で入力し直してください",
                        self.id
                    ),
                )
            };
            let value = secret::unprotect(encrypted).map_err(|_| error())?;
            if value.contains('\0') {
                return Err(error());
            }
            command.env(key, value.as_str());
        }
        Ok(command)
    }

    /// 設定の検証や一覧表示は機密値を復号せずに行う。
    ///
    /// `before_build` なら、ビルドで作られるjarやクラスがまだなくてもよい。
    pub(super) fn prepare_command(&self, before_build: bool) -> Result<Command, AppError> {
        let invalid = |message: String| invalid(format!("アプリ「{}」: {message}", self.id));
        self.validate_environment()?;
        self.validate_arguments().map_err(invalid)?;
        if self
            .log_retention_days
            .is_some_and(|days| !(1..=365).contains(&days))
        {
            return Err(invalid(
                "logRetentionDaysは1〜365の整数にしてください".to_owned(),
            ));
        }
        if self
            .group
            .as_deref()
            .is_some_and(|name| !is_valid_group(name))
        {
            return Err(invalid(format!(
                "groupは1〜{MAX_GROUP_CHARS}文字にし、前後の空白と制御文字を除いてください"
            )));
        }
        if let Some(check) = &self.health_check {
            check.validate().map_err(invalid)?;
        }
        if let Some(policy) = &self.auto_restart {
            policy.validate().map_err(invalid)?;
        }
        if let Some(build) = &self.build {
            build.validate().map_err(invalid)?;
        }
        for link in &self.open_urls {
            link.validate().map_err(invalid)?;
        }
        let directory = &self.working_directory;
        if !directory.is_absolute() || !directory.is_dir() {
            return Err(invalid(format!(
                "workingDirectoryは、既にあるフォルダの絶対パスにしてください: {}",
                directory.display()
            )));
        }
        if let Some(worktree) = self
            .git
            .as_ref()
            .and_then(|git| git.worktree_path.as_deref())
            && (!worktree.is_absolute() || !worktree.is_dir())
        {
            return Err(invalid(format!(
                "git.worktreePathは、既にあるフォルダの絶対パスにしてください: {}",
                worktree.display()
            )));
        }
        let java = match &self.jdk {
            Some(jdk) => jdk.join("bin").join("java.exe"),
            None => find_java()
                .ok_or_else(|| invalid("Javaが見つかりません。jdkを指定してください".to_owned()))?,
        };
        if !java.is_absolute() || !java.is_file() {
            return Err(invalid(format!(
                "Javaが見つかりません（jdkは絶対パスで指定してください）: {}",
                java.display()
            )));
        }

        let mut command = Command::new(java);
        command
            .args(&self.jvm_options)
            .current_dir(directory)
            // 常駐プロセス自身の設定は、アプリに引き継がない。
            .env_remove(PIPE_ENV)
            .env_remove(HOME_ENV)
            .envs(&self.env);
        match (&self.jar, &self.main_class) {
            (Some(jar), None) if self.classpath.is_empty() => {
                let path = directory.join(jar);
                if !before_build && !path.is_file() {
                    return Err(invalid(format!("jarが見つかりません: {}", path.display())));
                }
                command.arg("-jar").arg(jar);
            }
            (None, Some(main_class)) if !self.classpath.is_empty() => {
                if !before_build
                    && self.build.is_some()
                    && let Some(missing) = self.unbuilt_classes(main_class)
                {
                    return Err(invalid(format!(
                        "クラスパスの項目が見つかりません: {}",
                        missing.display()
                    )));
                }
                command
                    .arg("-cp")
                    .arg(self.classpath.join(";"))
                    .arg(main_class);
            }
            _ => {
                return Err(invalid(
                    "jarだけ、またはclasspathとmainClassの両方を指定してください".to_owned(),
                ));
            }
        }
        command.args(&self.args);
        Ok(command)
    }

    /// ビルドで作られるはずの、まだないクラスパスの項目。
    ///
    /// Javaはない項目を無視するので、メインクラスがあれば、足りないとはみなさない。
    fn unbuilt_classes(&self, main_class: &str) -> Option<PathBuf> {
        let elements = || self.classpath.iter().flat_map(|part| part.split(';'));
        let missing =
            elements().find(|element| !classpath_exists(&self.working_directory, element))?;
        let class = format!("{}.class", main_class.replace('.', "/"));
        let found = elements().any(|element| {
            let file = self.working_directory.join(element).join(&class);
            file.is_file()
        });
        (!found).then(|| self.working_directory.join(missing))
    }

    fn validate_arguments(&self) -> Result<(), String> {
        let has_nul = |values: &[String]| values.iter().any(|value| value.contains('\0'));
        if has_nul(&self.args) || has_nul(&self.jvm_options) || has_nul(&self.classpath) {
            return Err("引数・JVMオプション・クラスパスにヌル文字は使えません".to_owned());
        }
        if self
            .main_class
            .as_ref()
            .is_some_and(|value| value.trim().is_empty() || value.contains('\0'))
        {
            return Err("メインクラスを入力してください".to_owned());
        }
        let mut used = std::collections::HashSet::new();
        if self
            .ports
            .iter()
            .any(|&port| port == 0 || !used.insert(port))
        {
            return Err("予定TCPポートには、重複のない1〜65535の番号を指定してください".to_owned());
        }
        Ok(())
    }

    pub(super) fn validate_environment(&self) -> Result<(), AppError> {
        let mut names = std::collections::HashSet::new();
        for name in self.env.keys().chain(self.secret_env.keys()) {
            if name.is_empty() || name.contains(['=', '\0']) || !names.insert(name.to_uppercase()) {
                return Err(invalid(
                    "環境変数名の空欄、無効な文字、または重複があります".to_owned(),
                ));
            }
        }
        if self.env.values().any(|value| value.contains('\0')) {
            return Err(invalid("環境変数の値にヌル文字は使えません".to_owned()));
        }
        Ok(())
    }
}

/// 画面に出すための、登録の要約。
pub struct Summary {
    pub id: String,
    pub name: Option<String>,
    pub group: Option<String>,
    pub working_directory: Option<String>,
    pub ports: Vec<u16>,
    pub git: Option<GitConfig>,
    /// この登録では起動できない理由。
    pub error: Option<String>,
    /// ビルドしてから起動できるか。jarやクラスがまだないだけなら、`error` があっても `true`。
    pub can_build: bool,
    pub open_urls: Vec<Link>,
}

/// すべての登録を、書かれた順に返す。2つ目は、どのアプリのものか分からない誤り。
pub fn summaries(file: &Path) -> Result<(Vec<Summary>, Option<String>), AppError> {
    let entries = read(file)?;
    let mut result: Vec<Summary> = Vec::new();
    let mut unnamed = 0;
    for entry in &entries {
        let Some(id) = id_of(entry) else {
            unnamed += 1;
            continue;
        };
        // 重複していることは、先に出たほうの誤りとして示す。
        if result.iter().any(|other| other.id.eq_ignore_ascii_case(id)) {
            continue;
        }
        let text = |key: &str| entry[key].as_str().map(str::to_owned);
        let parsed = lookup(file, &entries, id);
        let (ports, git, error, can_build, open_urls) = match parsed {
            Ok(config) => {
                let error = config.prepare_command(false).err().map(|e| e.message);
                let can_build = config.build.is_some()
                    && (error.is_none() || config.prepare_command(true).is_ok());
                (config.ports, config.git, error, can_build, config.open_urls)
            }
            Err(e) => {
                let ports = entry["ports"]
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|value| value.as_u64().and_then(|n| u16::try_from(n).ok()))
                            .collect()
                    })
                    .unwrap_or_default();
                let git = serde_json::from_value::<GitConfig>(entry["git"].clone()).ok();
                (ports, git, Some(e.message), false, Vec::new())
            }
        };
        result.push(Summary {
            name: text("name"),
            group: text("group").filter(|name| is_valid_group(name)),
            working_directory: text("workingDirectory"),
            ports,
            git,
            error,
            can_build,
            open_urls,
            id: id.to_owned(),
        });
    }
    let error = (unnamed > 0).then(|| {
        format!(
            "{}に、id（文字列）のない登録が{unnamed}件あります",
            file.display()
        )
    });
    Ok((result, error))
}

/// `id` の登録を読む。他のアプリの登録に誤りがあっても影響しない。
pub fn find(file: &Path, id: &str) -> Result<AppConfig, AppError> {
    lookup(file, &read(file)?, id)
}

pub(super) fn id_of(entry: &Value) -> Option<&str> {
    entry["id"].as_str()
}

pub(super) fn lookup(file: &Path, entries: &[Value], id: &str) -> Result<AppConfig, AppError> {
    // 出力のファイル名に使うため、大文字と小文字だけが違うIDも重複とみなす。
    let matches: Vec<&Value> = entries
        .iter()
        .filter(|entry| id_of(entry).is_some_and(|other| other.eq_ignore_ascii_case(id)))
        .collect();
    let Some(entry) = matches.iter().find(|entry| entry["id"] == id) else {
        let known: Vec<&str> = entries.iter().filter_map(id_of).collect();
        let known = if known.is_empty() {
            "登録はまだありません".to_owned()
        } else {
            format!("登録済み: {}", known.join(", "))
        };
        return Err(AppError::new(
            "app_not_found",
            format!(
                "アプリ「{id}」は{}に登録されていません（{known}）",
                file.display()
            ),
        ));
    };
    if matches.len() > 1 {
        let ids: Vec<&str> = matches.iter().filter_map(|entry| id_of(entry)).collect();
        return Err(invalid(format!(
            "アプリ「{id}」が重複して登録されています（{}）。大文字と小文字だけが違うIDも使えません",
            ids.join(", ")
        )));
    }
    if !is_valid_id(id) {
        return Err(invalid(format!(
            "アプリ「{id}」: idは半角英数字と「-」「_」「.」の64文字以内にし、英数字で始めてください"
        )));
    }
    AppConfig::deserialize(*entry).map_err(|e| invalid(format!("アプリ「{id}」: {e}")))
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AppDocument {
    #[serde(rename = "$schema", skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub apps: Vec<Value>,
}

fn read(file: &Path) -> Result<Vec<Value>, AppError> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(invalid(format!("{}を読めません: {e}", file.display()))),
    };
    Ok(parse_document(file, &text)?.apps)
}

pub(super) fn parse_document(file: &Path, text: &str) -> Result<AppDocument, AppError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    serde_json::from_str(text)
        .map_err(|e| invalid(format!("{}の書き方に誤りがあります: {e}", file.display())))
}

pub(super) fn invalid(message: String) -> AppError {
    AppError::new("config_invalid", message)
}

pub fn is_valid_id(id: &str) -> bool {
    id.len() <= 64
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

fn is_valid_group(name: &str) -> bool {
    (1..=MAX_GROUP_CHARS).contains(&name.chars().count())
        && name.trim() == name
        && !name.contains(char::is_control)
}

fn find_java() -> Option<PathBuf> {
    let home = env::var_os("JAVA_HOME").map(|home| PathBuf::from(home).join("bin"));
    let path = env::var_os("PATH").unwrap_or_default();
    home.into_iter()
        .chain(env::split_paths(&path))
        // Oracleの中継用java.exeは、本体を別のプロセスとして起動するため管理できない。
        .filter(|folder| {
            let folder = folder.to_string_lossy().to_ascii_lowercase();
            !folder.contains(r"\oracle\java\java")
        })
        .map(|folder| folder.join("java.exe"))
        .find(|java| java.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config(value: Value) -> AppConfig {
        AppConfig::deserialize(value).unwrap()
    }

    fn jdk() -> PathBuf {
        let folder = env::temp_dir().join(format!("java-manager-config-{}", std::process::id()));
        fs::create_dir_all(folder.join("bin")).unwrap();
        fs::write(folder.join("bin/java.exe"), "").unwrap();
        fs::write(folder.join("app.jar"), "").unwrap();
        folder
    }

    #[test]
    fn builds_jar_and_classpath_commands() {
        let jdk = jdk();
        let args = |app: &AppConfig| -> Vec<String> {
            let command = app.command().unwrap();
            assert_eq!(command.get_current_dir(), Some(jdk.as_path()));
            let args = command.get_args();
            args.map(|arg| arg.to_string_lossy().into_owned()).collect()
        };
        let jar = config(json!({ "id": "a", "jdk": jdk, "jar": "app.jar",
            "jvmOptions": ["-Xmx1g"], "args": ["--port", "80"], "workingDirectory": jdk }));
        assert_eq!(args(&jar), ["-Xmx1g", "-jar", "app.jar", "--port", "80"]);
        let classes = config(
            json!({ "id": "a", "jdk": jdk, "classpath": ["classes", "lib/*"],
            "mainClass": "com.example.Main", "workingDirectory": jdk }),
        );
        assert_eq!(args(&classes), ["-cp", "classes;lib/*", "com.example.Main"]);
    }

    #[test]
    fn missing_classes_mean_unbuilt_only_when_the_app_can_be_built() {
        let folder = tempfile::tempdir().unwrap();
        let work = folder.path();
        fs::create_dir(work.join("lib")).unwrap();
        let app = |build: Value| {
            config(
                json!({ "id": "a", "jdk": jdk(), "classpath": ["classes;conf", "lib/*"],
                "mainClass": "com.example.Main", "workingDirectory": work, "build": build }),
            )
        };
        let buildable = app(json!({ "command": "build" }));
        let error = buildable.prepare_command(false).unwrap_err();
        assert!(error.message.contains("classes"), "{}", error.message);
        assert!(buildable.prepare_command(true).is_ok());
        assert!(app(Value::Null).prepare_command(false).is_ok());
        // ビルドした後は、任意のフォルダ（conf）がなくても起動できる。
        fs::create_dir_all(work.join("classes/com/example")).unwrap();
        fs::write(work.join("classes/com/example/Main.class"), "").unwrap();
        assert!(buildable.prepare_command(false).is_ok());
    }

    #[test]
    fn rejects_ambiguous_or_relative_settings() {
        let jdk = jdk();
        for value in [
            json!({ "id": "a", "jdk": jdk, "workingDirectory": jdk }),
            json!({ "id": "a", "jdk": jdk, "jar": "app.jar", "mainClass": "M", "workingDirectory": jdk }),
            json!({ "id": "a", "jdk": jdk, "mainClass": "M", "workingDirectory": jdk }),
            json!({ "id": "a", "jdk": jdk, "jar": "app.jar", "workingDirectory": "work" }),
            json!({ "id": "a", "jdk": "jdk", "jar": "app.jar", "workingDirectory": jdk }),
        ] {
            let error = config(value.clone()).command().unwrap_err();
            assert_eq!(error.code, "config_invalid", "{value}");
        }
    }

    #[test]
    fn validates_group_names() {
        let jdk = jdk();
        let command = |group: &str| {
            let app = json!({ "id": "a", "jdk": jdk, "jar": "app.jar",
                "workingDirectory": jdk, "group": group });
            config(app).command()
        };
        let longest = "あ".repeat(40);
        for name in ["backend", "API 本番", &longest] {
            assert!(command(name).is_ok(), "{name}");
        }
        for name in ["", " ", " api", "api ", "a\nb", &"あ".repeat(41)] {
            let error = command(name).unwrap_err();
            assert_eq!(error.code, "config_invalid", "{name:?}");
            assert!(error.message.contains("group"), "{}", error.message);
        }
    }

    const SCHEMA: &str = include_str!("../../../../schemas/apps.schema.json");
    const README: &str = include_str!("../../../../README.md");

    /// 知らない項目を渡したときのエラーから、読み取れる項目の名前を集める。
    fn fields<T: serde::de::DeserializeOwned>(mut value: Value) -> Vec<String> {
        value["?"] = json!(1);
        let error = serde_json::from_value::<T>(value)
            .err()
            .unwrap()
            .to_string();
        let (_, expected) = error.split_once("expected").expect(&error);
        let mut names: Vec<String> = expected
            .split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect();
        names.sort();
        names
    }

    fn keys(properties: &Value) -> Vec<String> {
        let mut names: Vec<String> = properties.as_object().unwrap().keys().cloned().collect();
        names.sort();
        names
    }

    #[test]
    fn schema_lists_the_same_settings_and_defaults() {
        let schema: Value = serde_json::from_str(SCHEMA).unwrap();
        let app = &schema["$defs"]["app"]["properties"];
        let of = |name: &str| &app[name]["properties"];
        assert_eq!(keys(app), fields::<AppConfig>(json!({})));
        assert_eq!(keys(of("build")), fields::<Build>(json!({})));
        assert_eq!(keys(of("autoRestart")), fields::<AutoRestart>(json!({})));
        assert_eq!(keys(of("git")), fields::<GitConfig>(json!({})));
        let link = &app["openUrls"]["items"]["properties"];
        assert_eq!(keys(link), fields::<Link>(json!({})));
        let checks = app["healthCheck"]["oneOf"].as_array().unwrap();
        for (kind, sample) in [
            (
                "http",
                json!({ "type": "http", "url": "http://localhost/" }),
            ),
            ("tcp", json!({ "type": "tcp", "port": 80 })),
        ] {
            let check = checks
                .iter()
                .map(|check| &check["properties"])
                .find(|properties| properties["type"]["const"] == kind)
                .unwrap();
            let mut names = fields::<HealthCheck>(json!({ "type": kind }));
            names.push("type".to_owned());
            names.sort();
            assert_eq!(keys(check), names, "{kind}");
            let filled: HealthCheck = serde_json::from_value(sample).unwrap();
            let filled = serde_json::to_value(filled).unwrap();
            let timeout = &schema["$defs"]["healthCheckTimeout"]["default"];
            assert_eq!(&filled["timeoutSeconds"], timeout);
            if kind == "http" {
                assert_eq!(filled["expectedStatus"], check["expectedStatus"]["default"]);
            }
        }
        let restart = serde_json::to_value(AutoRestart::default()).unwrap();
        for name in ["maxRetries", "delaySeconds"] {
            assert_eq!(restart[name], of("autoRestart")[name]["default"], "{name}");
        }
        let build: Build = serde_json::from_value(json!({ "command": "x" })).unwrap();
        assert_eq!(
            build.timeout_seconds,
            of("build")["timeoutSeconds"]["default"]
        );
    }

    #[test]
    fn readme_examples_can_be_read() {
        let mut found = Vec::new();
        for block in README.split("```json").skip(1) {
            let block = block.split("```").next().unwrap().trim();
            if block.starts_with('{') && block.contains("\"apps\"") {
                let document = parse_document(Path::new("README.md"), block).unwrap();
                for entry in document.apps {
                    config(entry);
                    found.push("apps");
                }
                continue;
            }
            // 項目だけの例は、アプリの設定に加えて読む。書き方を並べた例は、1行ずつ読む。
            let whole = format!("{{{block}}}");
            let parts = match serde_json::from_str::<Value>(&whole) {
                Ok(value) if block.lines().count() > 2 => vec![value],
                _ => block
                    .lines()
                    .filter_map(|line| serde_json::from_str(&format!("{{{line}}}")).ok())
                    .collect(),
            };
            for part in parts {
                for name in ["build", "healthCheck", "autoRestart", "openUrls"] {
                    // 状態の出力の例は、同じ名前でも設定ではない。
                    if part[name].is_null() || part[name].get("exhausted").is_some() {
                        continue;
                    }
                    config(json!({ "id": "a", "workingDirectory": "C:\\", name: part[name] }));
                    found.push(name);
                }
            }
        }
        found.sort_unstable();
        assert_eq!(
            found,
            [
                "apps",
                "autoRestart",
                "build",
                "healthCheck",
                "healthCheck",
                "openUrls"
            ]
        );
        let protocol = format!("\"protocol\":{},", crate::protocol::PROTOCOL_VERSION);
        assert!(README.contains(&protocol), "pingの例のprotocolが古い");
    }

    #[test]
    fn rejects_unsafe_and_duplicate_ids() {
        assert!(is_valid_id("my-app_1.0"));
        for id in ["", "../x", "a b", ".a", "a/b", &"x".repeat(65)] {
            assert!(!is_valid_id(id), "{id}");
        }
        let file = env::temp_dir().join(format!("java-manager-dup-{}.json", std::process::id()));
        fs::write(&file, r#"{"apps":[{"id":"app"},{"id":"APP"}]}"#).unwrap();
        // どちらを指定しても、同じ理由を示す。
        for id in ["app", "APP"] {
            let error = find(&file, id).unwrap_err();
            assert_eq!(error.code, "config_invalid", "{id}");
            assert!(error.message.contains("app, APP"), "{}", error.message);
        }
        assert_eq!(find(&file, "App").unwrap_err().code, "app_not_found");
    }

    #[test]
    fn reports_secret_unavailable_when_dpapi_ciphertext_is_corrupted() {
        let jdk = jdk();
        let app = config(json!({
            "id": "secret-broken",
            "jdk": jdk,
            "jar": "app.jar",
            "workingDirectory": jdk,
            "secretEnv": { "API_KEY": "not-valid-dpapi-base64!!!" }
        }));
        let error = app.command().unwrap_err();
        assert_eq!(error.code, "secret_unavailable");
    }
}
