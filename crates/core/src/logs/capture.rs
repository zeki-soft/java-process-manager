use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant, SystemTime},
};

use chrono::Utc;
use sha2::{Digest, Sha256};
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    System::{
        Console::{GetStdHandle, STD_ERROR_HANDLE},
        Threading::CREATE_NO_WINDOW,
    },
};

use super::{Stream, app_dir, directories, ordinary, run_at, run_dir, segments};
use crate::{
    paths::{HOME_ENV, Paths},
    process::ProcessHandle,
};

pub const COLLECT_ARG: &str = "--collect-logs";
pub(crate) const DEFAULT_DAYS: u32 = 7;
const SEGMENT_BYTES: usize = 10 * 1024 * 1024;
const KEPT_SEGMENTS_PER_STREAM: usize = 10;
const CLEANUP_INTERVAL: Duration = Duration::from_secs(30 * 60);
const LOCK: &str = "collecting.lock";
const RETENTION: &str = "retention-days";

pub(crate) struct Capture {
    pub run: String,
    pub files: (PathBuf, PathBuf),
    pub stdout: Stdio,
    pub stderr: Stdio,
    pub worker: ProcessHandle,
}

pub(crate) fn launch_collector(paths: &Paths, id: &str, days: u32) -> io::Result<Capture> {
    let crew = worker_copy(paths)?.canonicalize()?;
    let logs = paths.logs_dir();
    let runs = logs.join("runs");
    let app = runs.join(id);
    for folder in [&logs, &runs, &app] {
        match fs::create_dir(folder) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                ordinary(folder, true)?;
            }
            Err(e) => return Err(e),
        }
    }
    let mut timestamp = Utc::now().timestamp_millis();
    let (run, folder) = loop {
        let run = format!("{timestamp:016}");
        let folder = app.join(&run);
        match fs::create_dir(&folder) {
            Ok(()) => break (run, folder),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => timestamp += 1,
            Err(e) => return Err(e),
        }
    };
    let files = active_files(&folder);
    File::create_new(&files.0)?;
    File::create_new(&files.1)?;
    fs::write(app.join(RETENTION), days.to_string())?;

    let (stdout_reader, stdout) = io::pipe()?;
    let (stderr_reader, stderr) = io::pipe()?;
    // stderrの読み口も専用ハンドルとして渡し、Javaは2本の書き口だけを継承する。
    let worker = Command::new(crew)
        .args([COLLECT_ARG, id, &run, &days.to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .current_dir(&folder)
        .env(
            HOME_ENV,
            paths.state_file().parent().unwrap().canonicalize()?,
        )
        .stdin(stdout_reader)
        .stdout(Stdio::null())
        .stderr(stderr_reader)
        .spawn()?;
    let worker = ProcessHandle::new(worker.id(), OwnedHandle::from(worker));
    let deadline = Instant::now() + Duration::from_secs(3);
    while !folder.join(LOCK).is_file() {
        if worker.exit()?.is_some() {
            return Err(io::Error::other("ログ収集プロセスが起動中に終了しました"));
        }
        if Instant::now() >= deadline {
            worker.terminate()?;
            return Err(io::Error::other(
                "ログ収集プロセスの起動が時間切れになりました",
            ));
        }
        thread::sleep(Duration::from_millis(15));
    }
    Ok(Capture {
        run,
        files,
        stdout: stdout.into(),
        stderr: stderr.into(),
        worker,
    })
}

pub(crate) fn active_files(folder: &Path) -> (PathBuf, PathBuf) {
    (
        folder.join(Stream::Stdout.file_name(None)),
        folder.join(Stream::Stderr.file_name(None)),
    )
}

fn worker_copy(paths: &Paths) -> io::Result<PathBuf> {
    static DIGEST: Mutex<Option<String>> = Mutex::new(None);
    let mut digest = DIGEST.lock().unwrap();
    let source = env::current_exe()?;
    if digest.is_none() {
        let mut hash = Sha256::new();
        let mut file = File::open(&source)?;
        let mut data = [0; 32 * 1024];
        loop {
            let count = file.read(&mut data)?;
            if count == 0 {
                break;
            }
            hash.update(&data[..count]);
        }
        *digest = Some(
            hash.finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        );
    }
    let dir = paths.log_workers();
    fs::create_dir_all(&dir)?;
    ordinary(&dir, true)?;
    // 補助プロセスが稼働中でも、配布先のjava-managerd.exeは更新できる。
    let target = dir.join(format!("java-manager-log-{}.exe", digest.as_ref().unwrap()));
    match ordinary(&target, false) {
        Ok(_) => return Ok(target),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let temporary = dir.join(format!("collector-{}.tmp", std::process::id()));
    fs::copy(&source, &temporary)?;
    if let Err(error) = fs::rename(&temporary, &target) {
        let _ = fs::remove_file(&temporary);
        ordinary(&target, false).map_err(|_| error)?;
    }
    Ok(target)
}

enum Event {
    Rotated,
    Finished,
}

/// `java-managerd --collect-logs`からだけ呼ばれ、子の出力が閉じるまで動く。
pub fn collect(paths: &Paths, id: &str, run: &str, days: u32) -> io::Result<()> {
    if !(1..=365).contains(&days) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let folder = run_dir(paths, id, run)?;
    let guard = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(folder.join(LOCK))?;
    // SAFETY: このモードでは、起動元からstderrにパイプの読み口を渡される。
    let stderr = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
    if stderr.is_null() || stderr == INVALID_HANDLE_VALUE {
        return Err(io::Error::other("標準エラーのパイプがありません"));
    }
    // SAFETY: このプロセスはこのハンドルをstderrへの書き込みには使わない。
    let stderr = unsafe { File::from_raw_handle(stderr) };
    thread::scope(|scope| {
        let (send, receive) = mpsc::channel();
        let stdout_send = send.clone();
        let output = &folder;
        scope.spawn(move || drain(io::stdin().lock(), output, Stream::Stdout, stdout_send));
        scope.spawn(move || drain(stderr, output, Stream::Stderr, send));
        let mut finished = 0;
        prune_app(paths, id, days);
        while finished < 2 {
            match receive.recv_timeout(CLEANUP_INTERVAL) {
                Ok(Event::Finished) => finished += 1,
                Ok(Event::Rotated) | Err(mpsc::RecvTimeoutError::Timeout) => {
                    prune_app(paths, id, days)
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    drop(guard);
    prune_app(paths, id, days);
    Ok(())
}

fn drain(mut input: impl Read, folder: &Path, stream: Stream, send: mpsc::Sender<Event>) {
    let mut active = RotatingOutput {
        part: 0,
        remaining: SEGMENT_BYTES,
        file: None,
    };
    let mut data = [0; 32 * 1024];
    loop {
        let count = match input.read(&mut data) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => {
                let _ = fs::write(folder.join(format!("{}.error", stream.name())), "read");
                break;
            }
        };
        if active.write(folder, stream, &data[..count], &send).is_err() {
            let _ = fs::write(folder.join(format!("{}.error", stream.name())), "write");
            // ディスク不足でも、パイプを読み続けてJavaの出力が詰まらないようにする。
        }
    }
    drop(active);
    let _ = send.send(Event::Finished);
}

struct RotatingOutput {
    part: u32,
    remaining: usize,
    file: Option<File>,
}

impl RotatingOutput {
    fn write(
        &mut self,
        folder: &Path,
        stream: Stream,
        mut bytes: &[u8],
        send: &mpsc::Sender<Event>,
    ) -> io::Result<()> {
        let path = folder.join(stream.file_name(None));
        while !bytes.is_empty() {
            if self.remaining == 0 {
                self.file = None;
                fs::rename(&path, folder.join(stream.file_name(Some(self.part))))?;
                self.part += 1;
                self.remaining = SEGMENT_BYTES;
                let _ = send.send(Event::Rotated);
            }
            if self.file.is_none() {
                self.file = Some(OpenOptions::new().create(true).append(true).open(&path)?);
            }
            // 途中まで書いて失敗しても、書けた分は必ずサイズ上限に算入する。
            let limit = self.remaining.min(bytes.len());
            let count = self.file.as_mut().unwrap().write(&bytes[..limit])?;
            if count == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            self.remaining -= count;
            bytes = &bytes[count..];
        }
        Ok(())
    }
}

pub(crate) fn prune(paths: &Paths) {
    let runs = paths.logs_dir().join("runs");
    if ordinary(&runs, true).is_err() {
        return;
    }
    if let Ok(apps) = directories(&runs) {
        for (id, dir) in apps {
            let mut setting = String::new();
            let file = dir.join(RETENTION);
            let days = ordinary(&file, false)
                .and_then(|_| File::open(&file))
                .and_then(|file| file.take(16).read_to_string(&mut setting))
                .ok()
                .and_then(|_| setting.parse().ok())
                .filter(|days| (1..=365).contains(days))
                .unwrap_or(DEFAULT_DAYS);
            prune_app(paths, &id, days);
        }
    }
}

fn prune_app(paths: &Paths, id: &str, days: u32) {
    let Ok(runs) = app_dir(paths, id).and_then(|folder| directories(&folder)) else {
        return;
    };
    let expires = Duration::from_secs(u64::from(days) * 24 * 60 * 60);
    let now = SystemTime::now();
    let runs = runs
        .into_iter()
        .filter(|(run, _)| run_at(run).is_some())
        .map(|(_, path)| {
            let live = OpenOptions::new()
                .write(true)
                .share_mode(0)
                .open(path.join(LOCK))
                .is_err_and(|e| e.kind() != io::ErrorKind::NotFound);
            (path, live)
        })
        .collect::<Vec<_>>();
    for stream in Stream::ALL {
        let mut closed = Vec::new();
        for (folder, live) in &runs {
            if let Ok(files) = segments(folder, stream) {
                closed.extend(
                    files
                        .into_iter()
                        .filter(|(segment, _, _)| !live || segment.part.is_some()),
                );
            }
        }
        closed.sort_unstable_by(|(_, a, time_a), (_, b, time_b)| {
            time_b.cmp(time_a).then_with(|| b.cmp(a))
        });
        for (index, (_, path, time)) in closed.into_iter().enumerate() {
            if index >= KEPT_SEGMENTS_PER_STREAM
                || now.duration_since(time).is_ok_and(|age| age >= expires)
            {
                let _ = fs::remove_file(path);
            }
        }
    }
    for (dir, live) in runs {
        // 別の起動処理が準備中のディレクトリは、その場では整理しない。
        let old = ordinary(&dir, true)
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|time| {
                now.duration_since(time)
                    .is_ok_and(|age| age >= Duration::from_secs(60))
            });
        if !live
            && old
            && Stream::ALL
                .iter()
                .all(|&stream| segments(&dir, stream).is_ok_and(|files| files.is_empty()))
        {
            for name in [LOCK, "stdout.error", "stderr.error"] {
                let file = dir.join(name);
                if ordinary(&file, false).is_ok() {
                    let _ = fs::remove_file(file);
                }
            }
            let _ = fs::remove_dir(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_removes_old_segments_and_preserves_legacy_and_live_files() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::in_folder(temp.path());
        let folder = paths.logs_dir().join("runs/app/0001890000000000");
        fs::create_dir_all(&folder).unwrap();
        let expired = SystemTime::now() - Duration::from_secs(2 * 24 * 60 * 60);
        let live = folder.join(Stream::Stdout.file_name(None));
        let legacy = paths.logs("app").0;
        for path in [&live, &legacy] {
            File::create(path).unwrap().set_modified(expired).unwrap();
        }
        let marker = folder.join(LOCK);
        let writer = OpenOptions::new()
            .create_new(true)
            .write(true)
            .share_mode(0)
            .open(&marker)
            .unwrap();
        for part in 0..12 {
            let file = File::create(folder.join(Stream::Stdout.file_name(Some(part)))).unwrap();
            if part == 0 {
                file.set_modified(expired).unwrap();
            }
        }
        prune_app(&paths, "app", 1);
        assert!(live.is_file());
        assert!(legacy.is_file());
        assert_eq!(segments(&folder, Stream::Stdout).unwrap().len(), 11);
        assert!(!folder.join(Stream::Stdout.file_name(Some(0))).exists());
        drop(writer);
        prune_app(&paths, "app", 1);
        assert!(!live.exists());
    }
}
