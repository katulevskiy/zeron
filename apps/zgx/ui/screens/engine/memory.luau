-- Memory running low (src/memory_guard.rs says, as shared state `engine.memory`: `{ pressure, mode, locked, agents, free_gb, total_gb }`): from Elevated up, the three heaviest agents with a way to stop each one's build or the agent itself; dismissed until the level rises.

local sessions = require("@account/sessions")
local Icon = require("@ds/icon")
local Button = require("@ds/button")
local IconButton = require("@ds/icon_button").IconButton
local FadeText = require("@ds/fade_text")
local glass = require("@ds/glass")
local control = require("@ds/control")
local toast = require("@ds/toast")
local locale = require("@ds/locale")

local M = {}

type Heaviest = { pid: number, name: string, gb: number }
type Agent = { pid: number, chat: string?, program: string, gb: number, heaviest: Heaviest? }

local RANK: { [string]: number } = { normal = 0, elevated = 1, critical = 2 }

local memory = ui.shared("engine.memory", { pressure = "normal", mode = "warn", locked = false, agents = {} })
local dismissed = ui.state("engine_memory_dismissed", 0)
local stopping = ui.state("engine_memory_stopping", {} :: { [string]: boolean })

local function level(): number
	local m = memory:get()
	if m == nil or m.mode == "off" then
		return 0
	end
	return RANK[m.pressure] or 0
end

local function critical(): boolean
	return level() >= 2
end

local function tone(): string
	return if critical() then "danger" else "warning"
end

function M.call_stop(pid: number, whole: boolean): any
	return ui.call("engine.memory_stop", { pid = pid, whole = whole })
end

local function stop(pid: number, whole: boolean)
	local key = `{pid}:{if whole then "agent" else "build"}`
	if stopping:peek()[key] then
		return
	end
	stopping:set_key(key, true)
	M.call_stop(pid, whole):after(function()
		stopping:set_key(key, nil)
	end, function(err: any)
		stopping:set_key(key, nil)
		toast.show {
			title = locale.s("engine.memory.not_stopped"),
			body = if type(err) == "table" and err.message then tostring(err.message) else nil,
			tone = "danger",
		}
	end)
end

local function busy(pid: number, whole: boolean): () -> boolean
	local key = `{pid}:{if whole then "agent" else "build"}`
	return function(): boolean
		return stopping:get()[key] == true
	end
end

local function title_of(a: Agent): string
	if a.chat then
		local now = sessions.now:get()
		for _, list in { now.chats or {}, now.archived or {} } do
			for _, c in list do
				if c.id == a.chat and c.title and c.title ~= "" then
					return c.title
				end
			end
		end
	end
	return a.program
end

local function detail_of(a: Agent): string
	local size = locale.s("engine.memory.size", { gb = string.format("%.1f", a.gb) })
	if a.heaviest then
		return locale.s("engine.memory.with_build", {
			size = size,
			name = a.heaviest.name,
			build = locale.s("engine.memory.size", { gb = string.format("%.1f", a.heaviest.gb) }),
		})
	end
	if title_of(a) == a.program then
		return size
	end
	return `{a.program} · {size}`
end

local function AgentRow(row: State<Agent>): Node
	local pid = row:peek().pid
	return ui.row {
		id = `memory-agent-{pid}`,
		w_full = true,
		gap = "$space.2",
		items = "center",
		ui.column {
			grow = 1,
			min_w = 0,
			FadeText {
				function(): string
					return title_of(row:get())
				end,
				w_full = true,
				text_size = "$font.size.sm",
				weight = "$font.weight.medium",
				color = "$text.primary",
			},
			FadeText {
				function(): string
					return detail_of(row:get())
				end,
				w_full = true,
				text_size = "$font.size.xs",
				color = "$text.secondary",
			},
		},
		ui.show(function(): boolean
			return row:get().heaviest ~= nil
		end, Button {
			ui.t("engine.memory.stop_build"),
			id = `memory-stop-build-{pid}`,
			tooltip = locale.s("engine.memory.stop_build_tip"),
			size = "xs",
			tone = "secondary",
			shrink = 0,
			busy = busy(pid, false),
			on_click = function()
				stop(pid, false)
			end,
		}),
		Button {
			ui.t("engine.memory.stop_agent"),
			id = `memory-stop-agent-{pid}`,
			tooltip = locale.s("engine.memory.stop_agent_tip"),
			size = "xs",
			tone = "ghost",
			shrink = 0,
			busy = busy(pid, true),
			on_click = function()
				stop(pid, true)
			end,
		},
	}
