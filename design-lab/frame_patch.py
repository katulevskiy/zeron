"""Screens' names and agents at work move with the board (tab/canvas.luau, tab/agent_fx.luau).

Run on the integrated Luau after speed_patch, before the id rename:
``integrate(root, patch)`` with build.py's ``patch``.

Vu's marks canvas has no ``view``: every pan step runs its whole ``draw`` in
Luau, so the board (placed by its view in Rust) moves first and the agent's
orange outline and "In progress" badge follow a frame or more later, detached
from what they mark. This patch:

- writes ``tab/frame_marks.luau`` (below) and draws the Screens' names and the
  agents' outline and badge with it, on a canvas of their own given the
  board's ``view``: in Canvas units, every size divided by the zoom. A pan
  moves them with the board in Rust and runs no script; a zoom draws them
  again (they read only the zoom, held in a state a pan leaves equal).
- draws those marks with rectangles, straight lines and text only: no curve,
  ellipse or dash (the busy glyph was an ellipse and a cubic), a turned
  outline four lines.
- makes the badge compact: 18 high, bottom 6 above the frame, its right end
  before agent_fx's working dots, text placed by its measured height with the
  options it is drawn with (top baseline), the chat's name cut to the room
  left after the Screen's name, then "In progress" alone, then the glyph.
- while the view moves (and 180 ms after), agent_fx's working dots and its
  transient units are not mounted: those are placed by script per pan step.

Gesture handlers, comments elsewhere, shaders and agent_fx's animations are
left as they are. Tests: tests/frame_marks_test.luau, tests/frame_patch_test.py.
"""

MARK = "-- (design-lab frame) "

