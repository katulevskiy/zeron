--!nonstrict
-- Live shader fills on the board: a `lab:shader/…` or `lab:preset/…` fill
-- (engine/scene.luau gives its paint `live = "shader/…"`) is drawn from
-- frames the local renderer makes, while its root shows on a mounted canvas
-- in a shown window. Frames are transient: decoded Bitmaps here, never the
-- Design (no edit, no stored picture). Without frames the poster shows.
--
--   - one request in flight per shader, at most MAX_INFLIGHT in all, taken
--     round robin so every visible shader moves;
--   - FPS while the window is in front, SLOW_FPS behind other windows,
--     none while it is hidden; nothing off screen, nothing unmounted;
--   - one shared clock: Pause freezes every shader on its current frame.
--
-- tab/draw.luau asks `M.frame(id)` while the board draws (`M.board`), so
-- screenshots, thumbnails and Play keep the stored poster. tab/canvas.luau
-- calls `M.attach` per board; tab/shell.luau shows `M.Toggle`.
--
-- Required by tab/draw.luau, which the service also loads (engine/sim): the
-- top level touches no `ui`, no service and no other module.

local M = {}

M.FPS = 24 -- in front
M.SLOW_FPS = 12 -- shown, behind another window
M.MAX_INFLIGHT = 2 -- the renderer is one headless page: more only queues
M.TIMEOUT_MS = 4000 -- a frame not back by then is given up
M.IDLE_MS = 400 -- while nothing animates: look again (panned in, edited)
M.HIDDEN_MS = 1000 -- while the window is hidden
M.KEEP_MS = 15000 -- an unseen shader's last frame is let go after this
M.MARGIN = 64 -- screen points around the view that count as visible
M.KEY = "design-lab.motion.playing"

M.playing = true

-- What the module runs on: the tab's `ui`, the plugin's service and window.
-- Tests replace them with `M.use`.
local env = {}
local function the_ui(): any
	return env.ui or ui
end
local zeron_lib = nil
local function lib(): any
	if not zeron_lib then
		zeron_lib = require("../zeron")("design-lab")
	end
	return zeron_lib
end
local function service(): any
	if env.service then
		return env.service()
	end
	return lib().service()
end
local function window(): any
	if env.window then
		return env.window()
	end
	local ok, w = pcall(function()
		return lib().window(true)
	end)
	return if ok and type(w) == "table" then w else { shown = true, active = true }
end

local canvases = {} -- attached boards: { roots, view, size }
local streams = {} -- live id → { id, busy, sent, due, bitmap, errors, used, frames }
local board_depth = 0
local loop_on, loop_gen = false, 0
local seq, bumps, rr = 0, 0, 0
local epoch, paused_at = nil, nil
local warned = {}

local function now(): number
	return the_ui().now()
end

-- Seconds the shaders have run: paused time left out.
function M.elapsed(): number
	if not epoch then
		return 0
	end
	return math.max(0, ((paused_at or now()) - epoch) / 1000)
end

-- Which live id a paint url names ("lab:shader/aurora" → "shader/aurora").
-- engine/scene.luau keeps the same rule.
function M.id_of(url: any): string?
	if type(url) ~= "string" or #url > 160 then
		return nil
	end
	return string.match(url, "^lab:(shader/[%w%-_%.]+)$") or string.match(url, "^lab:(preset/[%w%-_%.]+)$")
end

-- Roots ----------------------------------------------------------------------

