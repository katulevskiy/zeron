use super::{HostMemory, Proc, Table};
use crate::process::registry::LiveAgent;

pub(super) const RAM_SIGNALS: bool = false;

pub(super) fn host() -> Option<HostMemory> {
    None
}

pub(super) fn table() -> Vec<Proc> {
    Vec::new()
}

pub(super) fn process_name(proc: &Proc) -> String {
    format!("pid {}", proc.pid)
}

pub(super) fn process_bytes(_proc: &Proc) -> u64 {
    0
}

pub(super) fn agent_bytes(_agent: &LiveAgent, _tree_sum: u64) -> Option<u64> {
    None
}

pub(super) fn stop_subtree(
    _agent: &LiveAgent,
    _table: &Table,
    _members: &[i32],
) -> Result<(), String> {
    Err("the memory guard can't stop processes on this platform".into())
}

pub(super) fn stop_whole(
    _agent: &LiveAgent,
    _table: &Table,
    _members: &[i32],
) -> Result<(), String> {
    Err("the memory guard can't stop processes on this platform".into())
}

pub(super) fn has_battery() -> bool {
    false
}
