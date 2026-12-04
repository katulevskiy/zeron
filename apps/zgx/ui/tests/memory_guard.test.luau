local AGENTS = {
	{ pid = 10, chat = "c1", program = "claude", gb = 14.2, heaviest = { pid = 11, name = "cargo test", gb = 12.1 } },
	{ pid = 20, program = "codex", gb = 3.4 },
	{ pid = 30, chat = "gone", program = "claude", gb = 1.2 },
}

local function memory(pressure: string, mode: string?): any
	return { pressure = pressure, mode = mode or "warn", locked = false, agents = AGENTS, free_gb = 0.9, total_gb = 64 }
end

local function open(): any
	local app = mount("memory_guard_fixture.luau")
	app:frames(10)
	expect(app:error()).to_be_nil()
	return app
end

local function stopped(app: any): { string }
	return (app:state("test_memory_stops") :: any) or {}
end

test("memory guard: normal: nothing shown", function()
	local app = open()
	app:set_state("engine.memory", memory("normal"))
	app:frames(10)
	expect(app:has("#memory-banner")).to_be(false)
end)

test("memory guard: elevated: the three heaviest, by chat title or program, with their sizes", function()
	local app = open()
	app:set_state("engine.memory", memory("elevated"))
	expect(app:wait('"Memory is running low"', { timeout_ms = 5000 })).to_be(true)
	expect(app:has('"Fix the flaky sync test"')).to_be(true)
	expect(app:has('"14.2 GB, cargo test 12.1 GB"')).to_be(true)
	expect(app:has('"3.4 GB"')).to_be(true)
	expect(app:has('"codex · 3.4 GB"')).to_be(false)
	expect(app:has("#memory-agent-30")).to_be(true)
	expect(app:has('~"Stop a build or an agent to free some up."')).to_be(true)
	expect(app:has('~"0.9 GB free of 64 GB."')).to_be(true)
	expect(app:has("#memory-stop-build-10")).to_be(true)
	expect(app:has("#memory-stop-build-20")).to_be(false)
	expect(app:has("#memory-stop-agent-20")).to_be(true)
end)

test("memory guard: stop build stops the heaviest descendant, stop agent the whole agent", function()
	local app = open()
	app:set_state("engine.memory", memory("elevated"))
	expect(app:wait("#memory-stop-build-10", { timeout_ms = 5000 })).to_be(true)
	app:click("#memory-stop-build-10")
	app:frames(5)
	app:click("#memory-stop-agent-20")
	app:frames(5)
	local said = stopped(app)
	expect(said[1]).to_be("10:build")
	expect(said[2]).to_be("20:agent")
end)

test("memory guard: a refused stop says so", function()
	local app = open()
	app:set_state("test_memory_refuse", true)
	app:set_state("engine.memory", memory("critical"))
	expect(app:wait("#memory-stop-agent-10", { timeout_ms = 5000 })).to_be(true)
	app:click("#memory-stop-agent-10")
	app:frames(5)
	expect(stopped(app)[1]).to_be("10:agent")
end)

test("memory guard: dismissed until the level rises, and back after it settles", function()
	local app = open()
	app:set_state("engine.memory", memory("elevated"))
	expect(app:wait("#memory-dismiss", { timeout_ms = 5000 })).to_be(true)
	app:click("#memory-dismiss")
	app:frames(20)
	expect(app:has("#memory-banner")).to_be(false)
	app:set_state("engine.memory", memory("elevated"))
	app:frames(20)
	expect(app:has("#memory-banner")).to_be(false)
	app:set_state("engine.memory", memory("critical", "autoStop"))
	expect(app:wait('"The machine is almost out of memory"', { timeout_ms = 5000 })).to_be(true)
	app:click("#memory-dismiss")
	app:frames(20)
	app:set_state("engine.memory", memory("normal"))
	app:frames(10)
	app:set_state("engine.memory", memory("elevated"))
	expect(app:wait("#memory-banner", { timeout_ms = 5000 })).to_be(true)
end)

test("memory guard: off: never shown", function()
	local app = open()
	app:set_state("engine.memory", memory("critical", "off"))
	app:frames(10)
	expect(app:has("#memory-banner")).to_be(false)
end)

test("memory guard: the setting shows the engine's mode", function()
	local app = mount("shell_fixture.luau")
	app:resize(1200, 900)
	app:frames(30)
	app:command("settings_stub.sign_in")
	app:command("shell.settings")
	app:frames(20)
	local asked = false
	for _, c in (app:state("settings_stub_calls") :: any) or {} do
		if c == "settings.engine:GetMemoryGuard" then
			asked = true
		end
	end
	expect(asked).to_be(true)
	expect(app:has('#settings-page >> "When memory runs low"')).to_be(true)
	expect(app:has('#settings-page >> "Zeron warns you and lists the agents using the most."')).to_be(true)
end)