-- A root's live ids and its bounds on the board, once per root table (a
-- root changes by being replaced).
local infos = setmetatable({}, { __mode = "k" })
local function info(root: any): any
	local got = infos[root]
	if got then
		return got
	end
	local set, list = {}, {}
	local x0, y0, x1, y1 = math.huge, math.huge, -math.huge, -math.huge
	for _, it in (type(root) == "table" and root.nodes) or {} do
		for _, p in it.fill or {} do
			local id = p.live
			if type(id) == "string" and not set[id] then
				set[id] = true
				table.insert(list, id)
			end
		end
		local b = it.box
		if type(b) == "table" and type(b.x) == "number" then
			x0, y0 = math.min(x0, b.x), math.min(y0, b.y)
			x1, y1 = math.max(x1, b.x + (b.w or 0)), math.max(y1, b.y + (b.h or 0))
		end
	end
	got = { set = set, list = list, box = if x0 <= x1 then { x0, y0, x1, y1 } else nil }
	infos[root] = got
	return got
end

-- Whether any of `list` (roots) has a live fill.
function M.has_live(list: any): boolean
	for _, r in list or {} do
		if #info(r).list > 0 then
			return true
		end
	end
	return false
end

-- A state's value now (zgx states are userdata, test fakes tables), a
-- function's result, or the value itself.
local function peek(s: any): any
	local t = type(s)
	if t == "function" then
		return s()
	elseif t == "userdata" or t == "table" then
		local ok, v = pcall(function(): any
			return s:peek()
		end)
		if ok then
			return v
		end
	end
	return s
end

-- A table, or a userdata reading as one (a value a state hands out).
local function readable(v: any): boolean
	local t = type(v)
	return t == "table" or t == "userdata"
end

-- Whether a root's bounds meet a board's view (board points; the view maps
-- board → screen as x * zoom + v.x).
local function in_view(cv: any, inf: any): boolean
	local b = inf.box
	local v, s = peek(cv.view), peek(cv.size)
	if not b or not readable(v) or not readable(s) then
		return false
	end
	local z = tonumber(v.zoom) or 1
	local vx, vy = tonumber(v.x) or 0, tonumber(v.y) or 0
	local sw, sh = tonumber(s.w) or 0, tonumber(s.h) or 0
	if z <= 0 or sw <= 0 or sh <= 0 then
		return false
	end
	local m = M.MARGIN
	local sx0, sy0 = b[1] * z + vx, b[2] * z + vy
	local sx1, sy1 = b[3] * z + vx, b[4] * z + vy
	return sx1 >= -m and sy1 >= -m and sx0 <= sw + m and sy0 <= sh + m
end

-- Live ids shown now, in a stable order.
local function shown(): { string }
	local seen, ids = {}, {}
	for _, cv in canvases do
		for _, r in cv.roots:peek() or {} do
			local inf = info(r)
			if #inf.list > 0 and in_view(cv, inf) then
				for _, id in inf.list do
					if not seen[id] then
						seen[id] = true
						table.insert(ids, id)
					end
				end
			end
		end
	end
	table.sort(ids)
	return ids
end

-- The board items showing `id` draw again: a value of the item changes,
-- not the roots (the panels reading the roots stay as they are).
local function bump(id: string)
	local U = the_ui()
	local function run()
		for _, cv in canvases do
			local items = cv.roots.items
			local list = cv.roots:peek() or {}
			local shown_items = if items then peek(items) else nil
			for i, r in list do
				local inf = info(r)
				if inf.set[id] and readable(shown_items) and shown_items[i] ~= nil and in_view(cv, inf) then
					bumps += 1
					local ok, why = pcall(function()
						items:set_key({ i, "motion" }, bumps)
					end)
					if not ok and not warned["\0bump"] then
						warned["\0bump"] = true
						print(`design-lab: live redraw: {tostring(why)}`)
					end
				end
			end
		end
	end
	if U.batch then
		U.batch(run)
	else
		run()
	end
end

-- Frames ---------------------------------------------------------------------

local function fail(s: any, why: any)
	s.busy = nil
	s.errors += 1
	s.due = now() + math.min(30000, 250 * 2 ^ s.errors)
	if s.errors >= 3 and not warned[s.id] then
		warned[s.id] = true
		print(`design-lab: live {s.id:match("^[^\n]+")}: {tostring(why)}`)
	end
