use std::path::{Path, PathBuf};

use super::unix;
use super::{HostMemory, Proc, Table};
use crate::process::registry::LiveAgent;

pub(super) use unix::{process_name, table};

pub(super) const RAM_SIGNALS: bool = true;

const CGROUP_ROOT: &str = "/sys/fs/cgroup";

pub(super) fn host() -> Option<HostMemory> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    let psi = std::fs::read_to_string("/proc/pressure/memory").ok();
    parse_host(&meminfo, psi.as_deref())
}

pub(super) fn parse_host(meminfo: &str, psi: Option<&str>) -> Option<HostMemory> {
    let total = kb_field(meminfo, "MemTotal:")?;
    let available = kb_field(meminfo, "MemAvailable:")
        .or_else(|| Some(kb_field(meminfo, "MemFree:")? + kb_field(meminfo, "Cached:")?))?;
    let swap_total = kb_field(meminfo, "SwapTotal:").unwrap_or(0);
    let swap_free = kb_field(meminfo, "SwapFree:").unwrap_or(swap_total);
    Some(HostMemory {
        total,
        available,
        swap_total,
        swap_used: swap_total.saturating_sub(swap_free),
        psi_full_avg10: psi.and_then(psi_full_avg10),
        pressure_level: None,
    })
}

fn kb_field(text: &str, name: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let kb = line.strip_prefix(name)?.trim();
        let kb = kb.strip_suffix("kB").unwrap_or(kb).trim();
        kb.parse::<u64>().ok().map(|kb| kb * 1024)
    })
}

pub(super) fn psi_full_avg10(text: &str) -> Option<f32> {
    let line = text.lines().find(|line| line.starts_with("full "))?;
    line.split_whitespace()
        .find_map(|field| field.strip_prefix("avg10="))
        .and_then(|value| value.parse().ok())
}

pub(super) fn process_bytes(proc: &Proc) -> u64 {
    std::fs::read_to_string(format!("/proc/{}/status", proc.pid))
        .ok()
        .map(|status| resident_and_swapped(&status))
        .unwrap_or(0)
}

pub(super) fn resident_and_swapped(status: &str) -> u64 {
    kb_field(status, "VmRSS:").unwrap_or(0) + kb_field(status, "VmSwap:").unwrap_or(0)
}

fn scope_dir(agent: &LiveAgent) -> Option<PathBuf> {
    let unit = crate::process::scope::units().remove(&agent.pid)?;
    let cgroup = std::fs::read_to_string(format!("/proc/{}/cgroup", agent.pid)).ok()?;
    let path = cgroup.lines().find_map(|line| line.strip_prefix("0::"))?;
    if !path.ends_with(&format!("/{unit}")) {
        return None;
    }
    Some(Path::new(CGROUP_ROOT).join(path.trim_start_matches('/')))
}

pub(super) fn agent_bytes(agent: &LiveAgent, _tree_sum: u64) -> Option<u64> {
    let dir = scope_dir(agent)?;
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    let current = read("memory.current")?.trim().parse::<u64>().ok()?;
    let stat = read("memory.stat").unwrap_or_default();
    let swap = read("memory.swap.current")
        .and_then(|text| text.trim().parse::<u64>().ok())
        .unwrap_or(0);
    Some(scope_working_set(current, &stat, swap))
}

pub(super) fn scope_working_set(current: u64, stat: &str, swap: u64) -> u64 {
    let inactive_file = stat
        .lines()
        .find_map(|line| line.strip_prefix("inactive_file "))
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(0);
    current.saturating_sub(inactive_file) + swap
}

pub(super) fn stop_subtree(
    _agent: &LiveAgent,
    table: &Table,
    members: &[i32],
) -> Result<(), String> {
    unix::terminate(table, members, || {})
}

pub(super) fn stop_whole(agent: &LiveAgent, table: &Table, members: &[i32]) -> Result<(), String> {
    let scope = scope_dir(agent);
    unix::terminate(table, members, move || {
        if let Some(dir) = scope
            && dir.is_dir()
        {
            let _ = std::fs::write(dir.join("cgroup.kill"), "1");
        }
    })
}

pub(super) fn has_battery() -> bool {
    let Ok(supplies) = std::fs::read_dir("/sys/class/power_supply") else {
        return false;
    };
    supplies.flatten().any(|supply| {
        let read = |name: &str| {
            std::fs::read_to_string(supply.path().join(name))
                .map(|text| text.trim().to_owned())
                .unwrap_or_default()
        };
        read("type") == "Battery" && read("scope") != "Device"
    })
}
