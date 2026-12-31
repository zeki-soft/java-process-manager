//! ログの行の判定（レベルと一致箇所）と、1回の起動のログ全体からの検索。

use std::{
    borrow::Cow,
    collections::VecDeque,
    fs::File,
    io::{self, BufRead, BufReader, Read},
    os::windows::fs::MetadataExt,
    path::PathBuf,
    sync::LazyLock,
};

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use super::{
    BUILD, LEGACY, Stream, ansi, decode, invalid_id, ordinary, run_dir, run_warning, segments,
};
use crate::{apps::is_valid_id, paths::Paths};

const MAX_LINES: usize = 1000;
const MAX_RESULT_BYTES: usize = 1024 * 1024;
/// 改行のない出力でも読み切れるよう、これより長い行は分けて調べる。行数は1行と数える。
const MAX_LINE_BYTES: usize = MAX_RESULT_BYTES / 2;
/// 画面が重くならないよう、強調する一致箇所の数を抑える。
const MAX_HIGHLIGHTS: usize = 5000;
const MAX_LINE_HIGHLIGHTS: usize = 200;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    #[serde(alias = "DEBUG")]
    Debug,
    #[serde(alias = "INFO")]
    Info,
    #[serde(alias = "WARN")]
    Warn,
    #[serde(alias = "ERROR")]
    Error,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Filter {
    pub query: String,
    pub case_sensitive: bool,
    pub regex: bool,
    /// `query` に一致する行だけを残す。
    pub matches_only: bool,
    /// このレベル以上の行だけを残す。
    pub min_level: Option<Level>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Line {
    /// 色のコードも含む、元の文字列。
    pub(super) text: String,
    /// 一致箇所。色のコードを除いた文字列での、UTF-16の位置。
    pub(super) matches: Vec<[usize; 2]>,
}

/// ログ全体から探した結果。行は古い順。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    lines: Vec<Line>,
    /// 条件に合う行の総数。`lines` に入りきらないことがある。
    matched_lines: usize,
    total_lines: usize,
    /// 調べたときの内容を見分ける値。同じなら、調べ直さなくてよい。
    revision: String,
    pattern_error: Option<String>,
    warning: Option<String>,
}

/// `known` は前回の `revision`。ログが増えていなければ、調べずに `None` を返す。
pub fn search(
    paths: &Paths,
    id: &str,
    run: &str,
    stream: Stream,
    filter: &Filter,
    known: Option<&str>,
) -> io::Result<Option<Found>> {
    let source = Source::new(paths, id, run, stream)?;
    if known.is_some() && known == Some(source.files()?.1.as_str()) {
        return Ok(None);
    }
    let (mut found, revision) = source.read(|files| scan(files, filter))?;
    found.revision = revision;
    if let Source::Run(folder, _) = &source {
        found.warning = run_warning(folder);
    }
    Ok(Some(found))
}

pub(super) enum Source {
    Run(PathBuf, Stream),
    Single(PathBuf),
}

impl Source {
    pub(super) fn new(paths: &Paths, id: &str, run: &str, stream: Stream) -> io::Result<Self> {
        if !is_valid_id(id) {
            return Err(invalid_id());
        }
        let (stdout, stderr) = paths.logs(id);
        Ok(match (run, stream) {
            (BUILD, _) => Self::Single(paths.build_log(id)),
            (LEGACY, Stream::Stdout) => Self::Single(stdout),
            (LEGACY, Stream::Stderr) => Self::Single(stderr),
            _ => Self::Run(run_dir(paths, id, run)?, stream),
        })
    }

    /// 古い順のファイルを渡して読む。読んだときの、内容が変わったかを見分ける値も返す。
    pub(super) fn read<T>(
        &self,
        read: impl Fn(&[PathBuf]) -> io::Result<T>,
    ) -> io::Result<(T, String)> {
        let (files, revision) = self.files()?;
        let result = read(&files)?;
        // 調べている間に分割された場合、移動したファイルも含めて調べ直す。
        let (current, new_revision) = self.files()?;
        if current == files {
            Ok((result, revision))
        } else {
            Ok((read(&current)?, new_revision))
        }
    }

