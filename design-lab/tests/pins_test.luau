--!nonstrict
-- overlay/tab/pin_tool.luau: where a board press pins a comment, the tool's
-- arming and restoring, Enter → source.comment add → board.add, Escape, C,
-- and Queue on an existing thread. Run: luau design-lab/tests/pins_test.luau

local P = require("../overlay/tab/pin_tool")

local passed, failed = 0, 0
local function test(name: string, fn: () -> ())
	local ok, err = pcall(fn)
	if ok then
		passed += 1
	else
		failed += 1
		print("FAIL " .. name .. ": " .. tostring(err))
	end
end
local function show(v: any): string
	if type(v) ~= "table" then
		return tostring(v)
	end
	local keys = {}
	for k in v do
		table.insert(keys, tostring(k))
	end
	table.sort(keys)
	local out = {}
	for _, k in keys do
		table.insert(out, k .. "=" .. show(v[k] or v[tonumber(k)]))
	end
	return "{" .. table.concat(out, ",") .. "}"
end
local function eq(a: any, b: any, what: string?)
	if show(a) ~= show(b) then
		error(`{what or "value"}: expected {show(b)}, got {show(a)}`, 2)
	end
end

-- ── fixtures ─────────────────────────────────────────────────────────────

-- An index shaped as model.luau's: by, kids, bounds; upright nodes only.
local function node(id: string, parent: string, x: number, y: number, w: number, h: number, extra: any?): any
	local it = { id = id, p = if parent == "" then nil else parent, box = { x = x, y = y, w = w, h = h } }
	for k, v in extra or {} do
		it[k] = v
	end
	return { id = id, parent = parent, it = it, bounds = { x, y, w, h } }
end
local function index(list: { any }): any
	local by, kids = {}, { [""] = {} }
	for _, n in list do
		by[n.id] = n
		kids[n.parent] = kids[n.parent] or {}
		table.insert(kids[n.parent], n.id)
	end
	return { by = by, kids = kids }
end
local function inside(n: any, x: number, y: number): boolean
	local b = n.bounds
	return x >= b[1] and y >= b[2] and x <= b[1] + b[3] and y <= b[2] + b[4]
end

local IX = index({
	node("home", "", 100, 100, 400, 800),
	node("card", "home", 120, 200, 360, 200),
	node("title", "card", 140, 220, 200, 40),
	node("badge", "card", 140, 220, 40, 40), -- above title (later sibling)
	node("ghost", "card", 300, 300, 100, 80, { hidden = true }),
	node("pinned", "card", 300, 300, 100, 80, { lock = true }),
	node("line", "card", 120, 390, 360, 0), -- no area
	node("settings", "", 600, 100, 400, 800),
})

local function state(v: any): any
	local s = { v = v, sets = 0 }
	function s:get()
		return self.v
	end
	function s:peek()
		return self.v
	end
	function s:set(x)
		self.v = x
		self.sets += 1
	end
	return s
end

