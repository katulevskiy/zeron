use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch};
use zeron_harness::process::memory_guard::{
    self as guard, Guard, GuardEvent, Mode, Pressure, Snapshot, Stopped,
};

use crate::doc_host::{DocHost, WeakDocHost};

const FILE: &str = "memory-guard.json";
const PUSH_EVERY_MS: u64 = 10_000;
const SAME_STOP: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    #[serde(default)]
    mode: Option<Mode>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub mode: Mode,
    pub locked: bool,
    pub snapshot: Option<Snapshot>,
}

pub struct MemoryGuard {
    guard: Guard,
    data_dir: PathBuf,
    locked: bool,
    status: watch::Sender<Status>,
    chats: Mutex<Option<(WeakDocHost, tokio::runtime::Handle)>>,
    posted: Mutex<VecDeque<((i32, i32, bool), Instant)>>,
}

static RUNNING: OnceLock<Arc<MemoryGuard>> = OnceLock::new();

pub fn parse_mode(word: &str) -> Option<Mode> {
    match word.trim().to_ascii_lowercase().as_str() {
        "off" | "0" => Some(Mode::Off),
        "warn" => Some(Mode::Warn),
        "auto" | "autostop" | "auto-stop" | "1" => Some(Mode::AutoStop),
        _ => None,
    }
}

fn env_mode() -> Option<Mode> {
    std::env::var(guard::MODE_ENV).ok().as_deref().and_then(parse_mode)
}

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

pub fn load(data_dir: &Path) -> Option<Mode> {
    zeron_harness::bounded_file::read(&path(data_dir), 64 * 1024)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Saved>(&bytes).ok())
        .and_then(|saved| saved.mode)
}

