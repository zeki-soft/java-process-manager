//! Javaのコンソール出力。収集プロセスは常駐プロセスと独立して動く。

mod capture;
mod grep;
mod search;

use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    time::SystemTime,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use windows_sys::Win32::{
    Globalization::{CP_ACP, MultiByteToWideChar},
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
};

use crate::{apps::is_valid_id, paths::Paths};

pub use capture::{COLLECT_ARG, collect};
pub(crate) use capture::{DEFAULT_DAYS, launch_collector, prune};
pub(crate) use grep::grep;
pub use grep::{LogMatches, LogQuery, MAX_CONTEXT_LINES, MAX_MATCHES};
pub use search::{Filter, Found, Level, Line, search};

const LEGACY: &str = "legacy";
/// 起動ではなく、最新のビルドの出力。
const BUILD: &str = "build";
const PAGE_BYTES: u64 = 64 * 1024;
const MAX_RUNS: usize = 50;
pub const MAX_TAIL_LINES: u16 = 1000;

pub(crate) fn status_files(paths: &Paths, id: &str, run: Option<&str>) -> (PathBuf, PathBuf) {
    match run.filter(|run| run_at(run).is_some()) {
        Some(run) => capture::active_files(&paths.logs_dir().join("runs").join(id).join(run)),
        None => paths.logs(id),
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stream {
    Stdout,
    Stderr,
}

impl Stream {
    const ALL: [Self; 2] = [Self::Stdout, Self::Stderr];

    fn name(self) -> &'static str {
        match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        }
    }

    fn file_name(self, part: Option<u32>) -> String {
        match part {
            Some(part) => format!("{}-{part:010}.log", self.name()),
            None => format!("{}.log", self.name()),
        }
    }

    fn segment(self, name: &str) -> Option<Option<u32>> {
        if name == self.file_name(None) {
            return Some(None);
        }
        let part = name
            .strip_prefix(self.name())?
            .strip_prefix('-')?
            .strip_suffix(".log")?;
        (part.len() == 10 && part.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
            .map(Some)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    id: String,
    started_at: Option<DateTime<Utc>>,
}

impl Run {
    fn warning(&self, paths: &Paths, id: &str) -> io::Result<Option<String>> {
        if self.id == LEGACY {
            return Ok(None);
        }
        Ok(run_warning(&run_dir(paths, id, &self.id)?))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Segment {
    part: Option<u32>,
    bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    segments: Vec<Segment>,
    /// 画面には、`FilteredPage` の `lines` で渡す。
    #[serde(skip)]
    text: String,
    start: u64,
    end: u64,
    size: u64,
    warning: Option<String>,
}

/// 条件に合う行だけを選んだページ。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilteredPage {
    #[serde(flatten)]
    page: Page,
    lines: Vec<Line>,
    /// 選ぶ前の行数。
    total_lines: usize,
    pattern_error: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogTail {
    pub app_id: String,
    pub run_id: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub stdout: StreamTail,
    pub stderr: StreamTail,
    pub warning: Option<String>,
}

impl LogTail {
    fn empty(id: &str) -> Self {
        Self {
            app_id: id.to_owned(),
            run_id: None,
            started_at: None,
            stdout: StreamTail::default(),
            stderr: StreamTail::default(),
            warning: None,
        }
    }

    pub fn is_build(&self) -> bool {
        self.run_id.as_deref() == Some(BUILD)
    }
}

#[derive(Default, Deserialize, Serialize)]
pub struct StreamTail {
    pub lines: Vec<String>,
    pub truncated: bool,
}

fn run_at(id: &str) -> Option<DateTime<Utc>> {
    if id.len() != 16 || !id.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    DateTime::from_timestamp_millis(id.parse().ok()?)
}

fn invalid_id() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "アプリIDまたはログの指定に誤りがあります",
    )
}

fn ordinary(path: &Path, is_dir: bool) -> io::Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || if is_dir {
            !metadata.is_dir()
        } else {
            !metadata.is_file()
        }
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "ログの保存先を確認できません",
        ));
    }
    Ok(metadata)
}

