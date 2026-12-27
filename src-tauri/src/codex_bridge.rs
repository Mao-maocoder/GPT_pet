use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

// 任务并行时的显示优先级。Done 只在所有任务结束时单独发出。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    #[default]
    Idle,
    Thinking,
    Defensive,
    Working,
    Waiting,
    Done,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct Snapshot {
    pub phase: Phase,
    pub count: usize,
    pub linked: bool,
    pub port_error: bool,
}

#[derive(Deserialize, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Prompt,
    Edit,
    Shell,
    After,
    Permission,
    Stop,
    Interrupt,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    event: Kind,
    turn: String,
    call: Option<String>,
}

impl Hook {
    pub fn valid(&self) -> bool {
        let id = |s: &str| {
            !s.is_empty()
                && s.len() <= 192
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.:".contains(&c))
        };
        id(&self.turn)
            && match self.event {
                Kind::Edit | Kind::Shell | Kind::After => self.call.as_deref().is_some_and(id),
                _ => self.call.is_none(),
            }
    }
}

struct Turn {
    updated: Instant,
    seen_log: bool,
    tools: HashMap<String, Phase>,
    // 短命令可能在异步 PreToolUse 到达之前就已结束。
    ended: HashMap<String, Instant>,
    hold: Option<(Phase, Instant)>,
}

impl Turn {
    fn phase(&self, now: Instant) -> Phase {
        if self.tools.values().any(|p| *p == Phase::Working) {
            Phase::Working
        } else if !self.tools.is_empty() {
            Phase::Defensive
        } else if let Some((phase, _)) = self.hold.filter(|(_, t)| *t > now) {
            phase
        } else {
            Phase::Thinking
        }
    }
}

#[derive(Default)]
pub struct Bridge {
    pub latest: Snapshot,
    pub port_error: bool,
    pub pending_reviews: HashSet<String>,
    linked: bool,
    active: HashMap<String, Turn>,
    closed: HashMap<String, Instant>,
    finished: bool,
}

impl Bridge {
    pub fn receive(&mut self, hook: Hook, now: Instant) {
        let Hook { event, turn, call } = hook;
        self.linked = true;
        // PermissionRequest 在自动审核前也会发送。兼容已安装插件，但它
        // 既不能证明弹框已经出现，也不能单独创建一个活动任务。
        if event == Kind::Permission || self.closed.contains_key(&turn) {
            return;
        }
        if matches!(event, Kind::Stop | Kind::Interrupt) {
            self.active.remove(&turn);
            self.closed.insert(turn, now);
            self.finished = event == Kind::Stop;
            return;
        }
        let task = self.active.entry(turn).or_insert_with(|| Turn {
            updated: now,
            seen_log: false,
            tools: HashMap::new(),
            ended: HashMap::new(),
            hold: None,
        });
        task.updated = now;
        match event {
            Kind::Prompt => {}
            Kind::Edit | Kind::Shell | Kind::After => {
                let Some(call) = call else { return };
                if task.ended.contains_key(&call) {
                    return;
                }
                if event == Kind::After {
                    task.tools.remove(&call);
                    task.ended.insert(call, now);
                } else {
                    let phase = if event == Kind::Edit {
                        Phase::Working
                    } else {
                        Phase::Defensive
                    };
                    task.tools.insert(call, phase);
                    task.hold = Some((phase, now + Duration::from_millis(1250)));
                }
            }
            Kind::Permission | Kind::Stop | Kind::Interrupt => unreachable!(),
        }
    }

