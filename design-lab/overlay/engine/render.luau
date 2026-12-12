-- At most one outstanding render. Neither the request nor its reply is
-- persisted unless the user or agent actually makes a design or image.
--
-- Optional image generation rides the same local worker but has its own slot,
-- so shaders and images never block or replace each other. The worker offers
-- images (polls render_next with {images=true}) only when the person set up a
-- local generator on that machine; without that offer nothing is generated.
-- A prompt is handed only to the worker; status replies carry the ticket and
-- a state, never the prompt or anything else from the job.
return function(z, serve, lookup, accept, live)
    local current, serial = nil, 0
    local image = nil         -- the job queued or generating, if any
    local jobs = {}           -- ticket -> job, until collected or expired
    local worker = {seen=-1000, images=false}
    -- For live frames: "none" when no worker polls (answered at once, never
    -- queued), "busy" while it renders an export (it polls again after).
    local function worker_state()
        if current and current.taken and os.time() - current.start < 26 then return "busy" end
        -- (a first compile can keep a working renderer from polling for seconds)
        if os.time() - worker.seen > 10 then return "none" end
        return "ok"
    end
    local nextFrame, complete, wanted = require("./stream")(z, serve, lookup, worker_state)
    local LIVE_HOLD = 0.03    -- render_next waits this long for a live frame
    local IMAGE_ROW = {title="Generated image"}
    local NO_WORKER = "Start the local renderer with node design-lab/shaders/worker.cjs"

    serve("render_next", function(args)
        worker.seen = os.time()
        worker.images = type(args) == "table" and args.images == true
        if current and not current.taken then
            current.taken = true
            return current.request
        end
        if image and not image.taken and not image.reply and worker.images then
            image.taken, image.taken_at = true, os.time()
            return image.request
        end
        if type(args) == "table" and args.live then
            local req = nextFrame()
            if req then return req end
            -- (boards are playing: the next frame is usually a few ms away,
            -- so hold the poll briefly rather than send the worker to sleep)
            if wanted() then
                local waited = 0
                while waited < LIVE_HOLD and not (current and not current.taken) do
                    z.sleep(0.002):await()
                    waited += 0.002
                    req = nextFrame()
                    if req then return req end
                end
                if current and not current.taken then
                    current.taken = true
                    return current.request
                end
            end
        end
        return {idle=true}
    end, true)
    serve("render_result", function(args)
        worker.seen = os.time()
        if complete(args) then
            -- Reuse the reply for the next ready frame. Regular jobs still
            -- take precedence and idle renderers resume the normal poll.
            if args.more and not (current and not current.taken) and not (image and not image.taken) then
                local ready = nextFrame()
                if ready then return ready end
            end
            return {accepted=true}
        end
        if current and args.ticket == current.request.ticket and current.taken then
            current.reply = args
            return {accepted=true}
        end
        if image and image.taken and not image.reply and args.ticket == image.request.ticket then
            image.reply = {
                base64=if type(args.base64) == "string" and args.base64 ~= "" then args.base64 else nil,
                error=if type(args.error) == "string" then string.sub(args.error, 1, 200) else nil,
            }
            image.done = os.time()
            image = nil
            return {accepted=true}
        end
        return {expired=true}
    end, true)
    local function request(args)
        local row = lookup(args.id)
        assert(row.kind == "shader", "Pick a shader")
        if require("./image_effects")[row.id:sub(8)] then
            return {error="This filter needs the board underneath it. Use a live fill on a layer above the artwork."}
        end
        if current and os.time() - current.start < 26 then return {error="A shader is rendering. Try again shortly."} end
        local id = string.sub(row.id, 8)
        if id == "soft-shape" then id = "soft-shape-original" end
        local uniforms = args.uniforms
        if type(uniforms) == "table" then uniforms = z.json.encode(uniforms) end
        serial += 1
        local job = {start=os.time(), request={ticket=tostring(serial) .. "-" .. tostring(os.time()), id=id,
            text=args.text, time=args.time, uniforms=uniforms, preset=args.preset, gif=args.gif==true}}
        current = job
        repeat
            z.sleep(0.1):await()
        until job.reply or os.time()-job.start > (if job.taken then 23 else 3)
        if current == job then current = nil end
        if not job.reply then
            return {error=if job.taken then "Render timed out" else "Start the local renderer with node design-lab/shaders/worker.cjs"}
        end
        if job.reply.error then return {error=job.reply.error} end
        return accept(row, args, job.reply.base64)
    end
    serve("render_shader", request)
    z.tool({name="design_render",run=function(args)
        if args.still or args.gif then return request(args) end
        return live(args)
    end})

    -- Reuse the export slot. Only the bytes selected by the user cross
    -- the bridge. The worker cannot open a path provided by the plugin.
    local function artifact(data, zip)
        assert(#data <= 11200000, "Choose a file up to 8 MiB")
        assert(os.time()-worker.seen < 10, NO_WORKER)
        assert(not current or os.time()-current.start >= 26, "An export is running. Try again shortly.")
        serial += 1
        local job = {start=os.time(),request={ticket="artifact-"..serial.."-"..os.time(),
            kind="artifact",data=data,zip=zip}}
        current = job
        repeat z.sleep(0.05):await() until job.reply or os.time()-job.start >= 23
        if current == job then current = nil end
        assert(job.reply, "Artifact import timed out")
        assert(job.reply.artifact, job.reply.error or "Could not import this file")
        return job.reply.artifact,job.reply.warnings
    end

    -- ── image generation ────────────────────────────────────────────────
    local TAKE_WAIT = 25      -- seconds for the worker to pick a job up
    local RUN_WAIT = 100      -- seconds of generation (the provider stops at 90)
    local KEEP = 600          -- seconds a finished, uncollected image is held
    local PARKED = 2          -- finished, uncollected images held at most
    local POLL_WAIT = 20      -- one design_generate({ticket}) waits this long
    local UI_WAIT = 110       -- generate_image's own limit (callers allow 120)

    local function whole(v: any, lo: number, hi: number): boolean
        return v == nil or (type(v) == "number" and v == math.floor(v) and v >= lo and v <= hi)
    end

    local function fail(job, message)
        if not job.reply then job.reply, job.done = {error=message}, os.time() end
        if image == job then image = nil end
    end

    -- Expires the queued job when no worker takes it or its generator hangs,
    -- and drops results nobody came back for.
    local function sweep()
        local now = os.time()
        local job = image
        if job then
            if not job.taken and now - job.start > TAKE_WAIT then
                fail(job, if now - worker.seen <= 5 and not worker.images then "Image generation is not set up" else NO_WORKER)
            elseif job.taken and now - job.taken_at > RUN_WAIT then
                fail(job, "Image generation timed out")
            end
        end
        local parked = {}
        for ticket, j in jobs do
            if j.collected or (j.reply and now - j.done > KEEP) then
                jobs[ticket] = nil
            elseif j.reply then
                table.insert(parked, j)
            end
        end
        table.sort(parked, function(a, b) return a.done > b.done end)
        for i = PARKED + 1, #parked do jobs[parked[i].request.ticket] = nil end
    end

    local function start(args)
        if type(args) ~= "table" then args = {} end
        local prompt = args.prompt
        if type(prompt) ~= "string" or not string.find(prompt, "%S") then return nil, "Describe the image to generate" end
        local length = utf8.len(prompt)
        if not length then return nil, "Prompt must be text" end
        if length > 1000 then return nil, "Prompt is longer than 1000 characters" end
        if not whole(args.width, 256, 2048) or not whole(args.height, 256, 2048) then
            return nil, "Width and height must be whole numbers from 256 to 2048"
        end
        if not whole(args.seed, 0, 4294967295) then return nil, "Seed must be a whole number from 0 to 4294967295" end
        if args.did ~= nil and type(args.did) ~= "string" then return nil, "Expected a design id" end
        sweep()
        if image then return nil, "An image is generating. Try again shortly." end
        if os.time() - worker.seen > 30 then return nil, NO_WORKER end
        if not worker.images then return nil, "Image generation is not set up" end
        serial += 1
        local ticket = string.format("img-%d-%06x%06x", serial, math.random(0, 0xffffff), math.random(0, 0xffffff))
        local job = {start=os.time(), did=args.did, request={ticket=ticket, kind="image", prompt=prompt,
            width=args.width, height=args.height, seed=args.seed}}
        image, jobs[ticket] = job, job
        return job
    end

    -- Waits up to `limit` seconds. Returns the final reply (made into an
    -- image, once) or nil while the job is still queued or generating.
    local function settle(job, limit: number)
        local until_ = os.time() + limit
        while not job.reply do
            sweep()
            if job.reply then break end
            if os.time() >= until_ then return nil end
            z.sleep(0.1):await()
        end
        if job.collected then return {error="Unknown or expired ticket"} end
        job.collected = true
        jobs[job.request.ticket] = nil
        local reply = job.reply
        if reply.error or not reply.base64 then return {error=reply.error or "Could not generate this image"} end
        return accept(IMAGE_ROW, {did=job.did}, reply.base64)
    end

    -- For agents: tool calls end after 30 s and generation can take 90 s, so
    -- the first call queues the job and replies {ticket,status}; later calls
    -- with {ticket} wait up to 20 s each and reply {ticket,status} until the
    -- final {did,name,fill,...} or {error}.
    z.tool({name="design_generate", run=function(args)
        if type(args) ~= "table" then args = {} end
        if args.ticket ~= nil then
            sweep()
            local job = if type(args.ticket) == "string" then jobs[args.ticket] else nil
            if not job or job.ui or job.collected then return {error="Unknown or expired ticket"} end
            local done = settle(job, POLL_WAIT)
            if done then return done end
            return {ticket=job.request.ticket, status=if job.taken then "generating" else "queued"}
        end
        local job, err = start(args)
        if not job then return {error=err} end
        return {ticket=job.request.ticket, status="queued"}
    end})

    -- For the window: one call that waits for the image and replies
    -- {did,name,fill,...} or {error}. Its ticket is never handed out. Served
    -- safe so the Design is not held for the whole generation.
    serve("generate_image", function(args)
        local job, err = start(args)
        if not job then return {error=err} end
        job.ui = true
        local done = settle(job, UI_WAIT)
        if done then return done end
        job.collected = true
        fail(job, "Image generation timed out")
        jobs[job.request.ticket] = nil
        return {error="Image generation timed out"}
    end, true)
    return artifact
end
