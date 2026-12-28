//! `list` の人向けの表示。

use chrono::Local;
use java_manager_core::java::{JavaProcess, ProcessList};
use unicode_width::UnicodeWidthStr;

const HEADER: [&str; 6] = ["PID", "名前", "バージョン", "ポート", "起動時刻", "区分"];
const UNKNOWN: &str = "不明";

pub fn render(list: &ProcessList) -> String {
    let mut lines = Vec::new();
    if list.processes.is_empty() {
        lines.push("実行中のJavaプロセスは見つかりませんでした".to_owned());
    } else {
        let rows: Vec<_> = list.processes.iter().map(row).collect();
        let header = HEADER.map(str::to_owned);
        let widths: [usize; HEADER.len()] = std::array::from_fn(|i| {
            let cells = rows.iter().chain([&header]).map(|row| row[i].width());
            cells.max().unwrap_or(0)
        });
        lines.push(align(&header, &widths));
        for (process, row) in list.processes.iter().zip(&rows) {
            lines.push(align(row, &widths));
            lines.push(format!("  実行ファイル: {}", text(&process.executable)));
            lines.push(format!(
                "  作業フォルダ: {}",
                text(&process.working_directory)
            ));
            lines.push(format!("  コマンド:     {}", text(&process.command)));
        }
        lines.push(String::new());
        lines.push(format!(
            "{}個のJavaプロセスが見つかりました",
            list.processes.len()
        ));
    }
    if list.unreadable_count > 0 {
        lines.push(format!(
            "権限不足などで、Javaかどうか確認できないプロセスが{}個あります",
            list.unreadable_count
        ));
    }
    lines.join("\n")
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
    let started_at = process.started_at.map_or_else(
        || UNKNOWN.to_owned(),
        |time| {
            time.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        },
    );
    let origin = if process.managed {
        "管理対象"
    } else {
        "外部起動"
    };
    [
        process.pid.to_string(),
        printable(&process.name),
        text(&process.java_version),
        ports,
        started_at,
        origin.to_owned(),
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
            java_version: None,
            working_directory: None,
            ports: None,
            managed: false,
        }
    }

    #[test]
    fn shows_missing_values_as_unknown() {
        let text = render(&ProcessList {
            processes: vec![unknown_process()],
            unreadable_count: 3,
        });
        let expected = "\
PID  名前      バージョン  ポート  起動時刻  区分
42   java.exe  不明        不明    不明      外部起動
  実行ファイル: 不明
  作業フォルダ: 不明
  コマンド:     不明

1個のJavaプロセスが見つかりました
権限不足などで、Javaかどうか確認できないプロセスが3個あります";
        assert_eq!(text, expected);
    }

    #[test]
    fn replaces_control_characters() {
        let mut process = unknown_process();
        process.command = Some("java \u{1b}[2J\nx".to_owned());
        let text = render(&ProcessList {
            processes: vec![process],
            unreadable_count: 0,
        });
        assert!(text.contains("コマンド:     java \u{fffd}[2J\u{fffd}x"));
    }

    #[test]
    fn reports_empty_list() {
        let text = render(&ProcessList {
            processes: vec![],
            unreadable_count: 0,
        });
        assert_eq!(text, "実行中のJavaプロセスは見つかりませんでした");
    }
}
