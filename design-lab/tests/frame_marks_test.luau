--!nonstrict
-- tab/frame_marks.luau on a fake canvas: only rectangles, lines and text (no
-- path, so no curve, ellipse or dash), drawn in Canvas units the same at any
-- pan, scaled by 1/zoom; the badge sits above the frame, right of the
-- Screen's name and left of the working dots, its text inside it, centred by
-- its measured height; long chat names are cut. Run from the repo root:
--   luau design-lab/tests/frame_marks_test.luau -a "$(python3 -B design-lab/frame_patch.py --module)"

local SRC = ...
assert(type(SRC) == "string" and #SRC > 0, "pass frame_marks.luau's source after -a")
local M = (loadstring(SRC, "frame_marks") :: any)()

local function fake()
	local c = { calls = {} }
	local function rec(kind)
		return function(self, ...)
			table.insert(self.calls, { kind = kind, args = { ... } })
		end
	end
	c.rect = rec("rect")
	c.line = rec("line")
	c.text = rec("text")
	c.fill = rec("fill")
	c.stroke = rec("stroke")
	c.clip = rec("clip")
	function c:measure_text(text, opts)
		return (utf8.len(text) or #text) * opts.size * 0.55, opts.size * 1.25
	end
	return c
end

local function ident(x, y)
	return { a = 1, b = 0, c = 0, d = 1, e = x, f = y }
end
local function apply(m, x, y)
	return m.a * x + m.c * y + m.e, m.b * x + m.d * y + m.f
end
local LOOK = {
	name = "#888888", name_hover = "#AAAAAA", accent = "#0D99FF", accent_fg = "#0D99FF",
	component = "#9747FF", agent = "#F2994A", agent_text = "#F2994A", agent_soft = "#F2994A22",
	on_accent = "#FFFFFF",
}

local function index(frame_w, wip, turned)
	local m = ident(100, 200)
	if turned then
		local cs, sn = math.cos(0.3), math.sin(0.3)
		m = { a = cs, b = sn, c = -sn, d = cs, e = 100, f = 200 }
	end
	local it = { t = "frame", name = "Day Trip / Desktop", wip = wip, by = "chat1", box = { w = frame_w, h = 400 } }
	return {
		kids = { [""] = { "f1" } },
		by = { f1 = { it = it, bounds = { 100, 200, frame_w, 400 }, m = m, parent = "" } },
	}
end

local function opts(i, zoom, who)
	return {
		zoom = zoom, ix = i, wip_ids = { "f1" }, sel = {}, hover = nil, look = LOOK, font = "Inter",
		apply = apply, upright = nil,
		who = function()
			return who
		end,
	}
end

local function badge_of(c)
	for _, k in c.calls do
		if k.kind == "rect" and k.args[5] == LOOK.agent and k.args[6] then
			return k.args
		end
	end
	return nil
end
local function texts(c)
	local out = {}
	for _, k in c.calls do
		if k.kind == "text" then
			table.insert(out, k)
		end
	end
	return out
end

local passed = 0
local function test(name, f)
	f()
	passed += 1
	print("ok " .. name)
end

test("no paths: no curve, ellipse or dash to raster", function()
	for _, turned in { false, true } do
		local c = fake()
		M.draw(c, opts(index(1400, true, turned), 1, "Design Simple Website Request"))
		for _, k in c.calls do
			assert(k.kind ~= "fill" and k.kind ~= "stroke" and k.kind ~= "clip", "drew a path: " .. k.kind)
		end
		assert(#c.calls > 8)
	end
end)

test("turned outline is four lines", function()
	local c = fake()
	M.draw(c, opts(index(800, true, true), 1, nil))
	local lines = 0
	for _, k in c.calls do
		if k.kind == "line" and k.args[5] == LOOK.agent and k.args[6] == 1.5 then
			lines += 1
		end
	end
	assert(lines == 4, `expected 4 outline lines, got {lines}`)
end)

test("upright outline lies on the frame's edges", function()
	local c = fake()
	M.draw(c, opts(index(1400, true), 1, nil))
	local found = 0
	for _, k in c.calls do
		local a = k.args
		if k.kind == "rect" and a[5] == LOOK.agent and not a[6] then
			found += 1
			-- every strip touches the frame's box (100,200)-(1500,600), centred on an edge
			local cx, cy = a[1] + a[3] / 2, a[2] + a[4] / 2
			local on_x = math.abs(cx - 100) < 1 or math.abs(cx - 1500) < 1 or (cx > 99 and cx < 1501)
			local on_y = math.abs(cy - 200) < 1 or math.abs(cy - 600) < 1 or (cy > 199 and cy < 601)
			assert(on_x and on_y, "strip off the frame")
			assert(math.min(a[3], a[4]) <= 1.5 + 1e-9, "strip too thick")
		end
	end
	assert(found == 4, `expected 4 strips, got {found}`)
end)

test("badge: above the frame, before the dots, after the title, text inside", function()
	local c = fake()
	local o = opts(index(1400, true), 1, "Design Simple Website Request")
	M.draw(c, o)
	local b = badge_of(c)
	assert(b, "no badge")
	local left, top, w, h = b[1], b[2], b[3], b[4]
	assert(h == M.BADGE_H)
	assert(math.abs(top + h - (200 - M.GAP)) < 1e-9, "badge bottom not GAP above the frame")
	assert(left + w <= 100 + 1400 - M.DOTS_W - M.GAP + 1e-9, "badge under the working dots")
	local ts = texts(c)
	local title, label = ts[1], ts[2]
	assert(title.args[1] == "Day Trip / Desktop")
	local tw = c:measure_text(title.args[1], title.args[4])
	assert(left >= title.args[2] + tw + M.TITLE_GAP - 1e-9, "badge over the Screen's name")
	assert(label.args[1] == "Design Simple Website Request · In progress", label.args[1])
	local lo = label.args[4]
	assert(lo.baseline == "top" and lo.align == nil, "label placed by its top")
	local lw, lh = c:measure_text(label.args[1], lo)
	assert(label.args[2] >= left and label.args[2] + lw <= left + w + 1e-9, "label out of the badge sideways")
	assert(math.abs((label.args[3] + lh / 2) - (top + h / 2)) < 1e-9, "label not centred in the badge")
end)

test("long chat names are cut, then In progress alone, then the glyph", function()
	local long = string.rep("Design Simple Website Request ", 6)
	local c = fake()
	M.draw(c, opts(index(900, true), 1, long))
	local label = texts(c)[2]
	assert(label and string.find(label.args[1], "… · In progress$"), label and label.args[1])
	local b = badge_of(c)
	assert(b[1] >= 100, "badge left of the frame")

	c = fake()
	M.draw(c, opts(index(300, true), 1, long))
	label = texts(c)[2]
	assert(label and label.args[1] == "In progress", label and label.args[1])

	c = fake()
	M.draw(c, opts(index(250, true), 1, long))
	assert(#texts(c) == 1, "no room: glyph only")
	assert(badge_of(c), "glyph badge kept")
end)

test("cut keeps whole characters", function()
	local function measure(s)
		return utf8.len(s) or error("invalid UTF-8: " .. s)
	end
	assert(M.cut("héllo wörld", 6, measure) == "héllo…")
	assert(M.cut("abc", 3, measure) == "abc")
	assert(M.cut("abcdef", 1, measure) == nil)
end)

test("zoom: Canvas units scale by 1/zoom, no pan input at all", function()
	local c1, c2 = fake(), fake()
	M.draw(c1, opts(index(1400, true), 1, "Chat"))
	M.draw(c2, opts(index(1400, true), 2, "Chat"))
	local b1, b2 = badge_of(c1), badge_of(c2)
	assert(math.abs(b2[4] - b1[4] / 2) < 1e-9, "badge height not halved at zoom 2")
	assert(math.abs(texts(c2)[2].args[4].size - 6) < 1e-9)
	-- the same drawing for the same inputs: nothing depends on the view's x, y
	local c3 = fake()
	M.draw(c3, opts(index(1400, true), 1, "Chat"))
	assert(#c3.calls == #c1.calls)
	for k, call in c1.calls do
		for j, a in call.args do
			if type(a) == "number" then
				assert(a == c3.calls[k].args[j])
			end
		end
	end
end)

test("not at work: title only, no outline or badge", function()
	local c = fake()
	local o = opts(index(1400, false), 1, "Chat")
	M.draw(c, o)
	assert(badge_of(c) == nil)
	assert(#texts(c) == 1)
end)

test("moving a selection preserves a single title and status badge", function()
    local o = opts(index(1400, true), 1, "Chat")
    o.sel.f1 = true
    o.boxes = {f1={bounds={200, 300, 1400, 400}}}
    local still, moving = fake(), fake()
    o.selectedOnly = false
    M.draw(still, o)
    assert(#still.calls == 0)
    o.selectedOnly = true
    M.draw(moving, o)
    assert(#texts(moving)==2 and texts(moving)[1].args[2]==218 and badge_of(moving))
end)

print(`{passed} passed`)
