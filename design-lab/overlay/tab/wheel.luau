-- Keep the wheel's exact destination separate from the last presented frame.
-- Fold a burst into one outstanding callback. Each new notch starts from
-- the displayed camera but compounds against the intended camera, including
-- when the cursor changes position. Pinch and small deltas stay direct.
return function(ui, view, present, reduced, lo, hi)
    local goal, origin, start
    local scheduled = false
    local function cancel()
        goal = nil
    end
    local function tick()
        scheduled = false
        if not goal then return end
        local t = math.clamp((ui.now() - start) / 32, 0, 1)
        if t == 1 then
            local target = goal
            goal = nil
            present(target.x, target.y, target.zoom)
            return
        end
        local f = 0.32 + 0.68 * t
        present(origin.x + (goal.x-origin.x)*f,
            origin.y + (goal.y-origin.y)*f,
            origin.zoom + (goal.zoom-origin.zoom)*f)
        scheduled = true
        ui.after(7, tick)
    end
    local function wheel(factor, ax, ay)
        local current = view:peek()
        if not current or factor == 1 then return end
        local base = goal or current
        local z = math.clamp(base.zoom * factor, lo, hi)
        if base.zoom == z then return end
        local ratio = z / base.zoom
        local x, y = ax + (base.x-ax)*ratio, ay + (base.y-ay)*ratio
        if math.abs(factor-1) < 0.06 or reduced() then
            cancel()
            present(x, y, z)
            return
        end
        goal, origin, start = {x=x, y=y, zoom=z}, current, ui.now()
        if not scheduled then tick() end
    end
    return wheel, cancel
end
