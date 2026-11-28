-- Bounded operator progression from the matching, already-open native confirmation panel.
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
  return char
end
local function progress(char,evolve)
  local value=evolve and int(B.enum(get(char,'evolvePhase')),0,2) or nil
  if not evolve then value=int(get(char,'mainSkillLvl'),1,7) end
  if value==nil then fail('无法核实当前养成进度') end
  return value
end
local function panel(evolve)
  local U=CS.Torappu.UI
  local kind=evolve and U.CharacterInfo.CharacterInfoEvolveState or U.CharacterInfo.CharacterInfoSkillAllLevelUpState
  if get(U.UIPageController,'isTransiting')~=false or S.blocked() then fail('请先关闭其他弹窗并等待界面稳定') end
  B.privateAccess(U.State)
  B.privateAccess(kind)
  local objs=CS.UnityEngine.Object.FindObjectsOfType(typeof(kind))
  local n=int(get(objs,'Length'),0,32)
  if not n then fail('无法核实原生养成窗口') end
  local state
  for i=0,n-1 do
    local o=get(objs,i)
    if B.alive(o) and get(get(o,'gameObject'),'activeInHierarchy')==true and get(o,'isResumed')==true then
      if state then fail('检测到多个同类养成窗口，未提交') end
      state=o
    end
  end
  if not state then fail('请先打开指定干员的对应原生确认窗口') end
  local bean=get(state,'_stateBean')
  if not B.alive(bean) then fail('无法读取原生养成窗口数据') end
  return state,bean
end
local function stock(root,id)
  local value=lookup(get(root,'inventory'),id)
  if value==nil then return 0 end
  local n=int(value,0,2147483647)
  if not n then fail('无法核实材料库存') end
  return n
end
local function result(job,phase,observed)
  local view={status=phase,operatorId=job.operatorId,instanceId=job.instanceId,cost=job.cost,
    action=job.evolve and 'evolve' or 'upgrade_skill'}
  if job.evolve then
    view.fromElite,view.targetElite,view.observedElite=job.before,job.target,observed
    view.goldCost,view.goldAvailable=job.goldCost,job.goldAvailable
  else
    view.fromSkillRank,view.skillRank,view.observedSkillRank=job.before,job.target,observed
  end
  return view
end
local function status(uid,root)
  local job=last
  if not job or job.uid~=uid then return {status='idle'} end
  local ok,value=pcall(function() return progress(owned(root,job.instanceId,job.operatorId),job.evolve) end)
  local phase='pending'
  if ok and value==job.target then phase='confirmed'
  elseif ok and value>job.target then phase='changed'
  elseif job.dispatchFailed or B.clock()>=job.deadline then phase='unconfirmed' end
  return result(job,phase,ok and value or nil)
end
function M.status()
  return status(session())