MODULE = r'''--!strict
-- (design-lab frame) Screens' names and agents at work (outline and status
-- badge), drawn in Canvas units on a canvas given the board's `view`: a pan
-- moves them with the board in Rust, with no script; a zoom draws them again,
-- every size divided by it so they keep their size on screen. Rectangles,
-- straight lines and text only: no curve, ellipse or dash to raster.
-- Pure (no `ui`): tests/frame_marks_test.luau draws it on a fake canvas.

local M = {}

M.DOTS_W = 33 -- agent_fx.luau's working dots, right of the badge
M.BADGE_H = 18
M.GAP = 6 -- badge to dots, badge bottom to the frame's top edge
M.TITLE_GAP = 10 -- a Screen's name to the badge, at least
M.SETTLE_MS = 180 -- the view still this long: no longer moving
M.SEP = " · "
M.BUSY = "In progress"

-- `text` cut on a character boundary, with "…", to at most `max_w` wide;
-- nil when not even one character fits.
function M.cut(text: string, max_w: number, measure: (string) -> number): string?
	if measure(text) <= max_w then
		return text
	end
	local n = utf8.len(text) or #text
	local function head(k: number): string
		return string.sub(text, 1, (utf8.offset(text, k + 1) or (#text + 1)) - 1) .. "…"
	end
	local lo, hi = 0, n - 1
	while lo < hi do
		local mid = (lo + hi + 1) // 2
		if measure(head(mid)) <= max_w then
			lo = mid
		else
			hi = mid - 1
		end
	end
	if lo == 0 then
		return nil
	end
	return head(lo)
end

local function alpha(c: string, a: string): string
	return string.sub(c, 1, 7) .. a
end

-- A box's outline `t` wide centred on its edges, as a stroke is: four
-- rectangles when upright, four lines when turned.
local function outline(c: any, o: any, m: any, w: number, h: number, color: string, width: number, fill: string?)
	local t = width / o.zoom
	local apply = o.apply
	local upright: any = o.upright
	local up = (type(upright) == "function" and (upright :: any)(m)) or (math.abs(m.b) < 1e-9 and math.abs(m.c) < 1e-9)
	if up then
		local x0, y0 = apply(m, 0, 0)
		local x1, y1 = apply(m, w, h)
		local ax, ay, bx, by = math.min(x0, x1), math.min(y0, y1), math.max(x0, x1), math.max(y0, y1)
		local bw, bh = bx - ax, by - ay
		if fill then
			c:rect(ax, ay, bw, bh, fill)
		end
		c:rect(ax - t / 2, ay - t / 2, bw + t, t, color)
		c:rect(ax - t / 2, by - t / 2, bw + t, t, color)
		c:rect(ax - t / 2, ay + t / 2, t, math.max(0, bh - t), color)
		c:rect(bx - t / 2, ay + t / 2, t, math.max(0, bh - t), color)
		return
	end
	local pts = {}
	for _, q in { { 0, 0 }, { w, 0 }, { w, h }, { 0, h } } do
		local x, y = apply(m, q[1], q[2])
		table.insert(pts, { x, y })
	end
	for k = 1, 4 do
		local a, b = pts[k], pts[k % 4 + 1]
		c:line(a[1], a[2], b[1], b[2], color, t)
	end
end

-- 12 points: a frame's "#", four lines.
local function glyph_frame(c: any, gx: number, gy: number, k: number, color: string)
	c:line(gx + 1 * k, gy + 3.5 * k, gx + 11 * k, gy + 3.5 * k, color, k)
	c:line(gx + 1 * k, gy + 8.5 * k, gx + 11 * k, gy + 8.5 * k, color, k)
	c:line(gx + 3.5 * k, gy + 1 * k, gx + 3.5 * k, gy + 11 * k, color, k)
	c:line(gx + 8.5 * k, gy + 1 * k, gx + 8.5 * k, gy + 11 * k, color, k)
end

-- 11 points wide: an agent at work, three squares (the middle one full).
local function glyph_busy(c: any, gx: number, cy: number, k: number, color: string)
	local s = 3 * k
	for j = 0, 2 do
		c:rect(gx + j * 4 * k, cy - s / 2, s, s, if j == 1 then color else alpha(color, "8c"))
	end
end
M.GLYPH_W = 11

-- A top-level frame's name over its top left; returns its right end (Canvas
-- units), nil when it isn't drawn.
local function title(c: any, o: any, id: string, n: any, b: { number }): number?
	local zoom = o.zoom
	local k = 1 / zoom
	local w = b[3] * zoom
	if w < 24 then
		return nil
	end
	local L = o.look
	local icon, color = L.name, L.name
	if o.sel[id] then
		icon, color = L.accent, L.accent_fg
	elseif n.it.comp then
		icon, color = L.component, L.component
	elseif n.it.wip then
		icon, color = L.agent, L.agent_text
	elseif o.hover == id then
		icon, color = L.name_hover, L.name_hover
	end
	local name = n.it.name or ""
	local max = math.max(1, math.floor((w - 22) / 6.6))
	if (utf8.len(name) or #name) > max then
		local cut = utf8.offset(name, math.max(1, max - 1) + 1) or (#name + 1)
		name = string.sub(name, 1, cut - 1) .. "…"
	end
	local x0, y0 = b[1], b[2]
	glyph_frame(c, x0, y0 - 19 * k, k, icon)
	local opts = { size = 12 * k, weight = 500, font = o.font, color = color, baseline = "bottom" }
	c:text(name, x0 + 18 * k, y0 - 6 * k, opts)
	if not n.it.wip then return nil end
	local tw = c:measure_text(name, opts)
	return x0 + 18 * k + tw
end

-- The status badge over node `n`'s top right, before the working dots,
-- right of `min_x` (a Screen's name). Returns its box, nil when none fits.
function M.badge(c: any, o: any, n: any, b: { number }, min_x: number?): { number }?
	local k = 1 / o.zoom
	local L = o.look
	local right = b[1] + b[3] - (M.DOTS_W + M.GAP) * k
	local avail = right - math.max(b[1], min_x or b[1])
	local opts = { size = 12 * k, weight = 600, font = o.font, color = L.on_accent, baseline = "top" }
	local function measure(s: string): number
		local tw = c:measure_text(s, opts)
		return tw
	end
	local pad, lead = 7 * k, (M.GLYPH_W + 5) * k
	local room = avail - 2 * pad - lead
	local who_of: any = o.who
	local who = if type(who_of) == "function" then (who_of :: any)(n) else nil
	local text: string? = nil
	if type(who) == "string" and who ~= "" then
		local short = M.cut(who, room - measure(M.SEP .. M.BUSY), measure)
		if short and (short == who or (utf8.len(short) or 0) >= 5) then
			text = short .. M.SEP .. M.BUSY
		end
	end
	if not text and measure(M.BUSY) <= room then
		text = M.BUSY
	end
	local bw = if text then 2 * pad + lead + measure(text) else 2 * pad + M.GLYPH_W * k
	if bw > avail then
		return nil
	end
	local hh = M.BADGE_H * k
	local top = b[2] - (M.GAP + M.BADGE_H) * k
	local left = right - bw
	c:rect(left, top, bw, hh, L.agent, 5 * k)
	glyph_busy(c, left + pad, top + hh / 2, k, L.on_accent)
	if text then
		local _, th = c:measure_text(text, opts)
		c:text(text, left + pad + lead, top + (hh - th) / 2, opts)
	end
	return { left, top, bw, hh }
end

-- o = { zoom, ix, wip_ids, sel: {[id]: true}, hover, boxes?, look, font,
--       apply, upright?, who? }
function M.draw(c: any, o: any)
	if type(o.zoom) ~= "number" or o.zoom <= 0 then
		return
	end
	local i = o.ix
	local L = o.look
	local ends: { [string]: number } = {}
	local function belongs(id: string): boolean
		return o.selectedOnly == nil or (o.sel[id] == true) == o.selectedOnly
	end
	for _, id in i.kids[""] or {} do
		if not belongs(id) then continue end
		local n = i.by[id]
		if n and n.it.t == "frame" then
			local live = o.boxes and o.boxes[id]
			local r = title(c, o, id, n, if live then live.bounds else n.bounds)
			if r then
				ends[id] = r
			end
		end
	end
	for _, id in o.wip_ids do
		if not belongs(id) then continue end
		local n = i.by[id]
		if n and n.it.wip then
			outline(c, o, n.m, n.it.box.w, n.it.box.h, L.agent, 1.5, L.agent_soft)
			local e = ends[id]
			M.badge(c, o, n, n.bounds, if e then e + M.TITLE_GAP / o.zoom else nil)
		end
	end
end

return M
'''

