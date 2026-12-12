-- A stack of retained board segments and GPU-painted rectangles. Compile
-- only bundled modules, with numerical literal values from the live key.
local ui = require("./pointer").ui
local Motion = require("./motion")
local Timeline = require("./timeline")
local Draw = require("./draw")
local available = require("./gpu_index")
local G = {}
local programs, failed = {}, {}
local count = 0

local function literal(spec, value)
	local typ = spec[1]
	if value == nil then
		value = spec[2]
	end
	local function number(x)
		local n = tonumber(x)
		assert(n and math.abs(n) <= 1e9, "bad shader value")
		return string.format("%.9f", n)
	end
	if typ == "float" then
		return number(value)
	end
	if typ == "int" then
		return tostring(math.floor(tonumber(number(value))))
	end
	local nums = {}
	if type(value) == "string" and value:sub(1, 1) == "#" then
		for pair in value:sub(2):gmatch("%x%x") do
			table.insert(nums, tonumber(pair, 16) / 255)
		end
	elseif type(value) == "string" then
		for part in value:gmatch("[^,]+") do
			table.insert(nums, part)
		end
	elseif type(value) == "table" then
		nums = value
	end
	local args = {}
	for i = 1, tonumber(typ:sub(-1)) do
		args[i] = number(nums[i] or (if i == 4 then 1 else 0))
	end
	return typ .. "f(" .. table.concat(args, ",") .. ")"
end

local function compile(key, name, preset, values)
	if programs[key] then
		return programs[key]
	end
	if failed[key] or count >= 128 then
		return
	end
	local spec = require("./gpu_src/" .. name)
	local ok, shader = pcall(function()
		local uniforms = if values then Timeline.decode(values) else {}
		local base = spec.presets[preset or spec.default] or {}
		for k in uniforms do
			assert(spec.fields[k], "unknown uniform")
		end
		local code = spec.source:gsub("LAB_(u_[%w_]+)", function(k)
			return literal(spec.fields[k], uniforms[k] or base[k])
		end)
		if available[name] ~= "Procedural" then
			return ui.layer_shader(code, { fps = 120 })
		end
		return ui.shader(code, { fps = 120 })
	end)
	if ok then
		count += 1
		programs[key] = shader
		return shader
	end
	failed[key] = true
	print("design-lab GPU fallback", name, tostring(shader):sub(1, 200))
end

local function descriptor(id, cache, ready)
	if id:sub(1, 4) == "gif/" then
		local key = id:sub(5)
		if not Draw.images[key] then
			cache[id] = true
			return
		end
		return { image = Draw.images[key], name = "gif" }
	end
	local raw = id:gsub("^filter/[^/]+/", "")
	local glyph = raw:sub(1, 6) == "glyph/"
	raw = raw:gsub("^glyph/", "")
	local base, text, values = raw:match("^([^\n]+)\n([^\n]*)\n(.+)$")
	base = base or raw
	local name, preset = base:match("^preset/(.+)%-(%d+)$")
	name = name or base:match("^shader/(.+)$")
	if not available[name] or (glyph and available[name] ~= "Shape") then
		return
	end
	local program = compile(base .. "\n" .. (values or ""), name, tonumber(preset), values)
	if not program then
		return
	end
	local bitmap
	if available[name] == "Shape" then
		local k = (if glyph then "g:" else "m:") .. (text or "")
		if cache[k] == nil then
			if cache.n >= 16 then
				return
			end
			cache.n += 1
			cache[k] = false
			ui.after(0, function()
				Motion.mask(text, glyph, function(b)
					if not cache.alive then
						return
					end
					if b then
						cache[k] = b
						ready:set(ready:peek() + 1)
					end
				end)
			end)
		end
		bitmap = cache[k]
		if not bitmap then
			return
		end
	end
	return { program = program, name = name, image = bitmap, glyph = glyph }
end

-- The local camera is the same affine view used by ui.canvas. Crop
-- oversized 16:9 paints to their leaf box and then to all clipping parents.
local function element(e, view, speed, elapsed)
	local b, c = e.box, e.clip
	local function pos(axis, value)
		return function()
			local v = view:get()
			return if v then v[axis] + value * v.zoom else 0
		end
	end
	local function size(value)
		return function()
			local v = view:get()
			return if v then value * v.zoom else 0
		end
	end
	local a = {
		absolute = true,
		left = size(b.x - c.x),
		top = size(b.y - c.y),
		w = size(b.w),
		h = size(b.h),
		pointer_events = "none",
	}
	local crop = { 0, 0, 1, 1 }
	if e.mode == "cover" and not e.glyph then
		local k = (b.w / b.h) / (16 / 9)
		if k > 1 then
			crop = { 0, (1 - 1 / k) / 2, 1, 1 / k }
		else
			crop = { (1 - k) / 2, 0, k, 1 }
		end
	end
	local params = { { speed, elapsed, e.op, 0 }, crop }
	if e.name == "gif" then
		a.src = e.image
		a.fit = "cover"
		a.opacity = e.op
	elseif available[e.name] ~= "Procedural" then
		a.layer_shader = e.program
		a.layer_params = params
		a.layer_clock = speed > 0
		if e.image then
			a.src = e.image
			a.fit = if e.glyph then "fill" else "cover"
		else
			a.bg = "#00000001"
		end
	else
		a.bg_shader = e.program
		a.shader_params = params
		a.shader_clock = speed > 0
	end
	if e.radius > 0 then
		a.rounded = size(e.radius)
	end
	return ui.div({
		absolute = true,
		left = pos("x", c.x),
		top = pos("y", c.y),
		w = size(c.w),
		h = size(c.h),
		overflow = "hidden",
		pointer_events = "none",
		if a.src then ui.image(a) else ui.div(a),
	})