end
function M.upgrade(opts)
  local uid,root=session()
  local evolve=opts.targetElite~=nil
  local char=owned(root,opts.instanceId,opts.operatorId)
  local before=progress(char,evolve)
  local target=opts.targetElite or opts.skillRank
  if target~=before+1 then fail('养成目标必须比当前进度高一级／一阶') end
  local state,bean=panel(evolve)
  local instField=evolve and 'chrInstId' or 'charInstId'
  local shownTarget
  if evolve then
    if get(bean,'afterEvolveFlag')~=false or get(bean,'charId')~=opts.operatorId then
      fail('当前不是指定干员的精英化确认页')
    end
    shownTarget=B.enum(get(get(bean,'evolveAttrs'),'targetEvolvePhase'))
  else shownTarget=int(get(bean,'targetSkillLevel'),2,7) end
  if int(get(bean,instField),1,2147483647)~=opts.instanceId or shownTarget~=target then
    fail('当前窗口的干员实例或目标与请求不符')
  end
  local U=CS.Torappu.UI.CharacterInfo.LvlUpRequireType
  local levelType,itemType=B.enum(U.LEVEL),B.enum(U.ITEM)
  local entries=get(bean,evolve and 'evolveRequires' or 'requireItem')
  local n=int(get(entries,'Length'),evolve and 2 or 1,evolve and 18 or 17)
  if levelType==nil or itemType==nil or levelType==itemType or not n then fail('无法核实养成需求') end
  local goldType=evolve and B.enum(get(CS.Torappu.ItemType,'GOLD')) or nil
  local goldCost,goldAvailable
  local canApply,levelCount,cost,seen=true,0,B.array(),{}
  for i=0,n-1 do
    local row=get(entries,i)
    local kind=B.enum(get(row,'requireType'))
    local ready=get(row,'isSatisfied')
    if type(ready)~='boolean' then fail('无法核实升级前置条件') end
    canApply=canApply and ready
    if kind==levelType then
      levelCount=levelCount+1
      if evolve then
        local needLevel=int(get(row,'requireCount'),1,100)
        local currentLevel=int(get(char,'level'),1,100)
        if i~=0 or not needLevel or not currentLevel then fail('无法核实精英化等级条件') end
        canApply=canApply and currentLevel==needLevel
      end
    elseif kind==itemType then
      local model=get(row,'itemModel')
      local id=get(model,'itemId')
      local count=int(get(row,'requireCount'),1,999999)
      local isGold=id=='4001' or (goldType~=nil and B.enum(get(model,'type'))==goldType)
      if not model or not count then fail('无法核实养成消耗') end
      if evolve and i==1 then
        -- The native bean builds level, then gold, then item rows. Gold's
        -- UIItemViewModel may not have an item ID, unlike material rows.
        if id~=nil and id~='' and not isGold then fail('无法核实精英化龙门币行') end
        goldCost=count
        goldAvailable=int(get(get(root,'status'),'gold'),0,9007199254740991)
        if goldAvailable==nil then fail('无法核实龙门币余额') end
        canApply=canApply and goldAvailable>=goldCost
      else
        if isGold or type(id)~='string' or id=='' or seen[id] then fail('无法核实养成材料明细') end
        seen[id]=true
        local available=stock(root,id)
        canApply=canApply and available>=count
        cost[#cost+1]={itemId=id,count=count,available=available}
      end
    else fail('发现未知养成需求，未提交') end
  end
  if levelCount~=1 or (evolve and goldCost==nil) or (not evolve and #cost==0) then
    fail('养成前置条件或材料明细不完整')
  end
  table.sort(cost,function(a,b) return a.itemId<b.itemId end)
  local withinCaps=#cost==0 or opts.materialCaps~=nil
  for _,item in ipairs(cost) do
    local cap=opts.materialCaps and opts.materialCaps[item.itemId]
    withinCaps=withinCaps and cap~=nil and item.count<=cap
  end
  local job={uid=uid,evolve=evolve,operatorId=opts.operatorId,instanceId=opts.instanceId,before=before,
    target=target,cost=cost,goldCost=goldCost,goldAvailable=goldAvailable}
  local withinGold=evolve and opts.maxGold~=nil and goldCost<=opts.maxGold
  if opts.preview then
    local view=result(job,'preview')
    view.requirementsMet,view.withinMaterialCaps=canApply,withinCaps
    if evolve then view.withinGoldCap=withinGold end
    return view
  end
  if not canApply then fail('养成前置条件未满足或库存不足，未提交') end
  if not withinCaps then fail('养成材料不在指定上限内，未提交') end
  if evolve and not withinGold then fail('龙门币消耗超出指定上限，未提交') end
  if last then
    local phase=status(uid,root).status
    if phase~='confirmed' and phase~='changed' then fail('上次养成结果未确认，不会再次提交') end
  end
  local submit=get(state,'OnUpgradeConfirmClick')
  if type(submit)~='function' then fail('无法调用原生养成确认按钮') end
  -- Record before crossing the native boundary: an exception need not mean no write.
  job.deadline=B.clock()+20
  last=job
  last.dispatchFailed=not pcall(submit,state)
  return status(session())
end
DTNEXT_MAA_PROGRESS=M
