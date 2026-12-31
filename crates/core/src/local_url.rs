//! このPCを指すURL。利用者が登録したURLで、ほかのPCやプログラムを開かないために確かめる。

/// `http://` か `https://` で始まる、このPCのURLを分けたもの。
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LocalUrl<'a> {
    pub https: bool,
    pub authority: &'a str,
    /// 順に接続を試すアドレス。
    pub addresses: &'static [&'static str],
    pub port: u16,
    /// クエリを含み、`#` 以降は含まない。
    pub path: String,
}

impl<'a> LocalUrl<'a> {
    pub fn parse(url: &'a str) -> Option<Self> {
        // 空白や改行を通すと、要求に余分な行を足せてしまう。
        if !url.bytes().all(|byte| byte.is_ascii_graphic()) {
            return None;
        }
        let (scheme, rest) = url.split_once("://")?;
        let https = scheme.eq_ignore_ascii_case("https");
        if !https && !scheme.eq_ignore_ascii_case("http") {
            return None;
        }
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        let path = path.split('#').next().unwrap_or_default();
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) if !port.ends_with(']') => {
                let digits = port.bytes().all(|byte| byte.is_ascii_digit());
                let port = port.parse().ok().filter(|port| digits && *port != 0);
                (host, port?)
            }
            _ => (authority, if https { 443 } else { 80 }),
        };
        let addresses: &[&str] = match host.to_ascii_lowercase().as_str() {
            "localhost" => &["127.0.0.1", "::1"],
            "127.0.0.1" => &["127.0.0.1"],
            "[::1]" => &["::1"],
            _ => return None,
        };
        Some(Self {
            https,
            authority,
            addresses,
            port,
            path: if path.starts_with('/') {
                path.to_owned()
            } else {
                format!("/{path}")
            },
        })
    }
}

/// 既定のブラウザに渡してよいURLか。
pub fn is_openable(url: &str) -> bool {
    has_only_url_chars(url) && LocalUrl::parse(url).is_some()
}

/// 引用符などを通すと、ブラウザの起動コマンドの区切りが変わるおそれがある。
pub(crate) fn has_only_url_chars(text: &str) -> bool {
    text.bytes()
        .all(|byte| byte.is_ascii_graphic() && !br#""<>\^`{|}"#.contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_only_web_pages_on_this_computer() {
        for url in [
            "http://127.0.0.1:8080/",
            "HTTPS://LocalHost/admin?a=b&c=%22#/top",
            "http://[::1]:81",
        ] {
            assert!(is_openable(url), "{url}");
        }
        for url in [
            "",
            "/admin",
            "localhost:8080",
            "file://localhost/C:/Windows/System32/calc.exe",
            "javascript://localhost/%0aalert(1)",
            "ms-settings://localhost/",
            "http://example.com/",
            "https://localhost.example.com/",
            "http://localhost@example.com/",
            "http://localhost:80@example.com/",
            r"http://localhost\@example.com/",
            r"\\localhost\share",
            "http://localhost/\"--flag",
            "http://localhost/a b",
            "http://localhost/日本",
            "http://localhost:0/",
        ] {
            assert!(!is_openable(url), "{url}");
        }
        assert_eq!(LocalUrl::parse("https://localhost/").unwrap().port, 443);
    }
}
