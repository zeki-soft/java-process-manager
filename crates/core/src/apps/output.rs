//! 起動に失敗したときに示す、出力の末尾。

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar};

const MAX_BYTES: u64 = 16 * 1024;

/// ファイルの最後の `lines` 行。読めなければ空にする。
pub fn tail(file: &Path, lines: usize) -> String {
    let text = decode(&read_end(file).unwrap_or_default());
    let all: Vec<&str> = text.trim_end().lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

fn read_end(file: &Path) -> io::Result<Vec<u8>> {
    let mut file = File::open(file)?;
    let length = file.metadata()?.len();
    let start = length.saturating_sub(MAX_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES).read_to_end(&mut bytes)?;
    if start > 0 {
        // 途中から読んだ最初の行は、文字の途中かもしれないので捨てる。
        let skip = bytes.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1);
        bytes.drain(..skip);
    }
    Ok(bytes)
}

/// Javaは出力先がファイルだと、日本語をWindowsの文字コード（MS932）で書くことがある。
fn decode(bytes: &[u8]) -> String {
    if let Ok(text) = str::from_utf8(bytes) {
        return text.to_owned();
    }
    let mut wide = vec![0u16; bytes.len()];
    // SAFETY: 長さは最大16KBで、変換後の文字数は元のバイト数を超えない。
    let length = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            wide.as_mut_ptr(),
            wide.len() as i32,
        )
    };
    String::from_utf16_lossy(&wide[..usize::try_from(length).unwrap_or(0)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_last_lines_of_long_output() {
        let file = std::env::temp_dir().join(format!("java-manager-tail-{}", std::process::id()));
        let text: String = (0..5000).map(|i| format!("行{i}\r\n")).collect();
        std::fs::write(&file, text).unwrap();
        assert_eq!(tail(&file, 2), "行4998\n行4999");
        assert_eq!(tail(&file.with_extension("missing"), 2), "");
    }
}