    pub fn update(&mut self, logs: &HashSet<String>, now: Instant) -> Option<Snapshot> {
        self.closed
            .retain(|id, t| logs.contains(id) || now.duration_since(*t).as_secs() < 30);
        self.active.retain(|id, task| {
            task.seen_log |= logs.contains(id);
            task.ended
                .retain(|_, t| now.duration_since(*t).as_secs() < 10);
            let age = now.duration_since(task.updated).as_secs();
            if task.seen_log && !logs.contains(id) {
                return false;
            }
            age < 900
        });

        let mut count = logs
            .iter()
            .filter(|id| !self.closed.contains_key(*id) && !self.active.contains_key(*id))
            .count();
        let mut phase = if count > 0 {
            Phase::Defensive
        } else {
            Phase::Idle
        };
        count += self.active.len();
        for task in self.active.values() {
            phase = phase.max(task.phase(now));
        }
        if self
            .pending_reviews
            .iter()
            .any(|turn| logs.contains(turn) && !self.closed.contains_key(turn))
        {
            phase = Phase::Waiting;
        }
        if count == 0 && self.finished {
            phase = Phase::Done;
        }
        self.finished = false;
        let snapshot = Snapshot {
            count,
            phase,
            linked: self.linked,
            port_error: self.port_error,
        };
        if snapshot == self.latest {
            return None;
        }
        self.latest = snapshot.clone();
        Some(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Kind::*;

    fn send(state: &mut Bridge, now: Instant, turn: &str, event: Kind) {
        let call = matches!(event, Edit | Shell | After).then(|| "tool".to_owned());
        let hook = Hook {
            event,
            turn: turn.into(),
            call,
        };
        assert!(hook.valid());
        state.receive(hook, now);
    }

    #[test]
    fn parallel_tasks_and_log_fallback() {
        let now = Instant::now();
        let mut b = Bridge::default();
        let logs = HashSet::from(["a".into(), "b".into()]);
        assert_eq!(b.update(&logs, now).unwrap().phase, Phase::Defensive);
        send(&mut b, now, "a", Edit);
        let editing = b.update(&logs, now).unwrap();
        assert_eq!((editing.phase, editing.count), (Phase::Working, 2));
        send(&mut b, now, "b", Permission);
        send(&mut b, now, "b", Shell);
        assert!(b.update(&logs, now).is_none());
        b.pending_reviews.insert("b".into());
        assert_eq!(b.update(&logs, now).unwrap().phase, Phase::Waiting);
        send(&mut b, now, "b", After);
        assert!(b.update(&logs, now).is_none());
        b.pending_reviews.clear();
        assert_eq!(b.update(&logs, now).unwrap().phase, Phase::Working);
        send(&mut b, now, "a", Stop);
        let one = b.update(&logs, now).unwrap();
        assert_eq!((one.phase, one.count), (Phase::Defensive, 1));
        send(&mut b, now, "b", Interrupt);
        assert_eq!(b.update(&logs, now).unwrap().phase, Phase::Idle);
        send(&mut b, now, "a", Prompt);
        assert!(b.update(&logs, now).is_none());
    }

    #[test]
    fn permission_hook_never_implies_a_dialog() {
        let mut b = Bridge::default();
        let now = Instant::now();
        let logs = HashSet::new();
        send(&mut b, now, "t", Permission);
        assert_eq!(b.update(&logs, now).unwrap().count, 0);
        send(&mut b, now, "t", Shell);
        send(&mut b, now, "t", Permission);
        assert_eq!(
            b.update(&logs, now + Duration::from_secs(30))
                .unwrap()
                .phase,
            Phase::Defensive
        );
        send(&mut b, now, "t", After);
        send(&mut b, now, "t", Permission);
        assert_eq!(
            b.update(&logs, now + Duration::from_secs(31))
                .unwrap()
                .phase,
            Phase::Thinking
        );
    }

    #[test]
    fn desktop_review_does_not_need_a_hook_and_stops_on_interrupt() {
        let mut b = Bridge::default();
        let now = Instant::now();
        let logs = HashSet::from(["t".into()]);
        b.pending_reviews.insert("t".into());
        assert_eq!(b.update(&logs, now).unwrap().phase, Phase::Waiting);
        send(&mut b, now, "t", Interrupt);
        assert_eq!(b.update(&logs, now).unwrap().phase, Phase::Idle);
    }

    #[test]
    fn rapid_calls_hold_pose_and_finish_once() {
        let now = Instant::now();
        let mut b = Bridge::default();
        let logs = HashSet::new();
        send(&mut b, now, "a", Prompt);
        assert_eq!(b.update(&logs, now).unwrap().phase, Phase::Thinking);
        send(&mut b, now, "a", Shell);
        send(&mut b, now, "a", After);
        assert_eq!(b.update(&logs, now).unwrap().phase, Phase::Defensive);
        send(&mut b, now, "a", Shell);
        let later = now + Duration::from_secs(2);
        assert_eq!(b.update(&logs, later).unwrap().phase, Phase::Thinking);
        send(&mut b, later, "a", Stop);
        assert_eq!(b.update(&logs, later).unwrap().phase, Phase::Done);
        assert_eq!(b.update(&logs, later).unwrap().phase, Phase::Idle);
        send(&mut b, later, "a", Stop);
        assert!(b.update(&logs, later).is_none());
    }

    #[test]
    fn lost_stop_recovers_from_logs_or_timeout() {
        let mut b = Bridge::default();
        let now = Instant::now();
        send(&mut b, now, "one", Permission);
        send(&mut b, now, "two", Edit);
        assert_eq!(
            b.update(&HashSet::from(["one".into()]), now).unwrap().count,
            2
        );
        let logs = HashSet::new();
        assert_eq!(b.update(&logs, now).unwrap().count, 1);
        assert_eq!(
            b.update(&logs, now + Duration::from_secs(901))
                .unwrap()
                .count,
            0
        );
    }
}
