-- One native common skill rank, only from its already-open confirmation panel.
local B=DTNEXT_BATTLE
local S=DTNEXT_MAA_MALL
local M={}
local get=B.get
local last
local function fail(s) error(s,0) end
local function int(value,min,max)
  local n=tonumber(value)
  if n and n%1==0 and n>=min and n<=max then return n end
end
local function lookup(map,id)
  local fetch=get(map,'TryGetValue')
  if type(fetch)~='function' then fail('无法核实原生库存或干员列表') end
  local found,value=fetch(map,id)
  if type(found)~='boolean' or (found and value==nil) then fail('原生列表读数不完整') end
  if found then return value end
end
local function session()
  local T=CS.Torappu
  local N=T.Network.Networker
  B.privateAccess(N)
  local uid=get(get(N,'instance'),'uid')
  local root=get(get(T.PlayerData,'instance'),'data')
  if type(uid)~='string' or uid=='' or not root then fail('无法核实当前账号及其玩家数据') end
  return uid,root
end
local function owned(root,instId,operatorId)
  local char=lookup(get(get(root,'troop'),'chars'),tostring(instId))
  if get(char,'charId')~=operatorId or int(get(char,'instId'),1,2147483647)~=instId then
    fail('指定干员或实例与已拥有干员不符')
  end
  local rank=int(get(char,'mainSkillLvl'),1,7)
  if not rank then fail('无法核实当前通用技能等级') end
  return rank
end
local function panel()
  local U=CS.Torappu.UI
  local kind=U.CharacterInfo.CharacterInfoSkillAllLevelUpState
  if get(U.UIPageController,'isTransiting')~=false or S.blocked() then fail('请先关闭其他弹窗并等待界面稳定') end
  B.privateAccess(U.State)
  B.privateAccess(kind)
  local objs=CS.UnityEngine.Object.FindObjectsOfType(typeof(kind))
  local n=int(get(objs,'Length'),0,32)
  if not n then fail('无法核实原生技能升级窗口') end
  local state
  for i=0,n-1 do
    local o=get(objs,i)
    if B.alive(o) and get(get(o,'gameObject'),'activeInHierarchy')==true and get(o,'isResumed')==true then
      if state then fail('检测到多个技能升级窗口，未提交') end
      state=o
    end
  end
  if not state then fail('请先打开指定干员的通用技能升级确认窗口') end
  local bean=get(state,'_stateBean')
  if not B.alive(bean) then fail('无法读取技能升级窗口数据') end
  return state,bean
end
local function stock(root,id)
  local value=lookup(get(root,'inventory'),id)
  if value==nil then return 0 end
  local n=int(value,0,2147483647)
  if not n then fail('无法核实材料库存') end
  return n
end
local function status(uid,root)
  local job=last
  if not job or job.uid~=uid then return {status='idle'} end
  local ok,rank=pcall(owned,root,job.instanceId,job.operatorId)
  local phase='pending'
  if ok and rank==job.target then phase='confirmed'
  elseif ok and rank>job.target then phase='changed'
  elseif job.dispatchFailed or B.clock()>=job.deadline then phase='unconfirmed' end
  return {status=phase,operatorId=job.operatorId,instanceId=job.instanceId,fromSkillRank=job.before,
    skillRank=job.target,observedSkillRank=ok and rank or nil,cost=job.cost}
end
function M.status()
  return status(session())
end
function M.upgrade(opts)
  local uid,root=session()
  local rank=owned(root,opts.instanceId,opts.operatorId)
  if opts.skillRank~=rank+1 then fail('通用技能只能按当前等级提升一级') end
  local state,bean=panel()
  if int(get(bean,'charInstId'),1,2147483647)~=opts.instanceId
      or int(get(bean,'targetSkillLevel'),2,7)~=opts.skillRank then
    fail('当前窗口的干员或目标等级与请求不符')
  end
  local U=CS.Torappu.UI.CharacterInfo.LvlUpRequireType
  local levelType,itemType=B.enum(U.LEVEL),B.enum(U.ITEM)
  local entries=get(bean,'requireItem')
  local n=int(get(entries,'Length'),1,17)
  if levelType==nil or itemType==nil or levelType==itemType or not n then fail('无法核实升级需求') end
  local canApply,levelCount,cost,seen=true,0,B.array(),{}
  for i=0,n-1 do
    local row=get(entries,i)
    local kind=B.enum(get(row,'requireType'))
    local ready=get(row,'isSatisfied')
    if type(ready)~='boolean' then fail('无法核实升级前置条件') end
    canApply=canApply and ready
    if kind==levelType then
      levelCount=levelCount+1
    elseif kind==itemType then
      local id=get(get(row,'itemModel'),'itemId')
      local count=int(get(row,'requireCount'),1,999999)
      if type(id)~='string' or id=='' or seen[id] or not count then fail('无法核实升级材料明细') end
      seen[id]=true
      local available=stock(root,id)
      canApply=canApply and available>=count
      cost[#cost+1]={itemId=id,count=count,available=available}
    else fail('发现未知升级需求，未提交') end
  end
  if levelCount~=1 or #cost==0 then fail('升级前置条件或材料明细不完整') end
  table.sort(cost,function(a,b) return a.itemId<b.itemId end)
  local withinCaps=opts.materialCaps~=nil
  for _,item in ipairs(cost) do
    local cap=opts.materialCaps and opts.materialCaps[item.itemId]
    withinCaps=withinCaps and cap~=nil and item.count<=cap
  end
  if opts.preview then
    return {status='preview',operatorId=opts.operatorId,instanceId=opts.instanceId,fromSkillRank=rank,
      skillRank=opts.skillRank,cost=cost,requirementsMet=canApply,withinMaterialCaps=withinCaps}
  end
  if not canApply then fail('升级前置条件未满足或库存不足，未提交') end
  if not withinCaps then fail('升级材料不在指定上限内，未提交') end
  if last then
    local phase=status(uid,root).status
    if phase~='confirmed' and phase~='changed' then fail('上次技能升级结果未确认，不会再次提交') end
  end
  local submit=get(state,'OnUpgradeConfirmClick')
  if type(submit)~='function' then fail('无法调用原生技能确认按钮') end
  -- Record before crossing the native boundary: an exception need not mean no write.
  last={uid=uid,operatorId=opts.operatorId,instanceId=opts.instanceId, before=rank,
    target=opts.skillRank,cost=cost,deadline=B.clock()+20}
  last.dispatchFailed=not pcall(submit,state)
  return status(session())
end
DTNEXT_MAA_PROGRESS=M
