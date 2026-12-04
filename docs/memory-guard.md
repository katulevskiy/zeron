# Memory guard

The engine watches memory per agent and for the whole machine, warns when the
machine runs short, and as a last resort stops the heaviest thing an agent
started, so the engine, the app and the other chats survive. Code:
`crates/harness/src/process/memory_guard/` (`zeron_harness::process::memory_guard`),
shared policy in `mod.rs`, one backend per OS (`linux.rs`, `macos.rs`,
`windows.rs`, with `unix.rs` for the signal handling Linux and macOS share).

On Linux it sits on top of [agent scopes](agent-scopes.md): systemd-oomd
usually acts first and stops a whole scope; the guard is the backstop that
stops only the build when it can, and the one that names what it stopped.

## API

`Guard::start(mode)` starts one sampling thread. `subscribe()` gives a
broadcast of `GuardEvent::Snapshot` (every sample) and `GuardEvent::Stopped`
(every stop, automatic or forced). `latest()` is the last snapshot, `None` while
the mode is `Off`. `set_mode` takes effect at once. `force_stop(agent_pid,
whole_agent)` stops the agent's heaviest child subtree, or the whole agent, and
also broadcasts its `Stopped`, so a consumer that posts notices from the event
stream should not post again for the returned value.

Agents are the processes `registry::spawn` started and that are still the same
process (pid and start time): `registry::live_agents()`. The chat comes from the
agent's `ZERON_ORIGIN` (`chat:<id>`).

## Modes

- `Off`: the thread sleeps until the mode changes; nothing is read.
- `Warn`: snapshots only.
- `AutoStop`: snapshots, and stops as described below.

`default_mode()` is `Warn` on machines with a battery and `AutoStop` otherwise.
`ZERON_MEMORY_GUARD=off|warn|auto` overrides the default, `start` and every
`set_mode`.

## Sampling

Every 5 s while pressure is normal, every 2 s above it. With no live agents a
sample reads only the host counters. Otherwise it walks the process table once
(`/proc/*/stat` on Linux, `proc_listallpids` on macOS, one Toolhelp snapshot on
Windows), builds a parent index and measures only processes under agents.

Per agent, `bytes` is:

- Linux: the scope's `memory.current − inactive_file + memory.swap.current` when
  `scope.rs` placed the agent, else the sum of `VmRSS + VmSwap` over its tree.
- macOS: the sum of `ri_phys_footprint` (`proc_pid_rusage`, `RUSAGE_INFO_V4`)
  over its tree, which is what Activity Monitor calls Memory.
- Windows: the sum of private working sets over the processes in the agent's
  Job Object (so processes whose parent exited still count). The guard also sets
  every process under an agent to below-normal memory priority, so Windows trims
  agents' pages before the engine's.

`heaviest` is the direct child of the agent whose whole subtree holds the most
memory (per-process numbers as above), never the agent process itself. Its name
skips shells and launchers (`bash -c "cargo test"` is shown as `cargo`).

## Pressure

Three levels: `Normal`, `Elevated`, `Critical`. A level is entered as soon as
its entry condition holds, and left only after its relaxed condition (RAM
thresholds doubled, swap and stall thresholds halved) has failed for 20 s
without a break; then it drops to the highest level whose relaxed condition
still holds.

| Signal | Elevated | Critical |
| --- | --- | --- |
| RAM available | < 10%, or < 20% with swap > 50% used | < 5% with swap > 80% used or no swap |
| Linux PSI `full avg10` (`/proc/pressure/memory`) | ≥ 5% | ≥ 25% |
| macOS `kern.memorystatus_vm_pressure_level` | 2 (warn) | 4 (critical) |

Per OS:

- Linux: `MemAvailable`, `SwapTotal/SwapFree` and PSI. systemd-oomd's defaults
  are swap 90% used and 60% memory pressure, so the guard's Critical comes a
  little before oomd's swap kill and well before its pressure kill.
- Windows: `GlobalMemoryStatusEx`. Swap is commit beyond RAM: `swap_total =
  commit limit − RAM`, `swap_used = commit charge − RAM`. Commit near the limit
  is what makes allocations fail.
