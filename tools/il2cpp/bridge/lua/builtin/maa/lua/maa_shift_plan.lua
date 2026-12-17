-- Pure infrastructure shift planner; plans that cannot be verified are never sent.
local B=DTNEXT_BATTLE
local P={}
local function fail(s) error(s,0) end
local function need(ok,s) if not ok then fail(s) end end
local function array(x,max)
  need(type(x)=='table' and #x<=max,'排班数组无效')
  local n=#x; local actual=0
  for k in pairs(x) do need(type(k)=='number' and k%1==0 and k>=1 and k<=n,'排班数组不连续');actual=actual+1 end
  need(actual==n,'排班数组不连续')
  return x
end
local function copy(t) local r=B.array();for i,v in ipairs(t)do r[i]=v end;return r end
function P.equal(a,b)
  if not a or not b or #a~=#b then return false end
  for i,v in ipairs(a)do if b[i]~=v then return false end end
  return true
end
P.order={'Power','Office','Control','Mfg','Trade','Reception','Recycle','Dorm','Processing'}
P.keys={Power='power',Office='hire',Control='control',Mfg='manufacture',Trade='trading',
  Reception='meeting',Recycle='recycle',Dorm='dormitory',Processing='processing'}
local function named(snapshot,v)
  if type(v)=='number' then return snapshot.chars[v] and v end
  need(type(v)=='string' and #v>0 and #v<=128,'干员名称或实例 ID 无效')
  local ids=snapshot.names[v]
  if ids and #ids==1 then return ids[1] end
  if ids and #ids>1 then fail('干员名称不唯一，请使用实例 ID：'..v) end
end
local function knownKeys(t, allowed,label)
  need(type(t)=='table',label..' 必须为对象')
  for k in pairs(t) do need(allowed[k],label..' 不支持字段 '..tostring(k)) end
end
local function intersect(a,b)
  for _,id in ipairs(a)do if id>0 and b[id]then return true end end
  return false
end
function P.plan(s,opt)
  local mode=opt.mode or 0
  need(mode==0 or mode==10000 or mode==20000,'未知换班模式')
  local threshold=opt.threshold or .3
  need(type(threshold)=='number' and threshold>=0 and threshold<=1,'threshold 必须在 0 到 1 之间')
  local requested=opt.facility and array(opt.facility,16) or P.order
  local selected,order={},{}
  for _,kind in ipairs(requested)do
    need(P.keys[kind],'当前适配不支持设施 '..tostring(kind))
    if not selected[kind] then selected[kind]=true;order[#order+1]=kind end
  end
  if mode==0 then order=P.order end
  local scoped,targets,claimed,retired,decisions={},{},{},{},B.array()
  for _,r in ipairs(s.rooms)do if selected[r.kind] then scoped[r.id]=true end end
  local custom,groups
  if mode==10000 then
    local doc=opt.schedule
    need(type(doc)=='table','自定义模式需要 schedule')
    if doc.plans then
      local plans=array(doc.plans,64)
      local i=opt.plan_index or 0
      need(type(i)=='number' and i%1==0 and i>=0 and i<#plans,'无效的排班索引')
      custom=plans[i+1]
    else need(opt.plan_index==nil or opt.plan_index==0,'单班排班只能使用索引 0');custom=doc end
    knownKeys(custom,{name=true,description=true,description_post=true,period=true,duration=true,rooms=true,groups=true,drones=true,Fiammetta=true},'排班')
    for _,key in ipairs({'drones','Fiammetta'})do
      local feature=custom[key]
      need(feature==nil or (type(feature)=='table' and feature.enable==false),'当前不能自动执行 '..key)
    end
    need(type(custom.rooms)=='table','自定义排班需要 rooms')
    do
      need(type(custom.rooms)=='table','rooms 必须为对象')
      local roomKeys={}
      for _,key in pairs(P.keys)do roomKeys[key]=true end
      for k in pairs(custom.rooms)do need(roomKeys[k],'当前不支持排班设施 '..tostring(k))end
    end
    groups={}
    for _,g in ipairs(array(custom.groups or {},64))do
      knownKeys(g,{name=true,operators=true},'干员编组')
      need(type(g.name)=='string' and #g.name>0 and #g.name<=128 and not groups[g.name],'干员编组名无效或重复')
      groups[g.name]=array(g.operators,16)
    end
  end
  local function eligible(id,r,used)
    local c=s.chars[id]
    if not c or c.locked or used[id] or claimed[id] then return false end
    if c.room and c.room~=r.id and not scoped[c.room] then return false end
    if r.kind=='Dorm' then return c.mood<1 and (not c.room or c.room==r.id or retired[id]) end
    return c.mood>0 and c.mood>=threshold
  end
  local function roster(r,used,onlyIdle)
    local candidates={}
    for id,c in pairs(s.chars)do
      if eligible(id,r,used) and (not onlyIdle or not c.room or c.room==r.id or retired[id]) then
        candidates[#candidates+1]=id
      end
    end
    table.sort(candidates,function(a,b)
      local x,y=s.chars[a],s.chars[b]
      if x.mood~=y.mood then
        if r.kind=='Dorm' then return x.mood<y.mood end
        return x.mood>y.mood
      end
      return a<b
    end)
    return candidates
  end
  local function desired(r,spec,fallback)
    local got,used=B.array(),{}
    local function add(id)
      if #got<r.capacity and id and eligible(id,r,used) then got[#got+1]=id;used[id]=true;return true end
    end
    if mode==20000 then
      local choices=r.presets or {}
      local start=0
      for i,t in ipairs(choices)do if P.equal(r.members,t)then start=i;break end end
      for i=1,#choices do
        local index=(start+i-1)%#choices+1
        local row=choices[index]
        local valid,seen,count=#row==r.capacity,{},0
        for _,id in ipairs(row)do
          if id>0 then count=count+1;if not eligible(id,r,seen) or (s.chars[id].room and s.chars[id].room~=r.id and not retired[id])then valid=false end;seen[id]=true end
        end
        if valid and count>0 and not P.equal(row,r.members) then return copy(row),index-1 end
      end
      return nil
    elseif mode==10000 and not fallback then
      if not spec then return nil end
      knownKeys(spec,{skip=true,operators=true,candidates=true,autofill=true,use_operator_groups=true,sort=true,product=true},'房间排班')
      for _,k in ipairs({'skip','autofill','use_operator_groups'})do need(spec[k]==nil or type(spec[k])=='boolean',k..' 必须为布尔值')end
      if spec.skip==true then return nil end
      if spec.product~=nil then need(type(spec.product)=='string' and r.product==spec.product,'当前产物与排班预期不一致：'..r.id) end
      need(spec.sort==nil or spec.sort==true or spec.sort==false,'sort 参数无效')
      local preferred=array(spec.operators or {},32)
      if spec.use_operator_groups then
        for _,g in ipairs(preferred)do
          local members=groups[g];need(members,'未找到干员编组 '..tostring(g))
          local group,seen,ok={}, {}, #members>0 and #members<=r.capacity
          for _,v in ipairs(members)do
            local id=named(s,v)
            if not id or not eligible(id,r,seen)then ok=false else seen[id]=true;group[#group+1]=id end
          end
          if ok then for _,id in ipairs(group)do add(id)end;break end
        end
      else for _,v in ipairs(preferred)do add(named(s,v))end end
      local alternatives=array(spec.candidates or {},32)
      need(#alternatives==0 or spec.autofill~=true,'候补与 autofill 不可同时设置')
      for _,v in ipairs(alternatives)do
        local id=named(s,v); local c=s.chars[id]
        if c and (not c.room or c.room==r.id) then add(id) end
      end
      if spec.autofill==true then for _,id in ipairs(roster(r,used,true))do add(id)end end
      if #got==0 then return nil end
      if spec.sort~=true then
        local order,seen=B.array(),{}
        for _,id in ipairs(r.members)do if used[id] and not seen[id]then order[#order+1]=id;seen[id]=true end end
        for _,id in ipairs(got)do if not seen[id]then order[#order+1]=id end end
        got=order
      end
    else
      for _,id in ipairs(r.members)do if id>0 then add(id)end end
      for _,id in ipairs(roster(r,used,true))do add(id)end
      if #got==0 then return nil end
      -- No forced understaffing in automatic mode if available replacements are short.
      if r.kind~='Dorm' then
        for _,id in ipairs(r.members)do
          if #got<r.capacity and id>0 and not used[id] and not claimed[id] then got[#got+1]=id;used[id]=true end
        end
      end
    end
    while #got<r.capacity do got[#got+1]=-1 end
    return got
  end
  for _,kind in ipairs(order)do if selected[kind] then
    local specs=custom and custom.rooms and custom.rooms[P.keys[kind]]
    if specs~=nil then
      local count=0;for _,r in ipairs(s.rooms)do if r.kind==kind then count=count+1 end end
      array(specs,64);need(#specs<=count,'排班引用不存在的房间：'..kind)
    end
    for _,r in ipairs(s.rooms)do if r.kind==kind then
      local spec=specs and specs[r.index]
      local target,preset=desired(r,spec,specs==nil)
      if target then
        local locked={}
        for _,id in ipairs(r.members)do
          if id>0 and (not s.chars[id] or s.chars[id].locked) then locked[id]=true end
        end
        need(not next(locked) or P.equal(r.members,target),'房间包含被锁定干员：'..r.id)
        local wanted={}
        for _,id in ipairs(target)do
          if id>0 then wanted[id]=true;claimed[id]=true
            local source=s.chars[id].room
            if source and source~=r.id then retired[id]=nil end
          end
        end
        targets[r.id]={ids=target,preset=preset,product=spec and spec.product}
        for _,id in ipairs(r.members)do if id>0 and not wanted[id] and not claimed[id]then retired[id]=true end end
      end
      decisions[#decisions+1]={roomSlotId=r.id,facility=r.kind,index=r.index,operators=target or r.members,
        previousOperators=r.members,presetIndex=preset,reason=not target and 'kept' or nil}
    end end
  end end
  local virtual={}
  for _,r in ipairs(s.rooms)do virtual[r.id]=copy(r.members) end
  local steps=B.array()
  for _,d in ipairs(decisions)do
    local id=d.roomSlotId
    local target=targets[id]
    if target and not P.equal(virtual[id],target.ids) then
      local step={roomSlotId=id,operators=target.ids,presetIndex=target.preset,product=target.product,before={},after={}}
      local wanted={};for _,x in ipairs(target.ids)do if x>0 then wanted[x]=true end end
      for _,r in ipairs(s.rooms)do if r.id~=id and intersect(virtual[r.id],wanted) then
        need(targets[r.id],'干员仍驻扎在未调整房间：'..r.id)
        step.before[r.id]=copy(virtual[r.id])
        for i,x in ipairs(virtual[r.id])do if wanted[x]then virtual[r.id][i]=-1 end end
        step.after[r.id]=copy(virtual[r.id])
      end end
      step.before[id]=copy(virtual[id]);step.after[id]=copy(target.ids);virtual[id]=copy(target.ids)
      steps[#steps+1]=step
    end
  end
  return steps,decisions,mode,threshold
end
DTNEXT_MAA_SHIFT_PLAN=P
return P
