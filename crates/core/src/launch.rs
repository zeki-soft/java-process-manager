//! 常駐プロセスの自動起動と停止。

use std::{
    env, io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr,
    time::Duration,
};

use tokio::time::{Instant, sleep};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::Threading::{
        CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_UNICODE_ENVIRONMENT,
        CreateProcessW, DETACHED_PROCESS, DeleteProcThreadAttributeList,
        EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, InitializeProcThreadAttributeList,
        OpenProcess, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, PROCESS_CREATE_PROCESS,
        PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
        STARTUPINFOEXW, STARTUPINFOW, UpdateProcThreadAttribute,
    },
    UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId},
};

use crate::{
    client::{Client, ClientError},
    environment, pipe,
    process::ProcessHandle,
    protocol::DaemonInfo,
};

const DAEMON_EXE: &str = "java-managerd.exe";
const START_TIMEOUT: Duration = Duration::from_secs(10);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// 常駐プロセスに接続する。動いていなければ起動する。
///
/// 同時に呼ばれて複数起動しても、パイプを取れなかった側は自分で終了する。その終了まで
/// 待ってから戻るので、直後に停止しても、負けた側が後を継ぐことはない。
pub async fn ensure_running(client: &Client) -> Result<DaemonInfo, ClientError> {
    ensure_running_with(client, spawn_daemon).await
}

/// `ensure_running` と同じ。ただし、呼び出し元が子孫をまとめて止めても、常駐プロセスと
/// アプリが残るように起動する。
pub async fn ensure_running_apart(client: &Client) -> Result<DaemonInfo, ClientError> {
    ensure_running_with(client, spawn_daemon_apart).await
}

async fn ensure_running_with(
    client: &Client,
    spawn_daemon: fn() -> Result<ProcessHandle, ClientError>,
) -> Result<DaemonInfo, ClientError> {
    match client.ping().await {
        Err(ClientError::NotRunning) => {}
        result => return result,
    }
    let deadline = Instant::now() + START_TIMEOUT;
    let mut spawned = spawn_daemon()?;
    loop {
        let exit_code = spawned.exit()?.map(|exit| exit.code);
        match client.ping().await {
            Ok(info) if info.pid == spawned.pid || exit_code.is_some() => return Ok(info),
            Ok(_) | Err(ClientError::NotRunning) if Instant::now() >= deadline => {
                return Err(ClientError::StartFailed(io::ErrorKind::TimedOut.into()));
            }
            Ok(_) => {}
            Err(ClientError::NotRunning) => match exit_code {
                None => {}
                // 先に動いていた側へ譲って終了したが、その相手も停止した。
                Some(0) => spawned = spawn_daemon()?,
                Some(code) => {
                    return Err(ClientError::StartFailed(io::Error::other(format!(
                        "終了コード {code} で終了しました"
                    ))));
                }
            },
            Err(e) => return Err(e),
        }
        sleep(POLL_INTERVAL).await;
    }
}

/// 常駐プロセスを停止し、次の起動や実行ファイルの置き換えとぶつからないよう、パイプが消えて
/// プロセスが終わるまで待つ。動いていなければ何もせず `None` を返す。
pub async fn stop(client: &Client) -> Result<Option<DaemonInfo>, ClientError> {
    let info = match client.shutdown().await {
        Ok(info) => info,
        Err(ClientError::NotRunning) => return Ok(None),
        Err(e) => return Err(e),
    };
    let deadline = Instant::now() + STOP_TIMEOUT;
    // 開けなければ、もう終わっている。
    let process = ProcessHandle::open(info.pid).ok();
    loop {
        match client.ping().await {
            Err(ClientError::NotRunning) => break,
            // 別の利用者がすぐに新しく起動した。止めた相手は既にいない。
            Ok(current) if current.pid != info.pid => break,
            _ if Instant::now() >= deadline => return Err(ClientError::Timeout),
            _ => sleep(POLL_INTERVAL).await,
        }
    }
    if let Some(process) = process {
        let left = deadline.saturating_duration_since(Instant::now());
        if process.wait(left).await?.is_none() {
            return Err(ClientError::Timeout);
        }
    }
    Ok(Some(info))
}

const DAEMON_FLAGS: PROCESS_CREATION_FLAGS = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;

fn daemon_exe() -> Result<PathBuf, ClientError> {
    let exe = env::current_exe()?.with_file_name(DAEMON_EXE);
    if exe.is_file() {
        Ok(exe)
    } else {
        Err(ClientError::DaemonNotFound(exe))
    }
}

fn spawn_daemon() -> Result<ProcessHandle, ClientError> {
    let exe = daemon_exe()?;
    // 呼び出し元のターミナルやエディターがジョブごと終了しても残るよう、離脱を試みる。
    create_process(&exe, DAEMON_FLAGS | CREATE_BREAKAWAY_FROM_JOB, None)
        .or_else(|e| match e.kind() {
            io::ErrorKind::PermissionDenied => create_process(&exe, DAEMON_FLAGS, None),
            _ => Err(e),
        })
        .map_err(ClientError::StartFailed)
}

