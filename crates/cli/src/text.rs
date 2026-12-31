//! 人向けの表示。

use chrono::{DateTime, Local, Utc};
use java_manager_core::{
    apps::{AppState, AppStatus, Overview, Readiness, StopReason},
    batch::{BatchResult, Outcome},
    java::{JavaProcess, ProcessList},
    logs::LogTail,
};
use unicode_width::UnicodeWidthStr;

const HEADER: [&str; 9] = [
    "PID",
    "名前",
    "バージョン",
    "ポート",
    "起動時刻",
    "稼働時間",
    "CPU",
    "メモリ",
    "区分",
];
const UNKNOWN: &str = "不明";

pub fn list(list: &ProcessList) -> String {
    let mut lines = Vec::new();
    if list.processes.is_empty() {
        lines.push("実行中のJavaプロセスは見つかりませんでした".to_owned());
    } else {
        lines.push(table(&list.processes));
        lines.push(String::new());
        lines.push(format!(
            "{}個のJavaプロセスが見つかりました",
            list.processes.len()
        ));
    }
    if let Some(note) = unreadable(list.unreadable_count) {
        lines.push(note);
    }
    lines.join("\n")
}

pub fn process(process: &JavaProcess) -> String {
    table(std::slice::from_ref(process))
}

pub fn overview(overview: &Overview) -> String {
    let mut lines = vec!["登録したアプリ".to_owned()];
    if let Some(error) = &overview.config_error {
        lines.push(message(error));
    }
    if overview.apps.is_empty() {
        lines.push("登録したアプリはありません".to_owned());
    }
    for app in &overview.apps {
        lines.push(status(&app.status));
        if let Some(group) = &app.group {
            lines.push(format!("  グループ:   {}", printable(group)));
        }
        if let Some(error) = &app.config_error {
            lines.push(format!("  設定エラー: {}", message(error)));
        }
        for warning in &app.port_warnings {
            lines.push(format!("  ポート警告: {}", message(warning)));
        }
    }
    lines.push("そのほかのJava".to_owned());
    if overview.external.is_empty() {
        lines.push("ほかに動いているJavaはありません".to_owned());
    } else {
        lines.push(table(&overview.external));
    }
    if let Some(note) = unreadable(overview.unreadable_count) {
        lines.push(note);
    }
    lines.join("\n")
}

pub fn batch(result: &BatchResult) -> String {
    let mut lines = vec![format!(
        "一括{}: {}",
        result.operation.label(),
        result.summary()
    )];
    for app in &result.results {
        let outcome = match app.outcome {
            Outcome::Succeeded => "成功",
            Outcome::Skipped => "対象外",
            Outcome::Failed => "失敗",
        };
        let detail = match (&app.status, &app.error) {
            (Some(status), _) => headline(status),
            (None, Some(error)) => format!(
                "{}（{}）: {}",
                printable(&app.name),
                app.id,
                message(&error.message).replace('\n', "\n    ")
            ),
            (None, None) => format!("{}（{}）: 既に実行中です", printable(&app.name), app.id),
        };
        lines.push(format!("  [{outcome}] {detail}"));
    }
    lines.join("\n")
}

pub fn logs(logs: &LogTail) -> String {
    let is_build = logs.is_build();
    let title = if is_build {
        "最新のビルド"
    } else {
        "ログ"
    };
    let mut lines = vec![format!("{} の{title}", logs.app_id)];
    if let Some(warning) = &logs.warning {
        lines.push(message(warning));
    }
    for (label, stream) in [
        ("標準出力 (stdout)", &logs.stdout),
        ("標準エラー (stderr)", &logs.stderr),
    ]
    .into_iter()
    // ビルドの出力は、標準エラーも1つにまとめてある。
    .take(if is_build { 1 } else { 2 })
    {
        if !is_build {
            lines.push(label.to_owned());
        }
        if stream.truncated {
            lines.push("読み取り上限により、ログの末尾だけを表示しています".to_owned());
        }
        if stream.lines.is_empty() {
            lines.push("出力はありません".to_owned());
        } else {
            lines.extend(stream.lines.iter().map(|line| printable(line)));
        }
    }
    lines.join("\n")
}

pub fn message(value: &str) -> String {
    value.lines().map(printable).collect::<Vec<_>>().join("\n")
}

fn unreadable(count: usize) -> Option<String> {
    (count > 0)
        .then(|| format!("権限不足などで、Javaかどうか確認できないプロセスが{count}個あります"))
}

