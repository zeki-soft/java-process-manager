//! Windows APIの呼び出し。

use std::{
    collections::HashMap,
    ffi::{OsString, c_void},
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr,
};

use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_BAD_LENGTH, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER,
        ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE, NO_ERROR,
    },
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
        MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    },
    Networking::WinSock::{AF_INET, AF_INET6},
    Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    },
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE,
        TH32CS_SNAPMODULE32,
    },
};

/// プロセスが読み込んでいる `jvm.dll` の場所。
#[derive(Debug, PartialEq, Eq)]
pub enum Jvm {
    Loaded(PathBuf),
    NotLoaded,
    /// 権限不足などで調べられない。
    Unreadable,
}

pub fn find_jvm(pid: u32) -> Jvm {
    match modules_contain_jvm(pid) {
        Ok(Some(path)) => Jvm::Loaded(path),
        Ok(None) => Jvm::NotLoaded,
        // 調べる前に終了した。
        Err(e) if e.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) => Jvm::NotLoaded,
        Err(_) => Jvm::Unreadable,
    }
}

fn modules_contain_jvm(pid: u32) -> io::Result<Option<PathBuf>> {
    const ATTEMPTS: usize = 10;
    let mut attempt = 0;
    let snapshot = loop {
        attempt += 1;
        // SAFETY: 引数は値だけで、返されたハンドルは下で閉じる。
        let handle =
            unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid) };
        if handle != INVALID_HANDLE_VALUE {
            break handle;
        }
        let error = io::Error::last_os_error();
        // モジュールの読み込み中に起きる一時的なエラーで、やり直すよう文書化されている。
        if error.raw_os_error() != Some(ERROR_BAD_LENGTH as i32) || attempt == ATTEMPTS {
            return Err(error);
        }
    };
    let mut entry = MODULEENTRY32W {
        dwSize: size_of::<MODULEENTRY32W>() as u32,
        ..Default::default()
    };
    let mut result = Ok(None);
    // SAFETY: snapshotは有効で、entryの大きさを設定済み。
    unsafe {
        let mut found = Module32FirstW(snapshot, &mut entry);
        while found != 0 {
            if from_wide(&entry.szModule).eq_ignore_ascii_case("jvm.dll") {
                result = Ok(Some(from_wide(&entry.szExePath).into()));
                break;
            }
            found = Module32NextW(snapshot, &mut entry);
        }
        if found == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
                result = Err(error);
            }
        }
        CloseHandle(snapshot);
    }
    result
}

/// ファイルに記録された製品バージョン（`25.0.4.0` など）。
pub fn product_version(path: &Path) -> Option<String> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: pathはNUL終端。dataは求められた大きさで、infoはdataの中を指す。
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), ptr::null_mut());
        if size == 0 {
            return None;
        }
        // VS_FIXEDFILEINFOの整列を満たすため、u32の配列で受け取る。
        let mut data = vec![0u32; (size as usize).div_ceil(4)];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut info: *mut c_void = ptr::null_mut();
        let mut length = 0;
        let root = [u16::from(b'\\'), 0];
        if VerQueryValueW(data.as_ptr().cast(), root.as_ptr(), &mut info, &mut length) == 0
            || (length as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let info = &*info.cast::<VS_FIXEDFILEINFO>();
        let (high, low) = (info.dwProductVersionMS, info.dwProductVersionLS);
        Some(format!(
            "{}.{}.{}.{}",
            high >> 16,
            high & 0xffff,
            low >> 16,
            low & 0xffff
        ))
    }
}

/// 待ち受け中のTCPポート。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Listener {
    pub pid: u32,
    /// `0.0.0.0` と `::` は、すべてのアドレス。
    pub address: IpAddr,
    pub port: u16,
}

/// 待ち受け中のTCPポートを、PIDごとに昇順で返す。
pub fn listening_ports() -> io::Result<HashMap<u32, Vec<u16>>> {
    let mut ports: HashMap<u32, Vec<u16>> = HashMap::new();
    for listener in listeners()? {
        ports.entry(listener.pid).or_default().push(listener.port);
    }
    for list in ports.values_mut() {
        list.sort_unstable();
        list.dedup();
    }
    Ok(ports)
}

pub fn listeners() -> io::Result<Vec<Listener>> {
    let mut listeners = Vec::new();
    let v4 = tcp_table(AF_INET)?;
    let v6 = tcp_table(AF_INET6)?;
    // SAFETY: 表はそれぞれのアドレス種別の形式で、件数分の行が続く。
    unsafe {
        let table = v4.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
        let rows = (&raw const (*table).table).cast::<MIB_TCPROW_OWNER_PID>();
        for row in std::slice::from_raw_parts(rows, (*table).dwNumEntries as usize) {
            listeners.push(Listener {
                pid: row.dwOwningPid,
                // メモリ上の並びが、そのままアドレスの順になっている。
                address: Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).into(),
                port: u16::from_be(row.dwLocalPort as u16),
            });
        }
        let table = v6.as_ptr().cast::<MIB_TCP6TABLE_OWNER_PID>();
        let rows = (&raw const (*table).table).cast::<MIB_TCP6ROW_OWNER_PID>();
        for row in std::slice::from_raw_parts(rows, (*table).dwNumEntries as usize) {
            listeners.push(Listener {
                pid: row.dwOwningPid,
                // IPv4のアドレスをIPv6の形で書いたものは、IPv4として扱う。
                address: Ipv6Addr::from(row.ucLocalAddr).to_canonical(),
                port: u16::from_be(row.dwLocalPort as u16),
            });
        }
    }
    Ok(listeners)
}

fn tcp_table(family: u16) -> io::Result<Vec<u32>> {
    let mut size = 16 * 1024;
    loop {
        let mut buffer = vec![0u32; (size as usize).div_ceil(4)];
        // SAFETY: bufferはsizeバイト以上ある。
        let status = unsafe {
            GetExtendedTcpTable(
                buffer.as_mut_ptr().cast(),
                &mut size,
                0,
                family.into(),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        match status {
            NO_ERROR => return Ok(buffer),
            // 必要な大きさがsizeに入る。その間に増えることもあるので、余裕を足してやり直す。
            ERROR_INSUFFICIENT_BUFFER => size += 4 * 1024,
            _ => return Err(io::Error::from_raw_os_error(status as i32)),
        }
    }
}

fn from_wide(text: &[u16]) -> OsString {
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    OsString::from_wide(&text[..end])
}
