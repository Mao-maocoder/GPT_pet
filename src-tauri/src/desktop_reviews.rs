//! Codex Desktop writes the window reveal and the answer in different processes.
//! Correlate both events by desktop session, method and request id, never by time alone.
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

const REVEAL: &str = "info [electron-message-handler] [windows-review-request] reveal requested ";
const RESPONSE: &str = "info [host-app-server-manager] Sending server response ";
const MAX_AGE: Duration = Duration::from_secs(15 * 60);

struct Review {
    at: SystemTime,
    // A response is a tombstone in case the other process flushes its log later.
    conversation: Option<String>,
}

#[derive(Default)]
pub(super) struct Reviews {
    offsets: HashMap<PathBuf, u64>,
    events: HashMap<String, Review>,
}

fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.split_ascii_whitespace()
        .find_map(|word| word.strip_prefix(key))
}

impl Reviews {
    fn observe(&mut self, session: &str, line: &str) {
        let Some((timestamp, rest)) = line.split_once(' ') else {
            return;
        };
        let (fields, id, conversation) = if let Some(fields) = rest.strip_prefix(REVEAL) {
            if field(fields, "hostId=") != Some("local") {
                return;
            }
            let Some(thread) = field(fields, "conversationId=") else {
                return;
            };
            (fields, field(fields, "requestId="), Some(thread.to_owned()))
        } else if let Some(fields) = rest.strip_prefix(RESPONSE) {
            let fields = fields.split(" response=").next().unwrap_or_default();
            (fields, field(fields, "id="), None)
        } else {
            return;
        };
        let (Some(id), Some(method)) = (id, field(fields, "method=")) else {
            return;
        };
        if !matches!(
            method,
            "mcpServer/elicitation/request"
                | "item/commandExecution/requestApproval"
                | "item/fileChange/requestApproval"
                | "item/permissions/requestApproval"
        ) {
            return;
        }
        let Ok(t) = OffsetDateTime::parse(timestamp, &Rfc3339) else {
            return;
        };
        let at = SystemTime::from(t);
        let key = format!("{session}/{method}/{id}");
        if self
            .events
            .get(&key)
            .is_some_and(|prev| prev.at > at || (prev.at == at && prev.conversation.is_none()))
        {
            return;
        }
        self.events.insert(key, Review { at, conversation });
    }

    fn read_file(&mut self, path: &Path, session: &str) -> io::Result<()> {
        let mut file = File::open(path)?;
        let len = file.seek(SeekFrom::End(0))?;
        let offset = self
            .offsets
            .get(path)
            .copied()
            .filter(|n| *n <= len)
            .unwrap_or(0);
        if len == offset {
            return Ok(());
        }
        // Bound initial reads on restart, and retry partial lines on the next poll.
        let start = offset.max(len.saturating_sub(256 * 1024));
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.take(len - start).read_to_end(&mut bytes)?;
        let Some(last) = bytes.iter().rposition(|&c| c == b'\n') else {
            return Ok(());
        };
        for line in bytes[..last].split(|&c| c == b'\n') {
            if let Ok(text) = std::str::from_utf8(line) {
                self.observe(session, text);
            }
        }
        self.offsets
            .insert(path.to_owned(), start + last as u64 + 1);
        Ok(())
    }

    pub(super) fn poll(&mut self, root: &Path, now: SystemTime) {
        let date = OffsetDateTime::from(now).date();
        // A local midnight can fall on either side of the UTC log timestamps.
        for day in [date, date - time::Duration::DAY, date + time::Duration::DAY] {
            let dir = root.join(format!(
                "{:04}/{:02}/{:02}",
                day.year(),
                day.month() as u8,
                day.day()
            ));
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(session) = path
                    .file_name()
                    .and_then(|f| f.to_str())
                    .filter(|s| s.ends_with(".log"))
                    .and_then(|s| s.strip_prefix("codex-desktop-"))
                    .and_then(|s| s.get(..36))
                else {
                    continue;
                };
                if let Err(err) = self.read_file(&path, session) {
                    eprintln!("读取 Codex 审批状态失败: {err}");
                }
            }
        }
        self.events
            .retain(|_, e| now.duration_since(e.at).unwrap_or_default() < MAX_AGE);
    }

    pub(super) fn pending(&self, active: &HashMap<&str, (&str, SystemTime)>) -> HashSet<String> {
        self.events
            .values()
            .filter_map(|review| {
                let (turn, started) = active.get(review.conversation.as_deref()?)?;
                (review.at >= *started).then(|| turn.to_string())
            })
            .collect()
    }
}

#[cfg(windows)]
pub(super) fn root() -> Option<PathBuf> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    let store = local.join("Packages/OpenAI.Codex_2p2nqsd0c76g0/LocalCache/Local/Codex/Logs");
    Some(if store.is_dir() {
        store
    } else {
        local.join("Codex/Logs")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const OPEN: &str = "2026-12-26T08:47:25.833Z info [electron-message-handler] [windows-review-request] reveal requested conversationId=thread hostId=local method=mcpServer/elicitation/request requestId=448 wasMinimized=false";
    const REPLY: &str = "2026-12-26T08:47:31.298Z info [host-app-server-manager] Sending server response id=448 method=mcpServer/elicitation/request response={}";

    #[test]
    fn only_visible_local_approval_requests_count() {
        let mut r = Reviews::default();
        r.observe(
            "app",
            &OPEN.replace(
                "mcpServer/elicitation/request",
                "item/tool/requestUserInput",
            ),
        );
        r.observe("app", &OPEN.replace("hostId=local", "hostId=remote"));
        r.observe("app", &OPEN.replace("reveal requested", "auto review"));
        r.observe("app", &format!("user text {OPEN}"));
        assert!(r.events.is_empty());
        r.observe("app", OPEN);
        assert!(r
            .pending(&HashMap::from([("another", ("a", SystemTime::UNIX_EPOCH))]))
            .is_empty());
        let later = OffsetDateTime::parse("2026-12-26T08:48:00Z", &Rfc3339).unwrap();
        assert!(r
            .pending(&HashMap::from([("thread", ("b", later.into()))]))
            .is_empty());
    }

    #[test]
    fn responses_clear_only_the_matching_dialog_even_if_logs_arrive_out_of_order() {
        let mut r = Reviews::default();
        let active = HashMap::from([("thread", ("turn", SystemTime::UNIX_EPOCH))]);
        r.observe("app", OPEN);
        r.observe("other", REPLY);
        assert!(r.pending(&active).contains("turn"));
        r.observe("app", &OPEN.replace("448", "449"));
        r.observe("app", REPLY);
        assert!(r.pending(&active).contains("turn"));
        r.observe("app", &REPLY.replace("448", "449"));
        r.observe("app", OPEN);
        assert!(r.pending(&active).is_empty());
    }
}