fn table(processes: &[JavaProcess]) -> String {
    let rows: Vec<_> = processes.iter().map(row).collect();
    let header = HEADER.map(str::to_owned);
    let widths: [usize; HEADER.len()] = std::array::from_fn(|i| {
        let cells = rows.iter().chain([&header]).map(|row| row[i].width());
        cells.max().unwrap_or(0)
    });
    let mut lines = vec![align(&header, &widths)];
    for (process, row) in processes.iter().zip(&rows) {
        lines.push(align(row, &widths));
        lines.push(format!("  実行ファイル: {}", text(&process.executable)));
        lines.push(format!(
            "  作業フォルダ: {}{}",
            text(&process.working_directory),
            if process.working_directory_missing {
                "（削除済み）"
            } else {
                ""
            }
        ));
        if let Some(git) = &process.git {
            lines.push(format!(
                "  Git:          {}（{}）",
                printable(&git.label()),
                printable(&git.worktree_path)
            ));
        }
        lines.push(format!("  コマンド:     {}", text(&process.command)));
    }
    lines.join("\n")
}

/// 名前と状態だけの1行。
fn headline(status: &AppStatus) -> String {
    let state = match status.state {
        AppState::Running => format!(
            "{}PID {}、起動 {}）",
            match status.readiness {
                None => "実行中（",
                Some(Readiness::Starting) => "起動中（準備待ち、",
                Some(Readiness::Ready) => "稼働中（",
                Some(Readiness::TimedOut) => "準備未確認（時間切れ、",
            },
            status.pid.unwrap_or_default(),
            time(status.started_at)
        ),
        AppState::Failed => {
            let restart = match &status.auto_restart {
                Some(restart) if restart.is_waiting() => format!(
                    "再起動待ち（{}/{}、予定 {}、",
                    restart.attempt,
                    restart.max_retries,
                    time(restart.next_retry_at)
                ),
                Some(restart) if restart.exhausted => {
                    format!("異常終了（自動再起動に{}回失敗、", restart.attempt)
                }
                _ => "異常終了（".to_owned(),
            };
            format!(
                "{restart}終了コード {}、{}）",
                exit_code(status),
                time(status.exited_at)
            )
        }
        AppState::Stopped => match status.stop_reason {
            None => "停止（まだ起動していません）".to_owned(),
            Some(StopReason::Unknown) => {
                "停止（常駐プロセスが動いていない間に終了したため、終了コードは不明）".to_owned()
            }
            Some(StopReason::Forced) => format!("停止（強制終了、{}）", time(status.exited_at)),
            Some(StopReason::Requested | StopReason::Exited) => format!(
                "停止（終了コード {}、{}）",
                exit_code(status),
                time(status.exited_at)
            ),
        },
    };
    let title = match &status.display_name {
        Some(display) if display != &status.name => {
            format!("{} / {}", printable(display), printable(&status.name))
        }
        _ => printable(&status.name),
    };
    format!("{title}（{}）: {state}", status.id)
}

pub fn status(status: &AppStatus) -> String {
    let mut lines = vec![headline(status)];
    if status.state == AppState::Running {
        lines.push(format!(
            "  使用量:     CPU {}、メモリ {}、稼働 {}",
            cpu(status.cpu_percent),
            memory(status.memory_bytes),
            uptime(status.uptime_seconds)
        ));
    }
    if let Some(since) = status.building_since {
        lines.push(format!("  ビルド中:   {} から", time(Some(since))));
    }
    if let Some(restart) = &status.auto_restart {
        if status.state == AppState::Running {
            lines.push(format!(
                "  自動再起動: {}/{}回目で起動しました",
                restart.attempt, restart.max_retries
            ));
        }
        if let Some(error) = &restart.last_error {
            lines.push(format!("  再起動できなかった理由: {}", message(error)));
        }
    }
    if let Some(git) = &status.git {
        let missing = if git.missing { " [削除済み]" } else { "" };
        lines.push(format!(
            "  Git:        {}（{}）{missing}",
            printable(&git.label()),
            printable(&git.worktree_path)
        ));
    }
    if let Some(dir) = &status.working_directory {
        lines.push(format!("  作業フォルダ: {}", printable(dir)));
    }
    if status.orphaned_worktree {
        lines.push("  警告:       削除済みワークツリーの残存プロセスです".to_owned());
    }
    if status.pid.is_some() || status.stop_reason.is_some() {
        lines.push(format!("  標準出力:   {}", status.stdout_log));
        lines.push(format!("  エラー出力: {}", status.stderr_log));
    }
    lines.join("\n")
}

/// `-1` や `0xC0000005` のような、負の値で知られるコードに合わせる。
fn exit_code(status: &AppStatus) -> String {
    status
        .exit_code
        .map_or_else(|| UNKNOWN.to_owned(), |code| code.cast_signed().to_string())
}

fn time(time: Option<DateTime<Utc>>) -> String {
    time.map_or_else(
        || UNKNOWN.to_owned(),
        |time| {
            time.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        },
    )
}

fn cpu(percent: Option<f64>) -> String {
    percent.map_or_else(|| UNKNOWN.to_owned(), |percent| format!("{percent:.1}%"))
}

