//! 実行中のJavaプロセスに付けた任意の名前（`process-names.json`）。
//! PIDとWindowsの100ナノ秒精度の起動時刻を紐付け、PID再利用での誤付与を防ぐ。

use std::{collections::BTreeMap, fs, io, path::Path};

use serde::{Deserialize, Serialize};

use super::AppError;

pub const MAX_PROCESS_NAME_CHARS: usize = 120;

pub type ProcessLabels = BTreeMap<u32, ProcessLabel>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessLabel {
    /// PIDの再利用を見分けるための、100ナノ秒単位の起動時刻。
    pub created: u64,
    /// 利用者またはMCP経由で付けた任意の名前。
    pub name: String,
}

/// 名前を検証・正規化する。`None` または空白のみは名前解除（`Ok(None)`）として扱う。
pub fn normalize_name(raw: Option<String>) -> Result<Option<String>, AppError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().any(char::is_control) {
        return Err(AppError::new(
            "invalid_arguments",
            "プロセス名に改行や制御文字は使えません",
        ));
    }
    if trimmed.chars().count() > MAX_PROCESS_NAME_CHARS {
        return Err(AppError::new(
            "invalid_arguments",
            format!("プロセス名は{MAX_PROCESS_NAME_CHARS}文字以内で指定してください"),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

pub fn load(file: &Path) -> io::Result<ProcessLabels> {
    let text = match fs::read(file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(ProcessLabels::new()),
        Err(e) => return Err(e),
    };
    match serde_json::from_slice(&text) {
        Ok(labels) => Ok(labels),
        Err(_) => {
            fs::rename(file, file.with_extension("broken.json"))?;
            Ok(ProcessLabels::new())
        }
    }
}

pub fn save(file: &Path, labels: &ProcessLabels) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = file.with_extension("tmp");
    fs::write(&temporary, serde_json::to_vec_pretty(labels)?)?;
    fs::rename(temporary, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_normalizes_process_names() {
        assert_eq!(normalize_name(None).unwrap(), None);
        assert_eq!(normalize_name(Some("   ".to_owned())).unwrap(), None);
        assert_eq!(
            normalize_name(Some("  受注API (Spring Boot)  ".to_owned())).unwrap(),
            Some("受注API (Spring Boot)".to_owned())
        );
        assert_eq!(
            normalize_name(Some("bad\nname".to_owned()))
                .unwrap_err()
                .code,
            "invalid_arguments"
        );
        assert_eq!(
            normalize_name(Some("あ".repeat(MAX_PROCESS_NAME_CHARS + 1)))
                .unwrap_err()
                .code,
            "invalid_arguments"
        );
    }

    #[test]
    fn round_trips_and_survives_corruption() {
        let folder =
            std::env::temp_dir().join(format!("java-manager-labels-{}", std::process::id()));
        let file = folder.join("process-names.json");
        let labels = ProcessLabels::from([(
            1234,
            ProcessLabel {
                created: 987654321,
                name: "order-service".to_owned(),
            },
        )]);
        save(&file, &labels).unwrap();
        assert_eq!(load(&file).unwrap(), labels);

        fs::write(&file, "{ broken").unwrap();
        assert!(load(&file).unwrap().is_empty());
        assert!(folder.join("process-names.broken.json").exists());
    }
}