fn app_dir(paths: &Paths, id: &str) -> io::Result<PathBuf> {
    if !is_valid_id(id) {
        return Err(invalid_id());
    }
    let runs = paths.logs_dir().join("runs");
    ordinary(&paths.logs_dir(), true)?;
    ordinary(&runs, true)?;
    let folder = runs.join(id);
    ordinary(&folder, true)?;
    Ok(folder)
}

fn run_dir(paths: &Paths, id: &str, run: &str) -> io::Result<PathBuf> {
    if run_at(run).is_none() {
        return Err(invalid_id());
    }
    let folder = app_dir(paths, id)?.join(run);
    ordinary(&folder, true)?;
    Ok(folder)
}

fn directories(folder: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    let mut result = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if let Ok(name) = entry.file_name().into_string()
            && ordinary(&entry.path(), true).is_ok()
        {
            result.push((name, entry.path()));
        }
    }
    Ok(result)
}

fn segments(folder: &Path, stream: Stream) -> io::Result<Vec<(Segment, PathBuf, SystemTime)>> {
    let mut result = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if let Some(part) = entry
            .file_name()
            .to_str()
            .and_then(|name| stream.segment(name))
            && let Ok(metadata) = ordinary(&entry.path(), false)
        {
            result.push((
                Segment {
                    part,
                    bytes: metadata.len(),
                },
                entry.path(),
                metadata.modified()?,
            ));
        }
    }
    result.sort_unstable_by_key(|(segment, _, _)| segment.part.unwrap_or(u32::MAX));
    Ok(result)
}

