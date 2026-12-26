use super::{CodexQuotaSnapshot, QuotaCacheState, QuotaWindowInfo, SharedQuotaState};
use serde::Deserialize;
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter};

#[derive(Deserialize)]
pub(super) struct Limits {
    primary: Option<Window>,
    secondary: Option<Window>,
}

#[derive(Deserialize)]
struct Window {
    #[serde(alias = "usedPercent")]
    used_percent: f64,
    #[serde(alias = "windowDurationMins")]
    window_minutes: Option<i64>,
    #[serde(alias = "resetsAt")]
    resets_at: Option<i64>,
}

impl Limits {
    pub(super) fn snapshot(self, observed: i64, now: i64) -> Option<CodexQuotaSnapshot> {
        let mut five_hour = None;
        let mut weekly = None;
        for window in [self.primary, self.secondary].into_iter().flatten() {
            if !(0.0..=100.0).contains(&window.used_percent) {
                continue;
            }
            let resets_at_unix = window.resets_at.filter(|t| *t > 0);
            if resets_at_unix.is_some_and(|reset| reset <= now) {
                continue;
            }
            let info = QuotaWindowInfo {
                // 99.5% 已用仍有余量，不能提前触发消散。
                remaining_percent: 100 - window.used_percent.floor() as i64,
                resets_at_unix,
            };
            match window.window_minutes {
                Some(300) => five_hour = Some(info),
                Some(10080) => weekly = Some(info),
                _ => {}
            }
        }
        (five_hour.is_some() || weekly.is_some()).then_some(CodexQuotaSnapshot {
            ok: true,
            five_hour,
            weekly,
            updated_at_unix: observed,
            error: None,
        })
    }
}

impl QuotaCacheState {
    pub(super) fn record(&mut self, at: SystemTime, snap: CodexQuotaSnapshot) -> bool {
        if self.observed_at.is_some_and(|prev| prev >= at) {
            return false;
        }
        self.observed_at = Some(at);
        self.latest = Some(snap);
        true
    }

    pub(super) fn finish_query(
        &mut self,
        started: SystemTime,
        result: Result<CodexQuotaSnapshot, String>,
        now: i64,
    ) -> CodexQuotaSnapshot {
        // 接口可能卡住几十秒，不能让旧请求覆盖等待期间收到的新日志。
        if self.observed_at.is_some_and(|at| at >= started) {
            return self.latest.clone().expect("newer quota");
        }
        match result {
            Ok(snap) => {
                self.record(started, snap.clone());
                snap
            }
            Err(error) => {
                if let Some(prev) = self
                    .latest
                    .as_ref()
                    .filter(|p| p.ok && now - p.updated_at_unix < 180)
                {
                    return CodexQuotaSnapshot {
                        error: Some(error),
                        ..prev.clone()
                    };
                }
                let failed = CodexQuotaSnapshot {
                    ok: false,
                    five_hour: None,
                    weekly: None,
                    updated_at_unix: now,
                    error: Some(error),
                };
                self.latest = Some(failed.clone());
                failed
            }
        }
    }
}

pub(super) fn publish_session(
    app: &AppHandle,
    state: &SharedQuotaState,
    at: SystemTime,
    snap: CodexQuotaSnapshot,
) {
    if state.lock().expect("quota cache").record(at, snap.clone()) {
        if let Err(err) = app.emit("codex-quota", snap) {
            eprintln!("广播本机额度失败: {err}");
        }
    }
}

pub(super) const PROXY_KEYS: [&str; 6] = [
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
    "HTTP_PROXY",
    "http_proxy",
];

// 仅在查询失败且所有代理都指向同一个已拒绝连接的本机 HTTP 端口时，
// 允许这次额度查询的子进程直连。远程代理和超时均保持原设置。
pub(super) async fn refused_local_proxy() -> bool {
    let mut addresses = PROXY_KEYS
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .filter(|s| !s.is_empty());
    let Some(proxy) = addresses.next() else {
        return false;
    };
    if addresses.any(|v| v != proxy) {
        return false;
    }
    let Some(address) = proxy
        .trim_end_matches('/')
        .strip_prefix("http://")
        .and_then(|s| s.parse::<std::net::SocketAddr>().ok())
        .filter(|addr| addr.ip().is_loopback())
    else {
        return false;
    };
    matches!(
        tokio::time::timeout(Duration::from_secs(4), tokio::net::TcpStream::connect(address)).await,
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::ConnectionRefused
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(used: f64, now: i64) -> CodexQuotaSnapshot {
        serde_json::from_value::<Limits>(serde_json::json!({
            "primary":{"usedPercent":used, "windowDurationMins":300, "resetsAt":1500},
            "secondary":{"usedPercent":100, "windowDurationMins":10080, "resetsAt":9000}
        }))
        .unwrap()
        .snapshot(now, now)
        .unwrap()
    }

    #[test]
    fn expired_five_hour_never_hides_new_weekly_reading() {
        let snap = sample(100., 1500);
        assert!(snap.five_hour.is_none());
        assert_eq!(snap.weekly.unwrap().remaining_percent, 0);
    }

    #[test]
    fn late_api_and_timeout_do_not_overwrite_exhaustion() {
        let mut cache = QuotaCacheState::default();
        let at = |secs| SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
        assert!(cache.record(at(1001), sample(100., 1001)));
        assert!(!cache.record(at(998), sample(92., 998)));
        let stale = cache.finish_query(at(1000), Ok(sample(99., 1004)), 1004);
        assert_eq!(stale.five_hour.unwrap().remaining_percent, 0);
        let timeout = cache.finish_query(at(1005), Err("网络连接超时".into()), 1010);
        assert!(timeout.error.is_some());
        assert_eq!(timeout.five_hour.unwrap().remaining_percent, 0);
        assert!(cache.latest.as_ref().unwrap().error.is_none());
        assert!(cache.record(at(1011), sample(2., 1011)));
        assert_eq!(
            cache.latest.unwrap().five_hour.unwrap().remaining_percent,
            98
        );
    }
}