/// 親をWindowsのシェルにして起動する。ジョブは親から引き継ぐので、呼び出し元のジョブにも
/// 親子関係にも入らない。できなければ、普通に起動する。
fn spawn_daemon_apart() -> Result<ProcessHandle, ClientError> {
    let exe = daemon_exe()?;
    shell_process()
        .and_then(|shell| create_process(&exe, DAEMON_FLAGS, Some(&shell)))
        .or_else(|_| spawn_daemon())
}

/// 同じユーザーで動いている、Windowsのシェル（エクスプローラー）。
fn shell_process() -> io::Result<OwnedHandle> {
    // SAFETY: 引数は値か、有効な出力先だけ。成功時のハンドルの所有権を移す。
    unsafe {
        let mut pid = 0;
        if GetWindowThreadProcessId(GetShellWindow(), &mut pid) == 0 {
            return Err(io::ErrorKind::NotFound.into());
        }
        let access = PROCESS_CREATE_PROCESS | PROCESS_QUERY_LIMITED_INFORMATION;
        let shell = OpenProcess(access, 0, pid);
        if shell.is_null() {
            return Err(io::Error::last_os_error());
        }
        let shell = OwnedHandle::from_raw_handle(shell);
        // 親にすると権限も引き継ぐ。別のユーザーの常駐プロセスには接続できない。
        if pipe::user_sid(shell.as_raw_handle())? != pipe::user_sid(GetCurrentProcess())? {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(shell)
    }
}

/// 新しいプロセスの親を指定する、起動時の属性。
struct ParentAttribute {
    /// 整列を満たすため、`usize` の配列で持つ。
    list: Vec<usize>,
    /// 属性はハンドルの置き場所を指すので、起動が終わるまで動かさない。
    parent: Box<HANDLE>,
}

impl ParentAttribute {
    fn new(parent: &OwnedHandle) -> io::Result<Self> {
        let mut size = 0;
        // SAFETY: 1回目は必要な大きさを調べるだけで、失敗を返すのが正しい。2回目からは、
        // その大きさの領域を渡す。
        unsafe {
            InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut size);
            let mut list = vec![0usize; size.div_ceil(size_of::<usize>())];
            if InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), 1, 0, &mut size) == 0 {
                return Err(io::Error::last_os_error());
            }
            let parent = Box::new(parent.as_raw_handle());
            let mut attribute = Self { list, parent };
            let updated = UpdateProcThreadAttribute(
                attribute.list.as_mut_ptr().cast(),
                0,
                PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize,
                (&raw const *attribute.parent).cast(),
                size_of::<HANDLE>(),
                ptr::null_mut(),
                ptr::null(),
            );
            if updated == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(attribute)
        }
    }
}

impl Drop for ParentAttribute {
    fn drop(&mut self) {
        // SAFETY: `new` で初期化した一覧を、一度だけ片付ける。
        unsafe { DeleteProcThreadAttributeList(self.list.as_mut_ptr().cast()) };
    }
}

/// `std::process::Command` はハンドルを継承させるため使わない。継承すると、CLIの出力を
/// 取り込む側が、常駐プロセスの終了まで待たされる。
///
/// `parent` を渡すと、その子として起動する。渡さなければ、このプロセスの子になる。
fn create_process(
    exe: &Path,
    flags: PROCESS_CREATION_FLAGS,
    parent: Option<&OwnedHandle>,
) -> io::Result<ProcessHandle> {
    let application = wide(exe);
    let mut command_line = wide(Path::new(&format!("\"{}\"", exe.display())));
    // 呼び出し元のフォルダ（ワークツリーなど）を占有して削除できなくしないよう、移しておく。
    let directory = wide(&env::var_os("SystemRoot").map_or_else(|| r"C:\".into(), PathBuf::from));
    // 補えなくても起動はできるので、失敗したら呼び出し元の環境をそのまま渡す。
    let environment = environment::completed_block().ok();
    let mut attribute = parent.map(ParentAttribute::new).transpose()?;
    let startup = STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: size_of::<STARTUPINFOEXW>() as u32,
            ..Default::default()
        },
        lpAttributeList: attribute.as_mut().map_or(ptr::null_mut(), |attribute| {
            attribute.list.as_mut_ptr().cast()
        }),
    };
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: 文字列はすべてNUL終端で、起動時の属性とともに、呼び出しが終わるまで有効。
    let created = unsafe {
        CreateProcessW(
            application.as_ptr(),
            command_line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            flags | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
            environment
                .as_ref()
                .map_or(ptr::null(), |block| block.as_ptr().cast()),
            directory.as_ptr(),
            (&raw const startup).cast(),
            &mut process,
        )
    };
    if created == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: 成功時の2つのハンドルは有効。hThreadは閉じ、hProcessの所有権は移す。
    unsafe {
        CloseHandle(process.hThread);
        Ok(ProcessHandle::new(
            process.dwProcessId,
            OwnedHandle::from_raw_handle(process.hProcess),
        ))
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}
