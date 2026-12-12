-- Exercise generated shaders and paint order with a stand-in for ZGX.
local source = ...
local tab = "../build/design-lab/tab/"
local index = require(tab .. "gpu_index")
local motion = { KEY = "playing", SPEED_KEY = "speed", playing = true, speed = 1 }
local function state(x)
	return {
		peek = function()
			return x
		end,
		get = function()
			return x
		end,
		set = function(_, v)
			x = v
		end,
	}
end
function motion.watch() end
function motion.has_live()
	return true
end
function motion.elapsed()
	return 1
end
function motion.mask(text, glyph, done)
	done({ text = text, glyph = glyph })
end
function motion.board(f, ...)
	f(...)
end
local compiled = 0
local function shader(code, opts)
	assert(not code:find("LAB_") and opts == nil)
	compiled += 1
	print("===WGSL===" .. code)
	return compiled
end
local function identity(x)
	return x
end
local named = {}
local mock = {
	state = function(k, x)
		named[k] = named[k] or state(x)
		return named[k]
	end,
	use_state = state,
	shader = shader,
	layer_shader = shader,
	on_cleanup = function() end,
	after = function(_, f)
		f()
	end,
	presence = function(get, f)
		return function()
			return f(get())
		end
	end,
	div = identity,
	image = identity,
	canvas = identity,
}
local timeline = require(tab .. "timeline")
timeline.use({ ui = mock })
function timeline.drawer()
	return function(c, root)
		table.insert(c, root.nodes)
	end
end
local req = require
local module = assert(loadstring(source))
setfenv(
	module,
	setmetatable({
		require = function(id)
			if id == "./pointer" then
				return { ui = mock }
			end
			if id == "./timeline" then
				return timeline
			end
			if id == "./draw" then
				return { listeners = {}, images = {}, draw_root = timeline.drawer() }
			end
			if id == "./motion" then
				return motion
			end
			return req(tab .. id:sub(3))
		end,
	}, { __index = getfenv() })
)
local G = module()
local function check(id, shape)
	local paint = { live = id, mode = "cover" }
	local box = { x = 0, y = 0, w = 300, h = 100 }
	local root = {
		id = "root",
		nodes = {
			{ id = "p", box = box, clip = true, n = 2, stroke = {}, fill = { { k = "solid" } } },
			{ id = "a", box = box, p = "p", fill = { { k = "solid" }, paint } },
			{ id = "b", box = box, p = "p", t = "text", text = { s = "after" } },
		},
	}
	local roots = state({ root })
	roots.rev = 1
	roots.items = state({})
	function roots:full()
		return root
	end
	local active = {}
	local render = G.board({ id = "test", view = state({ x = 0, y = 0, zoom = 1 }) }, roots, active, "d")
	local kids = render()
	if shape then
		kids = render()
	end
	assert(active[id], id)
	assert(#kids == 3)
	local before, after = {}, {}
	kids[1].draw_item(before, {})
	kids[3].draw_item(after, {})
	assert(before[1][1].fill and not before[1][1].stroke)
	assert(before[1][2].fill[1].k == "solid" and #before[1][2].fill == 1)
	assert(not before[1][3].text)
	assert(not after[1][1].fill and after[1][1].stroke and after[1][1].clip)
	assert(not after[1][2].fill and after[1][3].text)
	assert(root.nodes[2].fill[2] == paint)
	if id == "shader/aurora" then
		local d = timeline.normalize({
			duration = 1000,
			tracks = {
				a = {
					x = { { t = 0, v = 0, ease = "linear" }, { t = 1000, v = 30 } },
					scale = { { t = 0, v = 0.5 } },
					opacity = {
						{ t = 0, v = 0.6 },
					},
				},
			},
		})
		timeline.session.doc = d
		named["design-lab.timeline.active"]:set("d")
		local anim = render()
		assert(active.retained and active[id] and #anim == 3)
		local wrapper = anim[2]
		local track = wrapper[1]
		assert(wrapper.overflow == "hidden" and #track == 3)
		assert(track.x() == 75 and track.y() == 25 and track.opacity() == 0.6 and track.scale() == 0.5)
		named["design-lab.timeline.pos"]:set(500)
		assert(math.abs(track.x() - 90) < 0.001)
		local base, middle, top = {}, {}, {}
		anim[1].draw_item(base, {})
		track[1].draw_item(middle, {})
		anim[3].draw_item(top, {})
		assert(base[1][1].fill and base[1][2].hidden)
		assert(not middle[1][1].clip and middle[1][2].fill and middle[1][3].hidden)
		assert(top[1][2].hidden and top[1][3].text and top[1][1].stroke)
		d.tracks.p = d.tracks.a
		assert(render().id == "test" and not active.retained)
		named["design-lab.timeline.active"]:set(false)
		root.nodes[3].fill = { { live = "shader/gasfire" } }
		local mixed = render()
		assert(mixed[1].draw and not mixed[1].draw_item)
		assert(mixed[3].draw_item and not mixed[3].draw)
		root.nodes[3].fill = nil
	end
end
for k, v in index do
	check("shader/" .. k, v == "Shape")
end
check('shader/color-field\n\n{"u_colorA":"#ef0188","u_drift":0.12}')
check('glyph/shader/chrome-pro\nSpring\n{"u_speed":0.4}', true)
assert(compiled >= 6)