pub fn runs(paths: &Paths, id: &str) -> io::Result<Vec<Run>> {
    let mut runs = match app_dir(paths, id).and_then(|folder| directories(&folder)) {
        Ok(folders) => folders
            .into_iter()
            .filter_map(|(id, _)| {
                let started_at = run_at(&id)?;
                Some(Run {
                    id,
                    started_at: Some(started_at),
                })
            })
            .collect::<Vec<_>>(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    runs.sort_unstable_by(|a, b| b.id.cmp(&a.id));
    runs.truncate(MAX_RUNS);
    let (stdout, stderr) = paths.logs(id);
    if ordinary(&stdout, false).is_ok() || ordinary(&stderr, false).is_ok() {
        runs.push(Run {
            id: LEGACY.to_owned(),
            started_at: None,
        });
    }
    if ordinary(&paths.build_log(id), false).is_ok() {
        runs.push(Run {
            id: BUILD.to_owned(),
            started_at: None,
        });
    }
    Ok(runs)
}

/// 画面で「最新の起動」を選んだときと同じ履歴。
fn latest_run(paths: &Paths, id: &str) -> io::Result<Option<Run>> {
    Ok(runs(paths, id)?.into_iter().find(|run| run.id != BUILD))
}

/// 最新の起動の、両方の出力を読む。
pub(crate) fn tail(paths: &Paths, id: &str, limit: u16) -> io::Result<LogTail> {
    let mut result = LogTail::empty(id);
    let Some(run) = latest_run(paths, id)? else {
        return Ok(result);
    };
    if run.id == LEGACY {
        let (stdout, stderr) = paths.logs(id);
        result.stdout = read_tail([stdout], limit)?;
        result.stderr = read_tail([stderr], limit)?;
    } else {
        let folder = run_dir(paths, id, &run.id)?;
        result.stdout = tail_stream(&folder, Stream::Stdout, limit)?;
        result.stderr = tail_stream(&folder, Stream::Stderr, limit)?;
    }
    result.warning = run.warning(paths, id)?;
    result.run_id = Some(run.id);
    result.started_at = run.started_at;
    Ok(result)
}

/// 最新のビルドの出力を読む。まだビルドしていなければ空。
pub(crate) fn build_tail(paths: &Paths, id: &str, limit: u16) -> io::Result<LogTail> {
    if !is_valid_id(id) {
        return Err(invalid_id());
    }
    let mut result = LogTail::empty(id);
    let file = paths.build_log(id);
    if file.exists() {
        result.stdout = read_tail([file], limit)?;
        result.run_id = Some(BUILD.to_owned());
    }
    Ok(result)
}

fn tail_stream(folder: &Path, stream: Stream, limit: u16) -> io::Result<StreamTail> {
    let files = segments(folder, stream)?;
    let newest_sealed = |files: &[(Segment, PathBuf, SystemTime)]| {
        files.iter().rev().find_map(|(segment, _, _)| segment.part)
    };
    let previous = newest_sealed(&files);
    let tail = read_tail(files.into_iter().rev().map(|(_, path, _)| path), limit)?;
    // 読み取り中に分割された場合、移動したファイルも含めて読み直す。
    let files = segments(folder, stream)?;
    if newest_sealed(&files) == previous {
        Ok(tail)
    } else {
        read_tail(files.into_iter().rev().map(|(_, path, _)| path), limit)
    }
}

fn read_tail(
    newest_first: impl IntoIterator<Item = PathBuf>,
    limit: u16,
) -> io::Result<StreamTail> {
    let mut pieces = Vec::new();
    let mut remaining = PAGE_BYTES;
    let mut truncated = false;
    for path in newest_first {
        let file = ordinary(&path, false).and_then(|_| File::open(&path));
        let mut file = match file {
            Ok(file) => file,
            // 分割や保存期間の整理で、一覧を読んだ後に消える場合がある。
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let size = file.metadata()?.len();
        let start = size.saturating_sub(remaining);
        truncated = start > 0;
        if remaining > 0 && size > 0 {
            file.seek(SeekFrom::Start(start))?;
            let mut bytes = Vec::new();
            file.take(size - start).read_to_end(&mut bytes)?;
            remaining -= bytes.len() as u64;
            pieces.push(bytes);
        }
        if truncated {
            break;
        }
    }
    let bytes: Vec<u8> = pieces.into_iter().rev().flatten().collect();
    let text = decode(&bytes, truncated);
    let mut lines: Vec<_> = text
        .lines()
        .rev()
        .take(usize::from(limit))
        .map(str::to_owned)
        .collect();
    lines.reverse();
    Ok(StreamTail { lines, truncated })
}

fn run_warning(folder: &Path) -> Option<String> {
    Stream::ALL
        .into_iter()
        .any(|stream| folder.join(format!("{}.error", stream.name())).is_file())
        .then(|| {
            "ログの保存中にエラーが発生しました。一部の出力が保存されていない可能性があります。"
                .to_owned()
        })
}

/// エクスプローラーで開くフォルダ。起動を選んでいなければ、アプリのログ全体の置き場所。
pub fn folder(paths: &Paths, id: &str, run: Option<&str>) -> io::Result<PathBuf> {
    if !is_valid_id(id) {
        return Err(invalid_id());
    }
    let folder = match run {
        Some(BUILD) => paths.logs_dir().join("builds"),
        Some(LEGACY) => paths.logs_dir(),
        Some(run) => return run_dir(paths, id, run),
        None => app_dir(paths, id).unwrap_or_else(|_| paths.logs_dir()),
    };
    ordinary(&folder, true).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => {
            io::Error::new(error.kind(), "ログのフォルダは、まだ作られていません")
        }
        _ => error,
    })?;
    Ok(folder)
}

pub fn filtered_page(
    paths: &Paths,
    id: &str,
    run: &str,
    stream: Stream,
    part: Option<u32>,
    end: Option<u64>,
    filter: &Filter,
) -> io::Result<FilteredPage> {
    let page = page(paths, id, run, stream, part, end)?;
    let (lines, total_lines, pattern_error) = search::select(&page.text, filter);
    Ok(FilteredPage {
        page,
        lines,
        total_lines,
        pattern_error,
    })
}

/// ファイル名や絶対パスはフロントエンドから受け取らない。
fn page(
    paths: &Paths,
    id: &str,
    run: &str,
    stream: Stream,
    part: Option<u32>,
    end: Option<u64>,
) -> io::Result<Page> {
    if !is_valid_id(id) {
        return Err(invalid_id());
    }
    if run == LEGACY || run == BUILD {
        let (stdout, stderr) = paths.logs(id);
        let path = match stream {
            _ if run == BUILD => paths.build_log(id),
            Stream::Stdout => stdout,
            Stream::Stderr => stderr,
        };
        let (text, start, end, size) = match read_page(&path, end, false) {
            Ok(page) => page,
            Err(error) if error.kind() == io::ErrorKind::NotFound => (String::new(), 0, 0, 0),
            Err(error) => return Err(error),
        };
        return Ok(Page {
            segments: vec![Segment {
                part: None,
                bytes: size,
            }],
            text,
            start,
            end,
            size,
            warning: None,
        });
    }
    let folder = run_dir(paths, id, run)?;
    let files = segments(&folder, stream)?;
    let warning = run_warning(&folder);
    let may_start_mid_char = part.map_or_else(
        || files.iter().any(|(file, _, _)| file.part.is_some()),
        |part| part > 0,
    );
    let contents = read_page(
        &folder.join(stream.file_name(part)),
        end,
        may_start_mid_char,
    );
    let (text, start, end, size) = match contents {
        Ok(page) => page,
        // 分割時には、旧ファイルを移動して新しいファイルを開くまでの間がある。
        Err(error) if error.kind() == io::ErrorKind::NotFound && part.is_none() => {
            (String::new(), 0, 0, 0)
        }
        Err(error) => return Err(error),
    };
    Ok(Page {
        segments: files.into_iter().map(|(file, _, _)| file).collect(),
        text,
        start,
        end,
        size,
        warning,
    })
}

fn read_page(
    path: &Path,
    end: Option<u64>,
    may_start_mid_char: bool,
) -> io::Result<(String, u64, u64, u64)> {
    ordinary(path, false)?;
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let end = end.unwrap_or(size).min(size);
    let start = end.saturating_sub(PAGE_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut data = Vec::new();
    file.take(end - start).read_to_end(&mut data)?;
    let end = start + data.len() as u64;
    // 改行で区切れる場合は次のページと重ならないように境界を合わせる。
    let offset = if start > 0 {
        data.iter()
            .position(|&byte| byte == b'\n')
            .map_or(0, |i| i + 1)
    } else {
        0
    };
    let offset = if offset < data.len() { offset } else { 0 };
    let text = decode(
        &data[offset..],
        offset == 0 && (start > 0 || may_start_mid_char),
    );
    Ok((text, start + offset as u64, end, size))
}

fn decode(data: &[u8], may_start_mid_char: bool) -> String {
    let skip = if may_start_mid_char {
        data.iter()
            .take(3)
            .take_while(|&&byte| byte & 0xc0 == 0x80)
            .count()
    } else {
        0
    };
    let utf8 = &data[skip..];
    match str::from_utf8(utf8) {
        Ok(text) => return text.to_owned(),
        Err(error) if error.error_len().is_none() => {
            return String::from_utf8_lossy(&utf8[..error.valid_up_to()]).into_owned();
        }
        _ => {}
    }
    ansi(data)
}

/// UTF-8ではない出力を、Windowsの既定の文字コードとして読む。
fn ansi(data: &[u8]) -> String {
    let mut wide = vec![0; data.len()];
    // SAFETY: 読み取りサイズは上限付き。入力と変換先は呼び出し中有効。
    let length = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            0,
            data.as_ptr(),
            data.len() as i32,
            wide.as_mut_ptr(),
            wide.len() as i32,
        )
    };
    String::from_utf16_lossy(&wide[..length.max(0) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_joins_segments_before_decoding_and_uses_latest_run() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::in_folder(temp.path());
        let dir = paths.logs_dir().join("runs/app/0001890000000000");
        fs::create_dir_all(&dir).unwrap();
        let first = "古い\r\n境".as_bytes();
        let (sealed, active) = first.split_at(first.len() - 1);
        fs::write(dir.join("stdout-0000000000.log"), sealed).unwrap();
        fs::write(
            dir.join("stdout.log"),
            [active, "界\r\n最新\r\n".as_bytes()].concat(),
        )
        .unwrap();
        fs::write(dir.join("stderr.log"), "エラー\n\n").unwrap();
        fs::write(paths.logs("app").0, "更新前").unwrap();

        let recent = tail(&paths, "app", 2).unwrap();
        assert_eq!(recent.run_id.as_deref(), Some("0001890000000000"));
        assert_eq!(recent.stdout.lines, ["境界", "最新"]);
        assert_eq!(recent.stderr.lines, ["エラー", ""]);
        assert!(!recent.stdout.truncated);

        fs::write(paths.logs("legacy-app").0, "更新前").unwrap();
        let legacy = tail(&paths, "legacy-app", 5).unwrap();
        assert_eq!(legacy.run_id.as_deref(), Some(LEGACY));
        assert_eq!(legacy.stdout.lines, ["更新前"]);
        assert!(legacy.stderr.lines.is_empty());
    }

    #[test]
    fn reads_bounded_pages_and_keeps_legacy_logs_separate() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::in_folder(temp.path());
        let run = "0001890000000000";
        let dir = paths.logs_dir().join("runs").join("app").join(run);
        fs::create_dir_all(&dir).unwrap();
        let contents = "行\n".repeat(32 * 1024) + "末尾\n";
        fs::write(dir.join("stdout.log"), &contents).unwrap();
        fs::write(dir.join("stderr-0000000000.log"), "error\n").unwrap();
        fs::write(paths.logs("app").0, "legacy").unwrap();

        assert_eq!(runs(&paths, "app").unwrap().len(), 2);
        let latest = page(&paths, "app", run, Stream::Stdout, None, None).unwrap();
        assert!(latest.text.ends_with("末尾\n"));
        assert!(latest.text.len() <= PAGE_BYTES as usize);
        let previous = page(&paths, "app", run, Stream::Stdout, None, Some(latest.start)).unwrap();
        assert_eq!(previous.end, latest.start);
        assert_eq!(
            previous.text.to_owned() + &latest.text,
            contents[previous.start as usize..]
        );
        assert_eq!(
            page(&paths, "app", run, Stream::Stderr, Some(0), None)
                .unwrap()
                .text,
            "error\n"
        );
        assert_eq!(
            page(&paths, "app", LEGACY, Stream::Stdout, None, None)
                .unwrap()
                .text,
            "legacy"
        );
        assert!(runs(&paths, "../app").is_err());
        assert!(page(&paths, "app", "../app", Stream::Stdout, None, None).is_err());

        let filter = Filter {
            query: "末".to_owned(),
            matches_only: true,
            ..Default::default()
        };
        let filtered = filtered_page(&paths, "app", run, Stream::Stdout, None, None, &filter);
        let filtered = serde_json::to_value(filtered.unwrap()).unwrap();
        assert_eq!(
            filtered["lines"],
            serde_json::json!([{ "text": "末尾", "matches": [[0, 1]] }])
        );
        assert_eq!(filtered["start"], latest.start);
        assert!(filtered["totalLines"].as_u64().unwrap() > 1000);
        assert_eq!(filtered.get("text"), None);

        assert_eq!(folder(&paths, "app", Some(run)).unwrap(), dir);
        assert_eq!(folder(&paths, "app", None).unwrap(), dir.parent().unwrap());
        assert_eq!(folder(&paths, "new", None).unwrap(), paths.logs_dir());
        assert_eq!(
            folder(&paths, "app", Some(LEGACY)).unwrap(),
            paths.logs_dir()
        );
        assert!(folder(&paths, "app", Some(BUILD)).is_err());
        assert!(folder(&paths, "app", Some("..")).is_err());
        assert!(folder(&paths, "..", None).is_err());
    }
}
