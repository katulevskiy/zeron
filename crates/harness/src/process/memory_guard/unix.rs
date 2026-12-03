use std::time::{Duration, Instant};

use super::{KILL_GRACE, Proc, Table};
use crate::process::{proc_table, still_same};

pub(super) fn table() -> Vec<Proc> {
    proc_table::read()
        .into_iter()
        .map(|entry| Proc {
            pid: entry.pid,
            ppid: entry.ppid,
            pgid: entry.pgid,
            start: entry.start,
            name: None,
        })
        .collect()
}

const COMM_LEN: usize = 15;

pub(super) fn process_name(proc: &Proc) -> String {
    let name = proc.name.clone().or_else(|| proc_table::name(proc.pid));
    match name {
        Some(name) if name.len() >= COMM_LEN => proc_table::exe(proc.pid)
            .and_then(|exe| {
                exe.file_name()
                    .map(|file| file.to_string_lossy().into_owned())
            })
            .filter(|file| file.starts_with(&name))
            .unwrap_or(name),
        Some(name) => name,
        None => format!("pid {}", proc.pid),
    }
}

pub(super) fn terminate(
    table: &Table,
    members: &[i32],
    after: impl FnOnce() + Send + 'static,
) -> Result<(), String> {
    let engine = std::process::id() as i32;
    let engine_group = unsafe { libc::getpgrp() };
    let targets: Vec<(i32, Option<u64>)> = members
        .iter()
        .filter(|pid| **pid > 1 && **pid != engine)
        .filter_map(|pid| table.get(*pid).map(|proc| (proc.pid, proc.start)))
        .collect();
    let groups: Vec<i32> = targets
        .iter()
        .filter_map(|(pid, _)| table.get(*pid))
        .filter(|proc| proc.pgid == proc.pid && proc.pgid > 1 && proc.pgid != engine_group)
        .map(|proc| proc.pgid)
        .collect();
    let mut signaled = 0;
    for (pid, start) in &targets {
        if still_same(*pid, *start) && unsafe { libc::kill(*pid, libc::SIGTERM) } == 0 {
            signaled += 1;
        }
    }
    for group in &groups {
        unsafe { libc::kill(-group, libc::SIGTERM) };
    }
    if signaled == 0 {
        return Err("nothing left to stop".into());
    }
    let spawned = std::thread::Builder::new()
        .name("zeron-memory-guard-kill".into())
        .spawn(move || {
            let alive = |(pid, start): &(i32, Option<u64>)| {
                still_same(*pid, *start) && !proc_table::zombie(*pid)
            };
            let group_alive = |group: &i32| unsafe { libc::kill(-group, 0) } == 0;
            let deadline = Instant::now() + KILL_GRACE;
            while Instant::now() < deadline
                && (targets.iter().any(alive) || groups.iter().any(group_alive))
            {
                std::thread::sleep(Duration::from_millis(100));
            }
            for target in &targets {
                if alive(target) {
                    unsafe { libc::kill(target.0, libc::SIGKILL) };
                }
            }
            for group in &groups {
                if group_alive(group) {
                    unsafe { libc::kill(-group, libc::SIGKILL) };
                }
            }
            after();
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "no thread to finish a memory guard stop; survivors keep running");
    }
    Ok(())
}
