-- MAA Infrast: drive the native to-do list and current factory editor.
local B,S=DTNEXT_BATTLE,DTNEXT_MAA_MALL
local I={}
local get=B.get
local function fail(s) error(s,0) end
local actions={
  products={kind='NEW_PRODUCTS',method='_OnNewProductItemClicked'},
  orders={kind='HAS_ORDERS',method='_OnNewOrdersItemClicked'},
  trust={kind='NEW_FAVOR',method='_OnNewFavorItemClicked'},
}
local function count(v,max)
  local n=tonumber(v)
  if n and n>=0 and n<=max and n==math.floor(n) then return n end
end
local function call(o,key,...)
  local fn=get(o,key)
  if type(fn)~='function' then fail('缺少原生基建入口 '..key) end
  return fn(o,...)
end
local function ownBase()
  local T=CS.Torappu
  local param=get(get(T.GameFlowController,'currentSceneBundle'),'param')
  return param and get(param,'isVisit')==false
end
local function ready()
  return get(CS.Torappu.UI.UIPageController,'isTransiting')==false and not S.blocked()
end
local function find(kind,flag)
  B.privateAccess(kind)
  local objs=CS.UnityEngine.Object.FindObjectsOfType(typeof(kind))
  local n=count(get(objs,'Length'),32)
  if not n then fail('无法核实基建面板') end
  local result
  for i=0,n-1 do
    local item=get(objs,i)
    if B.alive(item) and get(get(item,'gameObject'),'activeInHierarchy')==true and get(item,flag)==true then
      if result then fail('出现多个相同基建面板') end
      result=item
    end
  end
  return result
end
local function board()
  local T=CS.Torappu
  local F=T.Building.UI.Float
  B.privateAccess(F.BuildingFloatState)
  local p=find(F.BuildingFloatToDoNotifyState,'isStateActive')
  if not p then return nil end
  local model=get(p,'m_viewModel')
  if not model then return nil end
  local result={}
  local categories=T.BuildingToDoCategory
  local kinds=T.BuildingData.BuildingToDoType
  local key={}
  for id,def in pairs(actions) do
    local v=B.enum(kinds[def.kind])
    if v==nil or key[v] then fail('基建待办类别不可核实') end
    key[v]=id
  end
  local available=false
  for _,c in ipairs({categories.NORMAL,categories.EMERGENCY}) do
    local list=call(model,'GetNotifications',c)
    if list then
      available=true
      local n=count(get(list,'Count'),80)
      if not n then fail('基建待办列表不可核实') end
      for k=0,n-1 do
        local native=get(list,k)
        local kind=key[B.enum(get(native,'type')) or -1]
        if kind and get(native,'available')==true then
          local num=count(get(native,'count'),99999)
          if not num or result[kind] then fail('基建待办数量或类别不可核实') end
          result[kind]={native=native,count=num}
        end
      end
    end
  end
  return available and p or nil,result
end
local function factory()
  local T=CS.Torappu
  B.privateAccess(T.UI.State)
  local p=find(T.Building.UI.Manufact.BuildingManufactHomeState,'isResumed')
  if not p then return nil end
  local bean=call(p,'GetCacheBean')
  local room=get(get(bean,'selectedRoomProperty'),'Value')
  local info=get(room,'info')
  local snap=get(info,'serviceSnapshot')
  local slot=get(bean,'selectedSlotId')
  local recipe=get(get(info,'formula'),'formulaId')
  if type(slot)~='string' or slot=='' or type(recipe)~='string' or recipe=='' then return nil end
  local remaining=count(get(snap,'remainSolutionCount'),99999)
  local output=count(get(snap,'outputSolutionCount'),99999)
  local editing=get(room,'isEditing')
  if remaining==nil or output==nil or type(editing)~='boolean' then return nil end
  return {owner=p,bean=bean,room=room,slotId=slot,recipeId=recipe,
    remaining=remaining,output=output,editing=editing}
