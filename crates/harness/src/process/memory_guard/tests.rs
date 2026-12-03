use super::*;

fn signals(available: f64, swap: Option<f64>, psi: Option<f64>) -> Signals {
    Signals {
        available: Some(available),
        swap,
        psi_full: psi,
        os_level: None,
    }
}

fn os(level: u32) -> Signals {
    Signals {
        os_level: Some(level),
        ..Signals::default()
    }
}

fn host(total: u64, available: u64, swap_total: u64, swap_used: u64) -> HostMemory {
    HostMemory {
        total,
        available,
        swap_total,
        swap_used,
        psi_full_avg10: None,
        pressure_level: None,
    }
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

#[test]
fn host_memory_becomes_ratios() {
    let mut memory = host(16 * GIB, 4 * GIB, 8 * GIB, 2 * GIB);
    memory.psi_full_avg10 = Some(12.5);
    let mapped = Signals::from_host(&memory, true);
    assert_eq!(mapped.available, Some(0.25));
    assert_eq!(mapped.swap, Some(0.25));
    assert_eq!(mapped.psi_full, Some(12.5));
    let no_swap = Signals::from_host(&host(16 * GIB, 4 * GIB, 0, 0), true);
    assert_eq!(no_swap.swap, None);
    memory.pressure_level = Some(4);
    let mac = Signals::from_host(&memory, false);
    assert_eq!(mac.available, None);
    assert_eq!(mac.swap, None);
    assert_eq!(mac.os_level, Some(4));
}

#[test]
fn elevated_needs_low_ram_swap_use_stalls_or_an_os_warning() {
    let elevated = |s: Signals| meets(Pressure::Elevated, &s, false);
    assert!(elevated(signals(0.09, None, None)));
    assert!(!elevated(signals(0.15, None, None)));
    assert!(!elevated(signals(0.15, Some(0.40), None)));
    assert!(elevated(signals(0.15, Some(0.60), None)));
    assert!(!elevated(signals(0.30, Some(0.90), None)));
    assert!(elevated(signals(0.50, None, Some(6.0))));
    assert!(!elevated(signals(0.50, None, Some(4.0))));
    assert!(elevated(os(2)));
    assert!(!elevated(os(1)));
    assert!(!elevated(Signals::default()));
}

#[test]
fn critical_needs_ram_and_swap_both_nearly_gone() {
    let critical = |s: Signals| meets(Pressure::Critical, &s, false);
    assert!(critical(signals(0.04, None, None)));
    assert!(!critical(signals(0.04, Some(0.50), None)));
    assert!(critical(signals(0.04, Some(0.90), None)));
    assert!(!critical(signals(0.07, Some(0.95), None)));
    assert!(critical(signals(0.50, None, Some(30.0))));
    assert!(!critical(signals(0.50, None, Some(20.0))));
    assert!(critical(os(4)));
    assert!(!critical(os(2)));
}

#[test]
fn pressure_rises_at_once_and_falls_only_after_a_calm_spell() {
    let t0 = Instant::now();
    let mut grader = Grader::new(t0);
    assert_eq!(
        grader.update(t0, &signals(0.5, None, None)),
        Pressure::Normal
    );
    assert_eq!(
        grader.update(t0 + secs(5), &signals(0.04, None, None)),
        Pressure::Critical
    );
    assert_eq!(
        grader.update(t0 + secs(7), &signals(0.08, None, None)),
        Pressure::Critical,
        "above the entry threshold but under twice it still counts"
    );
    assert_eq!(grader.held_for(t0 + secs(7)), secs(2));
    let calm = t0 + secs(10);
    assert_eq!(
        grader.update(calm, &signals(0.5, None, None)),
        Pressure::Critical
    );
    assert_eq!(
        grader.update(calm + secs(19), &signals(0.5, None, None)),
        Pressure::Critical
    );
    assert_eq!(
        grader.update(calm + EXIT_HOLD, &signals(0.5, None, None)),
        Pressure::Normal
    );
}

#[test]
fn a_calm_spell_must_be_unbroken() {
    let t0 = Instant::now();
    let mut grader = Grader::new(t0);
    grader.update(t0, &signals(0.5, None, Some(30.0)));
    assert_eq!(grader.level(), Pressure::Critical);
    grader.update(t0 + secs(2), &signals(0.5, None, Some(5.0)));
    grader.update(t0 + secs(12), &signals(0.5, None, Some(14.0)));
    grader.update(t0 + secs(14), &signals(0.5, None, Some(5.0)));
    assert_eq!(
        grader.update(t0 + secs(30), &signals(0.5, None, Some(5.0))),
        Pressure::Critical,
        "the calm restarted at 14 s"
    );
    assert_eq!(
        grader.update(t0 + secs(34), &signals(0.5, None, Some(5.0))),
        Pressure::Elevated,
        "psi 5 is still above half the elevated threshold"
    );
    assert_eq!(grader.held_for(t0 + secs(40)), secs(6));
}

#[test]
fn critical_steps_down_to_elevated_while_elevated_still_holds() {
    let t0 = Instant::now();
    let mut grader = Grader::new(t0);
    grader.update(t0, &signals(0.03, Some(0.9), None));
    assert_eq!(grader.level(), Pressure::Critical);
    grader.update(t0 + secs(2), &signals(0.15, Some(0.9), None));
    assert_eq!(
        grader.update(t0 + secs(22), &signals(0.15, Some(0.9), None)),
        Pressure::Elevated
    );
    assert_eq!(
        grader.update(t0 + secs(30), &signals(0.03, Some(0.9), None)),
        Pressure::Critical
    );
    assert_eq!(grader.held_for(t0 + secs(30)), Duration::ZERO);
}

#[test]
fn macos_levels_follow_the_kernel_with_a_hold() {
    let t0 = Instant::now();
    let mut grader = Grader::new(t0);
    assert_eq!(grader.update(t0, &os(4)), Pressure::Critical);
    assert_eq!(grader.update(t0 + secs(1), &os(1)), Pressure::Critical);
    assert_eq!(grader.update(t0 + secs(21), &os(1)), Pressure::Normal);
    assert_eq!(grader.update(t0 + secs(22), &os(2)), Pressure::Elevated);
}

fn critical_grader(t0: Instant) -> Grader {
    let mut grader = Grader::new(t0);
    grader.update(t0, &signals(0.01, None, None));
    grader
}

#[test]
fn auto_stop_waits_for_sustained_critical_pressure() {
    let t0 = Instant::now();
    let grader = critical_grader(t0);
    assert!(!auto_stop_due(Mode::AutoStop, &grader, None, t0 + secs(19)));
    assert!(auto_stop_due(Mode::AutoStop, &grader, None, t0 + SUSTAIN));
    assert!(!auto_stop_due(Mode::Warn, &grader, None, t0 + secs(600)));
    assert!(!auto_stop_due(Mode::Off, &grader, None, t0 + secs(600)));
    let mut elevated = Grader::new(t0);
    elevated.update(t0, &signals(0.08, None, None));
    assert_eq!(elevated.level(), Pressure::Elevated);
    assert!(!auto_stop_due(
        Mode::AutoStop,
        &elevated,
        None,
        t0 + secs(600)
    ));
}

#[test]
fn auto_stops_are_spaced_by_a_cooldown() {
    let t0 = Instant::now();
    let grader = critical_grader(t0);
    let now = t0 + secs(120);
    assert!(!auto_stop_due(
        Mode::AutoStop,
        &grader,
        Some(now - secs(30)),
        now
    ));
    assert!(!auto_stop_due(
        Mode::AutoStop,
        &grader,
        Some(now - secs(59)),
        now
    ));
    assert!(auto_stop_due(
        Mode::AutoStop,
        &grader,
        Some(now - COOLDOWN),
        now
    ));
}

fn agent(pid: i32, bytes: u64, own: u64, heaviest: Option<(i32, &str, u64)>) -> Measured {
    Measured {
        usage: AgentUsage {
            pid,
            chat_id: Some(format!("chat-{pid}")),
            program: "claude".into(),
            bytes,
            heaviest: heaviest.map(|(pid, name, bytes)| ProcessUsage {
                pid,
                name: name.into(),
                bytes,
            }),
        },
        own,
        heaviest_start: Some(2),
    }
}

#[test]
fn the_build_is_stopped_rather_than_the_agent() {
    let agents = [agent(10, 9 * GIB, 600 * MIB, Some((11, "cargo", 8 * GIB)))];
    let plan = choose(&agents, 64 * GIB).unwrap();
    assert_eq!(
        plan,
        Plan {
            agent_pid: 10,
            whole_agent: false,
            target: ProcessUsage {
                pid: 11,
                name: "cargo".into(),
                bytes: 8 * GIB
            }
        }
    );
}

#[test]
fn the_agent_is_stopped_when_it_is_the_hog_itself() {
    let agents = [agent(10, 9 * GIB, 8 * GIB, Some((11, "node", 300 * MIB)))];
    let plan = choose(&agents, 64 * GIB).unwrap();
    assert!(plan.whole_agent);
    assert_eq!(plan.target.pid, 10);
    assert_eq!(plan.target.name, "claude");
    assert_eq!(plan.target.bytes, 9 * GIB);
    let lone = [agent(10, 3 * GIB, 3 * GIB, None)];
    assert!(choose(&lone, 64 * GIB).unwrap().whole_agent);
}

#[test]
fn only_the_heaviest_agent_is_considered() {
    let agents = [
        agent(10, 3 * GIB, 100 * MIB, Some((11, "cargo", 2 * GIB))),
        agent(20, 12 * GIB, 300 * MIB, Some((21, "rustc", 11 * GIB))),
        agent(30, 5 * GIB, 100 * MIB, Some((31, "go", 4 * GIB))),
    ];
    let plan = choose(&agents, 64 * GIB).unwrap();
    assert_eq!((plan.agent_pid, plan.target.pid), (20, 21));
}

#[test]
fn a_small_agent_is_not_worth_stopping() {
    let agents = [agent(10, 1536 * MIB, 100 * MIB, Some((11, "cargo", GIB)))];
    assert_eq!(choose(&agents, 64 * GIB), None, "under 2 GiB and 15%");
    assert!(
        choose(&agents, 8 * GIB).is_some(),
        "15% of an 8 GiB machine"
    );
    assert_eq!(min_agent_bytes(64 * GIB), 2 * GIB);
    assert_eq!(min_agent_bytes(8 * GIB), (8.0 * GIB as f64 * 0.15) as u64);
    assert_eq!(choose(&[], 64 * GIB), None);
}

#[test]
fn nothing_is_stopped_when_no_process_holds_the_memory() {
    let agents = [agent(
        10,
        6 * GIB,
        100 * MIB,
        Some((11, "cargo", 150 * MIB)),
    )];
    assert_eq!(choose(&agents, 64 * GIB), None);
}

#[test]
fn a_forced_stop_can_name_either_target() {
    let measured = agent(10, 9 * GIB, 600 * MIB, Some((11, "cargo", 8 * GIB)));
    assert!(!target_of(&measured, false).unwrap().whole_agent);
    let whole = target_of(&measured, true).unwrap();
    assert!(whole.whole_agent);
    assert_eq!(whole.target.pid, 10);
}

fn proc(pid: i32, ppid: i32, name: &str) -> Proc {
    Proc {
        pid,
        ppid,
        pgid: pid,
        start: Some(pid as u64 * 7),
        name: Some(name.into()),
    }
}

fn live(pid: i32) -> LiveAgent {
    LiveAgent {
        pid,
        start: Some(pid as u64 * 7),
        program: "/home/me/.local/bin/claude".into(),
        pgid: pid,
        origin: Some("chat:abc".into()),
        #[cfg(windows)]
        job: std::sync::Weak::new(),
    }
}

fn fake_table() -> (Table, HashMap<i32, u64>) {
    let procs = vec![
        proc(1, 0, "init"),
        proc(100, 1, "zeron"),
        proc(200, 100, "claude"),
        proc(300, 200, "node"),
        proc(400, 200, "bash"),
        proc(410, 400, "cargo"),
        proc(420, 410, "rustc"),
        proc(421, 410, "rustc"),
        proc(430, 200, "python3"),
        proc(500, 1, "chrome"),
        proc(501, 100, "other-agent"),
    ];
    let bytes = HashMap::from([
        (1, 10 * MIB),
        (100, 200 * MIB),
        (200, 800 * MIB),
        (300, 1200 * MIB),
        (400, 5 * MIB),
        (410, 50 * MIB),
        (420, 1500 * MIB),
        (421, 1000 * MIB),
        (430, 0),
        (500, 10 * GIB),
        (501, 5 * GIB),
    ]);
    (Table::new(procs), bytes)
}

#[test]
fn the_heaviest_subtree_beats_the_heaviest_single_process() {
    let (table, bytes) = fake_table();
    let measured = measure_agent(
        &live(200),
        &table,
        &mut |proc| bytes[&proc.pid],
        &mut |proc| proc.name.clone().unwrap(),
        &mut |_, _| None,
    );
    let heaviest = measured.usage.heaviest.clone().unwrap();
    assert_eq!(heaviest.pid, 400);
    assert_eq!(heaviest.name, "cargo", "the shell is skipped for the name");
    assert_eq!(heaviest.bytes, (5 + 50 + 1500 + 1000) * MIB);
    assert_eq!(measured.heaviest_start, Some(400 * 7));
    assert_eq!(measured.own, 800 * MIB);
    assert_eq!(
        measured.usage.bytes,
        (800 + 1200 + 5 + 50 + 1500 + 1000) * MIB,
        "the engine, its other children and strangers are not counted"
    );
    assert_eq!(measured.usage.chat_id.as_deref(), Some("abc"));
    assert_eq!(measured.usage.program, "claude");
}

#[test]
fn the_scope_total_wins_over_the_tree_sum() {
    let (table, bytes) = fake_table();
    let measured = measure_agent(
        &live(200),
        &table,
        &mut |proc| bytes[&proc.pid],
        &mut |proc| proc.name.clone().unwrap(),
        &mut |_, tree| {
            assert_eq!(tree, 4555 * MIB);
            Some(2 * GIB)
        },
    );
    assert_eq!(measured.usage.bytes, 2 * GIB);
    assert_eq!(measured.usage.heaviest.unwrap().bytes, 2 * GIB);
}

#[test]
fn an_agent_without_children_has_no_heaviest() {
    let (table, bytes) = fake_table();
    let measured = measure_agent(
        &live(420),
        &table,
        &mut |proc| bytes[&proc.pid],
        &mut |proc| proc.name.clone().unwrap(),
        &mut |_, _| None,
    );
    assert_eq!(measured.usage.heaviest, None);
    assert_eq!(measured.usage.bytes, 1500 * MIB);
}

#[test]
fn an_agent_is_recognised_by_pid_and_start() {
    let (table, _) = fake_table();
    assert!(table.is_agent(&live(200)));
    let reused = LiveAgent {
        start: Some(1),
        ..live(200)
    };
    assert!(!table.is_agent(&reused));
    assert!(!table.is_agent(&live(999)));
}

#[test]
fn subtrees_survive_parent_cycles() {
    let table = Table::new(vec![
        proc(600, 601, "a"),
        proc(601, 600, "b"),
        proc(602, 601, "c"),
    ]);
    let mut tree = table.subtree(600);
    tree.sort();
    assert_eq!(tree, vec![600, 601, 602]);
}

#[test]
fn shells_and_launchers_are_skipped_when_naming() {
    assert!(is_wrapper("bash"));
    assert!(is_wrapper("/bin/sh"));
    assert!(is_wrapper("pwsh.exe"));
    assert!(is_wrapper("CMD.EXE"));
    assert!(!is_wrapper("cargo"));
    assert!(!is_wrapper("node"));
    let table = Table::new(vec![proc(1, 0, "sh"), proc(2, 1, "bash")]);
    let name = subtree_name(&table, &[1, 2], &mut |proc| proc.name.clone().unwrap());
    assert_eq!(name, "sh");
}

#[test]
fn the_reason_says_how_short_memory_was() {
    let mut memory = host(16 * GIB, GIB, 8 * GIB, 7 * GIB + 512 * MIB);
    memory.psi_full_avg10 = Some(41.7);
    assert_eq!(
        describe(&memory),
        "the machine was out of memory (1.0 GiB of 16.0 GiB free, swap 93% used, stalled on memory 42% of the time)"
    );
    let mut mac = host(24 * GIB, 300 * MIB, 0, 0);
    mac.pressure_level = Some(4);
    assert_eq!(
        describe(&mac),
        "the machine was out of memory (300 MiB of 24.0 GiB free, macOS reports critical memory pressure)"
    );
}

#[test]
fn modes_parse_and_serialize_for_the_ui() {
    assert_eq!(Mode::parse("off"), Some(Mode::Off));
    assert_eq!(Mode::parse(" Warn "), Some(Mode::Warn));
    assert_eq!(Mode::parse("auto"), Some(Mode::AutoStop));
    assert_eq!(Mode::parse("maybe"), None);
    assert_eq!(
        serde_json::to_string(&Mode::AutoStop).unwrap(),
        "\"autoStop\""
    );
    assert_eq!(
        serde_json::to_string(&Pressure::Critical).unwrap(),
        "\"critical\""
    );
    assert!(Pressure::Critical > Pressure::Elevated && Pressure::Elevated > Pressure::Normal);
    let snapshot = Snapshot {
        at_ms: 1,
        pressure: Pressure::Normal,
        host: host(1, 1, 0, 0),
        agents: Vec::new(),
        mode: Mode::Warn,
    };
    let json = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(json["atMs"], 1);
    assert_eq!(json["host"]["swapTotal"], 0);
    assert_eq!(json["host"]["psiFullAvg10"], serde_json::Value::Null);
}

#[test]
fn off_answers_none_and_samples_nothing() {
    let guard = Guard::start(Mode::Off);
    if env_mode().is_some() {
        return;
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(guard.latest(), None);
    assert_eq!(guard.mode(), Mode::Off);
}

#[test]
fn a_running_guard_publishes_snapshots_and_goes_quiet_when_off() {
    if env_mode().is_some() {
        return;
    }
    let guard = Guard::start(Mode::Warn);
    let mut events = guard.subscribe();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let snapshot = runtime.block_on(async {
        loop {
            match tokio::time::timeout(Duration::from_secs(10), events.recv()).await {
                Ok(Ok(GuardEvent::Snapshot(snapshot))) => break snapshot,
                Ok(Ok(_)) => continue,
                other => panic!("no snapshot: {other:?}"),
            }
        }
    });
    if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
        assert!(snapshot.host.total > 0);
        assert!(snapshot.host.available <= snapshot.host.total);
    }
    assert_eq!(snapshot.mode, Mode::Warn);
    assert!(guard.latest().is_some());
    guard.set_mode(Mode::Off);
    assert_eq!(guard.latest(), None);
}

#[cfg(target_os = "linux")]
#[test]
fn linux_host_memory_parses() {
    let meminfo = "MemTotal:       65536000 kB\nMemFree:  1000 kB\nMemAvailable:    3276800 kB\nSwapTotal:      8388608 kB\nSwapFree:       2097152 kB\n";
    let psi = "some avg10=12.00 avg60=3.10 avg300=1.00 total=1\nfull avg10=7.25 avg60=1.00 avg300=0.50 total=2\n";
    let memory = linux::parse_host(meminfo, Some(psi)).unwrap();
    assert_eq!(memory.total, 65536000 * 1024);
    assert_eq!(memory.available, 3276800 * 1024);
    assert_eq!(memory.swap_used, (8388608 - 2097152) * 1024);
    assert_eq!(memory.psi_full_avg10, Some(7.25));
    assert_eq!(
        linux::parse_host(meminfo, None).unwrap().psi_full_avg10,
        None
    );
    let status = "Name:\tcargo\nVmRSS:\t  2048 kB\nVmSwap:\t  1024 kB\n";
    assert_eq!(linux::resident_and_swapped(status), 3072 * 1024);
    let stat = "anon 100\nfile 900\ninactive_file 600\nactive_file 300\n";
    assert_eq!(linux::scope_working_set(1000, stat, 50), 450);
}

#[cfg(windows)]
#[test]
fn windows_commit_beyond_ram_counts_as_swap() {
    let memory = windows::host_from(16 * GIB, 2 * GIB, 24 * GIB, 4 * GIB);
    assert_eq!(memory.swap_total, 8 * GIB);
    assert_eq!(memory.swap_used, 4 * GIB);
    let calm = windows::host_from(16 * GIB, 10 * GIB, 24 * GIB, 18 * GIB);
    assert_eq!(calm.swap_used, 0);
}

const ROLE_ENV: &str = "ZERON_MEMORY_GUARD_TEST_ROLE";
const REAL_TEST: &str = "process::memory_guard::tests::a_real_agents_child_is_measured_and_stopped";
const HOG_BYTES: usize = 300 << 20;

fn helper(role: &str) -> std::process::Command {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", REAL_TEST, "--nocapture", "--test-threads=1"])
        .env(ROLE_ENV, role)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
}

fn play(role: &str) {
    match role {
        "agent" => {
            for _ in 0..2 {
                let mut hog = helper("hog").spawn().unwrap();
                let _ = hog.wait();
            }
            std::thread::sleep(Duration::from_secs(60));
        }
        "hog" => {
            let block = vec![1u8; HOG_BYTES];
            std::thread::sleep(Duration::from_secs(120));
            drop(block);
        }
        _ => std::thread::sleep(Duration::from_secs(60)),
    }
}

fn is_child(agent: i32, pid: i32) -> bool {
    Table::new(backend::table())
        .get(pid)
        .is_some_and(|proc| proc.ppid == agent)
}

async fn hog_seen(
    events: &mut tokio::sync::broadcast::Receiver<GuardEvent>,
    agent: i32,
    previous: Option<i32>,
) -> AgentUsage {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(GuardEvent::Snapshot(snapshot)) = events.recv().await
                && let Some(usage) = snapshot.agents.into_iter().find(|usage| usage.pid == agent)
                && usage.heaviest.as_ref().is_some_and(|heaviest| {
                    heaviest.bytes >= (HOG_BYTES as u64) * 4 / 5 && Some(heaviest.pid) != previous
                })
            {
                break usage;
            }
        }
    })
    .await
    .expect("the sampler never attributed the child's memory to its agent")
}

