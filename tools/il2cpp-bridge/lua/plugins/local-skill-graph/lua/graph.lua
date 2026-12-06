-- A closed, typed DAG. No evaluation of text, dynamic method names, or timers.
local G={}
-- Ports: e = execution, n = number, u = native unit sequence.
local spec={
  cast={{},{go='e'}}, sequence={{go='e'},{first='e',second='e'}},
  repeatN={{go='e'},{body='e',after='e'},'count'}, ifHp={{go='e',threshold='n'},{yes='e',no='e'}},
  number={{},{value='n'},'value'}, add={{a='n',b='n'},{value='n'}}, multiply={{a='n',b='n'},{value='n'}},
  units={{},{targets='u'},'side','limit','order'},
  attack={{go='e',targets='u',amount='n'},{next='e'},'damageType'}, damage={{go='e',targets='u',amount='n'},{next='e'}}, heal={{go='e',targets='u',amount='n'},{next='e'}},
  sp={{go='e',targets='u',amount='n'},{next='e'}}, buff={{go='e',targets='u'},{next='e'},'buffId'}
}
local function need(x,m) if not x then error(m,0) end; return x end
local function keys(t,set,at)
  need(type(t)=='table',at..': expected object')
  for k in pairs(t) do need(set[k],at..': unexpected '..tostring(k)) end
