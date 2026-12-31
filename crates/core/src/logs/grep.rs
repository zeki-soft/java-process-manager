//! 最新の起動のログ全体から、一致した行を前後の行と一緒に取り出す。

use std::{collections::VecDeque, io};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{
    Stream, latest_run,
    search::{Filter, Level, Line, Output, Selector, Source, compile, each_line, strip_ansi},
};
use crate::paths::Paths;

pub const MAX_CONTEXT_LINES: u16 = 50;
pub const MAX_MATCHES: u16 = 200;
/// 行の本文の合計。JSONにしたときの大きさで数える。
const MAX_BYTES: usize = 32 * 1024;
const MAX_LINE_CHARS: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogQuery {
    pub query: String,
    pub regex: bool,
    pub case_sensitive: bool,
    /// このレベル以上の行を探す。
    pub level: Option<Level>,
    /// 指定がなければ、両方の出力を探す。
    pub stream: Option<Stream>,
    pub context_lines: u16,
    /// 出力ごとの、一致した行の上限。
    pub limit: u16,
}

impl LogQuery {
    /// 引数の誤りを、利用者に示す文で返す。
    pub fn check(&self) -> Result<(), String> {
        if self.context_lines > MAX_CONTEXT_LINES {
            return Err(format!(
                "contextLines は 0〜{MAX_CONTEXT_LINES} の整数で指定してください"
            ));
        }
        if !(1..=MAX_MATCHES).contains(&self.limit) {
            return Err(format!(
                "limit は 1〜{MAX_MATCHES} の整数で指定してください"
            ));
        }
        let pattern = compile(&self.filter())?;
        if pattern.is_none() && self.level.is_none() {
            return Err("query か level のどちらかを指定してください".to_owned());
        }
        Ok(())
    }

