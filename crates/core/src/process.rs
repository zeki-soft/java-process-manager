//! プロセスのハンドル。持っている間はPIDが再利用されないので、確認した相手を取り違えない。

use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::Duration,
};

use chrono::{DateTime, Utc};
use tokio::time::{Instant, sleep};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE, WAIT_TIMEOUT},
    Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_STATISTICS, TokenStatistics},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{
            GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, OpenProcess, OpenProcessToken,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
            TerminateProcess, WaitForSingleObject,
        },
    },
};

/// 1601年から1970年までのマイクロ秒。
const UNIX_EPOCH_OFFSET: i64 = 11_644_473_600_000_000;
const POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Debug)]
pub(crate) struct ProcessHandle {
    pub pid: u32,
    handle: OwnedHandle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Exit {
    pub code: u32,
    pub at: Option<DateTime<Utc>>,
}

impl ProcessHandle {
    pub fn new(pid: u32, handle: OwnedHandle) -> Self {
        Self { pid, handle }
    }

    pub fn open(pid: u32) -> io::Result<Self> {
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
        Self::open_with(pid, access)
    }

    /// 止める権限がない相手でも、使用量は読めることがある。
    pub fn open_for_reading(pid: u32) -> io::Result<Self> {
        Self::open_with(pid, PROCESS_QUERY_LIMITED_INFORMATION)
    }

    fn open_with(pid: u32, access: u32) -> io::Result<Self> {
        // SAFETY: 引数は値だけ。成功時のハンドルの所有権を移す。
        unsafe {
            let handle = OpenProcess(access, 0, pid);
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(Self::new(pid, OwnedHandle::from_raw_handle(handle)))
        }
    }

    /// 起動時刻を、Windowsの記録どおりの細かさ（100ナノ秒単位）で返す。
    pub fn created(&self) -> io::Result<u64> {
        Ok(self.times()?.created)
    }

    /// 起動時刻と、これまでに使ったCPU時間（どちらも100ナノ秒単位）。
    pub fn cpu_time(&self) -> io::Result<(u64, u64)> {
        let times = self.times()?;
        Ok((times.created, times.cpu))
    }

