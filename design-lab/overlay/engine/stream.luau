-- Live textures have no media keys. Bound both the number and lifetime
-- of in-flight frames, including when a window closes during a draw.
return function(z, serve, lookup)
    local queue, sent, serial = {}, {}, 0
    local function forget()
        local now = os.time()
        for ticket, frame in sent do
            if frame.expires <= now then sent[ticket] = nil end
        end
        while queue[1] and queue[1].expires <= now do table.remove(queue,1) end
    end
    serve("live_frame", function(args)
        local row = lookup(args.id)
        local shader, preset
        if row.kind == "preset" then
            shader, preset = string.match(row.id, "^preset/(.+)%-(%d+)$")
        elseif row.kind == "shader" then
            shader = string.sub(row.id,8)
            if shader == "soft-shape" then shader = "soft-shape-original" end
        end
        if not shader then return {error="No live shader"} end
        forget()
        if #queue >= 12 then return {error="Renderer busy"} end
        serial += 1
        local ticket = "live-" .. serial .. "-" .. os.time()
        local uniforms = args.uniforms
        if type(uniforms) == "table" then uniforms = z.json.encode(uniforms) end
        if type(uniforms) ~= "string" or #uniforms > 4096 then uniforms = nil end
        local req = {kind="live", ticket=ticket, id=shader, preset=tonumber(preset),
            time=(tonumber(args.time) or 0)%86400, uniforms=uniforms,
            text=if type(args.text)=="string" then string.sub(args.text,1,256) else nil}
        local frame = {request=req, expires=os.time()+8}
        table.insert(queue,frame)
        local delay = 0.012
        repeat
            z.sleep(delay):await()
            delay = math.min(0.07, delay * 1.15)
        until frame.reply or os.time() >= frame.expires
        sent[ticket] = nil
        return frame.reply or {error="No live frame from the renderer"}
    end, true)
    local function nextFrame()
        forget()
        local frame = table.remove(queue,1)
        if frame then
            sent[frame.request.ticket] = frame
            return frame.request
        end
        return nil
    end
    local function complete(args)
        local frame = sent[args.ticket]
        if not frame then return false end
        sent[args.ticket] = nil
        frame.reply = if type(args.base64)=="string" and #args.base64<3000000 then
            {base64=args.base64} else {error="Unable to play this shader"}
        return true
    end
    return nextFrame, complete
end