    /// 古い順のファイルと、内容が変わったかを見分ける値。
    fn files(&self) -> io::Result<(Vec<PathBuf>, String)> {
        let (files, sizes): (Vec<PathBuf>, Vec<String>) = match self {
            Self::Run(folder, stream) => segments(folder, *stream)?
                .into_iter()
                .map(|(segment, path, _)| {
                    let part = segment.part.map_or(-1, i64::from);
                    (path, format!("{part}:{}", segment.bytes))
                })
                .unzip(),
            Self::Single(path) => match ordinary(path, false) {
                // ビルドのたびに書き直すので、同じ大きさの別の内容になることがある。
                Ok(metadata) => {
                    let revision = format!("{}@{}", metadata.len(), metadata.last_write_time());
                    (vec![path.clone()], vec![revision])
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => Default::default(),
                Err(error) => return Err(error),
            },
        };
        Ok((files, sizes.join(",")))
    }
}

fn scan(files: &[PathBuf], filter: &Filter) -> io::Result<Found> {
    let mut selector = Selector::new(filter);
    let mut kept = Kept::default();
    each_line(files, |line, starts| {
        selector.push_part(line, starts, &mut kept);
    })?;
    selector.finish(&mut kept);
    let mut lines = Vec::from(kept.lines);
    limit_highlights(&mut lines);
    Ok(Found {
        lines,
        matched_lines: selector.matched,
        total_lines: selector.total,
        revision: String::new(),
        pattern_error: selector.pattern_error,
        warning: None,
    })
}

/// 分割されたファイルをつなげて、1行ずつ渡す。2つ目は、行の始まりか。長い行を分けた
/// 続きなら `false`。
pub(super) fn each_line(files: &[PathBuf], mut line: impl FnMut(&str, bool)) -> io::Result<()> {
    let mut buffer = Vec::new();
    // 保存期間の整理で古いファイルが消えていると、文字の途中から始まることがある。
    let mut starts_mid_char = true;
    let mut starts_line = true;
    for path in files {
        let file = match ordinary(path, false).and_then(|_| File::open(path)) {
            Ok(file) => file,
            // 分割や保存期間の整理で、一覧を読んだ後に消える場合がある。
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        // 読む間に増え続けても終わるよう、今の大きさまでにする。
        let size = file.metadata()?.len();
        let mut reader = BufReader::with_capacity(256 * 1024, file.take(size));
        loop {
            let room = (MAX_LINE_BYTES - buffer.len()) as u64;
            if (&mut reader).take(room).read_until(b'\n', &mut buffer)? == 0 {
                // 行の途中で分割されていれば、次のファイルに続きがある。
                break;
            }
            let ended = buffer.ends_with(b"\n");
            if ended || buffer.len() == MAX_LINE_BYTES {
                line(&line_text(&buffer, starts_mid_char, !ended), starts_line);
                starts_mid_char = !ended;
                starts_line = ended;
                buffer.clear();
            }
        }
    }
    if !buffer.is_empty() {
        line(&line_text(&buffer, starts_mid_char, true), starts_line);
    }
    Ok(())
}

fn line_text(bytes: &[u8], starts_mid_char: bool, ends_mid_char: bool) -> String {
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    match str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) if starts_mid_char || ends_mid_char => decode(bytes, starts_mid_char),
        Err(_) => ansi(bytes),
    }
}

/// 新しいほうから、上限までの行を持つ。
#[derive(Default)]
struct Kept {
    lines: VecDeque<Line>,
    bytes: usize,
}

pub(super) trait Output {
    /// 条件に合う行。`has_level` は、その行にレベルが書かれているか。`starts` は、行の
    /// 始まりか。長い行を分けた続きなら `false`。
    fn add(&mut self, line: Line, has_level: bool, starts: bool);
    /// 条件に合わない行。
    fn skip(&mut self, _text: &str, _starts: bool) {}
}

impl Output for Kept {
    fn add(&mut self, line: Line, _: bool, _: bool) {
        self.bytes += line.text.len();
        self.lines.push_back(line);
        while self.lines.len() > MAX_LINES || self.bytes > MAX_RESULT_BYTES {
            let Some(oldest) = self.lines.pop_front() else {
                break;
            };
            self.bytes -= oldest.text.len();
        }
    }
}