end

local function intersection(b, c)
	if not c then
		return b
	end
	local x, y = math.max(b.x, c.x), math.max(b.y, c.y)
	return { x = x, y = y, w = math.min(b.x + b.w, c.x + c.w) - x, h = math.min(b.y + b.h, c.y + c.h) - y }
end

local function plan(list, cache, ready, speed)
	local effects, ranges, active, skipped = {}, {}, {}, {}
	for _, root in list do
		local parents = {}
		local range = { first = #effects, slots = {} }
		ranges[root.id] = range
		for i, it in root.nodes or {} do
			local up = parents[it.p]
			local op = (if up then up.op else root.op0 or 1) * (it.op or 1)
			local clip = up and up.clip
			local hidden = it.hidden or (up and up.hidden)
			local b = it.box
			if (it.n or 0) > 0 then
				parents[it.id] = { op = op, hidden = hidden, clip = if it.clip then intersection(b, clip) else clip }
			end
			for j, p in it.fill or {} do
				if not p.live then
					continue
				end
				local area = intersection(b, clip)
				local e
				if
					not hidden
					and not it.xf
					and area.w > 0
					and area.h > 0
					and #effects < 8
					and j == #it.fill
					and (not p.gif or speed == 1)
				then
					e = descriptor(p.live, cache, ready)
				end
				if not e then
					skipped[p.live] = true
					continue
				end
				active[p.live] = true
				e.box, e.clip, e.op, e.mode = b, area, op * (p.op or 1), p.mode
				local shape = it.shape
				e.radius = if shape and shape.k == "ellipse"
					then math.min(b.w, b.h) / 2
					elseif shape and shape.r then shape.r[1] or 0
					else 0
				table.insert(effects, e)
				range.slots[i] = #effects
			end
		end
		range.last = #effects
	end
	for id in skipped do
		active[id] = nil
	end
	return effects, ranges, active
end

-- Preserve ancestor clip and opacity stack across a break in paint order.
-- Descendants and the strokes over them go onto the following canvas.
local function segment(root, range, pass)
	if not range or pass < range.first or pass > range.last then
		return
	end
	if range.first == range.last then
		return root
	end
	local part = table.clone(root)
	local slot = range.first
	part.nodes = {}
	for i, it in root.nodes do
		local cut = range.slots[i]
		local out = it
		if cut or slot ~= pass or (it.stroke and it.n) then
			out = table.clone(it)
			if cut or slot ~= pass then
				out.fill, out.text, out.icon = nil, nil, nil
				out.t = "frame"
			end
			if cut and slot == pass and #it.fill > 1 then
				out.fill = table.clone(it.fill)
				table.remove(out.fill)
			end
			if slot ~= pass then
				out.fx = nil
			end
			local last = cut or slot
			if it.stroke and it.n then
				for at, num in range.slots do
					if at <= i + it.n then
						last = math.max(last, num)
					end
				end
			end
			if last ~= pass then
				out.stroke = nil
			end
		end
		if cut then
			slot = cut
		end
		part.nodes[i] = out
	end
	return part
end

function G.board(spec, roots, native, did)
	local cache = { n = 0, alive = true }
	local ready = ui.use_state(0)
	local timeline = ui.state("design-lab.timeline.active", false)
	local st = ui.use_state(Motion.playing)
	local sp = ui.use_state(Motion.speed)
	Motion.watch(st, sp)
	local function picture(key)
		if cache["gif/" .. key] then
			ready:set(ready:peek() + 1)
		end
	end
	table.insert(Draw.listeners, picture)
	ui.on_cleanup(function()
		cache.alive = false
		local i = table.find(Draw.listeners, picture)
		if i then
			table.remove(Draw.listeners, i)
		end
	end)
	local function key()
		local list = roots:get()
		if not Motion.has_live(list) or timeline:get() == did then
			return "plain"
		end
		-- A drag can move a subtree, hide it or resize its clip. Use the
		-- editor's transformed drawing until the new layout is committed.
		for _, item in roots.items:get() do
			if item.live then
				return "plain"
			end
		end
		return tostring(roots.rev) .. "/" .. ready:get() .. "/" .. tostring(st:get()) .. "/" .. sp:get()
	end
	return ui.presence(key, function(tag)
		table.clear(native)
		if tag == "plain" then
			return ui.canvas(spec)
		end
		local speed = if st:peek() then sp:peek() else 0
		local effects, ranges, active = plan(roots:peek(), cache, ready, speed)
		if #effects == 0 then
			return ui.canvas(spec)
		end
		local elapsed = Motion.elapsed()
		local kids = { absolute = true, left = 0, top = 0, w_full = true, h_full = true, pointer_events = "none" }
		for pass = 0, #effects do
			if pass > 0 then
				table.insert(kids, element(effects[pass], spec.view, speed, elapsed))
			end
			local layer = table.clone(spec)
			layer.id = spec.id .. "-part-" .. pass
			layer.pointer_events = "none"
			layer.draw_item = function(c, item)
				local root = roots:full(item)
				if root then
					local part = segment(root, ranges[root.id], pass)
					if part then
						Motion.board(Timeline.drawer(did), c, part, item.live or false)
					end
				end
			end
			table.insert(kids, ui.canvas(layer))
		end
		for id in active do
			native[id] = true
		end
		return ui.div(kids)
	end, { absolute = true, left = 0, top = 0, w_full = true, h_full = true, pointer_events = "none" })
end
return G
