//! 実行中のプロセスのCPU使用率とメモリ使用量。
//!
//! CPU使用率は、2回読んだCPU時間の差で求める。測るのは求められたときだけにし、前回の値を
//! 覚えておいて差を取る。比べられる値がなければ、少し待って読み直す。

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use windows_sys::Win32::System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount};

use crate::process::ProcessHandle;

/// これより短いと、CPU時間の刻みの粗さで値が荒れる。
const MIN_INTERVAL: Duration = Duration::from_millis(500);
/// これより前の値と比べると、今の負荷を表さない。
const MAX_INTERVAL: Duration = Duration::from_secs(10);

/// 読めなかった値は `None`。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Usage {
    /// PC全体を100%とした使用率。
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
}

/// PIDは使い回されるので、起動時刻と組にして見分ける。
type Key = (u32, u64);

#[derive(Debug, Clone, Copy)]
struct Reading {
    at: Instant,
    /// 使ったCPU時間の合計（100ナノ秒単位）。
    cpu: u64,
}

struct Sample {
    reading: Reading,
    percent: Option<f64>,
}

#[derive(Default)]
pub(crate) struct Sampler {
    samples: Mutex<HashMap<Key, Sample>>,
}

impl Sampler {
    pub async fn measure(&self, pids: &[u32]) -> HashMap<u32, Usage> {
        let mut usages = HashMap::new();
        // 待つ間はハンドルを持たない。持つと、その間に終了したプロセスがWindowsに残る。
        let mut waiting: Vec<(Key, Reading)> = Vec::new();
        {
            let mut samples = self.samples();
            samples.retain(|_, sample| sample.reading.at.elapsed() <= MAX_INTERVAL);
            for &pid in pids {
                let Ok(process) = ProcessHandle::open_for_reading(pid) else {
                    continue;
                };
                let usage = Usage {
                    cpu_percent: None,
                    memory_bytes: process.memory_bytes().ok(),
                };
                usages.insert(pid, usage);
                let Some((key, reading)) = read(&process) else {
                    continue;
                };
                match samples.get(&key).and_then(|last| advance(last, reading)) {
                    Some(sample) => {
                        usages.entry(pid).or_default().cpu_percent = sample.percent;
                        samples.insert(key, sample);
                    }
                    None => waiting.push((key, reading)),
                }
            }
        }
        if waiting.is_empty() {
            return usages;
        }
        tokio::time::sleep(MIN_INTERVAL).await;
        let mut samples = self.samples();
        for (key, first) in waiting {
            let again = ProcessHandle::open_for_reading(key.0).ok();
            if let Some((same, reading)) = again.as_ref().and_then(read)
                && same == key
            {
                let percent = Some(percent(first, reading));
                usages.entry(key.0).or_default().cpu_percent = percent;
                samples.insert(key, Sample { reading, percent });
            }
        }
        usages
    }

    fn samples(&self) -> MutexGuard<'_, HashMap<Key, Sample>> {
        self.samples.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn read(process: &ProcessHandle) -> Option<(Key, Reading)> {
    let (created, cpu) = process.cpu_time().ok()?;
    let at = Instant::now();
    Some(((process.pid, created), Reading { at, cpu }))
}

/// 前回の値から今の使用率を求める。待って読み直す必要があれば `None`。
fn advance(last: &Sample, now: Reading) -> Option<Sample> {
    let elapsed = now.at.saturating_duration_since(last.reading.at);
    if elapsed < MIN_INTERVAL {
        // 直前に求めた値を使い、比べる相手は変えない。
        return last.percent.map(|percent| Sample {
            reading: last.reading,
            percent: Some(percent),
        });
    }
    (elapsed <= MAX_INTERVAL).then(|| Sample {
        reading: now,
        percent: Some(percent(last.reading, now)),
    })
}

fn percent(from: Reading, to: Reading) -> f64 {
    let used = to.cpu.saturating_sub(from.cpu) as f64 / 1e7;
    let elapsed = to.at.saturating_duration_since(from.at).as_secs_f64();
    if elapsed <= 0.0 {
        return 0.0;
    }
    let percent = used / elapsed / f64::from(logical_processors()) * 100.0;
    (percent.min(100.0) * 10.0).round() / 10.0
}

/// PC全体の論理プロセッサ（スレッド）の数。
pub(crate) fn logical_processors() -> u32 {
    // SAFETY: 引数は値だけ。
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(start: Instant, millis: u64, cpu_millis: u64) -> Reading {
        Reading {
            at: start + Duration::from_millis(millis),
            cpu: cpu_millis * 10_000,
        }
    }

    #[test]
    fn whole_pc_is_100_percent() {
        let start = Instant::now();
        let threads = u64::from(logical_processors());
        let from = reading(start, 0, 5000);
        assert_eq!(percent(from, reading(start, 1000, 5000)), 0.0);
        let half = reading(start, 1000, 5000 + 500 * threads);
        assert_eq!(percent(from, half), 50.0);
        // 読む間のずれで、100%を超えない。
        let over = reading(start, 1000, 5000 + 1100 * threads);
        assert_eq!(percent(from, over), 100.0);
    }

    #[test]
    fn compares_only_with_recent_readings() {
        let start = Instant::now();
        let last = |percent| Sample {
            reading: reading(start, 0, 0),
            percent,
        };
        // 短すぎる間隔では、直前の値を使う。それもなければ読み直す。
        let kept = advance(&last(Some(12.5)), reading(start, 100, 100)).unwrap();
        assert_eq!(kept.percent, Some(12.5));
        assert_eq!(kept.reading.at, start);
        assert!(advance(&last(None), reading(start, 100, 100)).is_none());
        let next = advance(&last(Some(12.5)), reading(start, 2000, 0)).unwrap();
        assert_eq!(next.percent, Some(0.0));
        assert!(advance(&last(Some(12.5)), reading(start, 10_001, 0)).is_none());
    }

    #[tokio::test]
    async fn measures_this_process_and_skips_missing_ones() {
        let sampler = Sampler::default();
        let own = std::process::id();
        let usages = sampler.measure(&[own, u32::MAX - 3]).await;
        assert!(usages[&own].cpu_percent.is_some());
        assert!(usages[&own].memory_bytes.unwrap() > 1024 * 1024);
        assert!(!usages.contains_key(&(u32::MAX - 3)));
        let started = Instant::now();
        assert!(sampler.measure(&[own]).await[&own].cpu_percent.is_some());
        assert!(started.elapsed() < MIN_INTERVAL, "2回目は待たない");
    }
}
