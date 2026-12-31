//! 起動したアプリの準備ができたかの確認。準備ができたら、それ以上は確認しない。

use std::{io, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::watch,
    time::{Instant, sleep_until, timeout_at},
};

use crate::{java, process::ProcessHandle};

const INTERVAL: Duration = Duration::from_secs(1);
/// 1回の確認にかける時間の上限。
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_STATUS_LINE_BYTES: usize = 1024;

/// 起動完了の確かめ方。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum HealthCheck {
    /// GETの応答が期待したステータスになるまで待つ。
    Http {
        url: String,
        #[serde(default = "default_status")]
        expected_status: u16,
        #[serde(default = "default_timeout")]
        timeout_seconds: u16,
    },
    /// TCPポートの待ち受けが始まるまで待つ。
    Tcp {
        port: u16,
        #[serde(default = "default_timeout")]
        timeout_seconds: u16,
    },
}

fn default_status() -> u16 {
    200
}

fn default_timeout() -> u16 {
    60
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Readiness {
    /// 起動したが、まだ準備ができていない。
    Starting,
    Ready,
    /// 時間内に準備を確認できなかった。アプリは動いており、確認も続けている。
    TimedOut,
}

impl HealthCheck {
    pub(super) fn validate(&self) -> Result<(), String> {
        let timeout = match self {
            Self::Http {
                url,
                expected_status,
                timeout_seconds,
            } => {
                Target::parse(url)?;
                if !(100..=599).contains(expected_status) {
                    return Err(
                        "healthCheck.expectedStatusは100〜599の整数にしてください".to_owned()
                    );
                }
                timeout_seconds
            }
            Self::Tcp {
                port,
                timeout_seconds,
            } => {
                if *port == 0 {
                    return Err("healthCheck.portは1〜65535の整数にしてください".to_owned());
                }
                timeout_seconds
            }
        };
        if !(1..=600).contains(timeout) {
            return Err("healthCheck.timeoutSecondsは1〜600の整数にしてください".to_owned());
        }
        Ok(())
    }

    fn timeout(&self) -> Duration {
        let (Self::Http {
            timeout_seconds, ..
        }
        | Self::Tcp {
            timeout_seconds, ..
        }) = self;
        Duration::from_secs((*timeout_seconds).into())
    }

    async fn passes(&self, process: &Arc<ProcessHandle>) -> bool {
        match self {
            Self::Tcp { port, .. } => listens(process, *port).await,
            Self::Http {
                url,
                expected_status,
                ..
            } => {
                let Ok(target) = Target::parse(url) else {
                    return false;
                };
                listens(process, target.port).await
                    && target
                        .status()
                        .await
                        .is_ok_and(|status| status == *expected_status)
            }
        }
    }
}

/// 起動したプロセスの準備ができるか、終了するまで確認を続ける。
pub(super) fn watch(check: HealthCheck, process: Arc<ProcessHandle>) -> watch::Receiver<Readiness> {
    let (sender, receiver) = watch::channel(Readiness::Starting);
    tokio::spawn(async move {
        let deadline = Instant::now() + check.timeout();
        while !matches!(process.exit(), Ok(Some(_))) {
            let started = Instant::now();
            // 応答しない相手を待つ間も、時間切れは遅れずに知らせる。
            let cap = |time: Instant| {
                if started < deadline {
                    time.min(deadline)
                } else {
                    time
                }
            };
            let probe = check.passes(&process);
            if timeout_at(cap(started + PROBE_TIMEOUT), probe).await == Ok(true) {
                sender.send_replace(Readiness::Ready);
                return;
            }
            sleep_until(cap(started + INTERVAL)).await;
            if Instant::now() >= deadline {
                sender.send_replace(Readiness::TimedOut);
            }
        }
    });
    receiver
}

/// アプリ自身かその子孫が、ポートで待ち受けているか。別のプロセスの応答を準備完了と
/// 取り違えないために確かめる。
async fn listens(process: &Arc<ProcessHandle>, port: u16) -> bool {
    let process = process.clone();
    let result = tokio::task::spawn_blocking(move || -> io::Result<bool> {
        let listeners = java::listening_ports()?;
        let listening = |pid: &u32| {
            listeners
                .get(pid)
                .is_some_and(|ports| ports.contains(&port))
        };
        Ok(listening(&process.pid) || process.tree_pids()?.iter().any(listening))
    });
    matches!(result.await, Ok(Ok(true)))
}

/// 確認先のURLを分けたもの。
#[derive(Debug, PartialEq, Eq)]
struct Target<'a> {
    authority: &'a str,
    /// 順に接続を試すアドレス。
    addresses: &'static [&'static str],
    port: u16,
    path: String,
}