fn memory(bytes: Option<u64>) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    match bytes.map(|bytes| bytes as f64 / MB) {
        None => UNKNOWN.to_owned(),
        Some(mb) if mb.round() < 1024.0 => format!("{mb:.0} MB"),
        Some(mb) => format!("{:.1} GB", mb / 1024.0),
    }
}

/// 大きいほうから2つの単位で示す。
fn uptime(seconds: Option<u64>) -> String {
    let Some(seconds) = seconds else {
        return UNKNOWN.to_owned();
    };
    let (minutes, hours, days) = (seconds / 60, seconds / 3600, seconds / 86_400);
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds}秒"),
        (0, 0, _) => format!("{minutes}分"),
        (0, _, _) => format!("{hours}時間{}分", minutes % 60),
        _ => format!("{days}日{}時間", hours % 24),
    }
}

fn row(process: &JavaProcess) -> [String; HEADER.len()] {
    let ports = match &process.ports {
        None => UNKNOWN.to_owned(),
        Some(ports) if ports.is_empty() => "-".to_owned(),
        Some(ports) => ports
            .iter()
            .map(u16::to_string)
            .collect::<Vec<_>>()
            .join(","),
    };
    let origin = match &process.app_id {
        Some(id) => format!("管理対象: {id}"),
        None => "外部起動".to_owned(),
    };
    let name = match &process.display_name {
        Some(display) => format!("{} ({})", printable(display), printable(&process.name)),
        None => printable(&process.name),
    };
    [
        process.pid.to_string(),
        name,
        text(&process.java_version),
        ports,
        time(process.started_at),
        uptime(process.uptime_seconds),
        cpu(process.cpu_percent),
        memory(process.memory_bytes),
        origin,
    ]
}

fn align(cells: &[String], widths: &[usize]) -> String {
    let mut line = String::new();
    for (cell, width) in cells.iter().zip(widths) {
        line.push_str(cell);
        // 全角文字は2桁分なので、文字数ではなく表示幅でそろえる。
        line.push_str(&" ".repeat(width - cell.width() + 2));
    }
    line.trim_end().to_owned()
}

fn text(value: &Option<String>) -> String {
    value
        .as_deref()
        .map_or_else(|| UNKNOWN.to_owned(), printable)
}

/// 他のプロセスの引数に含まれる改行や端末の制御文字で、表示を崩さない。
fn printable(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unknown_process() -> JavaProcess {
        JavaProcess {
            pid: 42,
            name: "java.exe".to_owned(),
            executable: None,
            command: None,
            started_at: None,
            uptime_seconds: None,
            cpu_percent: None,
            memory_bytes: None,
            java_version: None,
            working_directory: None,
            ports: None,
            managed: false,
            app_id: None,
            display_name: None,
            git: None,
            working_directory_missing: false,
        }
    }

    #[test]
    fn shows_missing_values_as_unknown() {
        let text = list(&ProcessList {
            processes: vec![unknown_process()],
            unreadable_count: 3,
        });
        let expected = "\
PID  名前      バージョン  ポート  起動時刻  稼働時間  CPU   メモリ  区分
42   java.exe  不明        不明    不明      不明      不明  不明    外部起動
  実行ファイル: 不明
  作業フォルダ: 不明
  コマンド:     不明

1個のJavaプロセスが見つかりました
権限不足などで、Javaかどうか確認できないプロセスが3個あります";
        assert_eq!(text, expected);
    }

    #[test]
    fn formats_usage_with_readable_units() {
        assert_eq!(cpu(Some(0.0)), "0.0%");
        assert_eq!(cpu(Some(12.5)), "12.5%");
        const MB: u64 = 1024 * 1024;
        assert_eq!(memory(Some(744 * MB)), "744 MB");
        assert_eq!(memory(Some(1024 * MB - 1)), "1.0 GB");
        assert_eq!(memory(Some(2560 * MB)), "2.5 GB");
        for (seconds, expected) in [
            (0, "0秒"),
            (59, "59秒"),
            (3599, "59分"),
            (7500, "2時間5分"),
            (86_400, "1日0時間"),
        ] {
            assert_eq!(uptime(Some(seconds)), expected);
        }
    }

    #[test]
    fn replaces_control_characters() {
        let mut process = unknown_process();
        process.command = Some("java \u{1b}[2J\nx".to_owned());
        let text = list(&ProcessList {
            processes: vec![process],
            unreadable_count: 0,
        });
        assert!(text.contains("コマンド:     java \u{fffd}[2J\u{fffd}x"));
    }

    #[test]
    fn reports_empty_list() {
        let text = list(&ProcessList {
            processes: vec![],
            unreadable_count: 0,
        });
        assert_eq!(text, "実行中のJavaプロセスは見つかりませんでした");
    }
}
