//! 常駐プロセスに渡す環境変数。
//!
//! CodexなどのMCPクライアントは、`JAVA_HOME` などを除いた一部の環境変数しか渡さない。
//! そのまま引き継ぐと、アプリの動作が、誰が常駐プロセスを起動したかで変わってしまう。

use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr, slice,
};

use windows_sys::Win32::{
    Security::{TOKEN_DUPLICATE, TOKEN_QUERY},
    System::{
        Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

/// 接続先や保存先が呼び出し元と食い違わないよう、補わない変数の先頭。
const OWN_PREFIX: &str = "JAVA_MANAGER_";

type Variable = (OsString, OsString);

/// 今の環境に、Windowsに登録された変数のうち足りないものを加えた `CreateProcessW` 用の環境。
pub(crate) fn completed_block() -> io::Result<Vec<u16>> {
    Ok(to_block(&complete(env::vars_os(), registered()?)))
}

/// 名前は大文字と小文字を区別しない。Windowsの決まりに合わせ、名前の順に並べる。
fn complete(
    current: impl IntoIterator<Item = Variable>,
    registered: impl IntoIterator<Item = Variable>,
) -> BTreeMap<String, Variable> {
    let key = |name: &OsStr| name.to_string_lossy().to_uppercase();
    let mut result: BTreeMap<_, _> = current
        .into_iter()
        .map(|variable| (key(&variable.0), variable))
        .collect();
    for variable in registered {
        let key = key(&variable.0);
        if !key.starts_with(OWN_PREFIX) {
            result.entry(key).or_insert(variable);
        }
    }
    result
}

fn to_block(variables: &BTreeMap<String, Variable>) -> Vec<u16> {
    let mut block = Vec::new();
    for (name, value) in variables.values() {
        block.extend(name.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    // 変数が1つもなくても、終わりには2つのNULが要る。
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

/// システムとユーザーの環境変数として登録されているもの。
fn registered() -> io::Result<Vec<Variable>> {
    let mut token = ptr::null_mut();
    // SAFETY: 出力先は有効。成功時のハンドルの所有権を移す。
    let token = unsafe {
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_DUPLICATE,
            &mut token,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        OwnedHandle::from_raw_handle(token)
    };
    let mut block = ptr::null_mut();
    // SAFETY: 出力先とトークンは有効。
    if unsafe { CreateEnvironmentBlock(&mut block, token.as_raw_handle(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut result = Vec::new();
    let mut next = block.cast::<u16>().cast_const();
    // SAFETY: ブロックは、NUL終端の文字列の並びで、空の文字列で終わる。読み終えてから解放する。
    unsafe {
        loop {
            let length = (0..).take_while(|&at| *next.add(at) != 0).count();
            if length == 0 {
                break;
            }
            result.extend(split(slice::from_raw_parts(next, length)));
            next = next.add(length + 1);
        }
        DestroyEnvironmentBlock(block);
    }
    Ok(result)
}

/// `名前=値` を分ける。`=C:` のような隠し変数があるため、先頭の `=` は名前とみなす。
fn split(entry: &[u16]) -> Option<Variable> {
    let at = 1 + entry
        .get(1..)?
        .iter()
        .position(|&unit| unit == u16::from(b'='))?;
    Some((
        OsString::from_wide(&entry[..at]),
        OsString::from_wide(&entry[at + 1..]),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variables(items: &[(&str, &str)]) -> Vec<Variable> {
        items
            .iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect()
    }

    #[test]
    fn adds_only_what_the_caller_lacks() {
        let result = complete(
            variables(&[("Path", "caller"), ("=C:", r"C:\work"), ("EMPTY", "")]),
            variables(&[
                ("PATH", "registered"),
                ("JAVA_HOME", r"C:\jdk"),
                ("empty", "registered"),
                ("JAVA_MANAGER_HOME", r"C:\other"),
                ("java_manager_pipe", "other"),
            ]),
        );
        let text = String::from_utf16(&to_block(&result)).unwrap();
        assert_eq!(
            text,
            "=C:=C:\\work\0EMPTY=\0JAVA_HOME=C:\\jdk\0Path=caller\0\0"
        );
        assert_eq!(to_block(&BTreeMap::new()), [0, 0]);
    }

    #[test]
    fn reads_the_registered_variables() {
        let found = registered().unwrap();
        let value = |name: &str| {
            let entry = found.iter().find(|(key, _)| key.eq_ignore_ascii_case(name));
            entry.map(|(_, value)| value.clone())
        };
        assert_eq!(value("OS"), Some("Windows_NT".into()));
        assert_eq!(value("USERPROFILE"), env::var_os("USERPROFILE"));
    }
}
