--!nonstrict
-- Design Lab: the board's comment tool. The rail's message button or C arms
-- it; the next press on a layer drops a pin on the deepest visible layer under
-- the pointer and its Screen, with a small entry at that point. Enter saves
-- through `source.comment` and queues the thread for the agents' revision
-- (`board.add`), Escape cancels; either gives back the tool used before.
-- Pins show while the tool is armed and, as before, in the Comments tab.
-- Wired by design-lab/comments_patch.py (shell, canvas, comments_ui).

local M = {}

M.TOOL = "comment"
M.ENTRY_W = 248
M.PIN = 24

local function trim(s: string): string
	return (string.gsub(string.gsub(s, "^%s+", ""), "%s+$", ""))
end

local Model: any = nil
local function model_inside(n: any, x: number, y: number): boolean
	Model = Model or require("./model")
	return Model.inside(n, x, y)
end

local function shown(n: any): boolean
	return n ~= nil and n.it ~= nil and not n.it.lock and not n.it.hidden
end

-- Every visible, unlocked layer under (x, y), Screen first, the topmost
-- sibling at each depth, into Instances too. `inside(n, x, y)`: the hit test
-- (model.luau's by default).
function M.stack(ix: any, x: number, y: number, inside: any?): { any }
	local hit = inside or model_inside
	local out = {}
	local parent = ""
	while true do
		local best = nil
		for _, id in ix.kids[parent] or {} do
			local n = ix.by[id]
			if shown(n) and hit(n, x, y) then
				best = n
			end
		end
		if not best then
			return out
		end
		table.insert(out, best)
		parent = best.id
	end
end

-- A board point (Canvas units) → where a new pin goes, as the shell's pins
-- read it back: `{ screen, x, y, node?, nx?, ny? }` (x, y on the Screen; nx, ny
-- on the layer), or nil off every Screen. The layer is the deepest one with
-- an area; the Screen itself leaves `node` out.
function M.locate(ix: any, cx: number, cy: number, inside: any?): any?
	if type(ix) ~= "table" or type(ix.by) ~= "table" or type(ix.kids) ~= "table" then
		return nil
	end
	local s = M.stack(ix, cx, cy, inside)
	local screen = s[1]
	if not screen then
		return nil
	end
	local sb = screen.bounds
	local loc: any = { screen = screen.id, x = cx - sb[1], y = cy - sb[2] }
	for i = #s, 2, -1 do
		local b = s[i].bounds
		if b and b[3] >= 1 and b[4] >= 1 then
			loc.node = s[i].id
			loc.nx = cx - b[1]
			loc.ny = cy - b[2]
			break
		end
	end
	return loc
end

-- What `board.add` gets for a thread: the shell's comment rows or a new pin.
function M.item(t: any): any
	return { id = t.id, node = t.node, screen = t.screen, text = t.text, x = t.x, y = t.y }
end

local function load_board(): any?
	local ok, mod = pcall(function()
		return require("./board")
	end)
	return if ok then mod else nil
end

-- The tool's controller. `o` = {
--   tool: state (the Canvas's), state(initial) → state (ui.use_state),
--   index() → the Canvas index or nil, view() → { x, y, zoom }? (reactive),
--   comment(args, done(ok, r))?, did() → string?, focus()?, toast(text)?,
--   board() → module? (default require("./board")),
-- }
-- Returns { hook (the Canvas's: press, key), active, showing, arm, toggle,
-- cancel, post, queue, queue_thread, pending, layer(L) }.
function M.new(o: any): any
	local c: any = {}
	local tool = o.tool
	c.pending = o.state(nil) -- { n, lx, ly, cx, cy, loc }
	c.prev = nil :: string?
	c.draft = ""
	c.busy = false
	c.zone = { x = 0, y = 0, w = 0, h = 0 } -- the entry's box, overlay points
	local placed = 0

	local function focus()
		if o.focus then
			o.focus()
		end
	end
	local function toast(text: string)
		if o.toast then
			o.toast(text)
		end
	end

	-- armed (the rail button lit)
	function c.active(): boolean
		return tool:get() == M.TOOL
	end
	-- the board's pins shown
	function c.showing(): boolean
		return tool:get() == M.TOOL or c.pending:get() ~= nil
	end
	function c.arm()
		local t = tool:peek()
		if t ~= M.TOOL then
			c.prev = t
			tool:set(M.TOOL)
		end
	end
	function c.restore()
		c.pending:set(nil)
		c.draft = ""
		if tool:peek() == M.TOOL then
			local p = c.prev
			tool:set(if p and p ~= M.TOOL and p ~= "eyedrop" then p else "move")
		end
		c.prev = nil
	end
	function c.cancel()
		c.restore()
		focus()
	end
	function c.toggle()
		if tool:peek() == M.TOOL or c.pending:peek() ~= nil then
			c.cancel()
		else
			c.arm()
		end
	end

	-- A press on the board with the tool armed (the Canvas's `on_press`).
	-- Panel points (lx, ly), Canvas units (cx, cy). Off every Screen: armed still.
	function c.press(lx: number, ly: number, cx: number, cy: number): boolean
		local z = c.zone
		if c.pending:peek() ~= nil and z.w > 0 and lx >= z.x and ly >= z.y and lx <= z.x + z.w and ly <= z.y + z.h then
			return true -- (in the entry)
		end
		local loc = M.locate(o.index and o.index() or nil, cx, cy, o.inside)
		if not loc then
			if c.pending:peek() ~= nil then
				c.pending:set(nil)
			end
			return true
		end
		placed += 1
		c.pending:set({ n = placed, lx = lx, ly = ly, cx = cx, cy = cy, loc = loc })
		return true
	end

	-- The Canvas's keys: C arms or disarms, Escape cancels. Typing keeps its own.
	function c.key(k: any): boolean
		if k.editing then
			return false
		end
		local key = k.key
		if (key == "c" or key == "C") and not k.cmd and not k.ctrl and not k.meta and not k.alt and not k.shift then
			c.toggle()
			return true
		end
		if key == "Escape" and (tool:peek() == M.TOOL or c.pending:peek() ~= nil) then
			c.cancel()
			return true
		end
		return false
	end
	c.hook = { press = c.press, key = c.key }

	-- Queue one thread for the agents' bundled revision. True when queued.
	function c.queue(item: any): boolean
		local did = o.did and o.did()
		if type(did) ~= "string" or type(item) ~= "table" or type(item.id) ~= "string" then
			return false
		end
		local board = if o.board then o.board() else load_board()
		if type(board) ~= "table" or type(board.add) ~= "function" then
			return false
		end
		local ok, r = pcall(board.add, did, M.item(item))
		return ok and r ~= false
	end
	-- The Queue action of a comment already there.
	function c.queue_thread(t: any)
		toast(if c.queue(t) then "Queued for revision" else "Couldn't queue this comment")
	end

	-- Enter in the entry: the comment, then its queueing.
	function c.post(text: string)
		local p = c.pending:peek()
		local words = trim(text or "")
		if not p or words == "" or c.busy then
			return
		end
		if not o.comment then
			toast("Comments aren't available here")
			return
		end
		local loc = p.loc
		c.busy = true
		o.comment({ action = "add", screen = loc.screen, x = loc.x, y = loc.y, node = loc.node, nx = loc.nx, ny = loc.ny, text = words }, function(ok: boolean, r: any)
			c.busy = false
			if not (ok and type(r) == "table" and type(r.id) == "string") then
				toast("Comment not saved")
				return
			end
			if not c.queue({ id = r.id, node = loc.node, screen = loc.screen, text = words, x = loc.x, y = loc.y }) then
				toast("Saved, not queued")
			end
			if c.pending:peek() == p then
				c.restore()
				focus()
			end
		end)
	end

	-- Where the new pin shows (overlay points): it follows pans and zooms.
	function c.point(p: any): (number, number)
		local v = o.view and o.view() or nil
		if v and type(v.zoom) == "number" then
			return v.x + p.cx * v.zoom, v.y + p.cy * v.zoom
		end
		return p.lx, p.ly
	end

	-- The new pin and its entry, for the shell's layer over the Canvas.
	-- `size()` → { w, h } of that layer.
	function c.layer(L: any, size: (() -> any)?): Node
		local Look = require("./look")
		local inside = require("./comments_ui").inside
		-- (another tool picked meanwhile: the draft goes)
		ui.effect(function()
			if tool:get() ~= M.TOOL and c.pending:peek() ~= nil then
				c.pending:set(nil)
				c.draft = ""
			end
		end)
		local function entry_pos(x: number, y: number): (number, number)
			local s = if size then size() else nil
			local w = if s and s.w > 0 then s.w else 1e9
			local h = if s and s.h > 0 then s.h else 1e9
			local ex = x + M.PIN / 2 + 6
			if ex + M.ENTRY_W > w - 8 then
				ex = x - M.PIN / 2 - 6 - M.ENTRY_W
			end
			return math.max(8, ex), math.clamp(y - M.PIN - 4, 8, math.max(8, h - 80))
		end
		return ui.div {
			id = "pin-tool-layer",
			absolute = true,
			left = 0,
			top = 0,
			right = 0,
			bottom = 0,
			pointer_events = "none",
			ui.presence(function(): string
				local p = c.pending:get()
				return if p then `pin{p.n}` else "none"
			end, function(which: string): Node
				c.zone.w, c.zone.h = 0, 0
				local p = c.pending:peek()
				if which == "none" or not p then
					return ui.div {}
				end
				local function at(): (number, number)
					local cur = c.pending:get()
					return c.point(cur or p)
				end
				return ui.component(function(): Node
				local text = ui.use_state(c.draft)
				return ui.div {
					absolute = true,
					left = 0,
					top = 0,
					right = 0,
					bottom = 0,
					pointer_events = "none",
					ui.div {
						id = "pin-tool-new-pin",
						absolute = true,
						left = function(): number
							local x = at()
							return x - M.PIN / 2
						end,
						top = function(): number
							local _, y = at()
							return y - M.PIN
						end,
						w = M.PIN,
						h = M.PIN,
						corners = { tl = M.PIN / 2, tr = M.PIN / 2, br = M.PIN / 2, bl = 3 },
						border = 2,
						border_color = "#FFFFFF",
						bg = L.accent,
						shadow = { y = 2, blur = 6, color = "#00000059" },
						pointer_events = "none",
					},
					ui.div {
						id = "pin-tool-entry",
						role = "dialog",
						label = "New comment",
						absolute = true,
						left = function(): number
							local x, y = entry_pos(at())
							c.zone.x, c.zone.y = x, y
							return x
						end,
						top = function(): number
							local _, y = entry_pos(at())
							return y
						end,
						on_resize = function(s: { w: number, h: number })
							c.zone.w, c.zone.h = s.w, s.h
						end,
						w = M.ENTRY_W,
						p = 6,
						rounded = 10,
						bg = L.panel_solid or L.card,
						border = 1,
						border_color = L.border,
						shadow = { y = 6, blur = 20, color = L.shadow or "#00000040" },
						on_press = inside,
						ui.textarea {
							id = "pin-tool-text",
							label = "New comment",
							w_full = true,
							h = 30,
							value = function(): string
								return text:get()
							end,
							placeholder = "Add a comment",
							placeholder_color = L.faint,
							on_change = function(t: string)
								text:set(t)
								c.draft = t
							end,
							on_key = function(k: any): boolean?
								if k.key == "Enter" and not k.shift then
									c.post(text:peek())
									return true
								elseif k.key == "Escape" then
									c.cancel()
									return true
								end
								return nil
							end,
							on_mount = function(e: any)
								e:focus()
							end,
							wrap = true,
							px = 8,
							py = 6,
							rounded = 7,
							border = 0,
							bg = L.field,
							focus = { outline = 1, outline_color = L.accent, bg = L.field_active },
							text_size = 12,
							font = Look.UI,
							color = L.fg,
						},
					},
				}
				end)({})
			end, { absolute = true, left = 0, top = 0, right = 0, bottom = 0 }),
		}
	end

	return c
end

return M
