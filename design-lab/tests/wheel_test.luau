local create = require("../overlay/tab/wheel")
local now, nextTick, reduced = 0, nil, false
local ui = {
    now = function() return now end,
    after = function(ms, f)
        assert(not nextTick and ms > 0)
        nextTick = f
    end,
}
local current = {x=50,y=70,zoom=1}
local function draw(x,y,z) current = {x=x,y=y,zoom=z} end
local function advance(ms)
    now += ms
    local run = nextTick
    nextTick = nil
    run()
end
local wheel,cancel = create(ui, {peek=function() return current end}, draw, function() return reduced end, 0.02,25)
wheel(2,150,270)
assert(current.zoom>1 and current.zoom<2)
advance(8)
assert(current.x+current.zoom*100==150 and current.y+current.zoom*200==270)
-- Previous destination -50,-130,2. Compound against that goal.
wheel(2,10,20)
advance(32)
assert(current.zoom==4 and current.x==-110 and current.y==-280 and not nextTick)
wheel(2,30,45)
cancel()
draw(13,22,1)
advance(40)
assert(current.x==13 and current.zoom==1 and not nextTick)
wheel(1.01,0,0)
assert(current.zoom==1.01 and not nextTick)
reduced=true
wheel(100,12,10)
assert(current.zoom==25 and not nextTick)
wheel(0.0001,12,10)
assert(current.zoom==0.02 and not nextTick)
print("wheel: ok")