async fn gone(agent: i32, pid: i32) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while is_child(agent, pid) {
        assert!(Instant::now() < deadline, "pid {pid} survived its stop");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_real_agents_child_is_measured_and_stopped() {
    if let Ok(role) = std::env::var(ROLE_ENV) {
        play(&role);
        return;
    }
    if env_mode().is_some() {
        return;
    }
    let helper_command = helper("agent");
    let mut command = super::super::Command::new(helper_command.get_program());
    command
        .args(helper_command.get_args())
        .env(ROLE_ENV, "agent")
        .env(
            zeron_proto::ORIGIN_ENV,
            zeron_proto::chat_origin("guard-chat"),
        )
        .stdin(super::super::Stdio::null())
        .stdout(super::super::Stdio::null())
        .stderr(super::super::Stdio::null())
        .kill_on_drop(true);
    let mut agent = registry::spawn(&mut command).unwrap();
    let agent_pid = agent.id().unwrap() as i32;
    let mut stranger = helper("idle").spawn().unwrap();
    let stranger_pid = stranger.id() as i32;

    let guard = Guard::start(Mode::Warn);
    let mut events = guard.subscribe();
    let first = hog_seen(&mut events, agent_pid, None).await;
    let hog = first.heaviest.clone().unwrap();
    eprintln!("measured: {first:?}");
    assert!(is_child(agent_pid, hog.pid));
    assert_eq!(first.chat_id.as_deref(), Some("guard-chat"));
    assert!(first.bytes >= hog.bytes, "{first:?}");

    assert!(guard.force_stop(stranger_pid, false).is_err());
    assert!(guard.force_stop(std::process::id() as i32, true).is_err());
    let live = registry::live_agents()
        .into_iter()
        .find(|live| live.pid == agent_pid)
        .unwrap();
    let foreign = Plan {
        agent_pid,
        whole_agent: false,
        target: ProcessUsage {
            pid: stranger_pid,
            name: "stranger".into(),
            bytes: 0,
        },
    };
    assert!(stop_plan(&live, &foreign, None).is_err());
    assert!(
        stranger.try_wait().unwrap().is_none(),
        "a stranger was stopped"
    );

    let t0 = Instant::now();
    let mut grader = Grader::new(t0);
    grader.update(t0, &signals(0.01, None, None));
    let table = Table::new(backend::table());
    let sample = Sample {
        host: host(GIB, 10 * MIB, 0, 0),
        agents: measure_all(std::slice::from_ref(&live), &table),
    };
    let mut stops = guard.subscribe();
    guard.set_mode(Mode::AutoStop);
    tick(
        &guard.inner,
        Mode::AutoStop,
        &grader,
        t0 + secs(30),
        std::slice::from_ref(&live),
        sample,
    );
    guard.set_mode(Mode::Warn);
    let auto = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(GuardEvent::Stopped(stopped)) = stops.recv().await {
                break stopped;
            }
        }
    })
    .await
    .expect("critical pressure on a 1 GiB host stopped nothing");
    assert!(!auto.forced);
    assert!(!auto.whole_agent);
    assert_eq!(auto.target.pid, hog.pid);
    assert!(
        auto.reason.contains("10 MiB of 1.0 GiB free"),
        "{}",
        auto.reason
    );
    gone(agent_pid, hog.pid).await;
    assert!(
        agent.try_wait().unwrap().is_none(),
        "the agent was stopped too"
    );

    let second = hog_seen(&mut events, agent_pid, Some(hog.pid)).await;
    let hog = second.heaviest.clone().unwrap();
    let stopped = guard.force_stop(agent_pid, false).unwrap();
    assert!(!stopped.whole_agent);
    assert!(stopped.forced);
    assert_eq!(stopped.target.pid, hog.pid);
    assert_eq!(stopped.chat_id.as_deref(), Some("guard-chat"));
    gone(agent_pid, hog.pid).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        agent.try_wait().unwrap().is_none(),
        "the agent was stopped too"
    );
    assert!(
        registry::live_agents()
            .iter()
            .any(|live| live.pid == agent_pid)
    );

    let whole = guard.force_stop(agent_pid, true).unwrap();
    assert!(whole.whole_agent);
    assert_eq!(whole.target.pid, agent_pid);
    let status = tokio::time::timeout(Duration::from_secs(10), agent.wait())
        .await
        .expect("the whole agent survived its stop")
        .unwrap();
    assert!(!status.success());
    assert!(
        stranger.try_wait().unwrap().is_none(),
        "a stranger was stopped"
    );

    let _ = stranger.kill();
    let _ = stranger.wait();
}