impl Output for Vec<Line> {
    fn add(&mut self, line: Line, _: bool, _: bool) {
        self.push(line);
    }
}

/// 表示中のページから行を選ぶ。行の総数と、正規表現の誤りも返す。
pub(super) fn select(text: &str, filter: &Filter) -> (Vec<Line>, usize, Option<String>) {
    let mut selector = Selector::new(filter);
    let mut lines = Vec::new();
    for line in text.lines() {
        selector.push(line, &mut lines);
    }
    selector.finish(&mut lines);
    limit_highlights(&mut lines);
    (lines, selector.total, selector.pattern_error)
}

/// 新しい行を優先して、強調する数を上限までにする。
fn limit_highlights(lines: &mut [Line]) {
    let mut room = MAX_HIGHLIGHTS;
    for line in lines.iter_mut().rev() {
        line.matches.truncate(room);
        room -= line.matches.len();
    }
}

pub(super) struct Selector {
    pattern: Option<Regex>,
    pattern_error: Option<String>,
    matches_only: bool,
    min_level: Option<Level>,
    /// 直前の行のレベル。レベルのない行は、これを引き継ぐ。
    level: Option<Level>,
    /// 標準ロガーの日時の行。次の行を見るまで、レベルが決まらない。
    heading: Option<String>,
    total: usize,
    matched: usize,
    /// 今の行を、`matched` に数えたか。
    counted: bool,
}

impl Selector {
    pub(super) fn new(filter: &Filter) -> Self {
        let (pattern, pattern_error) = match compile(filter) {
            Ok(pattern) => (pattern, None),
            Err(message) => (None, Some(message)),
        };
        Self {
            matches_only: filter.matches_only && pattern.is_some(),
            pattern,
            pattern_error,
            min_level: filter.min_level,
            level: None,
            heading: None,
            total: 0,
            matched: 0,
            counted: false,
        }
    }

    pub(super) fn push(&mut self, text: &str, output: &mut impl Output) {
        self.push_part(text, true, output);
    }

    /// `starts` が偽なら、直前に渡した行の続きとして扱う。
    pub(super) fn push_part(&mut self, text: &str, starts: bool, output: &mut impl Output) {
        if !starts {
            // 日時の行の続きなら、レベルを待たない。
            self.finish(output);
            return self.emit(text, false, false, output);
        }
        self.total += 1;
        let plain = strip_ansi(text);
        let level = level_of(&plain);
        let heading = self.heading.take();
        if level.is_none() && HEADING.is_match(&plain) {
            if let Some(heading) = heading {
                self.emit(&heading, false, true, output);
            }
            self.heading = Some(text.to_owned());
            return;
        }
        self.level = level.or(self.level);
        if let Some(heading) = heading {
            self.emit(&heading, false, true, output);
        }
        self.emit(text, level.is_some(), true, output);
    }

    pub(super) fn finish(&mut self, output: &mut impl Output) {
        if let Some(heading) = self.heading.take() {
            self.emit(&heading, false, true, output);
        }
    }

    fn emit(&mut self, text: &str, has_level: bool, starts: bool, output: &mut impl Output) {
        if starts {
            self.counted = false;
        }
        if self.min_level.is_some_and(|min| self.level < Some(min)) {
            return output.skip(text, starts);
        }
        let matches = match &self.pattern {
            Some(pattern) => find(pattern, &strip_ansi(text)),
            None => Vec::new(),
        };
        if self.matches_only && matches.is_empty() {
            return output.skip(text, starts);
        }
        if !self.counted {
            self.counted = true;
            self.matched += 1;
        }
        let line = Line {
            text: text.to_owned(),
            matches,
        };
        output.add(line, has_level, starts);
    }
}

pub(super) fn compile(filter: &Filter) -> Result<Option<Regex>, String> {
    if filter.query.trim().is_empty() {
        return Ok(None);
    }
    let pattern = if filter.regex {
        filter.query.clone()
    } else {
        regex::escape(filter.query.trim())
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!filter.case_sensitive)
        .build()
        .map(Some)
        .map_err(|error| {
            // 1行目からは式と位置の図なので、理由だけを取り出す。
            let text = error.to_string();
            let reason = text.rsplit("error: ").next().unwrap_or(&text).trim();
            format!("正規表現が正しくありません: {reason}")
        })
}

