-- Capture the display list up to a single paint once for each scene
-- revision. No picture or screen content outside this root is included.
return function(ui, source, done)
    local Draw = require("./draw")
    local root, at, layer = source.root, source.at, source.layer
    local it = root.nodes[at]
    local box = it.box
    if box.w < 1 or box.h < 1 then return done(nil) end
    local prefix = table.clone(root)
    local nodes = table.create(at)
    for i=1,at-1 do nodes[i]=root.nodes[i] end
    if layer > 1 then
        local base = table.clone(it)
        base.fill,base.n,base.stroke,base.fx = {},0,nil,nil
        for i=1,layer-1 do base.fill[i]=it.fill[i] end
        nodes[at]=base
    end
    prefix.nodes=nodes
    local ok, promise = pcall(ui.render_canvas, function(c)
        Draw.draw_root(c,prefix)
    end, {width=box.w,height=box.h,x=box.x,y=box.y,scale=math.min(1,768/math.max(box.w,box.h))})
    if not ok then return done(nil) end
    promise:after(function(png)
        done(if type(png)=="string" and #png<=3500000 then png else nil)
    end,function() done(nil) end)
end
