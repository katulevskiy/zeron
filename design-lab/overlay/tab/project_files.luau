local ui = require("./pointer").ui
local M = {}

-- Send pictures one at a time. A project can be much larger than a single
-- service message. Never retransmit the image bytes as document metadata.
function M.open(zeron, ready, ticket, penOnly)
	local service = zeron.service()
	local function endPicker(action)
		if ticket then
			service:call("pen_picker", {action=action, ticket=ticket}):after(function() end, function() end)
		end
	end
	local function fail(why)
		endPicker("fail")
		zeron.toast("Open design · " .. tostring(why))
	end
	ui.open_files({ title = "Open design", pen_assets = true }):after(function(files)
		local f = files and files[1]
		if not f then
			endPicker("cancel")
			return
		end
		local filename = if type(f) == "table" then f.name or "" else ""
		local ext = filename:lower():match("%.([a-z]+)$")
		local pen = ext == "pen" or filename:lower():match("%.pen%.json$")
		if (ticket or penOnly) and not pen then return fail("Select a .pen file") end
		local artifact = if ext == "html" or ext == "htm" then "html" elseif ext == "zip" then "zip" else nil
		local name = if pen then filename:sub(1, if ext == "pen" then -5 else -10) else filename:gsub("%.[%w]+$", "")
		local pending = if artifact then ui.read_file(f, { base64 = true }) else ui.read_file(f)
		if artifact then
			zeron.toast("Importing static artwork locally…")
		elseif pen then
			zeron.toast("Opening " .. filename .. "…")
		end
		pending:after(function(text)
			local args = {
				text = text,
				name = if name ~= "" then name else nil,
				format = if pen then "pen" else artifact,
				source = if type(f) == "table" then f.path else nil,
			}
			local parts = if pen then f.penAssets or {} else {}
			local assets = {}
			local function nextItem(i)
				local item = parts[i]
				while item and not item.url:match("^%.?/?images/") do
					table.insert(assets, item)
					i += 1
					item = parts[i]
				end
				if not item then
					if #assets > 0 then
						args.assets = assets
					end
					if ticket then
						args.ticket, args.action, args.source = ticket, "import", nil
					end
					service:call(if ticket then "pen_picker" else "import", args, { timeout = 120 }):after(ready, fail)
				else
					service:call("image_put", { base64 = item.data }, { timeout = 60 }):after(function(img)
						table.insert(assets, { url = item.url, key = img.key })
						nextItem(i + 1)
					end, function()
						-- Let the existing missing-pictures picker repair this link.
						nextItem(i + 1)
					end)
				end
			end
			nextItem(1)
		end, fail)
	end, fail)
end

function M.listen(zeron, kind)
	local service = zeron.service()
	local function show(e, fallbackPage)
		local title = e.name or "Design"
		if not utf8.len(title) then title = "Design" end
		local tab = {kind=kind, title=title, icon="palette", data={key=e.did,did=e.did}}
		if utf8.len(tab.title) > 80 then tab.title = tab.title:sub(1, utf8.offset(tab.title, 80) - 1) .. "…" end
		if e.chat then tab.session = e.chat else tab.page = {plugin="design-lab",id=fallbackPage} end
		ui.invoke("plugin.design-lab.open_tab", tab)
	end
	ui.command {
		id="open-pen", title="Open .pen project…", menu="File",
		run=function()
			local panel = zeron.context("panel")
			M.open(zeron, function(result)
				if not result.did then return end
				show({chat=panel and panel.session, did=result.did, name=result.name}, "workspace")
				if result.warnings and result.warnings[1] then zeron.toast(result.warnings[1]) end
			end, nil, true)
		end,
	}
	service:on("pen_picker", function(e)
		service:call("pen_picker", {action="claim", ticket=e.ticket}):after(function(reply)
			if not reply.accepted then return end
			M.open(zeron, function(result)
				if result.error then zeron.toast(result.error) end
				if result.warnings and result.warnings[1] then zeron.toast(result.warnings[1]) end
			end, e.ticket)
		end, function() zeron.toast("Could not open the Pen picker") end)
	end)
	service:on("pen_opened", function(e)
		-- The active route may have changed while the picker was open.
		show(e, "designs")
	end)
end

function M.archive(uiHost, service, file, name, result, done, fail)
	local zip = uiHost.zip(file)
	local function add(i)
		local item = result.assets and result.assets[i]
		if not item then
			zip:close():after(done, fail)
			return
		end
		local function write(data)
			zip:add(item.name, data):after(function()
				add(i + 1)
			end, fail)
		end
		if item.key then
			service:call("image_get", { key = item.key }):after(function(img)
				write({ base64 = img.base64 })
			end, fail)
		else
			write(item.text)
		end
	end
	zip:add(name .. ".pen", result.text):after(function()
		add(1)
	end, fail)
end

function M.exports(source, Kit, L, Look, save)
	local function button(title, label, format)
		return ui.button({
			id = "lab-export-" .. format,
			label = label,
			tooltip = Kit.tip(L, label),
			h = 28,
			px = 5,
			rounded = 7,
			border = 0,
			items = "center",
			focus = { outline = 0 },
			bg = "#00000000",
			hover = { bg = L.hover },
			on_click = function()
				save(source, format)
			end,
			ui.text({ title, text_size = 12, weight = 500, color = L.fg, font = Look.UI }),
		})
	end
	return ui.row({
		items = "center",
		gap = 1,
		button(".pen", "Export Pen document beside its assets", "pen"),
		button(".zip", "Export Pen project with assets", "pen-project"),
	})
end
return M