end

local function Card(): Node
	local agents = ui.computed(function(): { Agent }
		local m = memory:get()
		return if m and m.agents then m.agents else {}
	end)
	local card = glass.style({
		id = "memory-banner",
		role = "alert",
		live = "assertive",
		label = ui.t("engine.memory.title"),
		w = "$zeron.toast.width",
		rounded = "$radius.xl",
		ui.column {
			w_full = true,
			rounded = "$radius.xl",
			bg = function(): string
				return `$zeron.tone.{tone()}.wash`
			end,
			pl = "$space.4",
			pr = "$space.2",
			py = "$space.3",
			gap = "$space.3",
			ui.row {
				w_full = true,
				gap = "$space.3",
				items = "start",
				ui.div {
					pt = ui.raw(1, "centres the 16 glyph on an 18 line"),
					shrink = 0,
					color = function(): string
						return `$zeron.tone.{tone()}.ink`
					end,
					Icon { name = "danger-triangle", size = 16 },
				},
				ui.column {
					grow = 1,
					min_w = 0,
					gap = "$zeron.space.hair",
					ui.text {
						function(): string
							return if critical() then locale.s("engine.memory.title_critical") else locale.s("engine.memory.title")
						end,
						text_size = "$font.size.md",
						line_height = "$font.line.md",
						weight = "$font.weight.medium",
						color = "$text.primary",
						wrap = true,
					},
					ui.text {
						function(): string
							local m = memory:get()
							local free = if m and m.free_gb and m.total_gb and m.total_gb > 0
								then locale.s("engine.memory.free", { free = string.format("%.1f", m.free_gb), total = string.format("%.0f", m.total_gb) }) .. " "
								else ""
							local next = if m and m.mode == "autoStop" then locale.s("engine.memory.auto") else locale.s("engine.memory.warn")
							return free .. next
						end,
						text_size = "$font.size.sm",
						line_height = "$font.line.sm",
						color = "$text.secondary",
						wrap = true,
					},
				},
				ui.div {
					mt = ui.raw(-4, "as far from the top as from the end"),
					theme = { zeron = { icon_button = { radius = control.nest("$radius.xl", 1, "$space.2") } } },
					shrink = 0,
					IconButton {
						id = "memory-dismiss",
						icon = "close",
						label = locale.t("common.dismiss"),
						size = "sm",
						tone = "quiet",
						tooltip = false,
						on_click = function()
							dismissed:set(level())
						end,
					},
				},
			},
			ui.each(agents, function(_a: Agent, _i: number, row: State<Agent>): Node
				return AgentRow(row)
			end, {
				key = function(a: Agent): number
					return a.pid
				end,
				w_full = true,
				gap = "$space.2",
				pr = "$space.2",
			}),
		},
	}, "menu")
	card.border_color = function(): string
		return `$zeron.tone.{tone()}.edge`
	end
	return ui.column(card)
end

M.Banner = ui.component(function(): Node
	ui.effect(function()
		if level() == 0 and dismissed:peek() ~= 0 then
			dismissed:set(0)
		end
	end)
	return ui.presence(function(): string
		return if level() >= 1 and level() > dismissed:get() then "shown" else ""
	end, function(kind: string): Node
		if kind == "" then
			return ui.div { w = 0, h = 0 }
		end
		return Card()
	end)
end)

return M
