-- Only the worker can offer automatic raster generation. SVG markup and
-- chat-side tools are supplied by the agent, never inferred from a login.
local Designs = require("./designs")
local Edit = require("./edit")
local Images = require("./images")
local Resolve = require("./resolve")
local U = require("./util")
local svgTarget = require("./svg_target")

local function editable(draft, id)
    local f = draft:find(id)
    if not f then return nil, "The target layer no longer exists" end
    local node = f.node
    while f do
        if f.node.locked then return nil, "The target or its parent is locked" end
        f = if f.parent then draft:find(f.parent.id) else nil
    end
    return node
end

-- Resolve auto layout once per containing screen when explicit sizes are absent.
local function dimensions(draft, id, node, boxes)
    local w, h = node.width, node.height
    if type(w) ~= "number" or type(h) ~= "number" then
        if not boxes[id] then
            local ok, roots = pcall(draft.laid_out, draft, id)
            if ok then
                Resolve.walk(roots, function(n)
                    if n.__box then boxes[n.id] = n.__box end
                    return true
                end)
            end
        end
        local box = boxes[id] or {}
        w, h = box.w, box.h
    end
    if type(w) ~= "number" or type(h) ~= "number" or w <= 0 or h <= 0 then
        return 1024, 1024
    end
    local scale = math.min(2048 / math.max(w, h), math.max(1, 256 / math.min(w, h)))
    return math.clamp(math.round(w * scale), 256, 2048), math.clamp(math.round(h * scale), 256, 2048)
end

local function attach(d, bytes)
    local img = Images.put(bytes)
    local url = "media:" .. img.key
    Images.link(d.did, url, img.key)
    return {did=d.did, width=img.w, height=img.h, fill={type="image", url=url, mode="cover"}}
end

return function(z, controller, exclusive, tell_changed)
    local M = {}
    local recent = {}
    -- A newer request on the same live layer supersedes any earlier request.
    local latest = setmetatable({}, {__mode="k"})

    function M.state(chat)
        local info = controller.state()
        info.svg, info.media = true, true
        info.svgMethod = "Write SVG markup and insert editable layers with design_svg"
        info.imageMethod = if info.localImage then "Generate queues local images and applies them automatically"
            else "Use an authorized image tool available in this chat or a supplied asset, then design_media"
        info.recent = {}
        for i = #recent, 1, -1 do
            local item = recent[i]
            if item.chat == chat then
                local reply = controller.status(item.ticket)
                if reply and reply.status then
                    table.insert(info.recent, {did=item.did, layer=item.layer, ticket=item.ticket, status=reply.status})
                    if #info.recent >= 16 then break end
                end
            end
        end
        return info
    end

    -- All writes run under the same per-design lock as design_execute.
    local function apply(d, draft, layer, result, chat)
        local label = "Apply image"
        local ok, c = pcall(function()
            draft:update(layer, {fill=result.fill})
            draft:finish()
            return Designs.commit(d, label, "agent", chat)
        end)
        if not ok then
            Designs.rollback(d)
            result.error, result.status = "Could not apply the image", "failed"
            return result
        end
        tell_changed(d, c, "agent", label, chat)
        result.target, result.version, result.status = layer, d.version, "completed"
        return result
    end

    local function submit(d, draft, r, chat, boxes)
        local did, layer = d.did, r.layer
        r.did, r.expectedVersion = did, d.version
        local node, why = editable(draft, layer)
        if not node then
            r.status, r.error = "failed", why
            return
        end
        if r.kind == "svg" then
            if node.type ~= "frame" then
                r.status, r.error = "failed", "Use a frame as the SVG target"
            else
                r.status, r.tool = "needs_agent", "design_svg"
            end
            return
        end
        r.width, r.height = dimensions(draft, layer, node, boxes)
        local fill = U.deep_copy(node.fill)
        local marker = {}
        local ticket
        local function done(bytes)
            return exclusive(did, function()
                if not Designs.exists(did) then
                    return {status="conflict", did=did, target=layer, error="The design was deleted"}
                end
                local current = Designs.get(did)
                local edit = Edit.draft(current)
                local target, reason = editable(edit, layer)
                local result = attach(current, bytes)
                -- Other layers may have changed while the artist kept working.
                -- Never paint over a replacement, undo, lock or manual fill.
                if target ~= node or latest[node] ~= marker or not U.equal(target.fill, fill) then
                    result.status, result.target, result.version = "conflict", layer, current.version
                    result.error = reason or "Target changed. Inspect the layer before reusing this fill."
                    return result
                end
                -- We can yield waiting on the lock and storing the image.
                -- A job that timed out while waiting must never edit later.
                if controller.status(ticket).status ~= "generating" then
                    return {status="failed", error="Image request expired"}
                end
                latest[node] = nil
                return apply(current, edit, layer, result, chat)
            end)
        end
        local reply = controller.enqueue({did=did, prompt=r.prompt, width=r.width, height=r.height}, done)
        if not reply.ticket then
            if controller.state().localImage then
                -- Invalid prompts and full queues are not a reason to switch providers.
                r.status, r.error = "failed", reply.error
            else
                r.status, r.tool, r.reason = "needs_agent", "design_media", reply.error
            end
            return
        end
        ticket = reply.ticket
        latest[node] = marker
        r.status, r.ticket, r.tool = reply.status, reply.ticket, "design_generate"
        table.insert(recent, {ticket=r.ticket, did=did, layer=layer, chat=chat})
        if #recent > 64 then table.remove(recent, 1) end
    end

    function M.submit(d, draft, chat)
        local boxes = {}
        for _, request in draft.generation do
            local ok = pcall(submit, d, draft, request, chat, boxes)
            if not ok then
                request.status, request.error = "failed", "Could not schedule generation"
            end
        end
        return draft.generation
    end

    local function targeted(args, call, vector)
        if type(args.did) ~= "string" or type(args.target) ~= "string" or type(args.expectedVersion) ~= "number" then
            return {error="Supply did, target and expectedVersion from the current design"}
        end
        return exclusive(args.did, function()
            if not Designs.exists(args.did) then return {error="Design not found"} end
            local d = Designs.get(args.did)
            if d.version ~= args.expectedVersion then
                return {error="Design changed. Re-read the target before applying.", version=d.version, did=d.did}
            end
            local chat = call and call.chat
            if vector then return svgTarget(d, args, chat, tell_changed) end
            local draft = Edit.draft(d)
            local node, why = editable(draft, args.target)
            if not node then return {error=why, version=d.version} end
            return apply(d, draft, args.target, attach(d, args.base64), chat)
        end)
    end

    M.targeted = targeted
    z.tool({name="design_media", run=function(args, call)
        if args.target ~= nil or args.expectedVersion ~= nil then return targeted(args, call, false) end
        if type(args.did) ~= "string" then return {error="Supply a design id"} end
        return exclusive(args.did, function()
            return attach(Designs.get(args.did), args.base64)
        end)
    end})
    return M
end