-- A controller over fakes: comment calls answered by `answer` (or held).
local function rig(opts: any?): any
	opts = opts or {}
	local r: any = { comments = {}, queued = {}, toasts = {}, focused = 0, held = {} }
	r.tool = state(opts.tool or "move")
	r.board = {
		add = function(did, item)
			if opts.board_fails then
				error("board down")
			end
			table.insert(r.queued, { did = did, item = item })
			return true
		end,
	}
	r.c = P.new({
		tool = r.tool,
		state = state,
		index = function()
			return IX
		end,
		view = function()
			return opts.view
		end,
		inside = inside,
		comment = if opts.no_comment then nil else function(args, done)
			table.insert(r.comments, args)
			if opts.hold then
				table.insert(r.held, done)
			elseif opts.reject then
				done(false, "bad_params: nope")
			else
				done(true, { id = "c" .. #r.comments, n = #r.comments })
			end
		end,
		did = function()
			return if opts.no_did then nil else "d1"
		end,
		focus = function()
			r.focused += 1
		end,
		toast = function(t)
			table.insert(r.toasts, t)
		end,
		board = function()
			return if opts.no_board then nil else r.board
		end,
	})
	return r
end

-- ── locate ───────────────────────────────────────────────────────────────

test("deepest visible layer and its Screen", function()
	eq(P.locate(IX, 150, 230, inside), { screen = "home", x = 50, y = 130, node = "badge", nx = 10, ny = 10 })
end)

test("topmost sibling, then the next deepest", function()
	eq(P.locate(IX, 200, 230, inside), { screen = "home", x = 100, y = 130, node = "title", nx = 60, ny = 10 })
end)

test("hidden and locked layers are passed over", function()
	eq(P.locate(IX, 350, 340, inside), { screen = "home", x = 250, y = 240, node = "card", nx = 230, ny = 140 })
end)

test("a layer with no area hangs the pin on its parent", function()
	eq(P.locate(IX, 200, 390, inside).node, "card")
end)

test("the Screen's background: no node", function()
	eq(P.locate(IX, 110, 850, inside), { screen = "home", x = 10, y = 750 })
end)

test("another Screen", function()
	eq(P.locate(IX, 700, 150, inside), { screen = "settings", x = 100, y = 50 })
end)

test("off every Screen, or no index", function()
	eq(P.locate(IX, 550, 50, inside), nil)
	eq(P.locate(nil, 1, 1, inside), nil)
	eq(P.locate({}, 1, 1, inside), nil)
end)

-- ── arming and restoring ─────────────────────────────────────────────────

test("arm keeps the tool before; cancel gives it back and focuses", function()
	local r = rig({ tool = "frame" })
	r.c.arm()
	eq(r.tool.v, "comment")
	eq(r.c.active(), true)
	eq(r.c.showing(), true)
	r.c.cancel()
	eq(r.tool.v, "frame")
	eq(r.c.showing(), false)
	eq(r.focused, 1)
end)

test("arming twice keeps the first tool", function()
	local r = rig({ tool = "pen" })
	r.c.arm()
	r.c.arm()
	r.c.cancel()
	eq(r.tool.v, "pen")
end)

test("the eyedropper isn't given back", function()
	local r = rig({ tool = "eyedrop" })
	r.c.arm()
	r.c.cancel()
	eq(r.tool.v, "move")
end)

test("toggle arms then disarms", function()
	local r = rig({ tool = "hand" })
	r.c.toggle()
	eq(r.tool.v, "comment")
	r.c.toggle()
	eq(r.tool.v, "hand")
end)

-- ── keys ─────────────────────────────────────────────────────────────────

test("C arms and disarms; with modifiers or typing it isn't ours", function()
	local r = rig()
	eq(r.c.hook.key({ key = "c" }), true)
	eq(r.tool.v, "comment")
	eq(r.c.hook.key({ key = "C" }), true)
	eq(r.tool.v, "move")
	eq(r.c.hook.key({ key = "c", cmd = true }), false)
	eq(r.c.hook.key({ key = "c", ctrl = true }), false)
	eq(r.c.hook.key({ key = "C", shift = true }), false)
	eq(r.c.hook.key({ key = "c", alt = true }), false)
	eq(r.c.hook.key({ key = "c", editing = true }), false)
	eq(r.tool.v, "move")
end)

test("Escape cancels only while armed or drafting", function()
	local r = rig({ tool = "text" })
	eq(r.c.hook.key({ key = "Escape" }), false)
	r.c.arm()
	r.c.hook.press(10, 10, 150, 230)
	eq(r.c.hook.key({ key = "Escape" }), true)
	eq(r.c.pending.v, nil)
	eq(r.tool.v, "text")
end)

test("other keys pass", function()
	local r = rig()
	r.c.arm()
	eq(r.c.hook.key({ key = "v" }), false)
	eq(r.c.hook.key({ key = "Enter" }), false)
end)

-- ── pressing ─────────────────────────────────────────────────────────────

test("a press drops the draft pin; the tool stays armed", function()
	local r = rig()
	r.c.arm()
	eq(r.c.hook.press(30, 40, 150, 230), true)
	local p = r.c.pending.v
	eq(p.loc.node, "badge")
	eq({ p.lx, p.ly, p.cx, p.cy }, { 30, 40, 150, 230 })
	eq(r.tool.v, "comment")
end)

test("a second press moves the draft; inside the entry it doesn't", function()
	local r = rig()
	r.c.arm()
	r.c.hook.press(30, 40, 150, 230)
	local n1 = r.c.pending.v.n
	r.c.zone.x, r.c.zone.y, r.c.zone.w, r.c.zone.h = 50, 20, 248, 42
	r.c.hook.press(60, 30, 999, 999)
	eq(r.c.pending.v.n, n1)
	r.c.hook.press(5, 5, 700, 150)
	eq(r.c.pending.v.loc.screen, "settings")
	eq(r.c.pending.v.n, n1 + 1)
end)

test("off every Screen: the draft goes, still armed", function()
	local r = rig()
	r.c.arm()
	r.c.hook.press(30, 40, 150, 230)
	r.c.hook.press(1, 1, 550, 50)
	eq(r.c.pending.v, nil)
	eq(r.tool.v, "comment")
end)

test("the draft follows the view", function()
	local r = rig({ view = { x = 10, y = 20, zoom = 2 } })
	r.c.arm()
	r.c.hook.press(30, 40, 150, 230)
	local x, y = r.c.point(r.c.pending.v)
	eq({ x, y }, { 310, 480 })
	local r2 = rig()
	r2.c.arm()
	r2.c.hook.press(30, 40, 150, 230)
	x, y = r2.c.point(r2.c.pending.v)
	eq({ x, y }, { 30, 40 })
end)

-- ── posting and queueing ─────────────────────────────────────────────────

test("Enter adds through source.comment, queues it, gives the tool back", function()
	local r = rig({ tool = "rectangle" })
	r.c.arm()
	r.c.hook.press(30, 40, 150, 230)
	r.c.post("  Make this bolder \n")
	eq(r.comments, { { action = "add", screen = "home", x = 50, y = 130, node = "badge", nx = 10, ny = 10, text = "Make this bolder" } })
	eq(r.queued, { { did = "d1", item = { id = "c1", node = "badge", screen = "home", text = "Make this bolder", x = 50, y = 130 } } })
	eq(r.tool.v, "rectangle")
	eq(r.c.pending.v, nil)
	eq(r.focused, 1)
	eq(r.toasts, {})
end)

test("a pin on a Screen's background queues without a node", function()
	local r = rig()
	r.c.arm()
	r.c.hook.press(0, 0, 110, 850)
	r.c.post("Spacing")
	eq(r.comments[1].node, nil)
	eq(r.queued[1].item, { id = "c1", screen = "home", text = "Spacing", x = 10, y = 750 })
end)

test("empty words or no draft: nothing sent", function()
	local r = rig()
	r.c.post("hello")
	r.c.arm()
	r.c.hook.press(30, 40, 150, 230)
	r.c.post("   ")
	eq(#r.comments, 0)
	eq(r.tool.v, "comment")
end)

test("one add at a time", function()
	local r = rig({ hold = true })
	r.c.arm()
	r.c.hook.press(30, 40, 150, 230)
	r.c.post("one")
	r.c.post("one")
	eq(#r.comments, 1)
	r.held[1](true, { id = "c9" })
	eq(r.queued[1].item.id, "c9")
	eq(r.tool.v, "move")
end)

test("a refused add keeps the draft open and queues nothing", function()
	local r = rig({ reject = true })
	r.c.arm()
	r.c.hook.press(30, 40, 150, 230)
	r.c.post("hello")
	eq(#r.queued, 0)
	eq(r.tool.v, "comment")
	eq(r.c.pending.v ~= nil, true)
	eq(r.toasts, { "Comment not saved" })
	r.c.post("again") -- (not stuck busy)
	eq(#r.comments, 2)
end)

test("saved while the draft moved: the new draft stays", function()
	local r = rig({ hold = true })
	r.c.arm()
	r.c.hook.press(30, 40, 150, 230)
	r.c.post("first")
	r.c.hook.press(5, 5, 700, 150)
	r.held[1](true, { id = "c1" })
	eq(r.queued[1].item.screen, "home")
	eq(r.c.pending.v.loc.screen, "settings")
	eq(r.tool.v, "comment")
end)

test("no board module, no did, or a failing board: saved, said so", function()
	for _, o in { { no_board = true }, { no_did = true }, { board_fails = true } } do
		local r = rig(o)
		r.c.arm()
		r.c.hook.press(30, 40, 150, 230)
		r.c.post("hi")
		eq(#r.comments, 1)
		eq(#r.queued, 0)
		eq(r.toasts, { "Saved, not queued" })
		eq(r.tool.v, "move")
	end
end)

test("no comment API: told, nothing sent", function()
	local r = rig({ no_comment = true })
	r.c.arm()
	r.c.hook.press(30, 40, 150, 230)
	r.c.post("hi")
	eq(r.toasts, { "Comments aren't available here" })
end)

test("Queue on an existing thread", function()
	local r = rig()
	r.c.queue_thread({ id = "c7", n = 7, screen = "home", node = "card", nx = 3, ny = 4, x = 23, y = 104, text = "Tighter", replies = { { id = "r1" } }, resolved = false })
	eq(r.queued, { { did = "d1", item = { id = "c7", node = "card", screen = "home", text = "Tighter", x = 23, y = 104 } } })
	eq(r.toasts, { "Queued for revision" })
	local r2 = rig({ no_board = true })
	r2.c.queue_thread({ id = "c7", screen = "home", x = 1, y = 2, text = "t" })
	eq(r2.toasts, { "Couldn't queue this comment" })
	eq(r2.c.queue({ screen = "home" }), false)
end)

print(`{passed} passed, {failed} failed`)
if failed > 0 then
	error("pins_test failed")
end
