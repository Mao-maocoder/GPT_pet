use super::{
    codex_quota, quota, CodexQuotaSnapshot, SharedCodexActivity, SharedQuotaLock, SharedQuotaState,
};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use sysinfo::{ProcessesToUpdate, System};
use tauri::{AppHandle, Emitter};

// Windows 上，仍被 Codex 打开的日志会增长，但修改时间可能一直不变。
const PAGE: u64 = 64 * 1024;
const SILENCE_HARD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const PROCESS_CHECK_SILENCE: Duration = Duration::from_secs(6);

#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: String,
    timestamp: String,
    payload: Option<Payload>,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(rename = "type")]
    kind: Option<String>,
    turn_id: Option<String>,
    rate_limits: Option<serde_json::Value>,
}

#[derive(Default)]
struct SessionTracker {
    len: u64,
    offset: u64,
    running: bool,
    turn: Option<String>,
    #[cfg(windows)]
    started: Option<SystemTime>,
    updated: Option<SystemTime>,
    pending_quota: Option<(SystemTime, CodexQuotaSnapshot)>,
}

impl SessionTracker {
    fn silence(&self, now: SystemTime) -> Duration {
        self.updated
            .map(|t| now.duration_since(t).unwrap_or_default())
            .unwrap_or(Duration::MAX)
    }

    // 从末尾向前查找最近一次开始/结束。首次打开时可跨越大段图片和工具输出，
    // 后续只读取新追加的部分。未写完的最后一行留给下次轮询。
    fn read_changes(
        &mut self,
        mut file: impl Read + Seek,
        len: u64,
        now: SystemTime,
    ) -> std::io::Result<()> {
        if len < self.len {
            *self = Self::default();
        }
        let mut end = len;
        let mut complete = None;
        let mut updated = None;
        let mut boundary_found = false;
        let mut quota = None;
        let mut line_end = len;
        let mut block = vec![0; PAGE as usize];
        'pages: while end > self.offset {
            let start = end.saturating_sub(PAGE).max(self.offset);
            file.seek(SeekFrom::Start(start))?;
            let mut right = (end - start) as usize;
            file.read_exact(&mut block[..right])?;
            while right > 0 {
                let nl = block[..right].iter().rposition(|&b| b == b'\n');
                if nl.is_none() && start > self.offset {
                    break;
                }
                let left = nl.map_or(0, |i| i + 1);
                let line_start = start + left as u64;
                let stop = line_end;
                line_end = line_start.saturating_sub(1);
                right = left.saturating_sub(1);
                if complete.is_none() {
                    if nl.is_some() {
                        complete = Some(line_start);
                    }
                    continue;
                }
                // 超长记录跨页时只回读一次，避免反复复制整段附件。
                let mut long_line;
                let line = if stop > end {
                    file.seek(SeekFrom::Start(line_start))?;
                    long_line = vec![0; (stop - line_start) as usize];
                    file.read_exact(&mut long_line)?;
                    &long_line[..]
                } else {
                    &block[left..(stop - start) as usize]
                };
                let Ok(event) = serde_json::from_slice::<Event>(line) else {
                    continue;
                };
                let Ok(t) = time::OffsetDateTime::parse(
                    &event.timestamp,
                    &time::format_description::well_known::Rfc3339,
                ) else {
                    continue;
                };
                let at = SystemTime::from(t);
                if now.duration_since(at).unwrap_or_default() >= SILENCE_HARD_TIMEOUT {
                    if updated.is_none() {
                        self.running = false;
                    }
                    break 'pages;
                }
                updated.get_or_insert(at);
                if event.kind != "event_msg" {
                    continue;
                }
                let Some(payload) = event.payload else {
                    continue;
                };
                // 倒序时经常先遇到 task_complete 和空的 premium 记录。
                // 任务边界和最近一次有效 Codex 额度必须独立查找。
                if !boundary_found {
                    match payload.kind.as_deref() {
                        Some("task_started") => {
                            self.running = true;
                            self.turn = payload.turn_id;
                            #[cfg(windows)]
                            {
                                self.started = Some(at);
                            }
                            boundary_found = true;
                        }
                        Some(
                            "task_complete" | "turn_aborted" | "task_aborted" | "task_cancelled"
                            | "task_failed",
                        ) => {
                            self.running = false;
                            boundary_found = true;
                        }
                        _ => {}
                    }
                }
                if quota.is_none()
                    && payload.kind.as_deref() == Some("token_count")
                    && at <= now + Duration::from_secs(1)
                {
                    if let Some(limits) = payload
                        .rate_limits
                        .filter(|v| v["limit_id"] == "codex")
                        .and_then(|v| serde_json::from_value::<quota::Limits>(v).ok())
                    {
                        let now_unix = now
                            .duration_since(SystemTime::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs() as i64;
                        quota = limits
                            .snapshot(t.unix_timestamp(), now_unix)
                            .map(|snap| (at, snap));
                    }
                }
                if boundary_found && quota.is_some() {
                    break 'pages;
                }
            }
            end = start;
        }
        self.len = len;
        self.pending_quota = quota;
        if let Some(offset) = complete {
            self.offset = offset;
        }
        if updated.is_some() {
            self.updated = updated;
        }
        Ok(())
    }
}

