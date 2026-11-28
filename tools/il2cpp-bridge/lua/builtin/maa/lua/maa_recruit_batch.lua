-- Native recruitment board workflow. Every transition is observed before advancing.
local B=DTNEXT_BATTLE
local Q={}
local get=B.get
local function fail(message) error(message,0) end
local function same(a,b)
  return a~=nil and b~=nil and a==b
end
local function active(o)
  return B.alive(o) and get(get(o,'gameObject'),'activeInHierarchy')==true
end
local function find(class,check)
  local list=CS.UnityEngine.Object.FindObjectsOfType(typeof(class))
  local n=tonumber(get(list,'Length'))
  if not n or n>32 then fail('原生公招界面不可核实') end
  local found
  for i=0,n-1 do
    local o=get(list,i)
    if active(o) and (not check or check(o)) then
      if found then fail('检测到多个原生公招界面') end
      found=o
    end
  end
  return found
end
local function hasModal()
  local list=CS.UnityEngine.Object.FindObjectsOfType(typeof(CS.Torappu.UI.CommonDialog))
  local n=tonumber(get(list,'Length'))
  if not n or n>32 then fail('原生弹窗状态不可核实') end
  for i=0,n-1 do
    local dialog=get(list,i)
    if active(dialog) and get(dialog,'isShowing')~=false then return true end
  end
  return false
