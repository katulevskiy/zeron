use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::registry::{self, LiveAgent};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as backend;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as backend;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as backend;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod unsupported;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
use unsupported as backend;

#[cfg(test)]
mod tests;

pub const MODE_ENV: &str = "ZERON_MEMORY_GUARD";

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;
const CALM_INTERVAL: Duration = Duration::from_secs(5);
const TENSE_INTERVAL: Duration = Duration::from_secs(2);
const EXIT_HOLD: Duration = Duration::from_secs(20);
const SUSTAIN: Duration = Duration::from_secs(20);
const COOLDOWN: Duration = Duration::from_secs(60);
#[cfg(unix)]
const KILL_GRACE: Duration = Duration::from_secs(5);
const MIN_AGENT_BYTES: u64 = 2 * GIB;
const MIN_AGENT_SHARE: f64 = 0.15;
const MIN_TARGET_BYTES: u64 = 256 * MIB;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pressure {
    Normal,
    Elevated,
    Critical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Off,
    #[default]
    Warn,
    AutoStop,
}

impl Mode {
    pub fn parse(text: &str) -> Option<Mode> {
        match text.trim().to_ascii_lowercase().as_str() {
            "off" | "0" | "false" | "no" => Some(Mode::Off),
            "warn" | "on" => Some(Mode::Warn),
            "auto" | "autostop" | "auto-stop" | "auto_stop" | "1" => Some(Mode::AutoStop),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostMemory {
    pub total: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub psi_full_avg10: Option<f32>,
    pub pressure_level: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessUsage {
    pub pid: i32,
    pub name: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentUsage {
    pub pid: i32,
    pub chat_id: Option<String>,
    pub program: String,
    pub bytes: u64,
    pub heaviest: Option<ProcessUsage>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub at_ms: u64,
    pub pressure: Pressure,
    pub host: HostMemory,
    pub agents: Vec<AgentUsage>,
    pub mode: Mode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stopped {
    pub at_ms: u64,
    pub agent_pid: i32,
    pub chat_id: Option<String>,
    pub target: ProcessUsage,
    pub whole_agent: bool,
    pub forced: bool,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub enum GuardEvent {
    Snapshot(Snapshot),
    Stopped(Stopped),
}

pub fn env_mode() -> Option<Mode> {
    std::env::var(MODE_ENV)
        .ok()
        .as_deref()
        .and_then(Mode::parse)
}

pub fn default_mode() -> Mode {
    env_mode().unwrap_or_else(|| {
        if backend::has_battery() {
            Mode::Warn
        } else {
            Mode::AutoStop
        }
    })
}

fn effective(mode: Mode) -> Mode {
    env_mode().unwrap_or(mode)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Signals {
    pub(crate) available: Option<f64>,
    pub(crate) swap: Option<f64>,
    pub(crate) psi_full: Option<f64>,
    pub(crate) os_level: Option<u32>,
}

impl Signals {
    pub(crate) fn from_host(host: &HostMemory, ram_signals: bool) -> Signals {
        let ratio = |part: u64, whole: u64| (whole > 0).then(|| part as f64 / whole as f64);
        Signals {
            available: ram_signals
                .then(|| ratio(host.available, host.total))
                .flatten(),
            swap: ram_signals
                .then(|| ratio(host.swap_used, host.swap_total))
                .flatten(),
            psi_full: host.psi_full_avg10.map(f64::from),
            os_level: host.pressure_level,
        }
    }
}

struct Limits {
    available_below: f64,
    swap_above: f64,
    swap_available_below: f64,
    psi_above: f64,
    os_level: u32,
}

const ELEVATED: Limits = Limits {
    available_below: 0.10,
    swap_above: 0.50,
    swap_available_below: 0.20,
    psi_above: 5.0,
    os_level: 2,
};

const CRITICAL: Limits = Limits {
    available_below: 0.05,
    swap_above: 0.80,
    swap_available_below: 0.05,
    psi_above: 25.0,
    os_level: 4,
};

pub(crate) fn meets(level: Pressure, signals: &Signals, relaxed: bool) -> bool {
    let limits = match level {
        Pressure::Normal => return true,
        Pressure::Elevated => &ELEVATED,
        Pressure::Critical => &CRITICAL,
    };
    let (low, high) = if relaxed { (2.0, 0.5) } else { (1.0, 1.0) };
    let short = |available: f64, below: f64| available < below * low;
    let psi = signals
        .psi_full
        .is_some_and(|psi| psi >= limits.psi_above * high);
    let os = signals.os_level.is_some_and(|os| os >= limits.os_level);
    let memory = signals.available.is_some_and(|available| {
        let swap_full = signals
            .swap
            .is_none_or(|swap| swap > limits.swap_above * high);
        match level {
            Pressure::Critical => short(available, limits.available_below) && swap_full,
            _ => {
                short(available, limits.available_below)
                    || (signals
                        .swap
                        .is_some_and(|swap| swap > limits.swap_above * high)
                        && short(available, limits.swap_available_below))
            }
        }
    });
    psi || os || memory
}

#[derive(Clone, Debug)]
pub(crate) struct Grader {
    level: Pressure,
    entered: Instant,
    calm_since: Option<Instant>,
}

impl Grader {
    pub(crate) fn new(now: Instant) -> Grader {
        Grader {
            level: Pressure::Normal,
            entered: now,
            calm_since: None,
        }
    }

    pub(crate) fn level(&self) -> Pressure {
        self.level
    }

    pub(crate) fn held_for(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.entered)
    }

    pub(crate) fn update(&mut self, now: Instant, signals: &Signals) -> Pressure {
        let raw = [Pressure::Critical, Pressure::Elevated]
            .into_iter()
            .find(|level| meets(*level, signals, false))
            .unwrap_or(Pressure::Normal);
        if raw > self.level {
            self.level = raw;
            self.entered = now;
            self.calm_since = None;
            return self.level;
        }
        if self.level == Pressure::Normal || meets(self.level, signals, true) {
            self.calm_since = None;
            return self.level;
        }
        let calm_since = *self.calm_since.get_or_insert(now);
        if now.saturating_duration_since(calm_since) >= EXIT_HOLD {
            let below = [Pressure::Elevated, Pressure::Normal]
                .into_iter()
                .filter(|level| *level < self.level)
                .find(|level| meets(*level, signals, true))
                .unwrap_or(Pressure::Normal);
            self.level = below;
            self.entered = now;
            self.calm_since = None;
        }
        self.level
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Measured {
    pub(crate) usage: AgentUsage,
    pub(crate) own: u64,
    pub(crate) heaviest_start: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) agent_pid: i32,
    pub(crate) whole_agent: bool,
    pub(crate) target: ProcessUsage,
}

pub(crate) fn auto_stop_due(
    mode: Mode,
    grader: &Grader,
    last_stop: Option<Instant>,
    now: Instant,
) -> bool {
    mode == Mode::AutoStop
        && grader.level() == Pressure::Critical
        && grader.held_for(now) >= SUSTAIN
        && last_stop.is_none_or(|last| now.saturating_duration_since(last) >= COOLDOWN)
}

pub(crate) fn min_agent_bytes(total: u64) -> u64 {
    MIN_AGENT_BYTES.min((total as f64 * MIN_AGENT_SHARE) as u64)
}

pub(crate) fn choose(agents: &[Measured], total: u64) -> Option<Plan> {
    let agent = agents.iter().max_by_key(|agent| agent.usage.bytes)?;
    if agent.usage.bytes < min_agent_bytes(total) {
        return None;
    }
    target_of(agent, false).filter(|plan| plan.target.bytes >= MIN_TARGET_BYTES)
}

pub(crate) fn target_of(agent: &Measured, whole_agent: bool) -> Option<Plan> {
    let whole = || Plan {
        agent_pid: agent.usage.pid,
        whole_agent: true,
        target: ProcessUsage {
            pid: agent.usage.pid,
            name: agent.usage.program.clone(),
            bytes: agent.usage.bytes,
        },
    };
    if whole_agent {
        return Some(whole());
    }
    match &agent.usage.heaviest {
        Some(heaviest) if heaviest.bytes >= agent.own => Some(Plan {
            agent_pid: agent.usage.pid,
            whole_agent: false,
            target: heaviest.clone(),
        }),
        _ => Some(whole()),
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB as f64)
    } else {
        format!("{} MiB", bytes / MIB)
    }
}

pub(crate) fn describe(host: &HostMemory) -> String {
    let mut details = vec![format!(
        "{} of {} free",
        format_bytes(host.available),
        format_bytes(host.total)
    )];
    if let Some(percent) = host
        .swap_used
        .saturating_mul(100)
        .checked_div(host.swap_total)
    {
        details.push(format!("swap {percent}% used"));
    }
    if let Some(psi) = host.psi_full_avg10.filter(|psi| *psi >= 1.0) {
        details.push(format!("stalled on memory {psi:.0}% of the time"));
    }
    match host.pressure_level {
        Some(4) => details.push("macOS reports critical memory pressure".into()),
        Some(2) => details.push("macOS reports memory pressure".into()),
        _ => {}
    }
    format!("the machine was out of memory ({})", details.join(", "))
}

pub(crate) const FORCED_REASON: &str = "stopped by hand from the memory warning";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Proc {
    pub(crate) pid: i32,
    pub(crate) ppid: i32,
    pub(crate) pgid: i32,
    pub(crate) start: Option<u64>,
    pub(crate) name: Option<String>,
}

pub(crate) struct Table {
    procs: Vec<Proc>,
    by_pid: HashMap<i32, usize>,
    children: HashMap<i32, Vec<usize>>,
}

impl Table {
    pub(crate) fn new(procs: Vec<Proc>) -> Table {
        let mut by_pid = HashMap::with_capacity(procs.len());
        let mut children: HashMap<i32, Vec<usize>> = HashMap::new();
        for (index, proc) in procs.iter().enumerate() {
            by_pid.insert(proc.pid, index);
            if proc.pid > 1 && proc.ppid != proc.pid {
                children.entry(proc.ppid).or_default().push(index);
            }
        }
        Table {
            procs,
            by_pid,
            children,
        }
    }

    pub(crate) fn get(&self, pid: i32) -> Option<&Proc> {
        self.by_pid.get(&pid).map(|index| &self.procs[*index])
    }

    pub(crate) fn children(&self, pid: i32) -> impl Iterator<Item = &Proc> {
        self.children
            .get(&pid)
            .into_iter()
            .flatten()
            .map(|index| &self.procs[*index])
    }

    pub(crate) fn subtree(&self, root: i32) -> Vec<i32> {
        let mut found = vec![root];
        let mut next = 0;
        while next < found.len() {
            let parent = found[next];
            next += 1;
            for child in self.children(parent) {
                if !found.contains(&child.pid) {
                    found.push(child.pid);
                }
            }
        }
        found
    }

    pub(crate) fn is_agent(&self, agent: &LiveAgent) -> bool {
        self.get(agent.pid).is_some_and(|proc| {
            proc.start.is_none() || agent.start.is_none() || proc.start == agent.start
        })
    }
}

const SHELLS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "fish",
    "ksh",
    "tcsh",
    "csh",
    "nu",
    "cmd",
    "powershell",
    "pwsh",
    "conhost",
    "env",
    "timeout",
    "nice",
    "nohup",
    "stdbuf",
    "time",
    "script",
];

pub(crate) fn is_wrapper(name: &str) -> bool {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let name = name
        .strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".EXE"))
        .unwrap_or(name);
    SHELLS.contains(&name.to_ascii_lowercase().as_str())
}

pub(crate) fn subtree_name(
    table: &Table,
    members: &[i32],
    name_of: &mut dyn FnMut(&Proc) -> String,
) -> String {
    let named: Vec<String> = members
        .iter()
        .filter_map(|pid| table.get(*pid))
        .map(&mut *name_of)
        .collect();
    named
        .iter()
        .find(|name| !is_wrapper(name))
        .or(named.first())
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn measure_agent(
    agent: &LiveAgent,
    table: &Table,
    bytes_of: &mut dyn FnMut(&Proc) -> u64,
    name_of: &mut dyn FnMut(&Proc) -> String,
    total_of: &mut dyn FnMut(&LiveAgent, u64) -> Option<u64>,
) -> Measured {
    let own = table.get(agent.pid).map(&mut *bytes_of).unwrap_or(0);
    let mut tree_sum = own;
    let mut heaviest: Option<(u64, i32, Option<u64>, Vec<i32>)> = None;
    let roots: Vec<(i32, Option<u64>)> = table
        .children(agent.pid)
        .map(|child| (child.pid, child.start))
        .collect();
    for (root, start) in roots {
        let members = table.subtree(root);
        let bytes: u64 = members
            .iter()
            .filter_map(|pid| table.get(*pid))
            .map(&mut *bytes_of)
            .sum();
        tree_sum += bytes;
        if heaviest.as_ref().is_none_or(|(best, ..)| bytes > *best) {
            heaviest = Some((bytes, root, start, members));
        }
    }
    let total = total_of(agent, tree_sum).unwrap_or(tree_sum);
    let heaviest_start = heaviest.as_ref().and_then(|(_, _, start, _)| *start);
    let heaviest = heaviest.map(|(bytes, root, _, members)| ProcessUsage {
        pid: root,
        name: subtree_name(table, &members, name_of),
        bytes: bytes.min(total),
    });
    Measured {
        usage: AgentUsage {
            pid: agent.pid,
            chat_id: agent.chat_id().map(str::to_owned),
            program: agent.name(),
            bytes: total,
            heaviest,
        },
        own,
        heaviest_start,
    }
}

pub(crate) struct Sample {
    pub(crate) host: HostMemory,
    pub(crate) agents: Vec<Measured>,
}

fn sample(agents: &[LiveAgent]) -> Option<Sample> {
    let host = backend::host()?;
    let measured = if agents.is_empty() {
        Vec::new()
    } else {
        let table = Table::new(backend::table());
        measure_all(agents, &table)
    };
    Some(Sample {
        host,
        agents: measured,
    })
}

fn measure_all(agents: &[LiveAgent], table: &Table) -> Vec<Measured> {
    let mut names: HashMap<i32, String> = HashMap::new();
    let mut bytes: HashMap<i32, u64> = HashMap::new();
    let mut measured: Vec<Measured> = agents
        .iter()
        .filter(|agent| table.is_agent(agent))
        .map(|agent| {
            measure_agent(
                agent,
                table,
                &mut |proc| {
                    *bytes
                        .entry(proc.pid)
                        .or_insert_with(|| backend::process_bytes(proc))
                },
                &mut |proc| {
                    names
                        .entry(proc.pid)
                        .or_insert_with(|| backend::process_name(proc))
                        .clone()
                },
                &mut |agent, tree_sum| backend::agent_bytes(agent, tree_sum),
            )
        })
        .collect();
    measured.sort_by_key(|agent| std::cmp::Reverse(agent.usage.bytes));
    measured
}

pub(crate) fn stop_plan(
    agent: &LiveAgent,
    plan: &Plan,
    target_start: Option<u64>,
) -> Result<(), String> {
    let table = Table::new(backend::table());
    if !table.is_agent(agent) {
        return Err(format!("agent {} has already exited", agent.pid));
    }
    let engine = std::process::id() as i32;
    if plan.whole_agent {
        if agent.pid == engine || agent.pid <= 1 {
            return Err("refusing to stop the engine itself".into());
        }
        let members = table.subtree(agent.pid);
        return backend::stop_whole(agent, &table, &members);
    }
    let Some(root) = table.get(plan.target.pid) else {
        return Err(format!("{} has already exited", plan.target.name));
    };
    if root.ppid != agent.pid
        || (target_start.is_some() && root.start.is_some() && root.start != target_start)
    {
        return Err(format!(
            "{} (pid {}) is no longer a child of agent {}",
            plan.target.name, plan.target.pid, agent.pid
        ));
    }
    let members: Vec<i32> = table
        .subtree(root.pid)
        .into_iter()
        .filter(|pid| *pid != engine && *pid != agent.pid && *pid > 1)
        .collect();
    backend::stop_subtree(agent, &table, &members)
}

struct Shared {
    mode: Mode,
    latest: Option<Snapshot>,
    last_auto_stop: Option<Instant>,
    shutdown: bool,
}

struct Inner {
    shared: Mutex<Shared>,
    wake: Condvar,
    events: tokio::sync::broadcast::Sender<GuardEvent>,
}

impl Inner {
    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

pub struct Guard {
    inner: Arc<Inner>,
}

impl Guard {
    pub fn start(mode: Mode) -> Guard {
        let (events, _) = tokio::sync::broadcast::channel(64);
        let inner = Arc::new(Inner {
            shared: Mutex::new(Shared {
                mode: effective(mode),
                latest: None,
                last_auto_stop: None,
                shutdown: false,
            }),
            wake: Condvar::new(),
            events,
        });
        let worker = inner.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("zeron-memory-guard".into())
            .spawn(move || run(worker))
        {
            tracing::warn!(%error, "no memory guard thread; memory is not watched");
        }
        Guard { inner }
    }

    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<GuardEvent> {
        self.inner.events.subscribe()
    }

    pub fn set_mode(&self, mode: Mode) {
        let mode = effective(mode);
        let mut shared = self.inner.lock();
        shared.mode = mode;
        if mode == Mode::Off {
            shared.latest = None;
        } else if let Some(latest) = shared.latest.as_mut() {
            latest.mode = mode;
        }
        drop(shared);
        self.inner.wake.notify_all();
    }

    pub fn mode(&self) -> Mode {
        self.inner.lock().mode
    }

    pub fn latest(&self) -> Option<Snapshot> {
        self.inner.lock().latest.clone()
    }

    pub fn force_stop(&self, agent_pid: i32, whole_agent: bool) -> Result<Stopped, String> {
        let agent = registry::live_agents()
            .into_iter()
            .find(|agent| agent.pid == agent_pid)
            .ok_or_else(|| format!("pid {agent_pid} is not a running agent of this engine"))?;
        let table = Table::new(backend::table());
        let measured = measure_all(std::slice::from_ref(&agent), &table)
            .into_iter()
            .next()
            .ok_or_else(|| format!("agent {agent_pid} has already exited"))?;
        let plan = if whole_agent {
            target_of(&measured, true)
        } else {
            measured.usage.heaviest.clone().map(|target| Plan {
                agent_pid,
                whole_agent: false,
                target,
            })
        }
        .ok_or_else(|| format!("agent {agent_pid} has no child processes to stop"))?;
        stop_plan(&agent, &plan, measured.heaviest_start)?;
        let stopped = stopped(&measured, plan, true, FORCED_REASON.to_owned());
        let _ = self.inner.events.send(GuardEvent::Stopped(stopped.clone()));
        Ok(stopped)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.inner.lock().shutdown = true;
        self.inner.wake.notify_all();
    }
}

fn stopped(measured: &Measured, plan: Plan, forced: bool, reason: String) -> Stopped {
    Stopped {
        at_ms: now_ms(),
        agent_pid: plan.agent_pid,
        chat_id: measured.usage.chat_id.clone(),
        target: plan.target,
        whole_agent: plan.whole_agent,
        forced,
        reason,
    }
}

fn run(inner: Arc<Inner>) {
    let mut grader = Grader::new(Instant::now());
    loop {
        let mode = {
            let mut shared = inner.lock();
            while shared.mode == Mode::Off && !shared.shutdown {
                grader = Grader::new(Instant::now());
                shared = inner
                    .wake
                    .wait(shared)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            if shared.shutdown {
                return;
            }
            shared.mode
        };
        let agents = registry::live_agents();
        let now = Instant::now();
        let interval = match sample(&agents) {
            Some(sample) => {
                let pressure =
                    grader.update(now, &Signals::from_host(&sample.host, backend::RAM_SIGNALS));
                tick(&inner, mode, &grader, now, &agents, sample);
                if pressure == Pressure::Normal {
                    CALM_INTERVAL
                } else {
                    TENSE_INTERVAL
                }
            }
            None => CALM_INTERVAL,
        };
        let shared = inner.lock();
        if shared.shutdown {
            return;
        }
        let _ = inner
            .wake
            .wait_timeout_while(shared, interval, |shared| {
                !shared.shutdown && shared.mode == mode
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

fn tick(
    inner: &Inner,
    mode: Mode,
    grader: &Grader,
    now: Instant,
    agents: &[LiveAgent],
    sample: Sample,
) {
    let snapshot = Snapshot {
        at_ms: now_ms(),
        pressure: grader.level(),
        host: sample.host.clone(),
        agents: sample
            .agents
            .iter()
            .map(|agent| agent.usage.clone())
            .collect(),
        mode,
    };
    let due = {
        let mut shared = inner.lock();
        if shared.mode != mode {
            return;
        }
        shared.latest = Some(snapshot.clone());
        auto_stop_due(mode, grader, shared.last_auto_stop, now)
    };
    let _ = inner.events.send(GuardEvent::Snapshot(snapshot));
    if !due {
        return;
    }
    let Some(plan) = choose(&sample.agents, sample.host.total) else {
        return;
    };
    let (Some(agent), Some(measured)) = (
        agents.iter().find(|agent| agent.pid == plan.agent_pid),
        sample
            .agents
            .iter()
            .find(|measured| measured.usage.pid == plan.agent_pid),
    ) else {
        return;
    };
    inner.lock().last_auto_stop = Some(now);
    match stop_plan(agent, &plan, measured.heaviest_start) {
        Ok(()) => {
            let reason = describe(&sample.host);
            tracing::warn!(
                agent = plan.agent_pid,
                target = plan.target.pid,
                name = %plan.target.name,
                bytes = plan.target.bytes,
                whole_agent = plan.whole_agent,
                %reason,
                "memory guard stopped an agent's processes"
            );
            let stopped = stopped(measured, plan, false, reason);
            let _ = inner.events.send(GuardEvent::Stopped(stopped));
        }
        Err(error) => {
            tracing::warn!(agent = plan.agent_pid, %error, "memory guard could not stop the heaviest agent");
        }
    }
}