end
local function arr(t,max,at)
  need(type(t)=='table' and #t<=max,at..': invalid length')
  local count=0; for k in pairs(t) do
    need(type(k)=='number' and k%1==0 and k>=1 and k<=#t,at..': not a dense array'); count=count+1
  end
  need(count==#t,at..': sparse array'); return t
end
local function int(v,lo,hi) return type(v)=='number' and v>=lo and v<=hi and v%1==0 end
local function ident(v) return type(v)=='string' and #v<=64 and v:match('^[%w_][%w_%.%-]*$') end
local function bounded(v) need(int(v,0,100000),'number outside [0, 100000]');return v end
function G.compile(w)
  keys(w,{format=true,enabled=true,charId=true,skillId=true,nodes=true,links=true},'workflow')
  need(w.format==1 and type(w.enabled)=='boolean','unsupported schema / missing permission')
  need(ident(w.charId) and w.charId:match('^char_') and type(w.skillId)=='string' and #w.skillId<=96 and w.skillId:match('^[%w_%.%-%[%]]+$'),'invalid operator/skill ID')
  local g={enabled=w.enabled,charId=w.charId,skillId=w.skillId,nodes={},inp={},out={},nums={},targets={}}
  for _,n in ipairs(arr(w.nodes,48,'nodes')) do
    need(type(n)=='table' and ident(n.id) and not g.nodes[n.id],'invalid or duplicate node id')
    local s=need(spec[n.kind],'unknown node: '..tostring(n.kind))
    local allowed={id=true,kind=true}; for i=3,#s do allowed[s[i]]=true end; keys(n,allowed,n.id)
    if n.kind=='cast' then need(not g.root,'multiple cast roots'); g.root=n.id
    elseif n.kind=='number' then bounded(n.value)
    elseif n.kind=='repeatN' then need(int(n.count,1,8),'repeat count must be 1..8')
    elseif n.kind=='units' then
      need(n.side=='self' or n.side=='allies' or n.side=='enemies','invalid target side')
      need(int(n.limit,1,12) and (n.side~='self' or n.limit==1),'target limit must be 1..12; self=1')
      need(n.order=='id' or n.order=='lowestHp','unknown target order')
    elseif n.kind=='attack' then need(n.damageType=='PHYSICAL' or n.damageType=='MAGICAL' or n.damageType=='PURE','invalid attack type')
    elseif n.kind=='buff' then need(ident(n.buffId),'invalid buff ID') end
    g.nodes[n.id]=n; g.inp[n.id]={}; g.out[n.id]={}
  end
  need(g.root,'no cast root')
  for _,l in ipairs(arr(w.links,96,'links')) do
    arr(l,4,'link'); need(#l==4,'link needs from/out/to/in')
    local a,o,b,i=l[1],l[2],l[3],l[4]; local na,nb=g.nodes[a],g.nodes[b]
    need(na and nb and type(o)=='string' and type(i)=='string','invalid link endpoint')
    local t=spec[na.kind][2][o]; need(t and t==spec[nb.kind][1][i],'incompatible link '..a..'.'..o..' -> '..b..'.'..i)
    need(not g.inp[b][i],'input already connected: '..b..'.'..i)
    g.inp[b][i]=a
    if t=='e' then need(not g.out[a][o],'execution fan-out requires sequence'); g.out[a][o]=b end
  end
  local seen,vis={},{}
  local function visit(id)
    if not id then return 0,0 end
    need(not vis[id],'cycle at '..id)
    if seen[id] then return seen[id][1],seen[id][2] end
    vis[id]=true
    local n=g.nodes[id]; local k=n.kind; local inputs=spec[k][1]
    for pin,t in pairs(inputs) do
      local src=need(g.inp[id][pin],'missing '..id..'.'..pin)
      if t~='e' then visit(src) end
    end
    local nexts=g.out[id]; local steps,writes=1,0
    local function child(pin,mul)
      if nexts[pin] then local s,h=visit(nexts[pin]); steps=steps+s*mul; writes=writes+h*mul end
    end
    if k=='cast' then need(nexts.go,'cast has no action'); child('go',1)
    elseif k=='sequence' then need(nexts.first and nexts.second,'sequence needs both branches'); child('first',1);child('second',1)
    elseif k=='repeatN' then need(nexts.body,'repeat has no body');child('body',n.count);child('after',1)
    elseif k=='ifHp' then
      need(nexts.yes or nexts.no,'condition has no branch')
      local a,b=visit(nexts.yes);local c,d=visit(nexts.no);steps=steps+math.max(a,c);writes=writes+math.max(b,d)
      need(g.nums[g.inp[id].threshold]<=100,'HP% must be 0..100')
    elseif k=='units' then g.targets[id]=n
    elseif k=='number' then g.nums[id]=n.value
    elseif k=='add' or k=='multiply' then
      local a,b=g.nums[g.inp[id].a],g.nums[g.inp[id].b]
      g.nums[id]=bounded(k=='add' and (a+b) or (a*b))
    else
      local target=g.targets[g.inp[id].targets]; need(target,'missing target selector')
      need((k~='damage' and k~='attack') or target.side=='enemies','damage only supports enemies')
      if k=='attack' then need(g.nums[g.inp[id].amount]<=1000,'attack scale must be 0..1000 percent') end
      need((k~='heal' and k~='sp') or target.side~='enemies','heal/SP only support own operators')
      writes=target.limit; child('next',1)
    end
    need(steps<=128 and writes<=64,'worst-case cast exceeds 128 steps or 64 writes')
    seen[id]={steps,writes}; vis[id]=nil; return steps,writes
  end
  g.steps,g.writes=visit(g.root)
  need(g.writes>0,'graph has no effect')
  for id in pairs(g.nodes) do need(seen[id],'orphan node: '..id) end
  return g
end
-- Observe and plan before changing the battle. A cast uses one target/HP snapshot.
function G.plan(g,ctx)
  local plan,cache={},{};local used=0
  local function run(id)
    if not id then return end;used=used+1;need(used<=g.steps,'execution budget')
    local n=g.nodes[id];local i,o=g.inp[id],g.out[id];local k=n.kind
    if k=='cast' then run(o.go)
    elseif k=='sequence' then run(o.first);run(o.second)
    elseif k=='repeatN' then for _=1,n.count do run(o.body) end;run(o.after)
    elseif k=='ifHp' then local hp=ctx.hp(); need(type(hp)=='number' and hp>=0 and hp<=100,'HP unavailable')
      if hp<g.nums[i.threshold] then run(o.yes) else run(o.no) end
    else
      local key=i.targets; if not cache[key] then
        local s=g.targets[key];cache[key]=arr(ctx.select(s),s.limit,'native targets')
      end
      for _,u in ipairs(cache[key]) do need(#plan<g.writes,'effect budget')
        plan[#plan+1]={kind=k,target=u,damageType=n.damageType,value=k=='buff' and n.buffId or g.nums[i.amount]}
      end
      run(o.next)
    end
  end
  run(g.root); return plan
end
return G