    fn filter(&self) -> Filter {
        Filter {
            query: self.query.clone(),
            case_sensitive: self.case_sensitive,
            regex: self.regex,
            matches_only: true,
            min_level: self.level,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogMatches {
    pub app_id: String,
    pub run_id: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    /// 探さなかった出力は `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout: Option<StreamMatches>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr: Option<StreamMatches>,
    pub warning: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamMatches {
    /// 一致した行の総数。`blocks` に入りきらないことがある。
    pub matched_lines: usize,
    /// 一致した行か、その前後の行を省いた。
    pub truncated: bool,
    /// 古い順。
    pub blocks: VecDeque<Block>,
}

/// 一致した行と前後の行。重なるか隣り合う範囲は、1つにまとめる。
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    /// 残っている最も古い行を1とする、`lines` の最初の行番号。
    pub start_line: usize,
    pub match_lines: VecDeque<usize>,
    pub lines: VecDeque<String>,
}

impl Block {
    fn end_line(&self) -> usize {
        self.start_line + self.lines.len() - 1
    }

    fn pop_front(&mut self) -> usize {
        self.start_line += 1;
        self.lines.pop_front().map_or(0, |line| cost(&line))
    }
}

/// `query` は `LogQuery::check` で確かめておく。
pub(crate) fn grep(paths: &Paths, id: &str, query: &LogQuery) -> io::Result<LogMatches> {
    let mut result = LogMatches {
        app_id: id.to_owned(),
        run_id: None,
        started_at: None,
        stdout: None,
        stderr: None,
        warning: None,
    };
    let run = latest_run(paths, id)?;
    let find = |stream| -> io::Result<Option<StreamMatches>> {
        if query.stream.is_some_and(|only| only != stream) {
            return Ok(None);
        }
        let Some(run) = &run else {
            return Ok(Some(StreamMatches::default()));
        };
        let source = Source::new(paths, id, &run.id, stream)?;
        let (hits, _) = source.read(|files| {
            let mut selector = Selector::new(&query.filter());
            let mut hits = Hits::new(query);
            each_line(files, |line, starts| {
                selector.push_part(line, starts, &mut hits);
            })?;
            selector.finish(&mut hits);
            Ok(hits)
        })?;
        Ok(Some(hits.found))
    };
    result.stdout = find(Stream::Stdout)?;
    result.stderr = find(Stream::Stderr)?;
    if let (Some(stdout), Some(stderr)) = (&mut result.stdout, &mut result.stderr) {
        // 半分ずつを保証し、片方が使わない分は、もう片方に回す。
        let (first, second) = (stdout.bytes(), stderr.bytes());
        let half = MAX_BYTES / 2;
        stdout.shrink(half.max(MAX_BYTES.saturating_sub(second)), query);
        stderr.shrink(half.max(MAX_BYTES.saturating_sub(first)), query);
    }
    if let Some(run) = run {
        result.warning = run.warning(paths, id)?;
        result.run_id = Some(run.id);
        result.started_at = run.started_at;
    }
    Ok(result)
}

fn cost(line: &str) -> usize {
    // 引用符と区切りも含む。
    serde_json::to_string(line).map_or(0, |json| json.len() + 1)
}

impl StreamMatches {
    fn bytes(&self) -> usize {
        let lines = self.blocks.iter().flat_map(|block| &block.lines);
        lines.map(|line| cost(line)).sum()
    }

    fn shrink(&mut self, budget: usize, query: &LogQuery) {
        let mut bytes = self.bytes();
        while bytes > budget {
            match self.drop_one(query.context_lines.into()) {
                Some(dropped) => bytes -= dropped,
                None => break,
            }
        }
    }

    /// 最も古い一致を省く。一致が1つなら、一致した行を残して前後を1行省く。
    /// 減った大きさを返す。もう省けなければ `None`。
    fn drop_one(&mut self, context: usize) -> Option<usize> {
        self.truncated = true;
        let only = self.blocks.len() == 1;
        let block = self.blocks.front_mut()?;
        if block.match_lines.len() > 1 {
            block.match_lines.pop_front();
            let start = block.match_lines[0].saturating_sub(context);
            let mut dropped = 0;
            while block.start_line < start {
                dropped += block.pop_front();
            }
            // 次の一致の前後に入っていれば、減る行はない。
            return Some(dropped);
        }
        if !only {
            let block = self.blocks.pop_front()?;
            return Some(block.lines.iter().map(|line| cost(line)).sum());
        }
        // スタックトレースが続くことが多いので、前の行から省く。
        if block.start_line < block.match_lines[0] {
            Some(block.pop_front())
        } else if block.lines.len() > 1 {
            block.lines.pop_back().map(|line| cost(&line))
        } else {
            None
        }
    }
}

/// 読みながら、新しいほうから上限までの一致を持つ。
struct Hits<'a> {
    query: &'a LogQuery,
    /// レベルが書かれた行だけを一致とする。続くスタックトレースは、前後の行として付ける。
    level_only: bool,
    line: usize,
    /// 今の行が一致したか。
    matched: bool,
    /// まだどの範囲にも入っていない、直前の行。今の行の続きが一致したときのために、
    /// 1行多く持つ。
    recent: VecDeque<String>,
    /// 最後の一致の後に、あと何行付けるか。
    after: usize,
    kept: usize,
    bytes: usize,
    found: StreamMatches,
}

impl<'a> Hits<'a> {
    fn new(query: &'a LogQuery) -> Self {
        Self {
            level_only: query.query.trim().is_empty(),
            query,
            line: 0,
            matched: false,
            recent: VecDeque::new(),
            after: 0,
            kept: 0,
            bytes: 0,
            found: StreamMatches::default(),
        }
    }

    fn trim_recent(&mut self) {
        while self.recent.len() > self.query.context_lines.into() {
            self.recent.pop_front();
        }
    }

    /// 長い行の始まりを前後の行として扱った後で、続きが一致したときに取り除く。
    fn forget_current(&mut self) {
        if self.recent.pop_back().is_some() {
            return;
        }
        if let Some(block) = self.found.blocks.back_mut()
            && block.end_line() == self.line
            && let Some(line) = block.lines.pop_back()
        {
            self.bytes -= cost(&line);
        }
    }

    fn hit(&mut self, line: String) {
        self.found.matched_lines += 1;
        self.kept += 1;
        self.after = self.query.context_lines.into();
        self.trim_recent();
        let start = self.line - self.recent.len();
        let mut lines = std::mem::take(&mut self.recent);
        lines.push_back(line);
        self.bytes += lines.iter().map(|line| cost(line)).sum::<usize>();
        match self.found.blocks.back_mut() {
            Some(block) if block.end_line() + 1 == start => {
                block.match_lines.push_back(self.line);
                block.lines.append(&mut lines);
            }
            _ => self.found.blocks.push_back(Block {
                start_line: start,
                match_lines: [self.line].into(),
                lines,
            }),
        }
        while self.kept > self.query.limit.into() {
            self.drop_one();
        }
        self.shrink();
    }

    fn shrink(&mut self) {
        while self.bytes > MAX_BYTES && self.drop_one() {}
    }

    fn drop_one(&mut self) -> bool {
        let Some(dropped) = self.found.drop_one(self.query.context_lines.into()) else {
            return false;
        };
        self.bytes -= dropped;
        let matches = self
            .found
            .blocks
            .iter()
            .map(|block| block.match_lines.len());
        self.kept = matches.sum();
        true
    }
}

impl Output for Hits<'_> {
    fn add(&mut self, line: Line, has_level: bool, starts: bool) {
        if self.level_only && !has_level {
            return self.skip(&line.text, starts);
        }
        if starts {
            self.line += 1;
            self.matched = false;
        } else if self.matched {
            return;
        } else {
            self.forget_current();
        }
        self.matched = true;
        let at = line.matches.first().map_or(0, |found| found[0]);
        self.hit(clip(&strip_ansi(&line.text), at));
    }

    fn skip(&mut self, text: &str, starts: bool) {
        // 長い行の続きは、前後の行としては始まりだけを示す。
        if !starts {
            return;
        }
        self.line += 1;
        self.matched = false;
        let context = usize::from(self.query.context_lines);
        if context == 0 {
            return;
        }
        let line = clip(&strip_ansi(text), 0);
        if self.after > 0
            && let Some(block) = self.found.blocks.back_mut()
        {
            self.after -= 1;
            self.bytes += cost(&line);
            block.lines.push_back(line);
            let end = self.line;
            self.shrink();
            // 最後の行を省いたら、間を空けて続きを付けない。
            if self
                .found
                .blocks
                .back()
                .is_some_and(|block| block.end_line() < end)
            {
                self.after = 0;
            }
            return;
        }
        self.trim_recent();
        self.recent.push_back(line);
    }
}

/// 長い行は、`at`（UTF-16の位置）の周辺だけにする。
fn clip(text: &str, at: usize) -> String {
    if text.len() <= MAX_LINE_CHARS || text.chars().count() <= MAX_LINE_CHARS {
        return text.to_owned();
    }
    let mut units = 0;
    let before = text
        .chars()
        .take_while(|char| {
            units += char.len_utf16();
            units <= at
        })
        .count();
    let start = before.saturating_sub(MAX_LINE_CHARS / 4);
    let mut chars = text.chars().skip(start);
    let mut result = String::new();
    if start > 0 {
        result.push('…');
    }
    result.extend(chars.by_ref().take(MAX_LINE_CHARS));
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const RUN: &str = "0001890000000000";

    fn query(value: serde_json::Value) -> LogQuery {
        let mut base = serde_json::json!({
            "query": "", "regex": false, "caseSensitive": false,
            "level": null, "stream": null, "contextLines": 0, "limit": 20,
        });
        for (key, value) in value.as_object().unwrap() {
            base[key] = value.clone();
        }
        serde_json::from_value(base).unwrap()
    }

    fn found(stdout: &str, stderr: &str, value: serde_json::Value) -> LogMatches {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::in_folder(temp.path());
        let dir = paths.logs_dir().join("runs/app").join(RUN);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("stdout.log"), stdout).unwrap();
        fs::write(dir.join("stderr.log"), stderr).unwrap();
        let query = query(value);
        query.check().unwrap();
        grep(&paths, "app", &query).unwrap()
    }

