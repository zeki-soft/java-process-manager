//! 起動コマンドに含まれる秘密情報の伏せ字。結果はAIエージェントやログに渡ることがある。

use std::sync::LazyLock;

use regex::{Captures, Regex};

pub const MASK: &str = "***";
const SENSITIVE: &str = r"(?:passwo?r?d|pwd|passphrase|secret|token|credential|api[-_.]?key|access[-_.]?key|private[-_.]?key)";

/// `-Dkey=値` や `KEY=値` のように、引数全体が1つの設定になっているもの。
static ASSIGNMENT: LazyLock<Regex> =
    LazyLock::new(|| regex(&format!(r"(?is)^([\w.\-]*{SENSITIVE}[\w.\-]*=).+$")));
/// `--password 値` のように、次の引数が値になるもの。
static FLAG: LazyLock<Regex> =
    LazyLock::new(|| regex(&format!(r"(?i)^-[\w.\-]*{SENSITIVE}[\w.\-]*$")));
/// 接続URLやJSONなど、値の中に埋め込まれた設定。
static EMBEDDED: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"(?i)(["']?[\w.\-]*{SENSITIVE}[\w.\-]*["']?\s*[=:]\s*)("(?:[^"\\]|\\.)*"|'[^']*'|[^&;,\s"'}}]+)"#
    ))
});
/// `scheme://user:password@host`
static USER_INFO: LazyLock<Regex> = LazyLock::new(|| regex(r"(://[^/\s:@]*:)[^/\s@]+@"));

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("正規表現は固定")
}

/// 名前から秘密情報と分かる値を伏せる。
pub fn mask_args(args: &[String]) -> Vec<String> {
    let mut value_follows = false;
    args.iter()
        .map(|arg| {
            if std::mem::replace(&mut value_follows, FLAG.is_match(arg)) {
                value_follows = false;
                return MASK.to_owned();
            }
            if let Some(found) = ASSIGNMENT.captures(arg) {
                return format!("{}{MASK}", &found[1]);
            }
            let masked = USER_INFO.replace_all(arg, |c: &Captures| format!("{}{MASK}@", &c[1]));
            EMBEDDED
                .replace_all(&masked, |c: &Captures| format!("{}{MASK}", &c[1]))
                .into_owned()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(input: &[&str], expected: &[&str]) {
        let input: Vec<String> = input.iter().map(|arg| arg.to_string()).collect();
        assert_eq!(mask_args(&input), expected);
    }

    #[test]
    fn masks_values_of_sensitive_keys() {
        check(
            &[
                "-Dspring.datasource.password=p&w d=1",
                "--apiKey=k",
                "DB_SECRET=s",
            ],
            &[
                "-Dspring.datasource.password=***",
                "--apiKey=***",
                "DB_SECRET=***",
            ],
        );
        check(
            &[
                "-Djavax.net.ssl.keyStorePassword=x",
                "--client-secret=y",
                "--AUTH_TOKEN=z",
            ],
            &[
                "-Djavax.net.ssl.keyStorePassword=***",
                "--client-secret=***",
                "--AUTH_TOKEN=***",
            ],
        );
    }

    #[test]
    fn masks_separate_value_argument() {
        check(
            &["--password", "-hunter2", "--port", "80"],
            &["--password", "***", "--port", "80"],
        );
    }

    #[test]
    fn masks_secrets_inside_values() {
        check(
            &[
                "-Durl=jdbc:mysql://h/db?user=a&password=b&ssl=true",
                "-Dproxy=http://user:pa:ss@host:8080/x",
                r#"--spring.application.json={"db.password": "a b", "port": 1}"#,
                "-javaagent:agent.jar=token=abc,level=1",
                r#"{"password": "a b", "url": "x=1"}"#,
            ],
            &[
                "-Durl=jdbc:mysql://h/db?user=a&password=***&ssl=true",
                "-Dproxy=http://user:***@host:8080/x",
                r#"--spring.application.json={"db.password": ***, "port": 1}"#,
                "-javaagent:agent.jar=token=***,level=1",
                r#"{"password": ***, "url": "x=1"}"#,
            ],
        );
    }

    #[test]
    fn keeps_ordinary_arguments() {
        let ordinary = [
            r"C:\Program Files\Java\bin\java.exe",
            "-Xmx512m",
            "-XX:+UseG1GC",
            "-Dserver.port=8080",
            "-Durl=http://localhost:8080/a@b",
            "-jar",
            "password-service.jar",
            "secret",
            "",
        ];
        check(&ordinary, &ordinary);
    }
}