end
local function assignment(list)
  local n=count(get(list,'Length') or get(list,'Count'),16)
  if not n or n==0 then fail('无法核实预设或派驻人数') end
  local ids=B.array()
  for i=0,n-1 do
    local id=tonumber(get(list,i))
    if not id or id~=math.floor(id) or (id~=-1 and (id<1 or id>2147483647)) then fail('无法核实预设干员编号') end
    ids[#ids+1]=id
  end
  return ids
end
local function equal(a,b)
  if #a~=#b then return false end
  for i,id in ipairs(a) do if b[i]~=id then return false end end
  return true
end
local function presets(root,slotId)
  local building=get(root,'building')
  local slot=get(get(building,'roomSlots'),slotId)
  if not slot then fail('没有找到指定的基建槽位') end
  local enum=CS.Torappu.BuildingData.RoomType
  local kind=B.enum(get(slot,'roomId'))
  local roomType=kind and ((kind==B.enum(enum.MANUFACTURE) and 'manufact') or (kind==B.enum(enum.TRADING) and 'trading'))
  if not roomType then fail('目前只支持制造站和贸易站的既有预设') end
  local room=get(get(get(building,'rooms'),roomType),slotId)
  local list=get(room,'presetQueue')
  local n=count(get(list,'Count'),32)
  if not n then fail('指定房间的原生预设尚未就绪') end
  local rows=B.array()
  for i=0,n-1 do rows[#rows+1]={presetIndex=i,operators=assignment(get(list,i))} end
  return {roomSlotId=slotId,roomType=roomType,operators=assignment(get(slot,'charInstIds')),rows=rows},get(building,'chars')
end
function I.presets(slotId)
  if not ownBase() then fail('请先进入自己的基建') end
  local _,_,root=S.session()
  local data=presets(root,slotId)
  return data
end
local function allowed(data,chars,index)
  local row=data.rows[index+1]
  local group=row and row.operators
  if not group or #group~=#data.operators then fail('指定预设不存在或与房间槽位数量不同') end
  local seen={}
  for _,id in ipairs(group) do
    if id>0 then
      local char=get(chars,tostring(id))
      local origin=get(char,'roomSlotId')
      local ap=tonumber(get(char,'ap'))
      if seen[id] or not char or not ap or ap<=0 or (origin and origin~='' and origin~=data.roomSlotId) then
        fail('预设包含重复、不可用、疲劳或仍在其他房间的干员；不会跨房间调动')
      end
      seen[id]=true
    end
  end
  if not next(seen) then fail('空预设不会用于清空房间') end
  return group
end
local function pending(j) return j and j.status=='running' end
I.pending=pending
function I.view(j)
  if not j then return {status='idle'} end
  return {status=j.status,action=j.action,kind=j.kind,slotId=j.slotId,recipeId=j.recipeId,
    message=j.message,before=j.before,after=j.after,presetIndex=j.presetIndex,operators=j.operators,awaiting=j.sent==true and j.status~='completed'}
end
function I.stop(j)
  if pending(j) then j.status='stopped'; j.message='已停止基建任务；已提交的原生操作不会撤回'; j.owner=nil end
end
function I.inspect()
  if not ownBase() then fail('请进入自己的基建') end
  local p,items=board()
  local f=factory()
  if not p and not f then fail('请打开基建待办或当前制造站') end
  local result={}
  if p then
    result.todo={}
    for kind in pairs(actions) do result.todo[kind]=items[kind] and items[kind].count or 0 end
  end
  if f then result.factory={slotId=f.slotId,recipeId=f.recipeId,remaining=f.remaining,output=f.output,editing=f.editing} end
  return result
end
function I.start(action,opts,prev)
  if not ownBase() or not ready() then fail('请在自己的基建关闭弹窗并打开对应界面') end
  local account,_,root=S.session()
  if prev and prev.account==account and prev.sent and prev.status~='completed' then
    local settled=false
    if prev.action=='collect' then
      local p,items=board()
      settled=p~=nil and (items[prev.kind] and items[prev.kind].count or 0)<prev.before
    elseif prev.action=='use_preset' then
      local current=presets(root,prev.slotId)
      settled=equal(current.operators,prev.operators)
    else
      local f=factory()
      settled=f and f.slotId==prev.slotId and f.recipeId==prev.recipeId and f.remaining>0 and not f.editing
    end
    if not settled then fail('上一项基建操作结果未确认；请在原界面核实，未重发') end
  end
  local j={status='running',action=action,account=account,deadline=B.clock()+8}
  if action=='collect' then
    local p,items=board()
    if not p then fail('请先打开基建待办列表') end
    local item=items[opts.kind]
    if not item or item.count==0 then return nil,{status='completed',action=action,kind=opts.kind,message='该类待办暂时没有可收取项目'} end
    j.owner=p;j.kind=opts.kind;j.before=item.count
  elseif action=='use_preset' then
    local data,chars=presets(root,opts.slotId)
    local operators=allowed(data,chars,opts.presetIndex)
    if opts.dryRun or equal(data.operators,operators) then
      return nil,{status=opts.dryRun and 'preview' or 'completed',action=action,slotId=opts.slotId,
        presetIndex=opts.presetIndex,operators=operators,previousOperators=data.operators}
    end
    j.slotId=opts.slotId;j.presetIndex=opts.presetIndex;j.operators=operators;j.previousOperators=data.operators
  else
    local f=factory()
    if not f or f.slotId~=opts.slotId or f.recipeId~=opts.recipeId or f.remaining~=0 or f.output~=0 or f.editing then
      fail('请打开指定的空闲制造站，先收取产物并退出编辑，且保留原配方')
    end
    if opts.dryRun then return nil,{status='preview',action='refill',slotId=f.slotId,recipeId=f.recipeId,targetCount=opts.targetCount} end
    j.owner=f.owner;j.slotId=f.slotId;j.recipeId=f.recipeId;j.target=opts.targetCount
  end
  return j
end
local function complete(j,after,s)
  j.status='completed';j.after=after;j.message=s;j.owner=nil
end
local function step(j)
  if B.clock()>=j.deadline then fail('等待原生基建结果超时；未重发操作') end
  local account,_,root=S.session()
  if account~=j.account or not ownBase() then fail('基建或游戏账号已切换') end
  if not ready() then return end
  if j.action=='collect' then
    local p,items=board()
    if not p and j.sent then return end
    if p~=j.owner then fail('原生待办页面已切换') end
    local item=items[j.kind]
    local n=item and item.count or 0
    if j.sent then
      if n<j.before then complete(j,n,'已观察到该类待办减少') end
    elseif n~=j.before then fail('基建待办已变化，未提交')
    else
      j.sent=true;j.deadline=B.clock()+35
      call(p,actions[j.kind].method,item.native)
    end
    return
  end
  if j.action=='use_preset' then
    local data,chars=presets(root,j.slotId)
    if j.sent then
      if equal(data.operators,j.operators) then complete(j,nil,'已确认房间派驻与预设一致') end
    else
      local operators=allowed(data,chars,j.presetIndex)
      if not equal(data.operators,j.previousOperators) or not equal(operators,j.operators) then
        fail('房间派驻或预设已变化，未提交')
      end
      j.sent=true;j.deadline=B.clock()+35
      CS.Torappu.Building.BuildingServiceUtil.SendBuildingUsePresetQueue(j.slotId,j.presetIndex)
    end
    return
  end
  local f=factory()
  if not f and j.sent then return end
  if not f or f.owner~=j.owner or f.slotId~=j.slotId or f.recipeId~=j.recipeId then fail('制造站或配方已切换') end
  if j.sent then
    if f.remaining>0 and not f.editing then complete(j,f.remaining,'已确认制造站恢复生产') end
    return
  end
  if f.editing or f.remaining~=0 or f.output~=0 then fail('制造站已变化，未补货') end
  call(f.bean,'EditChangeCount',j.target)
  local edit=factory()
  local input=edit and get(edit.room,'editInfo')
  if not edit or edit.owner~=f.owner or edit.slotId~=j.slotId or edit.recipeId~=j.recipeId then fail('制造站编辑对象已变化') end
  if not edit.editing or get(get(input,'formula'),'formulaId')~=j.recipeId or get(input,'itemCount')~=j.target then
    if edit.editing then call(edit.bean,'CancelEdit') end
    fail('原生数量受配方或库存限制，未提交补货')
  end
  j.sent=true;j.deadline=B.clock()+90
  call(edit.owner,'_OnConfirmEdit')
end
function I.tick(j)
  if not pending(j) then return end
  local ok,err=pcall(step,j)
  if not ok then j.status='error'; j.message=tostring(err); j.owner=nil end
end
DTNEXT_MAA_INFRAST=I
return I
