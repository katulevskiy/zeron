ui.theme.strict("warn")
local ds = require("@ds")
ds.setup()
local Memory = require("@app/screens/engine/memory")
local sessions = require("@account/sessions") :: any

local stops = ui.state("test_memory_stops", {} :: { string })
local refuse = ui.state("test_memory_refuse", false)
Memory.call_stop = function(pid: number, whole: boolean): any
	stops:push(`{pid}:{if whole then "agent" else "build"}`)
	local failing = refuse:peek()
	return {
		after = function(_self: any, ok: (any) -> (), err: (any) -> ())
			if failing then
				err({ message = "not running" })
			else
				ok(nil)
			end
		end,
	}
end

ui.effect(function()
	sessions.now:set({
		state = "ready",
		chats = { { id = "c1", title = "Fix the flaky sync test", device = "mac", status = "working", updated = 1, created = 1 } },
		archived = {},
		devices = {},
		projects = {},
	})
end)

local memory = ui.shared("engine.memory", { pressure = "normal", mode = "warn", locked = false, agents = {} })
local demo = ui.state("test_memory_demo", "")
ui.effect(function()
	local level = demo:get()
	if level == "" then
		return
	end
	memory:set({
		pressure = level,
		mode = if level == "critical" then "autoStop" else "warn",
		locked = false,
		free_gb = if level == "critical" then 0.6 else 3.2,
		total_gb = 64,
		agents = {
			{ pid = 10, chat = "c1", program = "claude", gb = 14.2, heaviest = { pid = 11, name = "cargo test", gb = 12.1 } },
			{ pid = 20, program = "codex", gb = 3.4, heaviest = { pid = 21, name = "rustc", gb = 2.2 } },
			{ pid = 30, program = "claude", gb = 1.2 },
		},
	})
end)

return ui.column {
	w = 420,
	h = 320,
	p = "$space.4",
	bg = "$background",
	Memory.Banner(),
}
