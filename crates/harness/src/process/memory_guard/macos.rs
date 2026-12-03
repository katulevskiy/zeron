use std::sync::OnceLock;

use super::unix;
use super::{HostMemory, Proc, Table};
use crate::process::registry::LiveAgent;

pub(super) use unix::{process_name, table};

pub(super) const RAM_SIGNALS: bool = false;

fn sysctl<T: Copy>(name: &std::ffi::CStr) -> Option<T> {
    let mut value: T = unsafe { std::mem::zeroed() };
    let mut size = std::mem::size_of::<T>();
    let read = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&mut value as *mut T).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (read == 0 && size == std::mem::size_of::<T>()).then_some(value)
}

unsafe extern "C" {
    fn mach_host_self() -> libc::mach_port_t;
}

fn host_port() -> libc::mach_port_t {
    static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
    *HOST.get_or_init(|| unsafe { mach_host_self() })
}

fn available() -> Option<u64> {
    unsafe {
        let mut stat: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let status = libc::host_statistics64(
            host_port(),
            libc::HOST_VM_INFO64,
            (&mut stat as *mut libc::vm_statistics64).cast(),
            &mut count,
        );
        if status != libc::KERN_SUCCESS {
            return None;
        }
        let page = libc::sysconf(libc::_SC_PAGESIZE);
        if page <= 0 {
            return None;
        }
        let pages = u64::from(stat.free_count)
            + u64::from(stat.inactive_count)
            + u64::from(stat.purgeable_count);
        Some(pages.saturating_mul(page as u64))
    }
}

pub(super) fn host() -> Option<HostMemory> {
    let total = sysctl::<u64>(c"hw.memsize")?;
    let swap = sysctl::<libc::xsw_usage>(c"vm.swapusage");
    let level = sysctl::<libc::c_int>(c"kern.memorystatus_vm_pressure_level");
    Some(HostMemory {
        total,
        available: available().unwrap_or(0).min(total),
        swap_total: swap.map(|swap| swap.xsu_total).unwrap_or(0),
        swap_used: swap.map(|swap| swap.xsu_used).unwrap_or(0),
        psi_full_avg10: None,
        pressure_level: level.and_then(|level| u32::try_from(level).ok()),
    })
}

pub(super) fn process_bytes(proc: &Proc) -> u64 {
    unsafe {
        let mut info: libc::rusage_info_v4 = std::mem::zeroed();
        let done = libc::proc_pid_rusage(
            proc.pid,
            libc::RUSAGE_INFO_V4,
            (&mut info as *mut libc::rusage_info_v4).cast(),
        );
        if done == 0 { info.ri_phys_footprint } else { 0 }
    }
}

pub(super) fn agent_bytes(_agent: &LiveAgent, _tree_sum: u64) -> Option<u64> {
    None
}

pub(super) fn stop_subtree(
    _agent: &LiveAgent,
    table: &Table,
    members: &[i32],
) -> Result<(), String> {
    unix::terminate(table, members, || {})
}

pub(super) fn stop_whole(_agent: &LiveAgent, table: &Table, members: &[i32]) -> Result<(), String> {
    unix::terminate(table, members, || {})
}

pub(super) fn has_battery() -> bool {
    std::process::Command::new("/usr/bin/pmset")
        .args(["-g", "batt"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).contains("InternalBattery"))
        .unwrap_or(false)
}
