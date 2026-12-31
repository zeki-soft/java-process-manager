//! 異常終了したアプリを自動で起動し直す予定。

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// これだけ動き続けたら立ち直ったとみなし、回数を0に戻す。
pub(super) const STABLE: Duration = Duration::from_secs(60);
const MAX_DELAY_SECONDS: u64 = 300;

/// 自動再起動の設定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct AutoRestart {
    pub max_retries: u8,
    /// 最初の再起動までの秒数。1回ごとに倍にする。
    pub delay_seconds: u16,
}

impl Default for AutoRestart {
    fn default() -> Self {
        Self {
            max_retries: 3,
            delay_seconds: 2,
        }
    }
}

/// 自動再起動の進み具合。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoRestartStatus {
    /// 待っている、または最後に行った再起動が何回目か。
    pub attempt: u8,
    pub max_retries: u8,
    /// 次に起動する時刻。待っている間だけ入る。
    pub next_retry_at: Option<DateTime<Utc>>,
    /// 上限に達したので、もう再起動しない。
    pub exhausted: bool,
    /// 前の再起動で、起動できなかった理由。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

impl AutoRestart {
    pub(super) fn validate(&self) -> Result<(), String> {
        if !(1..=20).contains(&self.max_retries) {
            return Err("autoRestart.maxRetriesは1〜20の整数にしてください".to_owned());
        }
        if !(1..=300).contains(&self.delay_seconds) {
            return Err("autoRestart.delaySecondsは1〜300の整数にしてください".to_owned());
        }
        Ok(())
    }

    /// `done` 回の再起動をした後で、また落ちたときの予定。
    pub(super) fn after(&self, done: u8, now: DateTime<Utc>) -> AutoRestartStatus {
        let exhausted = done >= self.max_retries;
        let delay = 1u64
            .checked_shl(done.into())
            .and_then(|factor| factor.checked_mul(self.delay_seconds.into()))
            .map_or(MAX_DELAY_SECONDS, |delay| delay.min(MAX_DELAY_SECONDS));
        AutoRestartStatus {
            attempt: if exhausted { done } else { done + 1 },
            max_retries: self.max_retries,
            next_retry_at: (!exhausted).then(|| now + Duration::from_secs(delay)),
            exhausted,
            last_error: None,
        }
    }
}

impl AutoRestartStatus {
    pub fn is_waiting(&self) -> bool {
        self.next_retry_at.is_some()
    }

    /// 再起動した後の、動いている間の表し方。
    pub(super) fn started(self) -> Self {
        Self {
            next_retry_at: None,
            last_error: None,
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn policy(value: Value) -> Result<AutoRestart, String> {
        let policy: AutoRestart = serde_json::from_value(value).map_err(|e| e.to_string())?;
        policy.validate().map(|()| policy)
    }

    #[test]
    fn fills_defaults_and_rejects_mistakes() {
        assert_eq!(policy(json!({})), Ok(AutoRestart::default()));
        assert!(policy(json!({ "maxRetries": 20, "delaySeconds": 300 })).is_ok());
        for value in [
            json!({ "maxRetries": 0 }),
            json!({ "maxRetries": 21 }),
            json!({ "delaySeconds": 0 }),
            json!({ "delaySeconds": 301 }),
            json!({ "retries": 1 }),
        ] {
            assert!(policy(value.clone()).is_err(), "{value}");
        }
    }

    #[test]
    fn doubles_the_delay_until_the_limit() {
        let now = Utc::now();
        let delays = |delay_seconds, max_retries| -> Vec<i64> {
            let policy = AutoRestart {
                max_retries,
                delay_seconds,
            };
            (0..max_retries)
                .map(|done| {
                    let next = policy.after(done, now);
                    assert_eq!((next.attempt, next.exhausted), (done + 1, false));
                    (next.next_retry_at.unwrap() - now).num_seconds()
                })
                .collect()
        };
        assert_eq!(delays(2, 3), [2, 4, 8]);
        assert_eq!(delays(100, 4), [100, 200, 300, 300]);
        assert_eq!(delays(300, 255).last(), Some(&300));

        let last = AutoRestart::default().after(3, now);
        assert_eq!((last.attempt, last.exhausted), (3, true));
        assert!(!last.is_waiting());
    }
}