end

-- Leave time for pointer-driven frames. Keep the same shader clock while
-- moving, but decode fewer textures until input settles.
local movingUntil = 0
function M.interact()
    if loop_on and next(streams) then movingUntil = now() + 100 end
end

local function request(s: any, interval: number)
	local U = the_ui()
	seq += 1
	local mine = seq
	local t = now()
	s.busy, s.sent, s.due = mine, t, t + (if t < movingUntil then math.max(125, interval) else interval)
	local function current(): boolean
		return s.busy == mine and streams[s.id] == s
	end
	local ok, err = pcall(function()
		local base, mask, values = string.match(s.id, "^([^\n]+)\n([^\n]*)\n(.+)$")
		service():call("live_frame", { id = base or s.id, text = mask, uniforms = values, time = M.elapsed() }, { timeout = M.TIMEOUT_MS / 1000 }):after(function(r: any)
			if not current() then
				return
			end
			if type(r) ~= "table" or type(r.base64) ~= "string" or r.base64 == "" then
				fail(s, if type(r) == "table" and r.error then r.error else "no frame")
				return
			end
			U.decode_image(r.base64):after(function(bitmap: any)
				if not current() then
					return
				end
				s.busy, s.errors, s.bitmap = nil, 0, bitmap
				s.frames += 1
				bump(s.id)
			end, function(e: any)
				if current() then
					fail(s, e)
				end
			end)
		end, function(e: any)
			if current() then
				fail(s, e)
			end
		end)
	end)
	if not ok then
		fail(s, err)
	end
end

local function stream(id: string): any
	local s = streams[id]
	if not s then
		s = { id = id, busy = nil, sent = 0, due = 0, bitmap = nil, errors = 0, used = now(), frames = 0 }
		streams[id] = s
	end
	return s
end

local function let_go(t: number)
	for id, s in streams do
		if not s.busy and t - s.used > M.KEEP_MS then
			streams[id] = nil
		end
	end
end

-- The loop -------------------------------------------------------------------

local tick: () -> ()

local function schedule(ms: number)
	local g = loop_gen
	the_ui().after(ms, function()
		if g == loop_gen and loop_on then
			tick()
		end
	end)
end

local function stop()
	loop_gen += 1
	loop_on = false
end

function tick()
	local U = the_ui()
	if #canvases == 0 or not M.playing or not U.decode_image then
		stop()
		return
	end
	local t = now()
	local w = window()
	if w.shown == false then
		schedule(M.HIDDEN_MS)
		return
	end
	local ids = shown()
	if #ids == 0 then
		let_go(t)
		schedule(M.IDLE_MS)
		return
	end
	local interval = 1000 / (if w.active == false then M.SLOW_FPS else M.FPS)
	local busy = 0
	for _, s in streams do
		if s.busy and t - s.sent > M.TIMEOUT_MS then
			fail(s, "timed out")
		end
		if s.busy then
			busy += 1
		end
	end
	local n = #ids
	local last = nil
	for k = 1, n do
		local at = (rr + k - 1) % n + 1
		local s = stream(ids[at])
		s.used = t
		if busy < M.MAX_INFLIGHT and not s.busy and t >= s.due then
			request(s, interval)
			busy += 1
			last = at
		end
	end
	if last then
		rr = last
	end
	let_go(t)
	schedule(math.max(8, interval / 2))
end

local function kick()
	if loop_on or #canvases == 0 or not M.playing then
		return
	end
	loop_on = true
	loop_gen += 1
	schedule(0)
end

-- API ------------------------------------------------------------------------

-- The frame to draw for `id`, while a board draws; nil: the stored poster.
function M.frame(id: string): any
	if board_depth == 0 then
		return nil
	end
	local s = streams[id]
	return if s then s.bitmap else nil
end