/// 長さのない一致は、強調できないので数えない。
fn find(pattern: &Regex, plain: &str) -> Vec<[usize; 2]> {
    let mut result = Vec::new();
    let (mut bytes, mut units) = (0, 0);
    let mut position = |at: usize| {
        units += plain[bytes..at].encode_utf16().count();
        bytes = at;
        units
    };
    for found in pattern
        .find_iter(plain)
        .filter(|found| !found.is_empty())
        .take(MAX_LINE_HIGHLIGHTS)
    {
        result.push([position(found.start()), position(found.end())]);
    }
    result
}

/// 画面の `logFormat.ts` と同じ規則で取り除く。違うと、一致箇所がずれる。
static ANSI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b(?:\][^\x07\x1b]*(?:\x07|\x1b\\)|\[[0-9;?]*[A-Za-z]|[@-Z\\-_])").unwrap()
});

pub(super) fn strip_ansi(text: &str) -> Cow<'_, str> {
    if text.contains('\x1b') {
        ANSI.replace_all(text, "")
    } else {
        text.into()
    }
}

static LEVEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\b(?:(?<error>FATAL|ERROR|SEVERE)|(?<warn>WARNING|WARN)|(?<info>INFO)",
        r"|(?<debug>DEBUG|TRACE|CONFIG|FINE|FINER|FINEST))\b",
    ))
    .unwrap()
});

/// 標準ロガーの1行目。例: `12月 31, 2026 1:05:21 午後 com.example.Main run`
static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:[A-Z][a-z]{2}|\d{1,2}月) \d{1,2}, \d{4},? ",
        r"\d{1,2}:\d{2}:\d{2}\s(?:AM|PM|午前|午後) ",
    ))
    .unwrap()
});