    fn stdout(text: &str, value: serde_json::Value) -> StreamMatches {
        found(text, "", value).stdout.unwrap()
    }

    /// 範囲ごとの、最初の行番号、一致した行の番号、行数。
    fn shape(found: &StreamMatches) -> Vec<(usize, Vec<usize>, usize)> {
        let blocks = found.blocks.iter();
        blocks
            .map(|block| {
                let matches = block.match_lines.iter().copied().collect();
                (block.start_line, matches, block.lines.len())
            })
            .collect()
    }

    const TRACE: &str = "\
INFO a
\u{1b}[31mERROR\u{1b}[0m first
java.lang.IllegalStateException: x
\tat A.a(A.java:1)
Caused by: java.io.IOException: refused
INFO b
INFO c
INFO d
WARN slow
ERROR second
";

    #[test]
    fn level_counts_each_error_once_and_context_brings_the_trace() {
        let error = serde_json::json!({ "level": "error" });
        let all = stdout(TRACE, error);
        assert_eq!(shape(&all), [(2, vec![2], 1), (10, vec![10], 1)]);
        assert_eq!((all.matched_lines, all.truncated), (2, false));
        assert_eq!(all.blocks[0].lines[0], "ERROR first", "色のコードは除く");

        let near = stdout(
            TRACE,
            serde_json::json!({ "level": "error", "contextLines": 3 }),
        );
        assert_eq!(shape(&near), [(1, vec![2], 5), (7, vec![10], 4)]);
    }

    #[test]
    fn query_with_level_finds_lines_inside_the_trace() {
        let cause = serde_json::json!({ "query": "caused by", "level": "error" });
        assert_eq!(shape(&stdout(TRACE, cause)), [(5, vec![5], 1)]);
        let info = serde_json::json!({ "query": "first|b$", "regex": true, "level": "info" });
        assert_eq!(
            shape(&stdout(TRACE, info)),
            [(2, vec![2], 1), (6, vec![6], 1)]
        );
        let exact = serde_json::json!({ "query": "caused by", "caseSensitive": true });
        assert_eq!(stdout(TRACE, exact).matched_lines, 0);
    }

    #[test]
    fn merges_touching_ranges_and_keeps_the_newest_matches() {
        let text: String = (1..=100)
            .map(|i| format!("{}{i}\n", if i % 10 == 0 { "hit" } else { "line" }))
            .collect();
        let far = serde_json::json!({ "query": "hit", "contextLines": 4, "limit": 2 });
        let far = stdout(&text, far);
        assert_eq!(shape(&far), [(86, vec![90], 9), (96, vec![100], 5)]);
        assert_eq!((far.matched_lines, far.truncated), (10, true));
        let near = serde_json::json!({ "query": "hit", "contextLines": 5, "limit": 3 });
        let near = stdout(&text, near);
        assert_eq!(shape(&near), [(75, vec![80, 90, 100], 26)]);
        assert_eq!(near.blocks[0].lines[0], "line75");
        assert_eq!(near.blocks[0].lines[25], "hit100");
        // 省く一致が次の一致の前後に入っていても、1件ずつ省く。
        let dense = serde_json::json!({ "query": "hit", "contextLines": 3, "limit": 5 });
        let dense = stdout("hit\nline\nhit\nhit\nhit\nhit\nhit\n", dense);
        assert_eq!(shape(&dense), [(1, vec![3, 4, 5, 6, 7], 7)]);
    }

    #[test]
    fn bounds_the_response_and_shares_it_between_streams() {
        let many = format!("hit {}\n", "x".repeat(500)).repeat(300);
        let value = || serde_json::json!({ "query": "hit", "contextLines": 0, "limit": 200 });
        let one = found(&many, "", value());
        let bytes = one.stdout.as_ref().unwrap().bytes();
        assert!(bytes <= MAX_BYTES && bytes > MAX_BYTES * 9 / 10, "{bytes}");
        let both = found(&many, &many, value());
        for stream in [both.stdout.unwrap(), both.stderr.unwrap()] {
            let bytes = stream.bytes();
            assert!(bytes <= MAX_BYTES / 2 && bytes > MAX_BYTES * 4 / 10);
            assert_eq!((stream.matched_lines, stream.truncated), (300, true));
        }

        // 一致が1つでも前後が大きければ、一致した行を残して前後を省く。
        // JSONでは1文字が6バイトになる。
        let around = ("\u{1}".repeat(900) + "\n").repeat(50);
        let wide = around.clone() + "hit\n" + &around;
        let wide = stdout(
            &wide,
            serde_json::json!({ "query": "hit", "contextLines": 50 }),
        );
        assert!(wide.truncated && wide.bytes() <= MAX_BYTES);
        let block = &wide.blocks[0];
        assert_eq!(block.match_lines, [51]);
        assert_eq!(block.lines[51 - block.start_line], "hit");
    }

    #[test]
    fn clips_long_lines_around_the_match() {
        let text = format!("{}needle{}\n", "😀".repeat(3000), "あ".repeat(3000));
        let found = stdout(&text, serde_json::json!({ "query": "needle" }));
        let line = &found.blocks[0].lines[0];
        assert!(line.starts_with('…') && line.ends_with('…'));
        assert!(line.contains("😀needleあ"));
        assert_eq!(line.chars().count(), MAX_LINE_CHARS + 2);
    }

    #[test]
    fn numbers_lines_correctly_after_a_very_long_line() {
        let long = "x".repeat(3 * 1024 * 1024);
        let text = format!("first\n{long}needle\nneedle\n");
        let query =
            |context: u16| serde_json::json!({ "query": "needle", "contextLines": context });
        assert_eq!(shape(&stdout(&text, query(0))), [(2, vec![2, 3], 2)]);
        assert_eq!(shape(&stdout(&text, query(1))), [(1, vec![2, 3], 3)]);
        // 前の一致に続く行としてすでに付けた行が、後から一致する。
        let text = format!("needle\n{long}needle{long}needle\nend\n");
        assert_eq!(shape(&stdout(&text, query(1))), [(1, vec![1, 2], 3)]);
        let found = stdout(&text, query(1));
        assert_eq!(found.matched_lines, 2);
        assert!(found.blocks[0].lines[1].contains("needle"));
    }

    #[test]
    fn reads_only_the_requested_stream_of_the_latest_run() {
        let value = serde_json::json!({ "level": "error", "stream": "stderr" });
        let result = found("ERROR out\n", "ERROR err\n", value);
        assert!(result.stdout.is_none());
        assert_eq!(result.stderr.unwrap().blocks[0].lines, ["ERROR err"]);
        assert_eq!(result.run_id.as_deref(), Some(RUN));

        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::in_folder(temp.path());
        let error = query(serde_json::json!({ "level": "error" }));
        let empty = grep(&paths, "app", &error).unwrap();
        assert_eq!(
            (empty.run_id, empty.stdout.unwrap().matched_lines),
            (None, 0)
        );
        assert!(grep(&paths, "../app", &error).is_err());
    }

    #[test]
    fn explains_invalid_queries() {
        let reason = |value| query(value).check().unwrap_err();
        assert!(reason(serde_json::json!({ "query": " " })).contains("query か level"));
        let broken = serde_json::json!({ "query": "(a", "regex": true });
        assert!(reason(broken).contains("unclosed group"));
        let level = |key: &str, value: u16| {
            let mut base = serde_json::json!({ "level": "error" });
            base[key] = value.into();
            query(base).check()
        };
        assert!(level("limit", 0).is_err() && level("limit", 201).is_err());
        assert!(level("contextLines", 51).is_err() && level("contextLines", 50).is_ok());
    }
}
