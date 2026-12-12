-- The editor and its detached window share drafts. Only the user sends
-- a message, using the real chat's project, provider and permission picker.
local ui = require("./pointer").ui
local Kit = require("./kit")
local Look = require("./look")
local z = require("../zeron")("design-lab")
local drafts = ui.state("lab.pending.reviews", {} :: any)
local M = {}

local function update(did, notes)
    local copy = table.clone(drafts:peek())
    copy[did] = if #notes > 0 then notes else nil
    drafts:set(copy)
end

function M.add(did, pin)
    if not did or type(pin.text) ~= "string" then return end
    local notes = table.clone(drafts:peek()[did] or {})
    for i, old in notes do
        if pin.id and pin.id == old.id then
            notes[i] = pin
            update(did, notes)
            return
        end
    end
    table.insert(notes, pin)
    update(did, notes)
end

local function reference(source, notes, text)
    local ids = source.selection:peek() or {}
    local header = "Design Lab · " .. (source.name or "Design") .. " (did=" .. source.did .. ")"
    local lines = {header, "Use design_state for this board. Apply requested edits here with design_execute and expectedVersion. Inspect the result."}
    if #ids > 0 then table.insert(lines,"Selected layers: " .. table.concat(ids,", ")) end
    if #notes > 0 then
        table.insert(lines, "Review these pinned revisions together:")
        for i, note in notes do
            local target = "screen " .. tostring(note.screen or "?")
            if note.node then target ..= ", layer " .. tostring(note.node) end
            if note.id then target ..= ", comment " .. tostring(note.id) end
            if note.x and note.y then target ..= string.format(" at %.1f, %.1f", note.x, note.y) end
            table.insert(lines, tostring(i) .. ". [" .. target .. "] " .. note.text)
        end
    end
    table.insert(lines, text)
    return table.concat(lines, "\n")
end

function M.attach(source, sid, text)
    local did = source.did
    local msg = reference(source, drafts:peek()[did] or {}, text or "")
    if #msg > 18000 then
        z.toast("That draft is too long. Remove a few pins or shorten the message.")
        return false
    end
    if sid then z.open({session=sid}) else z.open("home") end
    ui.invoke("zeron.compose.insert", {text=msg, session=sid, newDraft=sid == nil})
    ui.invoke("plugin.design-lab.open_tab", {
        page={plugin="design-lab",id="workspace"}, kind="design", icon="palette",
        title=string.sub(source.name or "Design",1,80),
        data={key=did,did=did,alongside=true},
    })
    update(did, {})
    return true
end

function M.editor(shell, source, session, dark)
    local did = source.did
    local sid = if session then session.id else nil
    local L = Look.of(dark)
    local prompt = ui.state("lab.draft." .. did, "")
    local expanded = ui.use_state(false)
    local function review()
        if M.attach(source, sid, prompt:peek()) then
            prompt:set("")
            expanded:set(false)
        end
    end
    local function queue()
        local rows = {}
        for i,note in drafts:peek()[did] or {} do
            local function remove()
                local list = table.clone(drafts:peek()[did] or {})
                table.remove(list,i)
                update(did, list)
            end
            table.insert(rows, ui.row {w_full=true,items="center",gap=6,
                ui.text {tostring(i) .. ". " .. note.text, truncate=true, min_w=0, grow=1, text_size=12, color=L.fg},
                Kit.button(L,{label="Remove",kind="ghost",h=26,on_click=remove})})
        end
        return ui.scroll {w_full=true,h=math.min(#rows*30,120),ui.column {w_full=true, gap=4,table.unpack(rows)}}
    end
    local function count() return #(drafts:get()[did] or {}) end
    return ui.column {w_full=true,h_full=true,
        ui.div {w_full=true,grow=1,basis=0,min_h=0,shell},
        ui.column {w_full=true,shrink=0,p=8,gap=6,bg=L.canvas,
            ui.presence(function()
                if not expanded:get() or count()==0 then return "" end
                local keys = {}
                for _,n in drafts:get()[did] do table.insert(keys, tostring(n.id) .. n.text) end
                return table.concat(keys,"|")
            end, function(k)
                return if k=="" then ui.div {h=0} else queue()
            end, {w_full=true}),
            ui.row {w_full=true,items="center",gap=6,
                ui.presence(function() return tostring(count()) end,function(n)
                    if n=="0" then return ui.div {w=0} end
                    return Kit.button(L,{label=n .. (if n=="1" then " pin" else " pins"),icon="message",
                        on_click=function() expanded:set(not expanded:peek()) end})
                end,{shrink=0}),
                ui.input {id="lab-agent-brief",grow=1,min_w=0,h=34,px=10,rounded=9,border=0,
                    bg=L.field,color=L.fg,text_size=13,font=Look.UI,value=prompt,label="Ask agent about design",
                    placeholder=function()
                        local n = #(source.selection:get() or {})
                        return if n>0 then "Ask agent about selection ("..n..")" else "Ask agent about this board…"
                    end,
                    on_key=function(e)
                        if e.key=="Enter" or e.key=="Return" then review() return true end
                        return false
                    end},
                Kit.button(L,{id="lab-attach",label=if sid then "Add to chat" else "Open in chat",kind="primary",h=34,on_click=review}),
            },
        },
    }
end

return M