/// 行に書かれたレベル。書かれていないか、前の行の続きなら `None`。
fn level_of(plain: &str) -> Option<Level> {
    if plain.starts_with([' ', '\t']) || plain.starts_with("Caused by:") {
        return None;
    }
    if plain.starts_with("Exception in thread \"") {
        return Some(Level::Error);
    }
    // 標準ロガーは、Windowsの表示言語でレベルを書く。
    match plain.split_once(": ").map(|(level, _)| level) {
        Some("重大") => return Some(Level::Error),
        Some("警告") => return Some(Level::Warn),
        Some("情報") => return Some(Level::Info),
        Some("構成" | "普通" | "詳細" | "最も詳細") => return Some(Level::Debug),
        _ => {}
    }
    let found = LEVEL.captures(plain)?;
    let is = |name| found.name(name).is_some();
    Some(if is("error") {
        Level::Error
    } else if is("warn") {
        Level::Warn
    } else if is("info") {
        Level::Info
    } else {
        Level::Debug
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const RUN: &str = "0001890000000000";

    fn filter(value: serde_json::Value) -> Filter {
        serde_json::from_value(value).unwrap()
    }

    fn texts(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|line| line.text.as_str()).collect()
    }

    fn selected(text: &str, value: serde_json::Value) -> Vec<String> {
        let (lines, _, error) = select(text, &filter(value));
        assert_eq!(error, None);
        texts(&lines).into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn keeps_stack_traces_with_their_level() {
        let text = "\
   古い記録の続き
2026-12-31 INFO  started after ERROR recovery
2026-12-31 \u{1b}[31mERROR\u{1b}[0m failed
java.lang.RuntimeException: x
\tat App.main(App.java:1)
Caused by: java.io.IOException: WARN
\t... 3 more
2026-12-31 WARN  slow
2026-12-31 DEBUG detail
Exception in thread \"main\" java.lang.Error
\tat App.main(App.java:2)";
        let lines: Vec<_> = text.lines().collect();
        let error = selected(text, serde_json::json!({ "minLevel": "error" }));
        assert_eq!(error, [&lines[2..7], &lines[9..]].concat());
        let warn = selected(text, serde_json::json!({ "minLevel": "warn" }));
        assert_eq!(warn, [&lines[2..8], &lines[9..]].concat());
        assert_eq!(selected(text, serde_json::json!({})), lines);
    }

    #[test]
    fn reads_levels_of_the_standard_logger_in_both_languages() {
        let text = "\
12月 31, 2026 1:05:21 午後 J main
重大: boom
java.lang.RuntimeException: x
12月 31, 2026 1:05:21 午後 J main
情報: hello
Dec 31, 2026 1:14:03\u{202f}PM x
SEVERE: m
Dec 31, 2026 1:14:03 PM x
WARNING: careful";
        let lines: Vec<_> = text.lines().collect();
        let error = selected(text, serde_json::json!({ "minLevel": "error" }));
        assert_eq!(error, [&lines[..3], &lines[5..7]].concat());
        let warn = selected(text, serde_json::json!({ "minLevel": "warn" }));
        assert_eq!(warn, [&lines[..3], &lines[5..]].concat());
    }

    #[test]
    fn reports_matches_in_visible_utf16_positions() {
        let text = "\u{1b}[32m😀Order\u{1b}[0mService\norderservice";
        let matches = |value| {
            let (lines, _, _) = select(text, &filter(value));
            lines
                .into_iter()
                .map(|line| line.matches)
                .collect::<Vec<_>>()
        };
        let both = matches(serde_json::json!({ "query": " OrderService " }));
        assert_eq!(both, [vec![[2, 14]], vec![[0, 12]]]);
        let exact = matches(serde_json::json!({ "query": "OrderService", "caseSensitive": true }));
        assert_eq!(exact, [vec![[2, 14]], vec![]]);
        // 正規表現でなければ、記号もそのまま探す。
        assert_eq!(
            matches(serde_json::json!({ "query": "o.*e" })),
            [Vec::<[usize; 2]>::new(), Vec::new()]
        );
        let pattern = serde_json::json!({ "query": "^o.d|e$", "regex": true, "matchesOnly": true });
        assert_eq!(matches(pattern), [vec![[13, 14]], vec![[0, 3], [11, 12]]]);
        // 長さのない一致で、すべての行を残さない。
        let empty = serde_json::json!({ "query": "z*", "regex": true, "matchesOnly": true });
        assert!(matches(empty).is_empty());
    }

    #[test]
    fn invalid_pattern_is_explained_without_hiding_the_log() {
        let value = serde_json::json!({ "query": "(a", "regex": true, "matchesOnly": true });
        let (lines, total, error) = select("a\nb", &filter(value));
        assert_eq!((lines.len(), total), (2, 2));
        let error = error.unwrap();
        assert!(
            error.starts_with("正規表現が正しくありません: unclosed group"),
            "{error}"
        );
        assert!(!error.contains('\n'));
    }

    #[test]
    fn searches_all_segments_and_joins_lines_split_between_them() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::in_folder(temp.path());
        let dir = paths.logs_dir().join("runs/app").join(RUN);
        fs::create_dir_all(&dir).unwrap();
        let text = "INFO a\r\nERROR 接続失敗\r\n\tat App.main\r\nINFO b\r\nWARN c\r\n";
        let bytes = text.as_bytes();
        // 文字の途中と、スタックトレースの途中で分ける。
        let first = text.find('続').unwrap() + 1;
        let second = text.find("App").unwrap();
        fs::write(dir.join("stdout-0000000003.log"), &bytes[..first]).unwrap();
        fs::write(dir.join("stdout-0000000004.log"), &bytes[first..second]).unwrap();
        fs::write(dir.join("stdout.log"), &bytes[second..]).unwrap();
        fs::write(dir.join("stderr.log"), "ERROR other\n").unwrap();

        let error = filter(serde_json::json!({ "minLevel": "error" }));
        let run = |known: Option<&str>| {
            search(&paths, "app", RUN, Stream::Stdout, &error, known).unwrap()
        };
        let found = run(None).unwrap();
        assert_eq!(texts(&found.lines), ["ERROR 接続失敗", "\tat App.main"]);
        assert_eq!((found.matched_lines, found.total_lines), (2, 5));
        assert!(run(Some(&found.revision)).is_none(), "増えていない");
        fs::write(
            dir.join("stdout.log"),
            [&bytes[second..], b"ERROR d"].concat(),
        )
        .unwrap();
        let more = run(Some(&found.revision)).unwrap();
        assert_eq!(more.lines.last().unwrap().text, "ERROR d");

        fs::create_dir_all(paths.build_log("app").parent().unwrap()).unwrap();
        fs::write(paths.build_log("app"), "[ERROR] compile\nok\n").unwrap();
        let build = search(&paths, "app", BUILD, Stream::Stdout, &error, None).unwrap();
        assert_eq!(texts(&build.unwrap().lines), ["[ERROR] compile", "ok"]);
        let missing = search(&paths, "app", LEGACY, Stream::Stdout, &error, None).unwrap();
        assert_eq!(missing.unwrap().total_lines, 0);
        assert!(search(&paths, "app", "../app", Stream::Stdout, &error, None).is_err());
        assert!(search(&paths, "../app", BUILD, Stream::Stdout, &error, None).is_err());
    }

    #[test]
    fn long_lines_are_searched_whole_and_counted_once() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::in_folder(temp.path());
        fs::create_dir_all(paths.logs_dir()).unwrap();
        let (stdout, stderr) = paths.logs("app");
        // 64KiBの境目をまたぐ言葉。
        let long = "x".repeat(64 * 1024 - 3) + "needle";
        fs::write(stdout, format!("{long}\nneedle\n")).unwrap();
        // 分けて扱うほど長くても、1行は1行と数える。
        let huge = "needle".to_owned() + &"x".repeat(MAX_LINE_BYTES) + "needle";
        fs::write(stderr, format!("{huge}\nlast\n")).unwrap();
        let query = filter(serde_json::json!({ "query": "needle", "matchesOnly": true }));
        for (stream, matched) in [(Stream::Stdout, 2), (Stream::Stderr, 1)] {
            let found = search(&paths, "app", LEGACY, stream, &query, None).unwrap();
            let found = found.unwrap();
            assert_eq!((found.matched_lines, found.total_lines), (matched, 2));
        }
    }

    #[test]
    fn build_log_replaced_with_the_same_size_is_searched_again() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::in_folder(temp.path());
        let log = paths.build_log("app");
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        let query = filter(serde_json::json!({ "query": "a", "matchesOnly": true }));
        let run = |known: Option<&str>| search(&paths, "app", BUILD, Stream::Stdout, &query, known);
        fs::write(&log, "a1\n").unwrap();
        let first = run(None).unwrap().unwrap();
        assert!(run(Some(&first.revision)).unwrap().is_none());
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&log, "a2\n").unwrap();
        let second = run(Some(&first.revision)).unwrap().unwrap();
        assert_eq!(texts(&second.lines), ["a2"]);
    }

    #[test]
    fn bounds_the_result_and_keeps_the_newest() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::in_folder(temp.path());
        fs::create_dir_all(paths.logs_dir()).unwrap();
        let (stdout, stderr) = paths.logs("app");
        let many: String = (0..3000).map(|i| format!("ERROR {i}\n")).collect();
        fs::write(stdout, many).unwrap();
        fs::write(
            stderr,
            "ERROR ".to_owned() + &"x".repeat(3 * MAX_RESULT_BYTES),
        )
        .unwrap();
        let query = filter(serde_json::json!({ "minLevel": "error", "query": "r" }));
        let find = |stream| {
            let found = search(&paths, "app", LEGACY, stream, &query, None).unwrap();
            found.unwrap()
        };
        let found = find(Stream::Stdout);
        assert_eq!(found.lines.len(), MAX_LINES);
        assert_eq!(found.matched_lines, 3000);
        assert_eq!(found.lines.last().unwrap().text, "ERROR 2999");
        let marks: usize = found.lines.iter().map(|line| line.matches.len()).sum();
        assert_eq!(marks, 3000);
        let long = find(Stream::Stderr);
        let bytes: usize = long.lines.iter().map(|line| line.text.len()).sum();
        assert!(bytes <= MAX_RESULT_BYTES && bytes > MAX_RESULT_BYTES / 2);

        let (lines, _, _) = select(
            &"e".repeat(MAX_LINE_BYTES),
            &filter(serde_json::json!({ "query": "e" })),
        );
        assert_eq!(lines[0].matches.len(), MAX_LINE_HIGHLIGHTS);
    }
}
