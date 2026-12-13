local ui = require("./pointer").ui
local zeron = require("../zeron")("design-lab")
local assets = require("./assets")
local M = {}

local function report(why)
    zeron.toast("Design Lab · " .. tostring(why))
end

local function warnings(result)
    if result.warnings and #result.warnings > 0 then report(result.warnings[1]) end
end

function M.save(source, format)
    if source.save and source.save:peek() ~= "saved" then
        report("Wait for the current edit to finish saving")
        return false
    end
    local service = zeron.service()
    local archive = format == "pen-project"
    local extension = if archive then "zip" else format
    service:call("export", {did=source.did, format=format}, {timeout=120}):after(function(result)
        warnings(result)
        local name = string.gsub(result.name or "Design", "[/\\:%c]", "-")
        local filename = name .. "." .. extension
        local title = if format=="pen" then "Save .pen beside its assets" else "Save design copy"
        ui.save_file({title=title, name=filename}):after(function(file)
            if not file then return end
            local function saved() report("Saved " .. (file.name or filename)) end
            if archive then
                require("./project_files").archive(ui, service, file, name, result, saved, report)
            else
                ui.write_file(file, result.text):after(saved, report)
            end
        end, report)
    end, report)
    return true
end

function M.merge(source)
    ui.open_files({title="Merge feedback from a review copy"}):after(function(files)
        if not files or not files[1] then return end
        ui.read_file(files[1]):after(function(text)
            zeron.service():call("review_merge", {did=source.did, text=text}):after(function(res)
                warnings(res)
                report(tostring(#res.added) .. " new comments · " .. tostring(res.replies) .. " replies")
            end, report)
        end, report)
    end, report)
end

local function apply(edit, ids, fill, label)
    local ops = {}
    for _,id in ids do table.insert(ops, {op="update", id=id, props={fill=fill}}) end
    edit(ops, label)
end

function M.actions(source, selection, edit, actions)
    local function add(label, run)
        table.insert(actions, {section="Design Lab", label=label, icon="palette", run=run})
    end
    add("Open in second window", function() require("./dev").open(source.did, source.name) end)
    add("Export .pen copy…", function() M.save(source, "pen") end)
    add("Export Pen project with assets…", function() M.save(source, "pen-project") end)
    add("Merge review comments…", function() M.merge(source) end)
    add("Fill from local image…", function()
        local ids = table.clone(selection())
        if #ids == 0 then report("Select a layer first") return end
        ui.open_files({title="Choose an image"}):after(function(files)
            if not files or not files[1] then return end
            assets.read_base64(files[1], function(bytes)
                if not bytes then report("Could not read this image") return end
                zeron.service():call("image_put", {did=source.did,base64=bytes,localMedia=true}):after(function(img)
                    apply(edit, ids, {type="image",url="media:" .. img.key,mode="cover"}, "Local image")
                end, report)
            end)
        end, report)
    end)
    for _,kind in {"image", "SVG"} do
        add("Draft " .. kind .. " request for agent…", function()
            local ids = selection()
            local target = if #ids>0 then "layers " .. table.concat(ids,", ") else "a new layer"
            local task = if kind == "SVG" then "Draw original editable SVG paths as native vector layers."
                else "Use an available on-device model or my enabled GPT Image tool if authorized. Import the result with zeron plugin design-image and apply its fill. Do not use Pen or another provider."
            source.compose("Design Lab " .. source.did .. ", " .. target .. ". " .. task .. " Brief: ")
        end)
    end
    for _,row in require("../catalog") do
        if row.kind == "shader" and row.picture then
            add("Shader " .. row.title, function()
                local ids = selection()
                if #ids == 0 then report("Select a layer first") return end
                apply(edit, ids, require("../material")(row), row.title)
            end)
        end
    end
end

return M
