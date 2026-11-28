-- Native room snapshots and one-at-a-time receipt-gated staffing.
local B,S,P=DTNEXT_BATTLE,DTNEXT_MAA_MALL,DTNEXT_MAA_SHIFT_PLAN
local N={}
local get=B.get
local function need(ok,s) if not ok then error(s,0) end end
local function number(v) return B.number(v) end
local function count(v,max)
  local a=number(v);need(a and a>=0 and a<=max and a%1==0,'原生列表长度无效');return a
end
local facilities={POWER='Power',HIRE='Office',CONTROL='Control',MANUFACTURE='Mfg',TRADING='Trade',
  MEETING='Reception',SHOP='Recycle',DORMITORY='Dorm',WORKSHOP='Processing'}
local serial=0
local function ready()
  return get(CS.Torappu.UI.UIPageController,'isTransiting')==false and not S.blocked()
end
local function own()
  local flow=CS.Torappu.GameFlowController
  local bundle=get(flow,'currentSceneBundle')
  need(get(flow,'currentScene')=='building' and get(get(bundle,'param'),'isVisit')==false,'请先进入自己的基建')
  return get(bundle,'param')
end
local function listIds(list,cap)
  local n=count(get(list,'Length') or get(list,'Count'),cap)
  local ids=B.array()
  for i=0,n-1 do
    local id=number(get(list,i))
    need(id and id%1==0 and (id==-1 or id>0 and id<=2147483647),'原生干员槽无效')
    ids[#ids+1]=id
  end
  while #ids<cap do ids[#ids+1]=-1 end
  return ids
end
local function buildingData(class)
  local data=get(class,'data')
  if data then return data end
  local ok,result=pcall(function()
    local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
    local kind=typeof(class)
    for _=1,8 do
      if not kind then return end
      local property=kind:GetProperty('data',flags)
      if property and property:GetGetMethod(true).IsStatic then return property:GetValue(nil,nil) end
      kind=kind.BaseType
    end
  end)
  return ok and result or nil
end
local function product(T,kind,room,data)
  if kind=='Trade' then
    local order=B.enum(get(room,'strategy'))
    local types=T.BuildingData.OrderType
    if order~=nil and order==B.enum(get(types,'O_GOLD')) then return 'LMD' end
    if order~=nil and order==B.enum(get(types,'O_DIAMOND')) then return 'Orundum' end
  elseif kind=='Mfg' then
    local formula=get(get(data,'manufactFormulas'),get(room,'formulaId'))
    local formulaType=B.enum(get(formula,'formulaType'))
    local types=T.BuildingData.FormulaItemType
    for key,name in pairs({F_EXP='Battle Record',F_GOLD='Pure Gold',F_EVOLVE='Dualchip',F_DIAMOND='Originium Shard'})do
      if formulaType~=nil and formulaType==B.enum(get(types,key))then return name end
    end
  end
end
local function snapshot(withChars,withPresets)
  local bundle=own()
  local uid,_,root=S.session()
  local T=CS.Torappu
  local base=get(root,'building')
  local ctx=get(T.Building.BuildingContextProvider,'context')
  local model=get(ctx,'model')
  local layout=get(model,'layout')
  local stored=get(base,'roomSlots')
  local state= B.enum(T.PlayerRoomSlotState.BUILT)
  need(model and stored and state~=nil,'基建状态尚未同步')
  local types={}
  for key,kind in pairs(facilities)do
    local n=B.enum(T.BuildingData.RoomType[key])
    need(n and not types[n],'无法核对基建设施枚举');types[n]=kind
  end
  local out={uid=uid,bundle=bundle,model=model,rooms=B.array(),byId={},chars={},names={},owners={}}
  local indices={}
  local staticData=withChars and buildingData(T.BuildingData) or nil
  for i=0,count(get(layout,'Count'),256)-1 do
    local native=get(layout,i)
    local id=get(native,'slotId')
    local raw=get(stored,id)
    local kind=types[B.enum(get(raw,'roomId')) or -1]
    if raw and kind and B.enum(get(raw,'state'))==state then
      local cap=count(get(native,'maxStationedNum'),16)
      if cap>0 then
        need(type(id)=='string' and not out.byId[id] and get(native,'isBuilt')==true,'基建房间布局不一致')
        indices[kind]=(indices[kind] or 0)+1
        local r={id=id,kind=kind,index=indices[kind],capacity=cap,members=listIds(get(raw,'charInstIds'),cap)}
        if kind=='Mfg' or kind=='Trade' then
          local field=kind=='Mfg' and 'manufact' or 'trading'
          local data=get(get(get(base,'rooms'),field),id)
          if withChars then r.product=product(T,kind,data,staticData) end
          if withPresets then
            local queues=get(data,'presetQueue')
            r.presets={}
            if queues then
              for j=0,count(get(queues,'Count'),32)-1 do r.presets[#r.presets+1]=listIds(get(queues,j),cap) end
            end
          end
        end
        out.rooms[#out.rooms+1]=r;out.byId[id]=r
        for _,id2 in ipairs(r.members)do if id2>0 then
          need(not withChars or not out.owners[id2],'干员进驻状态冲突')
          out.owners[id2]=id
        end end
      end
    end
  end
  if withChars then
    local db=get(base,'chars')
    need(db and count(get(db,'Count'),2048)>0,'干员列表尚未同步')
    local e=db:GetEnumerator()
    local seen=0
    while e:MoveNext() do
      seen=seen+1;need(seen<=2048,'干员列表过大')
      local cur=e.Current
      local id=number(get(cur,'Key'))
      need(id and id>0 and id%1==0 and id<=2147483647 and not out.chars[id],'干员实例无效')
      local char=model:GetBuildingCharByInstId(id)
      local at=get(get(cur,'Value'),'roomSlotId')
      if at==''then at=nil end
      local max=number(get(char,'displayMaxAp'))
      local mood=number(get(char,'displayAp'))
      local charId=get(char,'charId')
      local name=get(char,'name')
      local locked=not max or max<=0 or not mood or mood<0 or mood>max
        or number(get(char,'instId'))~=id or get(char,'isTraining')~=false or get(char,'isDormLock')~=false
        or (at~=nil and type(at)~='string')
        or (out.byId[at] and out.owners[id]~=at) or (out.owners[id] and out.owners[id]~=at)
      out.chars[id]={mood=not locked and mood/max or 0,room=at,locked=not not locked}
      for _,key in ipairs({charId or '',name or ''})do
        if type(key)=='string' and key~='' then
          local ids=out.names[key] or {};out.names[key]=ids
          if ids[#ids]~=id then ids[#ids+1]=id end
        end
      end
    end
  end
  return out
end
local function matches(s,expected)
  for id,members in pairs(expected)do
    if not s.byId[id] or not P.equal(s.byId[id].members,members) then return false end
  end
  return true
end
local function same(s,j) return s.uid==j.uid and s.model==j.model and s.bundle==j.bundle end
function N.pending(j) return j and (j.status=='running' or j.status=='stopping') end
function N.view(j,details)
  if not j then return {status='idle'} end
  return {status=j.status,planId=j.planId,mode=j.mode,completed=j.completed,total=#j.steps,
    awaiting=j.sent==true,roomSlotId=j.steps[j.index] and j.steps[j.index].roomSlotId,
    message=j.message,rooms=details and j.decisions or nil}
end
function N.stop(j)
  if N.pending(j)then
    j.status=j.sent and 'stopping' or 'stopped'
    j.message=j.sent and '停止后续换班，等待已提交房间回执' or '已停止，未发送下一次换班'
  end
end
function N.plan(prev,opt)
  need(not N.pending(prev),'已有换班正在运行')
  if prev and prev.sent then
    local current=snapshot()
    need(same(current,prev) and matches(current,prev.steps[prev.index].after),'上一次换班回执仍未确认')
  end
  need(ready(),'请关闭基建弹窗并等界面稳定')
  local s=snapshot(true,opt.mode==20000)
  local steps,decisions,mode,threshold=P.plan(s,opt)
  serial=serial+1
  return {status='preview',planId=tostring(serial),uid=s.uid,bundle=s.bundle,model=s.model,
    steps=steps,decisions=decisions,index=1,completed=0,mode=mode,threshold=threshold}
end
function N.apply(j,id)
  need(j and j.status=='preview' and id==j.planId,'请先预览，使用最新 planId 执行')
  need(ready(),'请关闭基建弹窗并等界面稳定')
  local s=snapshot()
  need(same(s,j),'基建或账号已切换，请重新预览')
  local baseline={}
  for _,r in ipairs(j.decisions)do baseline[r.roomSlotId]=r.previousOperators end
  need(matches(s,baseline),'进驻已变化，请重新预览')
  j.status=#j.steps==0 and 'completed' or 'running'
  j.message=#j.steps==0 and '没有需要换班的房间' or nil
  j.deadline=B.clock()+12
end
local function dispatch(j,step,s)
  need(matches(s,step.before),'房间人员已变化，未提交下一次换班')
  local target=s.byId[step.roomSlotId]
  need(not step.product or step.product==target.product,'当前产物与排班预期不一致')
  local old={}
  for _,id in ipairs(target.members)do old[id]=true end
  for _,id in ipairs(step.operators)do if id>0 then
    local c=s.chars[id]
    need(c and not c.locked and (not c.room or step.before[c.room]),'待进驻干员不可用或来源变化')
    if not old[id] then
      need((target.kind=='Dorm' and c.mood<1) or
        (target.kind~='Dorm' and c.mood>0 and c.mood>=j.threshold),'待进驻干员心情已变化')
    end
  end end
  for _,id in ipairs(target.members)do
    if id>0 then need(s.chars[id] and not s.chars[id].locked,'现有进驻干员已锁定') end
  end
  local service=CS.Torappu.Building.BuildingServiceUtil
  local send
  if step.presetIndex~=nil then
    need(target.presets and P.equal(target.presets[step.presetIndex+1],step.operators),'原生预设已变化')
    need(type(get(service,'SendBuildingUsePresetQueue'))=='function','缺少原生预设接口')
    send=function() service.SendBuildingUsePresetQueue(step.roomSlotId,step.presetIndex) end
  else
    need(type(get(service,'SendAssignCharsService'))=='function','缺少原生进驻接口')
    local ids=CS.System.Collections.Generic.List(CS.System.Int32)()
    for _,id in ipairs(step.operators)do ids:Add(id)end
    send=function() service.SendAssignCharsService(step.roomSlotId,ids,nil) end
  end
  j.sent=true;j.deadline=B.clock()+35
  send()
end
local function step(j)
  need(B.clock()<j.deadline,j.sent and '未收到完整换班回执，不重试' or '基建忙，未提交')
  local x=j.steps[j.index]
  if j.sent then
    local s=snapshot()
    need(same(s,j),'基建或账号已切换')
    if matches(s,x.after)then
      j.sent=false;j.completed=j.completed+1;j.index=j.index+1
      if j.status=='stopping' then j.status='stopped';j.message='已停止；已核实最后一次进驻回执'
      elseif j.index>#j.steps then j.status='completed';j.message='全部进驻回执一致'
      else j.deadline=B.clock()+12 end
    end
  elseif ready() then
    local s=snapshot(true,x.presetIndex~=nil)
    need(same(s,j),'基建或账号已切换')
    dispatch(j,x,s)
  end
end
function N.tick(j)
  if not N.pending(j)then return end
  local ok,err=pcall(step,j)
  if not ok then j.status='error';j.message=tostring(err) end
end
DTNEXT_MAA_SHIFT=N
return N