fn resolve_sessions_dir() -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("CODEX_HOME") {
        let p = PathBuf::from(custom).join("sessions");
        if p.is_dir() {
            return Some(p);
        }
    }
    for key in ["USERPROFILE", "HOME"] {
        if let Some(home) = std::env::var_os(key) {
            let p = PathBuf::from(home).join(".codex").join("sessions");
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    None
}

fn collect_sessions(dir: &Path, depth: usize, out: &mut HashMap<PathBuf, u64>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() && !meta.is_symlink() {
            collect_sessions(&entry.path(), depth + 1, out);
        } else if meta.is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("jsonl"))
        {
            out.insert(entry.path(), meta.len());
        }
    }
}

fn refresh(dir: &Path, trackers: &mut HashMap<PathBuf, SessionTracker>, now: SystemTime) {
    let mut files = HashMap::new();
    collect_sessions(dir, 0, &mut files);
    trackers.retain(|path, _| files.contains_key(path));
    for (path, len) in files {
        let tracker = trackers.entry(path.clone()).or_default();
        if len == tracker.len {
            continue;
        }
        if let Err(err) = File::open(&path).and_then(|file| tracker.read_changes(file, len, now)) {
            eprintln!("读取 Codex 状态失败 {}: {err}", path.display());
        }
    }
}

fn has_any_codex_process(sys: &mut System) -> bool {
    sys.refresh_processes(ProcessesToUpdate::All, true);
    sys.processes().values().any(|p| {
        let n = p.name().to_string_lossy().to_ascii_lowercase();
        n == "codex.exe" || n == "codex"
    })
}