pub fn save(data_dir: &Path, mode: Mode) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let tmp = data_dir.join(format!(".{FILE}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(&Saved { mode: Some(mode) })?)?;
    std::fs::rename(&tmp, path(data_dir))
}

pub fn chosen_mode(env: Option<Mode>, saved: Option<Mode>) -> (Mode, bool) {
    match env {
        Some(mode) => (mode, true),
        None => (saved.unwrap_or_else(guard::default_mode), false),
    }
}

pub fn start(data_dir: &Path, doc_host: &DocHost) -> Arc<MemoryGuard> {
    let running = RUNNING.get_or_init(|| {
        let (mode, locked) = chosen_mode(env_mode(), load(data_dir));
        let guard = Guard::start(mode);
        let events = guard.subscribe();
        let running = Arc::new(MemoryGuard {
            status: watch::Sender::new(Status {
                mode,
                locked,
                snapshot: guard.latest(),
            }),
            guard,
            data_dir: data_dir.to_path_buf(),
            locked,
            chats: Mutex::new(None),
            posted: Mutex::new(VecDeque::new()),
        });
        tracing::info!(?mode, locked, "memory guard started");
        let forward = Arc::downgrade(&running);
        let spawned = std::thread::Builder::new()
            .name("zeron-memory-guard".into())
            .spawn(move || follow(forward, events));
        if let Err(err) = spawned {
            tracing::warn!(error = %err, "the memory guard's events aren't followed");
        }
        running
    });
    running.attach(doc_host);
    running.clone()
}

pub fn running() -> Option<Arc<MemoryGuard>> {
    RUNNING.get().cloned()
}

fn follow(guard: std::sync::Weak<MemoryGuard>, mut events: broadcast::Receiver<GuardEvent>) {
    let mut pushed: Option<(Pressure, u64)> = None;
    loop {
        let event = match events.blocking_recv() {
            Ok(event) => event,
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => return,
        };
        let Some(guard) = guard.upgrade() else {
            return;
        };
        match event {
            GuardEvent::Snapshot(snapshot) => {
                if due(pushed, &snapshot) {
                    pushed = Some((snapshot.pressure, snapshot.at_ms));
                    guard.status.send_modify(|status| {
                        status.mode = snapshot.mode;
                        status.snapshot = Some(snapshot);
                    });
                }
            }
            GuardEvent::Stopped(stopped) => guard.stopped(&stopped),
        }
    }
}

pub fn due(pushed: Option<(Pressure, u64)>, next: &Snapshot) -> bool {
    match pushed {
        None => true,
        Some((pressure, at_ms)) => {
            pressure != next.pressure || next.at_ms.saturating_sub(at_ms) >= PUSH_EVERY_MS
        }
    }
}

fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

pub fn notice(stopped: &Stopped) -> String {
    let name = stopped.target.name.trim().replace('`', "'");
    let name = if name.is_empty() { format!("pid {}", stopped.target.pid) } else { name };
    let size = gigabytes(stopped.target.bytes);
    let what = if stopped.whole_agent {
        format!("this agent (`{name}`, {size})")
    } else {
        format!("`{name}` ({size})")
    };
    let reason = stopped.reason.trim().trim_end_matches('.');
    let reason = match (reason.is_empty(), stopped.forced) {
        (false, _) => reason.to_owned(),
        (true, true) => "you asked to stop it".to_owned(),
        (true, false) => "the machine was out of memory".to_owned(),
    };
    format!("Memory guard stopped {what}: {reason}.")
}

impl MemoryGuard {
    fn attach(&self, doc_host: &DocHost) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            tracing::warn!("memory guard: no runtime, so stops won't be noted in chats");
            return;
        };
        *self.chats.lock().unwrap_or_else(PoisonError::into_inner) = Some((doc_host.downgrade(), runtime));
    }

    pub fn status(&self) -> Status {
        self.status.borrow().clone()
    }

    pub fn watch(&self) -> watch::Receiver<Status> {
        self.status.subscribe()
    }

    pub fn set_mode(&self, mode: Mode) -> Result<Status, String> {
        if self.locked {
            return Err(format!(
                "{} is set for this engine, so the memory guard's mode can't be changed here",
                guard::MODE_ENV
            ));
        }
        save(&self.data_dir, mode).map_err(|err| format!("couldn't save: {err}"))?;
        self.guard.set_mode(mode);
        tracing::info!(?mode, "memory guard mode changed");
        self.status.send_modify(|status| {
            status.mode = mode;
            if let Some(snapshot) = status.snapshot.as_mut() {
                snapshot.mode = mode;
            }
        });
        Ok(self.status())
    }

    pub fn force_stop(&self, agent_pid: i32, whole_agent: bool) -> Result<Stopped, String> {
        let stopped = self.guard.force_stop(agent_pid, whole_agent)?;
        self.stopped(&stopped);
        Ok(stopped)
    }

    fn first_time(&self, stopped: &Stopped) -> bool {
        let key = (stopped.agent_pid, stopped.target.pid, stopped.whole_agent);
        let mut posted = self.posted.lock().unwrap_or_else(PoisonError::into_inner);
        posted.retain(|(_, at)| at.elapsed() < SAME_STOP);
        if posted.iter().any(|(seen, _)| *seen == key) {
            return false;
        }
        posted.push_back((key, Instant::now()));
        true
    }

    fn stopped(&self, stopped: &Stopped) {
        if !self.first_time(stopped) {
            return;
        }
        tracing::warn!(
            agent = stopped.agent_pid,
            chat = ?stopped.chat_id,
            target = %stopped.target.name,
            bytes = stopped.target.bytes,
            whole_agent = stopped.whole_agent,
            forced = stopped.forced,
            reason = %stopped.reason,
            "memory guard stopped a process"
        );
        let Some(chat_id) = stopped.chat_id.clone() else {
            return;
        };
        let Some((doc_host, runtime)) = self.chats.lock().unwrap_or_else(PoisonError::into_inner).clone() else {
            return;
        };
        let id = format!("memory-guard-{}-{}", stopped.at_ms, stopped.target.pid);
        let text = notice(stopped);
        runtime.spawn(async move {
            let Some(doc_host) = doc_host.upgrade() else {
                return;
            };
            if let Err(err) = doc_host.post_notice(&chat_id, &id, &text) {
                tracing::warn!(chat = %chat_id, error = %err, "memory guard: the stop wasn't noted in the chat");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeron_harness::process::memory_guard::{HostMemory, ProcessUsage};

    fn snapshot(pressure: Pressure, at_ms: u64) -> Snapshot {
        Snapshot {
            at_ms,
            pressure,
            host: HostMemory {
                total: 64_000_000_000,
                available: 1_000_000_000,
                swap_total: 0,
                swap_used: 0,
                psi_full_avg10: None,
                pressure_level: None,
            },
            agents: Vec::new(),
            mode: Mode::Warn,
        }
    }

    fn stopped(whole_agent: bool, forced: bool, reason: &str) -> Stopped {
        Stopped {
            at_ms: 1,
            agent_pid: 10,
            chat_id: Some("c1".into()),
            target: ProcessUsage {
                pid: 11,
                name: "cargo test".into(),
                bytes: 14_200_000_000,
            },
            whole_agent,
            forced,
            reason: reason.into(),
        }
    }

    #[test]
    fn snapshots_go_out_on_a_new_level_or_every_ten_seconds() {
        assert!(due(None, &snapshot(Pressure::Normal, 0)));
        let pushed = Some((Pressure::Normal, 1_000));
        assert!(!due(pushed, &snapshot(Pressure::Normal, 5_000)));
        assert!(due(pushed, &snapshot(Pressure::Elevated, 3_000)));
        assert!(due(pushed, &snapshot(Pressure::Normal, 11_000)));
        assert!(!due(Some((Pressure::Critical, 1_000)), &snapshot(Pressure::Critical, 2_000)));
    }

    #[test]
    fn the_environment_wins_over_the_saved_mode() {
        assert_eq!(parse_mode("off"), Some(Mode::Off));
        assert_eq!(parse_mode(" Warn "), Some(Mode::Warn));
        assert_eq!(parse_mode("auto"), Some(Mode::AutoStop));
        assert_eq!(parse_mode("sometimes"), None);
        assert_eq!(chosen_mode(Some(Mode::Off), Some(Mode::AutoStop)), (Mode::Off, true));
        assert_eq!(chosen_mode(None, Some(Mode::AutoStop)), (Mode::AutoStop, false));
        assert_eq!(chosen_mode(None, None), (guard::default_mode(), false));
    }

    #[test]
    fn the_mode_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), None);
        save(dir.path(), Mode::Off).unwrap();
        assert_eq!(load(dir.path()), Some(Mode::Off));
        save(dir.path(), Mode::AutoStop).unwrap();
        assert_eq!(load(dir.path()), Some(Mode::AutoStop));
        std::fs::write(path(dir.path()), b"not json").unwrap();
        assert_eq!(load(dir.path()), None);
    }

    #[test]
    fn the_notice_names_what_was_stopped_and_why() {
        assert_eq!(
            notice(&stopped(false, false, "the machine was out of memory.")),
            "Memory guard stopped `cargo test` (14.2 GB): the machine was out of memory."
        );
        assert_eq!(
            notice(&stopped(true, true, "")),
            "Memory guard stopped this agent (`cargo test`, 14.2 GB): you asked to stop it."
        );
        let mut odd = stopped(false, false, "");
        odd.target.name = "`rm`".into();
        assert_eq!(notice(&odd), "Memory guard stopped `'rm'` (14.2 GB): the machine was out of memory.");
    }
}