- macOS: only the kernel's own level. Free RAM is small by design (compression)
  and swap grows on demand, so neither says much on its own. `available` (free +
  inactive + purgeable pages) and `vm.swapusage` are still reported.

## Smart stop

Only in `AutoStop`, only when all of these hold:

1. Pressure has been `Critical` for 20 s.
2. The last automatic stop was at least 60 s ago.
3. The heaviest agent holds at least 2 GiB or 15% of RAM, whichever is less.

Then, for that one agent: if its heaviest subtree holds at least as much as the
agent process itself, the subtree is stopped and the agent lives on to see its
command fail; otherwise the agent is the hog and is stopped whole. A subtree of
less than 256 MiB is not worth stopping (the memory is somewhere the guard can't
see), so nothing is stopped.

Stopping re-reads the process table and checks that the agent is still the same
process and that the subtree's root is still its child with the same start
time. The engine and anything outside the agent's tree are never signaled.

- Linux and macOS: `SIGTERM` to every process in the subtree, and to the
  process group of any of them that leads one; after 5 s, on a thread of its
  own, `SIGKILL` to whatever is still the same process or group. A whole agent
  on Linux also gets `cgroup.kill` on its scope after the grace, which reaches
  processes that left the tree.
- Windows: `TerminateProcess` on each process of the subtree that
  `IsProcessInJob` confirms is in the agent's job; a whole agent is
  `TerminateJobObject` on its job.

`Stopped.reason` says why, e.g. `the machine was out of memory (1.0 GiB of
16.0 GiB free, swap 93% used, stalled on memory 42% of the time)`; a forced stop
says `stopped by hand from the memory warning`.

## Engine and app

The engine starts one `memory_guard::Guard` (harness) when it's assembled:
`crates/engine/src/memory_guard.rs`.

- **Mode**: `ZERON_MEMORY_GUARD` (`off`, `warn`, `auto`) wins and locks the
  setting; otherwise `memory-guard.json` in the engine's data dir
  (`{"mode":"off"|"warn"|"autoStop"}`), else `default_mode()`. Settings →
  General → "When memory runs low" (Off / Warn / Auto-stop) writes it.
- **RPC** (capability `memory-guard-v1`): `GetMemoryGuard` and the stream
  `WatchMemoryGuard` answer `{ mode, locked, snapshot }`; `SetMemoryGuard
  { mode }`; `ForceStopMemory { agentPid, wholeAgent }`. The last two are
  local only: not agents, not other devices. The stream sends a snapshot when
  the pressure level changes and at most every 10 s otherwise, so a 2 s
  sample rate doesn't repaint the app.
- **A stop is noted in its chat** (`Stopped.chat_id`), automatic or forced:
  "Memory guard stopped `cargo test` (14.2 GB): the machine was out of
  memory." Mid-turn it goes into the running reply as an error part, so the
  turn carries on; otherwise it's an entry of its own. The agent itself learns
  from its command failing; nothing is sent to it, so a stop never starts a
  turn.
- **zgx**: `src/memory_guard.rs` follows the stream into shared state
  `engine.memory` (the three heaviest agents, sizes in GB) and offers the host
  action `engine.memory_stop`. `ui/screens/engine/memory.luau` floats a card
  under the title bar from Elevated up (stronger at Critical) naming each
  agent's chat, with Stop build (its heaviest descendant, when there is one)
  and Stop agent. Dismissing it holds until the level rises, or until it
  settles to Normal and comes back. `ui/tests/memory_guard.test.luau`.

## Testing

`cargo test -p zeron-harness --lib -- process::memory_guard`. The policy tests
run anywhere. `a_real_agents_child_is_measured_and_stopped` spawns a real agent
through `registry::spawn` (the test binary itself, whose child allocates
300 MiB), checks the sampler attributes the child to that agent and chat, that
nothing outside the agent can be stopped, that a simulated sustained Critical on
a 1 GiB host stops the child automatically, that `force_stop(pid, false)` stops
the next child while the agent survives, and that `force_stop(pid, true)` ends
the agent.

## Not done

- Holding back new agent spawns while pressure is Critical.
- On Windows the tree comes from Toolhelp parent ids, which can be stale after a
  parent exits and its pid is reused; measurement may then count a stranger, but
  a stop never reaches one (the job check).
- Free disk on the macOS swap volume is not watched.