CANVAS = [
    ('local AgentFx = require("./agent_fx")\n',
     'local AgentFx = require("./agent_fx")\nlocal FrameMarks = require("./frame_marks")\n'),
    ("\tlocal reduce_fx = AgentFx.reduced\n",
     "\tlocal reduce_fx = AgentFx.reduced\n"
     "\t" + MARK + "the zoom alone (a pan writes it equal, so the frames'\n"
     "\t-- canvas isn't drawn again) and whether the view is moving now.\n"
     "\tlocal frame_zoom = ui.use_state(1)\n"
     "\tlocal frame_moving = ui.use_state(false)\n"
     "\tlocal frame_seen = false\n"
     "\tui.effect(function()\n"
     "\t\tlocal v = view:get()\n"
     "\t\tif not v then\n\t\t\treturn\n\t\tend\n"
     "\t\tframe_zoom:set(v.zoom)\n"
     "\t\tif not frame_seen then\n\t\t\tframe_seen = true\n\t\t\treturn\n\t\tend\n"
     "\t\tif not frame_moving:peek() then\n\t\t\tframe_moving:set(true)\n\t\tend\n"
     "\t\t-- (the run's timer goes when the next pan step runs it again)\n"
     "\t\tui.after(FrameMarks.SETTLE_MS, function()\n\t\t\tframe_moving:set(false)\n\t\tend)\n"
     "\tend)\n"),
    # (the frame glyph and the busy glyph, an ellipse and a cubic, go with them)
    (("\t\tlocal function glyph_frame(", "\t\tlocal function glyph_spark("), ""),
    (("\t\tlocal function glyph_busy(", "\t\t-- Flashes.\n"),
     "\t\t" + MARK + "Screens' names and agents at work: frame_marks.luau,\n"
     "\t\t-- on the frames' canvas under the board's view.\n"),
    ("reduce = reduce_fx })",
     "reduce = reduce_fx, moving = frame_moving }),\n"
     "\t\t" + MARK + "Screens' names, agents' outlines and badges, in Canvas\n"
     "\t\t-- units under the board's view: a pan moves them with the board.\n"
     "\t\tframe_labels(false), frame_labels(true)"),
    ("return ui.overlay(with_aux({",
     "\t-- Only selected labels follow drag positions. Keep the rest recorded.\n"
     "\tlocal function frame_labels(selectedOnly: boolean)\n"
     "\t\treturn ui.canvas {\n"
     "\t\t\tid = if selectedOnly then `design-focus-{tab_id}` else `design-frames-{tab_id}`,\n"
     "\t\t\tw_full = true,\n\t\t\th_full = true,\n\t\t\tabsolute = true,\n\t\t\tleft = 0,\n\t\t\ttop = 0,\n"
     "\t\t\tpointer_events = \"none\",\n"
     "\t\t\tview = function(): any\n"
     "\t\t\t\treturn view:get() or { x = 0, y = 0, zoom = 1 }\n"
     "\t\t\tend,\n"
     "\t\t\tdraw = function(c: Canvas, _w: number, _h: number)\n"
     "\t\t\t\tlocal i = ix:get()\n"
     "\t\t\t\tlocal sel = {}\n"
     "\t\t\t\tfor _, id in selection:get() or {} do\n\t\t\t\t\tsel[id] = true\n\t\t\t\tend\n"
     "\t\t\t\tlocal sh = if selectedOnly then shown:get() else nil\n"
     "\t\t\t\tFrameMarks.draw(c, {\n"
     "\t\t\t\t\tzoom = frame_zoom:get(),\n"
     "\t\t\t\t\tix = i,\n"
     "\t\t\t\t\twip_ids = Draw.speed.wip_ids(i),\n"
     "\t\t\t\t\tsel = sel, selectedOnly = selectedOnly,\n"
     "\t\t\t\t\thover = hover:get(),\n"
     "\t\t\t\t\tboxes = sh and sh.boxes,\n"
     "\t\t\t\t\tlook = look(),\n"
     "\t\t\t\t\tfont = Look.UI,\n"
     "\t\t\t\t\tapply = Draw.apply,\n"
     "\t\t\t\t\tupright = Draw.upright,\n"
     "\t\t\t\t\twho = function(n: any): string?\n"
     "\t\t\t\t\t\tlocal title_of: any = (source :: any).chat_title\n"
     "\t\t\t\t\t\treturn if n.it.by and type(title_of) == \"function\" then (title_of :: any)(n.it.by) else nil\n"
     "\t\t\t\t\tend,\n"
     "\t\t\t\t})\n"
     "\t\t\tend,\n"
     "\t\t}\n\tend\n\treturn ui.overlay(with_aux({"),
]

AGENT_FX = [
    ("\t\tif not v or #list == 0 then\n\t\t\tmounted = {}",
     "\t\t" + MARK + "none while the view moves: each is placed by script\n"
     "\t\tif not v or #list == 0 or (o.moving and o.moving:get()) then\n\t\t\tmounted = {}"),
    ("\t\tif not v then\n\t\t\treturn { list = out, at = at }\n\t\tend\n\t\tfor _, id in ids do",
     "\t\tif not v or (o.moving and o.moving:get()) then\n\t\t\treturn { list = out, at = at }\n\t\tend\n\t\tfor _, id in ids do"),
]


def integrate(root, patch):
    canvas = (root / "tab/canvas.luau").read_text()
    if "Draw.speed.wip_ids(i)" not in canvas:
        raise ValueError("frame_patch runs after speed_patch")
    (root / "tab/frame_marks.luau").write_text(MODULE)
    patch(root, "tab/canvas", CANVAS)
    patch(root, "tab/agent_fx", AGENT_FX)


if __name__ == "__main__":
    import sys
    if sys.argv[1:] == ["--module"]:
        sys.stdout.write(MODULE)
    else:
        sys.exit("usage: frame_patch.py --module  (prints tab/frame_marks.luau)")