    /// 使っている物理メモリ（ワーキングセット）。
    pub fn memory_bytes(&self) -> io::Result<u64> {
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: ハンドルは有効で、出力先の大きさを正しく渡す。
        if unsafe { GetProcessMemoryInfo(self.handle.as_raw_handle(), &mut counters, size) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(counters.WorkingSetSize as u64)
    }

    pub fn started_at(&self) -> io::Result<DateTime<Utc>> {
        to_datetime(self.created()?).ok_or_else(|| io::ErrorKind::InvalidData.into())
    }

    /// 終了していれば、その結果を返す。
    pub fn exit(&self) -> io::Result<Option<Exit>> {
        let handle = self.handle.as_raw_handle();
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
        let at = self
            .times()
            .ok()
            .and_then(|times| to_datetime(times.exited));
        Ok(Some(Exit { code, at }))
    }

    /// 終了するまで、最大 `limit` だけ待つ。
    pub async fn wait(&self, limit: Duration) -> io::Result<Option<Exit>> {
        let deadline = Instant::now() + limit;
        loop {
            let exit = self.exit()?;
            if exit.is_some() || Instant::now() >= deadline {
                return Ok(exit);
            }
            sleep(POLL_INTERVAL).await;
        }
    }

    pub fn terminate(&self) -> io::Result<()> {
        // SAFETY: ハンドルはselfが所有しており有効。
        if unsafe { TerminateProcess(self.handle.as_raw_handle(), 1) } != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        // 既に終了したプロセスへの要求は失敗するが、目的は果たされている。
        if self.exit()?.is_some() {
            Ok(())
        } else {
            Err(error)
        }
    }

    /// 子孫も含めて強制終了する。間の親が先に終了していた孫は、たどれないため残る。
    pub fn terminate_tree(&self) -> io::Result<()> {
        // 先に親を止め、新しい子を作らせない。ハンドルを持つ間、PIDは再利用されない。
        self.terminate()?;
        let mut parents = vec![(self.pid, self.created()?)];
        let mut held: Vec<ProcessHandle> = Vec::new();
        loop {
            let found: Vec<_> = snapshot()?
                .into_iter()
                .filter(|(pid, _)| parents.iter().all(|(known, _)| known != pid))
                .filter_map(|(pid, parent)| {
                    let (_, parent_created) = parents.iter().find(|(known, _)| *known == parent)?;
                    let child = ProcessHandle::open(pid).ok()?;
                    // 親より古いものは、再利用されたPIDを親に持つ無関係のプロセス。
                    let created = child.created().ok()?;
                    (created >= *parent_created).then_some((child, created))
                })
                .collect();
            if found.is_empty() {
                return Ok(());
            }
            for (child, created) in found {
                let _ = child.terminate();
                parents.push((child.pid, created));
                held.push(child);
            }
        }
    }

    /// 自分と、動いている子孫のPID。間の親が先に終了していた孫は、たどれないため含まない。
    pub fn tree_pids(&self) -> io::Result<Vec<u32>> {
        let all = snapshot()?;
        let mut tree = vec![(self.pid, self.created()?)];
        let mut index = 0;
        while let Some(&(parent, parent_created)) = tree.get(index) {
            index += 1;
            for &(pid, _) in all.iter().filter(|(_, other)| *other == parent) {
                if tree.iter().any(|(known, _)| *known == pid) {
                    continue;
                }
                // 親より古いものは、再利用されたPIDを親に持つ無関係のプロセス。
                let created = ProcessHandle::open(pid).and_then(|child| child.created());
                if let Ok(created) = created
                    && created >= parent_created
                {
                    tree.push((pid, created));
                }
            }
        }
        Ok(tree.into_iter().map(|(pid, _)| pid).collect())
    }

    fn times(&self) -> io::Result<Times> {
        let mut times = [FILETIME::default(); 4];
        let [created, exited, kernel, user] = &mut times;
        // SAFETY: ハンドルは有効で、出力先はこの関数内の変数。
        let result =
            unsafe { GetProcessTimes(self.handle.as_raw_handle(), created, exited, kernel, user) };
        if result == 0 {
            return Err(io::Error::last_os_error());
        }
        let [created, exited, kernel, user] = times.map(to_u64);
        Ok(Times {
            created,
            exited,
            cpu: kernel + user,
        })
    }
}

struct Times {
    created: u64,
    exited: u64,
    cpu: u64,
}

fn to_u64(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

pub(crate) fn to_datetime(filetime: u64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_micros(i64::try_from(filetime / 10).ok()? - UNIX_EPOCH_OFFSET)
}

/// 今のサインインを表す番号。サインインし直すと変わる。
pub(crate) fn logon_session() -> io::Result<u64> {
    let mut token = std::ptr::null_mut();
    let mut statistics = TOKEN_STATISTICS::default();
    let mut length = 0;
    // SAFETY: 出力先はこの関数内の変数で、大きさを正しく渡す。取得したトークンは閉じる。
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(token);
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenStatistics,
            (&raw mut statistics).cast(),
            size_of::<TOKEN_STATISTICS>() as u32,
            &mut length,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    let id = statistics.AuthenticationId;
    Ok(u64::from(id.HighPart.cast_unsigned()) << 32 | u64::from(id.LowPart))
}

/// 動いているプロセスの、PIDと親のPIDの組。
fn snapshot() -> io::Result<Vec<(u32, u32)>> {
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut result = Vec::new();
    // SAFETY: snapshotは有効で最後に閉じる。entryの大きさは設定済み。
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut found = Process32FirstW(snapshot, &mut entry);
        while found != 0 {
            result.push((entry.th32ProcessID, entry.th32ParentProcessID));
            found = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    Ok(result)
}

/// 自分のコンソールを `pid` のものに切り替え、そこで動く全プロセスへCtrl+Cを送る。
/// 呼び出したプロセス全体に影響するため、専用の補助プロセスだけが使う。
pub fn send_ctrl_c(pid: u32) -> io::Result<()> {
    use windows_sys::Win32::System::Console::{
        AttachConsole, CTRL_C_EVENT, FreeConsole, GenerateConsoleCtrlEvent, SetConsoleCtrlHandler,
    };
    let check = |result| match result {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    };
    // SAFETY: 引数は値とNULLだけ。
    unsafe {
        FreeConsole();
        check(AttachConsole(pid))?;
        // 自分にも届くので無視する。
        check(SetConsoleCtrlHandler(None, 1))?;
        check(GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0))
    }
}

/// これから起動する子プロセスが、Ctrl+Cを受け取れるようにする。
///
/// 常駐プロセスは `CREATE_NEW_PROCESS_GROUP` で起動されるため、Ctrl+Cを無視する設定に
/// なっている。この設定は子に引き継がれ、残すとJavaを正常終了させられない。
pub fn accept_ctrl_c_in_children() {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    // SAFETY: 引数は値とNULLだけ。
    unsafe { SetConsoleCtrlHandler(None, 0) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    fn sleeper() -> (std::process::Child, ProcessHandle) {
        let child = Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let handle = ProcessHandle::open(child.id()).unwrap();
        (child, handle)
    }

    #[test]
    fn logon_session_is_stable() {
        assert_ne!(logon_session().unwrap(), 0);
        assert_eq!(logon_session().unwrap(), logon_session().unwrap());
    }

    #[tokio::test]
    async fn reports_times_and_exit() {
        let (_child, handle) = sleeper();
        let age = Utc::now() - handle.started_at().unwrap();
        assert!((-1..10).contains(&age.num_seconds()));
        assert_eq!(handle.exit().unwrap(), None);
        handle.terminate().unwrap();
        let exit = handle.wait(Duration::from_secs(5)).await.unwrap().unwrap();
        assert_eq!(exit.code, 1);
        assert!(exit.at.unwrap() >= handle.started_at().unwrap());
        handle.terminate().unwrap();
    }

    #[tokio::test]
    async fn terminates_descendants_but_not_siblings() {
        let (_other, sibling) = sleeper();
        let mut child = Command::new("cmd")
            .args(["/c", "cmd /c ping -n 60 127.0.0.1 & rem"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let root = ProcessHandle::open(child.id()).unwrap();
        let descendants = || {
            let all = snapshot().unwrap();
            let mut pids = vec![root.pid];
            let mut index = 0;
            while index < pids.len() {
                let parent = pids[index];
                pids.extend(all.iter().filter(|(_, p)| *p == parent).map(|(pid, _)| pid));
                index += 1;
            }
            pids.split_off(1)
        };
        while descendants().len() < 2 {
            sleep(POLL_INTERVAL).await;
        }
        let children: Vec<_> = descendants()
            .into_iter()
            .filter_map(|pid| ProcessHandle::open(pid).ok())
            .collect();
        let tree = root.tree_pids().unwrap();
        for process in children.iter().chain([&root]) {
            assert!(tree.contains(&process.pid));
        }
        assert!(!tree.contains(&sibling.pid));
        root.terminate_tree().unwrap();
        for process in children.iter().chain([&root]) {
            assert!(
                process
                    .wait(Duration::from_secs(5))
                    .await
                    .unwrap()
                    .is_some()
            );
        }
        child.wait().unwrap();
        assert_eq!(sibling.exit().unwrap(), None);
        sibling.terminate().unwrap();
    }
}