end
local function readBoard(cache)
  local R=CS.Torappu.UI.Recruit
  B.privateAccess(CS.Torappu.UI.State)
  B.privateAccess(R.RecruitSlideState)
  local owner=cache.owner or find(R.RecruitSlideState,function(o) return get(o,'isResumed')==true end)
  if not active(owner) or get(owner,'isResumed')~=true then return nil end
  if get(get(owner,'_gachaView'),'isCurrentNormalPage')~=true then return nil end
  if get(owner,'m_havePendingRequest')~=false then return nil end
  if hasModal() then return nil end
  local bean=get(owner,'_stateBean')
  local group=get(get(bean,'slotGroupProperty'),'Value')
  local list=get(group,'buildSlots')
  local n=tonumber(get(list,'Count'))
  if not n or n<1 or n>16 then fail('原生公招槽列表不可核实') end
  local kinds=CS.Torappu.RecruitBuildSlotState
  local states={}
  for k,v in pairs({EMPTY='idle',BUILDING='busy',FINISH='ready',LOCKED='locked',TOBUY='locked'}) do
    local value=B.enum(kinds[k])
    if value==nil or states[value] then fail('无法核实原生公招槽状态枚举') end
    states[value]=v
  end
  local rows,map=B.array(),{}
  for i=0,n-1 do
    local slot=get(list,i)
    local id=get(slot,'slotIndex')
    local state=states[B.enum(get(slot,'state')) or -1]
    if type(id)~='number' or id<0 or id>=16 or id~=math.floor(id) or map[id] or not state then
      fail('原生公招槽状态不可核实')
    end
    local row={slotId=id,state=state}
    rows[#rows+1]=row; map[id]=row
  end
  table.sort(rows,function(a,b) return a.slotId<b.slotId end)
  cache.owner=owner
  return rows,map
end
local function context()
  local source=DTNEXT_RECRUIT_SOURCE
  return source:context()
end
local function call(o,method,...)
  local fn=get(o,method)
  if type(fn)~='function' then fail('客户端缺少原生公招操作 '..method) end
  return fn(o,...)
end
local function phase(j,value,seconds)
  j.phase=value; j.deadline=B.clock()+seconds
end
local function pending(j) return j and j.status=='running' end
Q.pending=pending
function Q.stop(j)
  if pending(j) then j.status='stopped'; j.message='已停止公招队列；不会撤回已提交的游戏操作'; j.owner=nil; j.configOwner=nil end
end
function Q.view(j)
  if not j then return {status='idle'} end
  return {status=j.status,phase=j.phase,mode=j.mode,dryRun=j.dryRun,message=j.message,
    total=#j.ids,processed=#j.results,slotId=j.ids[#j.results+1],rows=j.results}
end
function Q.list()
  if context() then fail('请先关闭公招配置，回到公招槽列表') end
  return readBoard({}) or fail('请先打开公招槽列表并关闭游戏弹窗')
end
function Q.start(mode,p)
  if context() then fail('请先关闭公招配置，回到公招槽列表') end
  local j={mode=mode,dryRun=p.dryRun,durationSeconds=p.durationSeconds,
    minRarity=p.minRarity,status='running',ids={},results=B.array()}
  local rows,map=readBoard(j)
  if not rows then fail('请先打开公招槽列表并关闭游戏弹窗') end
  if mode=='batch_start' then
    for _,row in ipairs(rows) do
      if row.state=='idle' and #j.ids<p.maxSlots then j.ids[#j.ids+1]=row.slotId end
    end
    if #j.ids==0 then fail('没有空闲公招槽') end
  elseif mode=='collect' or mode=='expedite' then
    local expected=mode=='collect' and 'ready' or 'busy'
    if not map[p.slotId] or map[p.slotId].state~=expected then
      fail(mode=='collect' and '指定公招槽尚不可领取' or '指定公招槽未在招募中')
    end
    j.ids[1]=p.slotId
  else fail('未知原生公招队列操作') end
  phase(j,'board',8)
  return j
end
local function done(j)
  j.status='completed'; j.phase=nil; j.owner=nil; j.configOwner=nil
  j.message=j.mode=='batch_start' and (j.dryRun and '公招预览完成，未提交' or '公招队列已处理完毕')
    or '公招结果已由原生槽状态确认'
end
local function step(j,plan)
  if B.clock()>=j.deadline then fail('等待原生公招切换或服务器回执超时；未重发操作') end
  if not active(j.owner) then fail('原生公招页面已离开；未继续操作') end
  local id=j.ids[#j.results+1]
  if j.phase=='config' then
    local c=context()
    if not c or hasModal() then return end
    if c.slotId~=id then fail('公招配置槽与队列目标不符') end
    j.configOwner=c.owner
    local output=c.unsupportedReason and {offeredSpecialTagIds=B.array(),unsupportedReason=c.unsupportedReason}
      or plan({dryRun=true,durationSeconds=j.durationSeconds,minRarity=j.minRarity},c)
    local skipped=output.unsupportedReason or (#output.offeredSpecialTagIds>0 and '特殊标签，保留槽位')
      or (not output.minRarity and '没有达到要求的标签组合')
    j.row={slotId=id,minRarity=output.minRarity,targetTagNames=output.targetTagNames,
      offeredSpecialTagIds=output.offeredSpecialTagIds,reason=skipped or nil}
    if j.dryRun or skipped then
      j.row.outcome=skipped and 'skipped' or 'preview'
      phase(j,'returned',15)
      call(c.owner,'EventOnCancelClick')
    else
      phase(j,'submitted',30)
      plan({dryRun=false,durationSeconds=j.durationSeconds,minRarity=j.minRarity},c)
      j.row.outcome='started'
    end
    return
  end
  local c=context()
  if c then
    if j.phase=='board' or c.slotId~=id or not same(c.owner,j.configOwner) then fail('检测到未预期的公招配置界面') end
    return
  end
  local rows,map=readBoard(j)
  if not rows then return end
  local slot=map[id]
  if not slot then fail('队列目标公招槽已消失') end
  if j.phase=='board' then
    local mode=j.mode
    if mode=='batch_start' then
      if slot.state~='idle' then fail('队列目标已不再空闲') end
      phase(j,'config',12)
      call(j.owner,'EventOnStartBuildClick',id)
    elseif mode=='collect' then
      if slot.state~='ready' then fail('指定公招槽尚不可领取') end
      phase(j,'collecting',180)
      call(j.owner,'EventOnFinishBuildClick',id)
    else
      if slot.state~='busy' then fail('指定公招槽未在招募中') end
      phase(j,'expediting',180)
      j.message='已请求打开原生加急确认，请在游戏里自行确认或取消'
      call(j.owner,'EventOnFastFinishClick',id)
    end
    return
  end
  local observed={returned='idle',submitted='busy',collecting='idle',expediting='ready'}
  if slot.state~=observed[j.phase] then return end
  j.results[#j.results+1]=j.row or {slotId=id,outcome=j.phase=='collecting' and 'collected' or 'ready'}
  j.row=nil; j.configOwner=nil
  if #j.results==#j.ids then done(j) else phase(j,'board',8) end
end
function Q.tick(j,plan)
  if not pending(j) then return end
  local ok,err=pcall(step,j,plan)
  if not ok then
    j.status='error'; j.message=tostring(err); j.owner=nil; j.configOwner=nil
  end
end
function Q.refresh(plan)
  local c=context()
  if not c or hasModal() then fail('请打开公招配置并关闭其他弹窗') end
  if c.unsupportedReason then fail('槽位含特殊标签；请手动处理') end
  local preview=plan({dryRun=true},c)
  if #preview.offeredSpecialTagIds>0 then fail('槽位含特殊标签；请手动处理') end
  call(c.owner,'EventOnRefreshClick')
end
DTNEXT_MAA_RECRUIT_BATCH=Q
return Q
