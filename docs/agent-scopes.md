# Agent scopes (Linux)

Every agent the engine starts runs in a systemd user scope of its own:
`app-zeron.slice/zeron-agent-<engine pid>-<n>.scope`. Code:
`crates/harness/src/process/scope.rs`, called from `registry::spawn`.

## Why

An agent and everything it starts (MCP servers, browsers, the `cargo` builds
it runs) used to live in the engine's cgroup, or in the app's when the app hosts
the engine. Under memory pressure systemd-oomd stops whole cgroups: on a 62 GiB
machine running ~15 agents that each built Rust in parallel, RAM and swap
filled, and oomd picked the engine's cgroup (the biggest swap user) three times
in a day. The engine, every chat and the app's engine connection died together,
and nothing said why.

In a scope of its own each agent is a candidate on its own. oomd stops the one
that used the memory; the engine survives, sees that agent's process end, and
the chat says so: `killed by signal 9: the system ran out of memory and
systemd-oomd stopped this agent's scope`.

## How

The move happens between fork and exec, so nothing the agent starts can begin
life in the engine's cgroup:

1. `arm` makes two close-on-exec pipes and a helper thread, and adds a
   `pre_exec` hook.
2. In the child, the hook raises `oom_score_adj` to 300, writes its pid to the
   first pipe and waits (at most 3 s) on the second. Only async-signal-safe
   calls.
3. The helper reads the pid and calls `StartTransientUnit` on the user manager
   through `busctl` (`PIDs=[pid]`, `Slice=app-zeron.slice`,
   `OOMPolicy=continue`), waits until `/proc/<pid>/cgroup` shows the scope, and
   lets the child go on to exec.

The pid, parent, death signal and process group are the engine's as before, so
the agent ledger, peer authorization and the leftover sweep are unchanged.

It never fails a spawn. No systemd user manager (the engine's cgroup isn't
under `user@<uid>.service`), no user bus, no `busctl`, a bus call that fails or
is slow, or `ZERON_AGENT_SCOPES=0`: the agent starts where it did before.
macOS and Windows are unchanged.

## Policy

- **`app-zeron.slice`** is a child of `app.slice`, where distributions that run
  systemd-oomd (Omarchy, Fedora, Ubuntu) set `ManagedOOMSwap=kill` and
  `ManagedOOMMemoryPressure=kill`, so each agent scope is covered.
- **`OOMPolicy=continue`**: when the kernel kills one process in a scope (a
  `rustc` past the slice's `MemoryMax`), systemd's default would stop the whole
  scope. With `continue` the agent sees its build fail and carries on.
  systemd-oomd still stops a scope as a whole.
- **`oom_score_adj` 300** for agents (the engine stays at 0): if the kernel's
  own OOM killer runs, an agent's process goes first. Not higher, so jobs an
  agent detaches on purpose with `systemd-run --user` (typically 200) still go
  before agents.
- **Slice limits, sized by headroom**, set with `SetUnitProperties` after a
  placement, at most once a minute (RAM and swap can change):
  - `MemoryHigh = max(RAM − 6 GiB, RAM / 2)`, only when there is swap. Without
    swap a finite `MemoryHigh` only stalls agents for hours and frees nothing.
  - `MemoryMax = max(RAM − 4 GiB, 3/4 RAM)`.
  - CPU isn't limited.
- **OOM attribution**: an agent scope that oomd stopped fails with
  `Result=oom-kill` and stays listed until reset. When an agent dies of
  `SIGKILL`, `take_oom_kill` looks for one such failed scope of this engine,
  resets it and reports it. Failed scopes of engines that are gone are reset by
  the leftover sweep at startup.

## Seeing it

```sh
systemctl --user list-units 'zeron-agent-*'
systemctl --user show app-zeron.slice -p MemoryCurrent -p MemoryHigh -p MemoryMax
systemd-cgls --user-unit app-zeron.slice
```

## Testing

`cargo test -p zeron-harness --lib -- process::scope` includes
`a_spawned_agent_gets_its_own_scope`, which spawns a real agent and checks that
it and its first child are in the new scope and that its `oom_score_adj` is
300. It skips itself without a systemd user manager (CI containers).

## Memory guard

On top of the scopes, the [memory guard](memory-guard.md) watches each agent's
memory (the scope's `memory.current`) and the machine's (PSI, `MemAvailable`,
swap), warns when it runs short, and as a last resort stops the heaviest build
an agent started, or the agent itself. It runs on macOS and Windows too.

## Not done

Prior art: t3code puts agents in per-agent scopes the same way.

- Holding back new agent spawns while pressure is severe.
- Spawning through a small helper process so the engine never forks.
- macOS and Windows containment (a Job Object per agent on Windows).

## Memory guard: engine and UI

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
