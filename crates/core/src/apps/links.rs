//! 管理画面からブラウザで開くURLの登録。

use serde::{Deserialize, Serialize};

use crate::local_url::{has_only_url_chars, is_openable};

const MAX_NAME_CHARS: usize = 40;
const MAX_URL_BYTES: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Link {
    /// 省略時は、URLをそのまま表示する。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `/` で始まるパスか、このPCのURL。パスは、待ち受け中のポートに続ける。
    pub url: String,
}

impl Link {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.name.as_deref().is_some_and(|name| {
            name.trim().is_empty()
                || name.chars().count() > MAX_NAME_CHARS
                || name.chars().any(char::is_control)
        }) {
            return Err(format!(
                "ブラウザで開くURL（openUrls）の名前は1〜{MAX_NAME_CHARS}文字にし、制御文字を除いてください"
            ));
        }
        let path = self.url.starts_with('/') && has_only_url_chars(&self.url);
        if self.url.len() > MAX_URL_BYTES || !(path || is_openable(&self.url)) {
            return Err(format!(
                "ブラウザで開くURL（openUrls）は、/で始まるパスか、このPC（localhost、127.0.0.1、[::1]）のhttp・httpsのURLにしてください。日本語や空白は%で始まる形にします: {}",
                self.url.escape_debug()
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_paths_and_local_urls() {
        let check = |name: Option<&str>, url: &str| {
            Link {
                name: name.map(str::to_owned),
                url: url.to_owned(),
            }
            .validate()
        };
        for url in ["/", "/swagger-ui.html?a=b#/top", "https://localhost:8443/"] {
            assert_eq!(check(Some("管理画面"), url), Ok(()));
            assert_eq!(check(None, url), Ok(()));
        }
        for url in [
            "",
            "swagger-ui.html",
            "/a b",
            "/\"x",
            "/日本",
            "http://example.com/",
        ] {
            assert!(check(None, url).is_err(), "{url}");
        }
        assert!(check(None, &format!("/{}", "a".repeat(MAX_URL_BYTES))).is_err());
        for name in ["", " ", "a\nb", &"あ".repeat(MAX_NAME_CHARS + 1)] {
            assert!(check(Some(name), "/").is_err(), "{name:?}");
        }
    }
}