impl<'a> Target<'a> {
    fn parse(url: &'a str) -> Result<Self, String> {
        let error = || {
            format!(
                "healthCheck.urlは、http://で始まるこのPC（localhost、127.0.0.1、[::1]）のURLにしてください: {}",
                url.escape_debug()
            )
        };
        // 空白や改行を通すと、要求に余分な行を足せてしまう。
        if !url.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(error());
        }
        let rest = url
            .split_at_checked(7)
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("http://"))
            .ok_or_else(error)?
            .1;
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        let path = path.split('#').next().unwrap_or_default();
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) if !port.ends_with(']') => {
                let digits = port.bytes().all(|byte| byte.is_ascii_digit());
                let port = port.parse().ok().filter(|port| digits && *port != 0);
                (host, port.ok_or_else(error)?)
            }
            _ => (authority, 80),
        };
        let addresses: &[&str] = match host.to_ascii_lowercase().as_str() {
            "localhost" => &["127.0.0.1", "::1"],
            "127.0.0.1" => &["127.0.0.1"],
            "[::1]" => &["::1"],
            _ => return Err(error()),
        };
        Ok(Self {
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

    /// GETを送り、応答のステータスを返す。リダイレクトは追わない。
    async fn status(&self) -> io::Result<u16> {
        let mut stream = self.connect().await?;
        let request = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: java-manager\r\nAccept: */*\r\nConnection: close\r\n\r\n",
            self.path, self.authority
        );
        stream.write_all(request.as_bytes()).await?;
        let mut reply = Vec::new();
        while !reply.contains(&b'\n') && reply.len() < MAX_STATUS_LINE_BYTES {
            if stream.read_buf(&mut reply).await? == 0 {
                break;
            }
        }
        parse_status(&reply).ok_or_else(|| io::ErrorKind::InvalidData.into())
    }

    async fn connect(&self) -> io::Result<TcpStream> {
        let mut result = Err(io::ErrorKind::AddrNotAvailable.into());
        for address in self.addresses {
            result = TcpStream::connect((*address, self.port)).await;
            if result.is_ok() {
                break;
            }
        }
        result
    }
}

fn parse_status(reply: &[u8]) -> Option<u16> {
    let line = reply.split(|&byte| byte == b'\n').next()?;
    let mut words = std::str::from_utf8(line).ok()?.split_ascii_whitespace();
    words.next().filter(|word| word.starts_with("HTTP/1."))?;
    words.next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::process::{Child, Command, Stdio};
    use tokio::net::TcpListener;

    fn check(value: Value) -> Result<HealthCheck, String> {
        let check: HealthCheck = serde_json::from_value(value).map_err(|e| e.to_string())?;
        check.validate().map(|()| check)
    }

    fn this_process() -> Arc<ProcessHandle> {
        Arc::new(ProcessHandle::open(std::process::id()).unwrap())
    }

    /// 接続のたびに、次の応答を返す。最後の応答は繰り返す。
    async fn serve(replies: &'static [&'static str]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut replies = replies.iter();
            let mut reply = *replies.next().unwrap();
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 1024];
                let _ = stream.read(&mut request).await;
                assert!(request.starts_with(b"GET /health?full=1 HTTP/1.1\r\n"));
                let _ = stream.write_all(reply.as_bytes()).await;
                reply = replies.next().unwrap_or(&reply);
            }
        });
        port
    }

    fn http(port: u16, timeout: u16) -> HealthCheck {
        check(json!({
            "type": "http",
            "url": format!("http://localhost:{port}/health?full=1#top"),
            "timeoutSeconds": timeout
        }))
        .unwrap()
    }

    /// `expected` になるまで待ち、そこまでの時間を返す。
    async fn expect(receiver: &mut watch::Receiver<Readiness>, expected: Readiness) -> Duration {
        let started = Instant::now();
        let limit = started + Duration::from_secs(10);
        timeout_at(limit, receiver.wait_for(|value| *value == expected))
            .await
            .expect("時間切れ")
            .unwrap();
        started.elapsed()
    }

    #[test]
    fn fills_defaults_and_rejects_mistakes() {
        assert_eq!(
            check(json!({ "type": "http", "url": "http://localhost/" })),
            Ok(HealthCheck::Http {
                url: "http://localhost/".to_owned(),
                expected_status: 200,
                timeout_seconds: 60
            })
        );
        assert_eq!(
            check(json!({ "type": "tcp", "port": 8080 })),
            Ok(HealthCheck::Tcp {
                port: 8080,
                timeout_seconds: 60
            })
        );
        for value in [
            json!({ "type": "udp", "port": 1 }),
            json!({ "type": "tcp" }),
            json!({ "type": "tcp", "port": 0 }),
            json!({ "type": "tcp", "port": 1, "url": "http://localhost/" }),
            json!({ "type": "tcp", "port": 1, "timeoutSeconds": 0 }),
            json!({ "type": "tcp", "port": 1, "timeoutSeconds": 601 }),
            json!({ "type": "http", "url": "http://localhost/", "expectedStatus": 99 }),
            json!({ "type": "http", "url": "http://localhost/", "expectedStatus": 600 }),
        ] {
            assert!(check(value.clone()).is_err(), "{value}");
        }
    }

    #[test]
    fn accepts_only_plain_http_on_this_computer() {
        let parts = |url| {
            let target = Target::parse(url).unwrap();
            (target.addresses, target.port, target.path)
        };
        let path = |text: &str| text.to_owned();
        assert_eq!(
            parts("HTTP://LocalHost:8080/a?b=c#d"),
            (&["127.0.0.1", "::1"][..], 8080, path("/a?b=c"))
        );
        assert_eq!(
            parts("http://127.0.0.1"),
            (&["127.0.0.1"][..], 80, path("/"))
        );
        assert_eq!(parts("http://[::1]:81?x"), (&["::1"][..], 81, path("/?x")));
        assert_eq!(parts("http://[::1]/"), (&["::1"][..], 80, path("/")));
        for url in [
            "",
            "localhost:8080",
            "https://localhost/",
            "http://",
            "http://example.com/",
            "http://localhost.example.com/",
            "http://user@localhost/",
            "http://localhost@example.com/",
            "http://localhost:0/",
            "http://localhost:/",
            "http://localhost:+80/",
            "http://localhost:65536/",
            "http://localhost/a b",
            "http://localhost/\r\nX-Injected: 1",
            "http://localhost/日本",
        ] {
            assert!(Target::parse(url).is_err(), "{url:?}");
        }
    }

    #[test]
    fn reads_only_http_status_lines() {
        assert_eq!(parse_status(b"HTTP/1.1 204 No Content\r\n"), Some(204));
        assert_eq!(parse_status(b"HTTP/1.0 503\r\n"), Some(503));
        for reply in [&b""[..], b"SSH-2.0-x\r\n", b"HTTP/1.1 abc\r\n", b"\xff\n"] {
            assert_eq!(parse_status(reply), None);
        }
    }

    #[tokio::test]
    async fn becomes_ready_when_the_expected_status_is_returned() {
        let port = serve(&[
            "HTTP/1.1 503 Service Unavailable\r\n\r\n",
            "HTTP/1.1 302 Found\r\nLocation: /ok\r\n\r\n",
            "HTTP/1.1 200 OK\r\n\r\n",
        ])
        .await;
        let mut receiver = watch(http(port, 60), this_process());
        assert_eq!(*receiver.borrow(), Readiness::Starting);
        let elapsed = expect(&mut receiver, Readiness::Ready).await;
        assert!(elapsed >= INTERVAL * 2, "{elapsed:?}");
    }

    #[tokio::test]
    async fn keeps_checking_after_the_timeout() {
        let port = serve(&[
            "HTTP/1.1 503 \r\n\r\n",
            "HTTP/1.1 503 \r\n\r\n",
            "HTTP/1.1 200 \r\n\r\n",
        ])
        .await;
        let mut receiver = watch(http(port, 1), this_process());
        expect(&mut receiver, Readiness::TimedOut).await;
        expect(&mut receiver, Readiness::Ready).await;
    }

    #[tokio::test]
    async fn times_out_on_schedule_when_the_server_never_replies() {
        // 接続は受けるが、応答しない。
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut receiver = watch(http(port, 1), this_process());
        let elapsed = expect(&mut receiver, Readiness::TimedOut).await;
        assert!(elapsed < Duration::from_secs(3), "{elapsed:?}");
    }

    struct Sleeper(Child);

    impl Drop for Sleeper {
        fn drop(&mut self) {
            let _ = self.0.kill();
        }
    }

    #[tokio::test]
    async fn ignores_ports_owned_by_other_processes() {
        let child = Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let other = Arc::new(ProcessHandle::open(child.id()).unwrap());
        let _child = Sleeper(child);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(listens(&this_process(), port).await);
        assert!(!listens(&other, port).await);
        drop(listener);
        assert!(!listens(&this_process(), port).await);
    }
}
