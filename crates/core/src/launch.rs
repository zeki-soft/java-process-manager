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
    Foundation::{CloseHandle, WAIT_TIMEOUT},
    System::Threading::{
        CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CreateProcessW, DETACHED_PROCESS,
        GetExitCodeProcess, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW,
        WaitForSingleObject,
    },
};

use crate::{
    client::{Client, ClientError},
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
    match client.ping().await {
        Err(ClientError::NotRunning) => {}
        result => return result,
    }
    let deadline = Instant::now() + START_TIMEOUT;
    let mut spawned = spawn_daemon()?;
    loop {
        let exit_code = spawned.exit_code()?;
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

/// 常駐プロセスを停止し、次の起動とぶつからないようパイプが消えるまで待つ。
/// 動いていなければ何もせず `None` を返す。
pub async fn stop(client: &Client) -> Result<Option<DaemonInfo>, ClientError> {
    let info = match client.shutdown().await {
        Ok(info) => info,
        Err(ClientError::NotRunning) => return Ok(None),
        Err(e) => return Err(e),
    };
    let deadline = Instant::now() + STOP_TIMEOUT;
    loop {
        match client.ping().await {
            Err(ClientError::NotRunning) => break,
            // 別の利用者がすぐに新しく起動した。止めた相手は既にいない。
            Ok(current) if current.pid != info.pid => break,
            _ if Instant::now() >= deadline => return Err(ClientError::Timeout),
            _ => sleep(POLL_INTERVAL).await,
        }
    }
    Ok(Some(info))
}

struct Spawned {
    pid: u32,
    process: OwnedHandle,
}

impl Spawned {
    /// 終了していれば終了コードを返す。
    fn exit_code(&self) -> io::Result<Option<u32>> {
        let handle = self.process.as_raw_handle();
        let mut code = 0;
        // SAFETY: ハンドルはselfが所有しており有効。
        unsafe {
            if WaitForSingleObject(handle, 0) == WAIT_TIMEOUT {
                return Ok(None);
            }
            if GetExitCodeProcess(handle, &mut code) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(Some(code))
    }
}

fn spawn_daemon() -> Result<Spawned, ClientError> {
    let exe = env::current_exe()?.with_file_name(DAEMON_EXE);
    if !exe.is_file() {
        return Err(ClientError::DaemonNotFound(exe));
    }
    let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    // 呼び出し元のターミナルやエディターがジョブごと終了しても残るよう、離脱を試みる。
    create_process(&exe, flags | CREATE_BREAKAWAY_FROM_JOB)
        .or_else(|e| match e.kind() {
            io::ErrorKind::PermissionDenied => create_process(&exe, flags),
            _ => Err(e),
        })
        .map_err(ClientError::StartFailed)
}

/// `std::process::Command` はハンドルを継承させるため使わない。継承すると、CLIの出力を
/// 取り込む側が、常駐プロセスの終了まで待たされる。
fn create_process(exe: &Path, flags: PROCESS_CREATION_FLAGS) -> io::Result<Spawned> {
    let application = wide(exe);
    let mut command_line = wide(Path::new(&format!("\"{}\"", exe.display())));
    // 呼び出し元のフォルダ（ワークツリーなど）を占有して削除できなくしないよう、移しておく。
    let directory = wide(&env::var_os("SystemRoot").map_or_else(|| r"C:\".into(), PathBuf::from));
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: 文字列はすべてNUL終端で、呼び出しが終わるまで有効。
    let created = unsafe {
        CreateProcessW(
            application.as_ptr(),
            command_line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            flags,
            ptr::null(),
            directory.as_ptr(),
            &startup,
            &mut process,
        )
    };
    if created == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: 成功時の2つのハンドルは有効。hThreadは閉じ、hProcessの所有権は移す。
    unsafe {
        CloseHandle(process.hThread);
        Ok(Spawned {
            pid: process.dwProcessId,
            process: OwnedHandle::from_raw_handle(process.hProcess),
        })
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}
