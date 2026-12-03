use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::JobObjects::{
    IsProcessInJob, JOBOBJECT_BASIC_PROCESS_ID_LIST, JobObjectBasicProcessIdList,
    QueryInformationJobObject,
};
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    MEMORY_PRIORITY_BELOW_NORMAL, MEMORY_PRIORITY_INFORMATION, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_TERMINATE, PROCESS_VM_READ,
    ProcessMemoryPriority, SetProcessInformation, TerminateProcess,
};

use super::{HostMemory, Proc, Table};
use crate::process::registry::LiveAgent;
use crate::windows_process::Job;

pub(super) const RAM_SIGNALS: bool = true;

pub(super) fn host() -> Option<HostMemory> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return None;
    }
    Some(host_from(
        status.ullTotalPhys,
        status.ullAvailPhys,
        status.ullTotalPageFile,
        status.ullAvailPageFile,
    ))
}

pub(super) fn host_from(
    total: u64,
    available: u64,
    commit_limit: u64,
    commit_free: u64,
) -> HostMemory {
    let charge = commit_limit.saturating_sub(commit_free);
    HostMemory {
        total,
        available,
        swap_total: commit_limit.saturating_sub(total),
        swap_used: charge.saturating_sub(total),
        psi_full_avg10: None,
        pressure_level: None,
    }
}

fn open(pid: i32, access: u32) -> Option<OwnedHandle> {
    let pid = u32::try_from(pid).ok().filter(|pid| *pid > 4)?;
    let handle = unsafe { OpenProcess(access, 0, pid) };
    (!handle.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(handle) })
}

pub(super) fn table() -> Vec<Proc> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
        return Vec::new();
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut procs = Vec::new();
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) } != 0;
    while more {
        let len = entry
            .szExeFile
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(entry.szExeFile.len());
        let exe = String::from_utf16_lossy(&entry.szExeFile[..len]);
        procs.push(Proc {
            pid: entry.th32ProcessID as i32,
            ppid: entry.th32ParentProcessID as i32,
            pgid: 0,
            start: None,
            name: Some(exe.strip_suffix(".exe").unwrap_or(&exe).to_owned()),
        });
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) } != 0;
    }
    procs
}

pub(super) fn process_name(proc: &Proc) -> String {
    proc.name
        .clone()
        .unwrap_or_else(|| format!("pid {}", proc.pid))
}

fn lower_memory_priority(handle: HANDLE) {
    let info = MEMORY_PRIORITY_INFORMATION {
        MemoryPriority: MEMORY_PRIORITY_BELOW_NORMAL,
    };
    unsafe {
        SetProcessInformation(
            handle,
            ProcessMemoryPriority,
            (&info as *const MEMORY_PRIORITY_INFORMATION).cast(),
            std::mem::size_of::<MEMORY_PRIORITY_INFORMATION>() as u32,
        )
    };
}

fn bytes_of(handle: HANDLE) -> u64 {
    let mut ex2 = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    if unsafe {
        GetProcessMemoryInfo(
            handle,
            (&mut ex2 as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
            ex2.cb,
        )
    } != 0
    {
        return ex2.PrivateWorkingSetSize as u64;
    }
    let mut basic = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    if unsafe { GetProcessMemoryInfo(handle, &mut basic, basic.cb) } != 0 {
        return basic.WorkingSetSize as u64;
    }
    0
}

pub(super) fn process_bytes(proc: &Proc) -> u64 {
    let base = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ;
    if let Some(handle) = open(proc.pid, base | PROCESS_SET_INFORMATION) {
        lower_memory_priority(handle.as_raw_handle());
        return bytes_of(handle.as_raw_handle());
    }
    open(proc.pid, base)
        .or_else(|| open(proc.pid, PROCESS_QUERY_LIMITED_INFORMATION))
        .map(|handle| bytes_of(handle.as_raw_handle()))
        .unwrap_or(0)
}

fn job_pids(job: &Job) -> Vec<i32> {
    let header = std::mem::offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList)
        / std::mem::size_of::<usize>();
    let mut capacity = 256usize;
    loop {
        let mut buffer = vec![0usize; header + capacity];
        let bytes = (buffer.len() * std::mem::size_of::<usize>()) as u32;
        let done = unsafe {
            QueryInformationJobObject(
                job.as_handle().as_raw_handle(),
                JobObjectBasicProcessIdList,
                buffer.as_mut_ptr().cast(),
                bytes,
                std::ptr::null_mut(),
            )
        };
        let list = unsafe {
            buffer
                .as_ptr()
                .cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>()
                .read()
        };
        let assigned = list.NumberOfAssignedProcesses as usize;
        if assigned > capacity && capacity < 65536 {
            capacity = assigned + 16;
            continue;
        }
        if done == 0 {
            return Vec::new();
        }
        let listed = (list.NumberOfProcessIdsInList as usize).min(capacity);
        return buffer[header..header + listed]
            .iter()
            .map(|pid| *pid as i32)
            .collect();
    }
}

fn in_job(handle: HANDLE, job: &Job) -> bool {
    let mut result = 0;
    let asked = unsafe { IsProcessInJob(handle, job.as_handle().as_raw_handle(), &mut result) };
    asked != 0 && result != 0
}

pub(super) fn agent_bytes(agent: &LiveAgent, _tree_sum: u64) -> Option<u64> {
    let job = agent.job.upgrade()?;
    let pids = job_pids(&job);
    if pids.is_empty() {
        return None;
    }
    Some(
        pids.into_iter()
            .map(|pid| {
                process_bytes(&Proc {
                    pid,
                    ppid: 0,
                    pgid: 0,
                    start: None,
                    name: None,
                })
            })
            .sum(),
    )
}

pub(super) fn stop_subtree(
    agent: &LiveAgent,
    _table: &Table,
    members: &[i32],
) -> Result<(), String> {
    let job = agent
        .job
        .upgrade()
        .ok_or_else(|| format!("agent {} has already exited", agent.pid))?;
    let engine = std::process::id() as i32;
    let mut stopped = 0;
    for pid in members {
        if *pid == engine || *pid == agent.pid {
            continue;
        }
        let Some(handle) = open(*pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION) else {
            continue;
        };
        if !in_job(handle.as_raw_handle(), &job) {
            continue;
        }
        if unsafe { TerminateProcess(handle.as_raw_handle(), 1) } != 0 {
            stopped += 1;
        }
    }
    if stopped == 0 {
        return Err("nothing left to stop".into());
    }
    Ok(())
}

pub(super) fn stop_whole(
    agent: &LiveAgent,
    _table: &Table,
    _members: &[i32],
) -> Result<(), String> {
    let job = agent
        .job
        .upgrade()
        .ok_or_else(|| format!("agent {} has already exited", agent.pid))?;
    job.terminate().map_err(|error| error.to_string())
}

pub(super) fn has_battery() -> bool {
    let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return false;
    }
    status.BatteryFlag != 128 && status.BatteryFlag != 255
}