-- Runs a board's drawing (`fn(...)`) with live frames.
function M.board(fn: (...any) -> (), ...: any)
	board_depth += 1
	local ok, err = pcall(fn, ...)
	board_depth -= 1
	if not ok then
		error(err, 0)
	end
end

-- A board shows `cv.roots` (tab/roots.luau) through `cv.view` ({x, y, zoom})
-- in `cv.size` ({w, h}). Returns the function that lets it go (on cleanup).
function M.attach(cv: any): () -> ()
	local entry = { roots = cv.roots, view = cv.view, size = cv.size }
	table.insert(canvases, entry)
	if not epoch then
		epoch = now()
		if not M.playing then
			paused_at = epoch
		end
	end
	kick()
	return function()
		local i = table.find(canvases, entry)
		if i then
			table.remove(canvases, i)
		end
		if #canvases == 0 then
			stop()
			table.clear(streams)
		end
	end
end

local states = setmetatable({}, { __mode = "k" })

function M.set_playing(on: boolean)
	if on == M.playing then
		return
	end
	M.playing = on
	if not on then
		paused_at = if epoch then now() else nil
		stop()
		-- (a frame asked for before the pause would move the picture on)
		for _, s in streams do
			s.busy = nil
		end
	else
		if epoch and paused_at then
			epoch += now() - paused_at
		end
		paused_at = nil
		for _, s in streams do
			s.due = 0
		end
		kick()
	end
	for st in states do
		st:set(on)
	end
end

function M.toggle()
	M.set_playing(not M.playing)
end

-- What tests and the status of a board read.
function M.stats(): any
	local list = {}
	for id, s in streams do
		list[id] = { frames = s.frames, busy = s.busy ~= nil, errors = s.errors, bitmap = s.bitmap }
	end
	return { streams = list, canvases = #canvases, looping = loop_on, bumps = bumps, elapsed = M.elapsed() }
end

-- Tests: `M.use({ ui, service = fn, window = fn })`, `M.reset()`.
function M.use(e: any)
	env = e or {}
end
function M.reset()
	stop()
	table.clear(canvases)
	table.clear(streams)
	table.clear(warned)
	board_depth, seq, bumps, rr = 0, 0, 0, 0
	movingUntil = 0
	epoch, paused_at = nil, nil
	M.playing = true
end

-- The top bar's button (32, as its neighbours), only while the Design has a
-- live fill: pause or play every shader.
local ICONS = {
	on = '<circle cx="12" cy="12" r="9"/><path d="M10 9v6M14 9v6"/>',
	off = '<circle cx="12" cy="12" r="9"/><path d="M10 8.5v7l5.5-3.5z"/>',
}

function M.Toggle(L: any, source: any, Kit: any): any
	local U = require("./pointer").ui
	local st = U.state(M.KEY, M.playing)
	states[st] = true
	if st:peek() ~= M.playing then
		st:set(M.playing)
	end
	local function button(which: string): any
		local label = if which == "on" then "Pause shaders" else "Play shaders"
		return U.button {
			id = "motion-toggle",
			label = label,
			tooltip = if Kit and Kit.tip then Kit.tip(L, label) else label,
			tooltip_placement = { side = "bottom", align = "end", offset = 8 },
			w = 32,
			h = 32,
			p = 0,
			rounded = 8,
			border = 0,
			items = "center",
			justify = "center",
			focus = { outline = 0 },
			color = L.muted,
			bg = "#00000000",
			hover = { bg = L.hover },
			on_click = function()
				M.toggle()
			end,
			U.svg {
				code = `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">{ICONS[which]}</svg>`,
				w = 15,
				h = 15,
				tint = "currentColor",
				label = "",
			},
		}
	end
	return U.show(function(): boolean
		return M.has_live(source.roots:get())
	end, U.component(function(): any
		return U.presence(function(): string
			return if st:get() then "on" else "off"
		end, button, { direction = "row", items = "center", shrink = 0 })
	end))
end

return M
