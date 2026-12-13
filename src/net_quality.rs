//! 网络质量：每隔一段时间测一次到公共 DNS 的 TCP 连接延迟。
//!
//! 只做轻量探测（TCP 53 端口，1 秒超时），不发 ICMP、不需要管理员权限。
//! 结果放在原子变量里，界面直接读，不阻塞渲染。

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// 最近一次延迟（毫秒）。`u32::MAX` 表示失败。
static LATENCY_MS: AtomicU32 = AtomicU32::new(u32::MAX);
/// 最近一次成功的时间戳（秒，自进程启动），0 表示还没成功过。
static LAST_OK: AtomicU64 = AtomicU64::new(0);
/// 连续失败次数。
static FAILS: AtomicU32 = AtomicU32::new(0);

const PROBE_INTERVAL: Duration = Duration::from_secs(15);
const TIMEOUT: Duration = Duration::from_secs(1);
const TARGETS: [&str; 2] = ["223.5.5.5:53", "119.29.29.29:53"];

/// 启动后台探测线程。重复调用只会启动一次。
pub fn start() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::thread::Builder::new()
            .name("daozai-net-quality".into())
            .spawn(|| loop {
                let mut best: Option<u128> = None;
                for target in TARGETS {
                    let begun = Instant::now();
                    if std::net::TcpStream::connect_timeout(&target.parse().expect("固定地址"), TIMEOUT).is_ok() {
                        let elapsed = begun.elapsed().as_millis();
                        best = Some(best.map_or(elapsed, |current| current.min(elapsed)));
                    }
                }
                match best {
                    Some(ms) => {
                        LATENCY_MS.store(ms.min(u32::MAX as u128) as u32, Ordering::Relaxed);
                        LAST_OK.store(now_secs(), Ordering::Relaxed);
                        FAILS.store(0, Ordering::Relaxed);
                    }
                    None => {
                        LATENCY_MS.store(u32::MAX, Ordering::Relaxed);
                        FAILS.fetch_add(1, Ordering::Relaxed);
                    }
                }
                std::thread::sleep(PROBE_INTERVAL);
            })
            .ok();
    });
}

fn now_secs() -> u64 {
    use std::sync::OnceLock;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs()
}

/// 最近的延迟。`None` 表示还没测到（或最近一次失败）。
pub fn latency() -> Option<u32> {
    let ms = LATENCY_MS.load(Ordering::Relaxed);
    (ms != u32::MAX).then_some(ms)
}

/// 连续失败次数，用来判断是不是断网。
pub fn consecutive_failures() -> u32 {
    FAILS.load(Ordering::Relaxed)
}

/// 一行摘要，例如「网络 12 ms」或「网络不可达」。
pub fn summary() -> String {
    match latency() {
        Some(ms) if ms < 80 => format!("网络 {ms} ms"),
        Some(ms) if ms < 300 => format!("网络 {ms} ms · 偏慢"),
        Some(ms) => format!("网络 {ms} ms · 很慢"),
        None if consecutive_failures() > 0 => "网络不可达".to_string(),
        None => "网络检测中".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_reports_state_without_panicking() {
        LATENCY_MS.store(12, Ordering::Relaxed);
        assert_eq!(summary(), "网络 12 ms");
        LATENCY_MS.store(150, Ordering::Relaxed);
        assert!(summary().contains("偏慢"));
        LATENCY_MS.store(u32::MAX, Ordering::Relaxed);
        FAILS.store(2, Ordering::Relaxed);
        assert_eq!(summary(), "网络不可达");
    }
}
