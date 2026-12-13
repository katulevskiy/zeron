-- Synthetic camera, asynchronous service and bitmap decoder.
local stream = require("../overlay/tab/streaming")
local overview = require("../overlay/engine/overview")
local function state(x)
    return {peek=function() return x end,set=function(v) x=v end}
end
local small = overview({
    {id="A",width=200,height=100,fill="#303030",children={
        {fill="#abcdef",x=10,y=20,width=50,height=70},
        {fill="#223344",x=290,width=50,height=70},
    }},
    {id="B",x=3000,width=300,height=200},
    {id="auto",width="fill",height=200},
    {id="hidden",width=100,height=200,enabled=false},
})
assert(#small==2 and #small[1][7]==1 and small[1][7][1][5]=="#abcdef")
local function pic(key,x)
    return {box={x=x,y=0,w=100,h=100},fill={{src="img:"..key}}}
end
local roots = state({
    {id="A",pending=small[1],nodes={pic("left",0),pic("left",5),pic("edge",550)}},
    {id="B",pending=small[2],nodes={pic("right",3000)}},
})
local view = state({x=0,y=0,zoom=1})
local detach = stream.watch(roots,view,state({w=500,h=300}))
assert(stream.order(roots,{"B","A"})[1]=="A")
local tasks,calls,fetches,settled={},{},{},{}
local function flush()
    local steps=0
    while #tasks>0 do
        steps+=1
        assert(steps<100,"queue failed to settle")
        table.remove(tasks,1)()
    end
end
local ui={
    after=function(_,f) table.insert(tasks,f) end,
    decode_image=function(s)
        return {after=function(_,ok,fail)
            if s=="corrupt" then fail() else ok("bitmap:"..s) end
        end}
    end,
}
local draw={images={},fetch=function(k,cb)
    table.insert(calls,k)
    assert(not fetches[k],"duplicate request")
    fetches[k]=cb
end}
local want = stream.queue(ui,draw,function(k)
    settled[k]=(settled[k] or 0)+1
end)
local function finish(key,bytes)
    local cb=assert(fetches[key],key)
    fetches[key]=nil
    cb(bytes)
    flush()
end
stream.moved(true)
flush()
assert(#calls==1 and calls[1]=="left")
view.set({x=-3000,y=0,zoom=1})
assert(stream.order(roots,{"A","B"})[1]=="B")
stream.moved()
flush()
assert(#calls==2 and calls[2]=="right")
finish("left","ok")
finish("right","yes")
assert(not fetches.edge and draw.images.right=="bitmap:yes")
-- Exports bypass distance. Their jobs share requests, never open a fourth slot.
for _,k in {"edge","edge","a","b","c"} do want(k) end
flush()
assert(#calls==5 and not fetches.c)
finish("b","valid")
assert(fetches.c)
finish("edge","ok")
finish("a","corrupt")
finish("a",nil)
finish("a","corrupt")
assert(settled.a==1 and draw.images.a==false and settled.edge==1)
finish("c","ok")
detach()
local old=#calls
stream.moved(true)
flush()
assert(#calls==old)
print("streaming: priorities, camera changes, coalescing, bounds, export and retry passed")
local a,b="p1-000000000000000080000","p1-aaaa000000000000fff00"
want(a)
want(b)
want("small")
flush()
assert(fetches[a] and not fetches[b] and fetches.small)
finish(a,"large")
assert(fetches[b])
finish(b,"large")
finish("small","small")
local reader=stream.reader({query=function(sql,params)
    assert(sql=="SELECT data FROM images WHERE key = ?" and #params==1)
    return {after=function(_,ok,fail)
        if params[1]=="old" then fail() else ok({{data=params[1]}}) end
    end}
end},function(k,cb) cb("fallback:"..k) end)
local got={}
for _,key in {"Zg","Zm8","Zm9v","old"} do reader(key,function(s) table.insert(got,s) end) end
assert(table.concat(got,",")=="Zg==,Zm8=,Zm9v,fallback:old")
print("streaming: local reads, padding, compatibility and large job pressure passed")