pub fn spawn_monitor(
    app: AppHandle,
    activity_flag: SharedCodexActivity,
    quota_state: SharedQuotaState,
    quota_lock: SharedQuotaLock,
) {
    tauri::async_runtime::spawn(async move {
        let mut trackers: HashMap<PathBuf, SessionTracker> = HashMap::new();
        let mut sys = System::new();
        let mut last_proc_check = Instant::now()
            .checked_sub(Duration::from_secs(10))
            .unwrap_or_else(Instant::now);
        let mut cached_proc_alive = false;

        let mut logs = HashSet::new();
        #[cfg(windows)]
        let mut reviews = super::desktop_reviews::Reviews::default();
        #[cfg(windows)]
        let review_root = super::desktop_reviews::root();
        let mut next_scan = Instant::now();
        let mut prev_active = false;
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let now = Instant::now();
            if now >= next_scan {
                next_scan = now + Duration::from_millis(650);
                let now_sys = SystemTime::now();

                if let Some(dir) = resolve_sessions_dir() {
                    refresh(&dir, &mut trackers, now_sys);
                    let newest = trackers
                        .values_mut()
                        .filter_map(|t| t.pending_quota.take())
                        .max_by_key(|(at, _)| *at);
                    if let Some((at, snap)) = newest {
                        quota::publish_session(&app, &quota_state, at, snap);
                    }
                } else {
                    trackers.clear();
                }

                let probe = trackers.values().any(|t| {
                    t.running
                        && (PROCESS_CHECK_SILENCE..SILENCE_HARD_TIMEOUT)
                            .contains(&t.silence(now_sys))
                });
                if probe && now.duration_since(last_proc_check) >= Duration::from_secs(4) {
                    cached_proc_alive = has_any_codex_process(&mut sys);
                    last_proc_check = now;
                }
                logs.clear();
                for (path, tracker) in &trackers {
                    let age = tracker.silence(now_sys);
                    if tracker.running
                        && (age < PROCESS_CHECK_SILENCE
                            || (age < SILENCE_HARD_TIMEOUT && cached_proc_alive))
                    {
                        logs.insert(
                            tracker
                                .turn
                                .clone()
                                .unwrap_or_else(|| path.to_string_lossy().into_owned()),
                        );
                    }
                }
                #[cfg(windows)]
                if let Some(root) = &review_root {
                    reviews.poll(root, now_sys);
                    // Only pair the dialog with the active turn in that same conversation.
                    let active = trackers
                        .iter()
                        .filter_map(|(path, tracker)| {
                            let turn = tracker.turn.as_deref()?;
                            if !logs.contains(turn) {
                                return None;
                            }
                            let stem = path.file_stem()?.to_str()?;
                            let thread = stem.get(stem.len().checked_sub(36)?..)?;
                            Some((thread, (turn, tracker.started?)))
                        })
                        .collect();
                    let pending = reviews.pending(&active);
                    activity_flag.lock().expect("Codex bridge").pending_reviews = pending;
                }
            }
            let change = activity_flag
                .lock()
                .expect("Codex bridge")
                .update(&logs, Instant::now());
            if let Some(snapshot) = change {
                let any_active = snapshot.count != 0;
                if let Err(err) = app.emit("codex-activity", snapshot) {
                    eprintln!("广播 Codex 状态失败: {err}");
                }
                // When Codex finishes a task, refresh GPT quota 2.5s later so any ≥5% drop is announced promptly!
                if prev_active && !any_active {
                    let app_c = app.clone();
                    let qs_c = quota_state.clone();
                    let ql_c = quota_lock.clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(2500)).await;
                        let _ = codex_quota::fetch_and_broadcast(&app_c, &qs_c, &ql_c).await;
                    });
                }
                prev_active = any_active;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn event(kind: &str) -> String {
        format!("{{\"timestamp\":\"2026-12-22T08:29:01.004Z\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"{kind}\"}}}}\n")
    }

    fn poll(t: &mut SessionTracker, text: &str) {
        let now = time::OffsetDateTime::parse(
            "2026-12-22T08:29:02Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap();
        t.read_changes(Cursor::new(text.as_bytes()), text.len() as u64, now.into())
            .unwrap();
    }

    #[test]
    fn exhausted_before_empty_premium_and_task_complete() {
        let mut t = SessionTracker::default();
        let line =
            |id: &str, used: f64| {
                serde_json::json!({
            "timestamp":"2026-12-22T08:29:01.555Z","type":"event_msg",
            "payload":{"type":"token_count","rate_limits":{
                "limit_id":id,
                "primary":{"used_percent":used,"window_minutes":300,"resets_at":1798271533},
                "secondary":{"used_percent":16,"window_minutes":10080,"resets_at":1798858333}
            }}
        }).to_string() + "\n"
            };
        let mut log = event("task_started") + &line("codex", 99.5);
        poll(&mut t, &log);
        assert_eq!(
            t.pending_quota
                .take()
                .unwrap()
                .1
                .five_hour
                .unwrap()
                .remaining_percent,
            1
        );
        log += &line("codex", 100.);
        log += &line("premium", 1.);
        log += &event("token_count").replace(
            r#""token_count""#,
            r#""token_count","rate_limits":{"limit_id":"premium","primary":null,"secondary":null}"#,
        );
        log += &line("codex", 50.).replace("event_msg", "response_item");
        log += &event("task_complete");
        for tracker in [&mut t, &mut SessionTracker::default()] {
            poll(tracker, &log);
            assert!(!tracker.running);
            let (_, snap) = tracker.pending_quota.take().unwrap();
            assert_eq!(snap.five_hour.unwrap().remaining_percent, 0);
            assert_eq!(snap.weekly.unwrap().remaining_percent, 84);
        }
    }

    #[test]
    fn old_thread_resumes_after_large_output() {
        let mut t = SessionTracker::default();
        let mut log = event("task_complete");
        poll(&mut t, &log);
        log += &event("task_started");
        log += &event(&"x".repeat(2_000_000));
        poll(&mut t, &log);
        assert!(t.running);
        let mut restart = SessionTracker::default();
        poll(&mut restart, &log);
        assert!(restart.running);
        log += &event("task_complete");
        poll(&mut t, &log);
        assert!(!t.running);
    }

    #[test]
    fn newest_boundary_wins_across_pages() {
        for size in [PAGE - 1, PAGE, PAGE + 1, PAGE * 3] {
            let huge = event(&"m".repeat(size as usize));
            let mut tracker = SessionTracker::default();
            let mut log = event("task_started") + &huge + &event("task_complete") + &huge;
            poll(&mut tracker, &log);
            assert!(!tracker.running);
            log += &event("task_started");
            log += huge.trim_end();
            poll(&mut tracker, &log);
            assert!(tracker.running);
            log.push('\n');
            log += &event("task_failed");
            poll(&mut tracker, &log);
            assert!(!tracker.running);
        }
    }

    #[test]
    fn handles_partial_line_and_truncation() {
        let mut t = SessionTracker::default();
        let mut log = event("task_started") + &event("turn_aborted");
        log.pop();
        poll(&mut t, &log);
        assert!(t.running);
        log.push('\n');
        poll(&mut t, &log);
        assert!(!t.running);
        poll(&mut t, &event("task_started"));
        assert!(t.running);
    }

    #[test]
    fn ignores_stale_and_embedded_events() {
        let mut t = SessionTracker::default();
        poll(&mut t, &event("task_started").replace("08:29", "07:29"));
        assert!(!t.running);
        poll(
            &mut t,
            &(event("task_complete")
                + &event("task_started").replace("event_msg", "response_item")),
        );
        assert!(!t.running);
    }

    #[test]
    #[ignore = "只在本机手动核对运行中的任务，仅读取事件状态"]
    fn check_live_session() {
        let mut sessions = HashMap::new();
        let now = SystemTime::now();
        refresh(&resolve_sessions_dir().unwrap(), &mut sessions, now);
        let active = sessions
            .values()
            .filter(|t| t.running && t.silence(now) < SILENCE_HARD_TIMEOUT)
            .count();
        println!("sessions={} active={active}", sessions.len());
        assert!(active > 0);
    }
}
