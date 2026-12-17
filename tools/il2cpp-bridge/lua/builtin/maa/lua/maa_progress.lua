-- Bounded operator progression from the matching, already-open native confirmation panel.
local B=DTNEXT_BATTLE
local S=DTNEXT_MAA_MALL
local M={}
local get=B.get
local last,submitOnce,plan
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
local function panel(name)
  local U=CS.Torappu.UI
  local kind=U.CharacterInfo[name]
  if not kind then fail('客户端缺少对应原生养成窗口') end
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
    action=job.levelUp and 'level_up' or (job.evolve and 'evolve' or 'upgrade_skill')}
  if job.levelUp then
    view.fromLevel,view.targetLevel,view.observedLevel=job.before,job.target,observed
    view.expectedElite=job.expectedElite
    view.goldCost,view.goldAvailable=job.goldCost,job.goldAvailable
  elseif job.evolve then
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
  local ok,value,elite=pcall(function()
    local char=owned(root,job.instanceId,job.operatorId)
    if job.levelUp then
      local level=int(get(char,'level'),1,100)
      if not level then fail('无法核实干员等级') end
      return level,progress(char,true)
    end
    return progress(char,job.evolve)
  end)
  local phase='pending'
  if ok and job.levelUp and elite~=job.expectedElite then phase='changed'
  elseif ok and value==job.target then phase='confirmed'
  elseif ok and value>job.target then phase='changed'
  elseif job.dispatchFailed or B.clock()>=job.deadline then phase='unconfirmed' end
  return result(job,phase,ok and value or nil)
end
function M.pendingReceipt()
  if not last or last.dispatchFailed or B.clock()>=last.deadline then return false end
  return M.status().status=='pending'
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
  local state,bean=panel(evolve and 'CharacterInfoEvolveState' or 'CharacterInfoSkillAllLevelUpState')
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
  return submitOnce(job,state,'OnUpgradeConfirmClick',root)
end
submitOnce=function(job,state,method,root)
  if last then
    local phase=status(job.uid,root).status
    if phase~='confirmed' and phase~='changed' then fail('上次养成结果未确认，不会再次提交') end
  end
  local submit=get(state,method)
  if type(submit)~='function' then fail('无法调用原生养成确认按钮') end
  if plan and plan.state=='running' then
    if not plan.arming or plan.uid~=job.uid then fail('请用 plan_next 推进当前养成计划') end
    local gold=job.goldCost or 0
    if gold>plan.gold then fail('本步超过计划剩余龙门币额度') end
    for _,item in ipairs(job.cost) do
      if item.count>(plan.caps[item.itemId] or 0) then fail('本步超过计划剩余材料额度') end
    end
    -- Reserve at dispatch, even if the native call throws or never confirms.
    plan.gold=plan.gold-gold
    for _,item in ipairs(job.cost) do plan.caps[item.itemId]=plan.caps[item.itemId]-item.count end
    plan.waiting=job
  end
  -- Record before crossing the native boundary: an exception need not mean no write.
  job.deadline=B.clock()+20
  last=job
  last.dispatchFailed=not pcall(submit,state)
  return status(session())
end
local function levelContext(opts)
  local uid,root=session()
  local char=owned(root,opts.instanceId,opts.operatorId)
  local before=int(get(char,'level'),1,100)
  if not before or before>=opts.targetLevel or progress(char,true)~=opts.expectedElite then
    fail('目标等级必须高于当前等级，且精英阶段必须一致')
  end
  local state,bean=panel('CharacterLvlupHomeState')
  if int(get(bean,'charInstId'),1,2147483647)~=opts.instanceId then fail('当前升级页不是指定干员实例') end
  local prop=get(bean,'lvlupViewProperty')
  local model=prop and prop:GetValueNotNull()
  if int(get(model,'currentLevel'),1,100)~=before or B.enum(get(model,'evolvePhase'))~=opts.expectedElite then
    fail('原生预览与当前等级或精英阶段不符')
  end
  return uid,root,before,state,bean,prop,model
end
function M.levelUp(opts)
  local uid,root,before,state,bean,_,model=levelContext(opts)
  if get(model,'isScrollMode')~=false or get(model,'isCounting')~=false then
    fail('请先在游戏里确认选好的作战记录，退出滚轮选择')
  end
  if int(get(model,'targetLevel'),1,100)~=opts.targetLevel then fail('原生预览与指定目标等级不符') end
  local selected=bean:AchieveAllSelectedItems()
  local n=int(get(selected,'Count'),1,16)
  local cardType=B.enum(get(CS.Torappu.ItemType,'CARD_EXP'))
  local goldCost=int(get(get(model,'itemCollectionViewModel'),'requireGoldCount'),0,999999)
  local goldAvailable=int(get(get(root,'status'),'gold'),0,9007199254740991)
  if not n or cardType==nil or goldCost==nil or goldAvailable==nil then fail('无法核实作战记录选择或龙门币消耗') end
  local canApply=goldAvailable>=goldCost
  local goldOK,expOK=bean:IsRequiredGoldValid(),bean:IsSelectedExpValid()
  if type(goldOK)~='boolean' or type(expOK)~='boolean' then fail('无法核实原生升级条件') end
  canApply=canApply and goldOK and expOK
  local cost,seen,withinCaps=B.array(),{},opts.materialCaps~=nil
  for i=0,n-1 do
    local item=get(get(selected,i),'itemViewModel')
    local id=get(item,'itemId')
    local count=int(get(item,'selectedCount'),1,999999)
    if type(id)~='string' or id=='' or seen[id] or not count or B.enum(get(item,'type'))~=cardType then
      fail('原生选择含未知或非作战记录物品')
    end
    seen[id]=true
    local available=stock(root,id)
    local cap=opts.materialCaps and opts.materialCaps[id]
    canApply=canApply and available>=count
    withinCaps=withinCaps and cap~=nil and count<=cap
    cost[#cost+1]={itemId=id,count=count,available=available}
  end
  table.sort(cost,function(a,b) return a.itemId<b.itemId end)
  local job={uid=uid,levelUp=true,operatorId=opts.operatorId,instanceId=opts.instanceId,expectedElite=opts.expectedElite,
    before=before,target=opts.targetLevel,cost=cost,goldCost=goldCost,goldAvailable=goldAvailable}
  local withinGold=opts.maxGold~=nil and goldCost<=opts.maxGold
  if opts.preview then
    local view=result(job,'preview')
    view.requirementsMet,view.withinMaterialCaps,view.withinGoldCap=canApply,withinCaps,withinGold
    return view
  end
  if not canApply then fail('当前龙门币、作战记录或原生升级条件不足，未提交') end
  if not withinCaps or not withinGold then fail('作战记录或龙门币消耗超出指定上限，未提交') end
  return submitOnce(job,state,'EventOnUpgradeBtnClick',root)
end
function M.selectLevel(opts)
  local _,_,_,state,bean,prop,model=levelContext(opts)
  if get(model,'isScrollMode')~=false or get(model,'isCounting')~=false then
    fail('请先退出滚轮选择并等待原生算量结束')
  end
  local count=int(get(bean:AchieveAllSelectedItems(),'Count'),0,16)
  if count==nil then fail('无法核实已有的作战记录选择') end
  local function preview()
    local view=M.levelUp(opts)
    view.action='select_level'
    view.status='selected'
    return view
  end
  if count>0 then
    if int(get(model,'targetLevel'),1,100)~=opts.targetLevel then
      fail('当前已有其他作战记录选择，请手动清空后重试')
    end
    return preview()
  end
  local wheel=get(get(model,'wheelViewModel'),'items')
  local n=int(get(wheel,'Count'),1,128)
  if not n then fail('无法读取原生可选等级') end
  local matches=0
  for i=0,n-1 do
    local row=get(wheel,i)
    if int(get(row,'number'),1,100)==opts.targetLevel and get(row,'isAttainable')==true then matches=matches+1 end
  end
  if matches~=1 then fail('目标不在原生可达等级中') end
  if type(get(bean,'SwitchToScrollMode'))~='function' or type(get(model,'TryModifyScrollToLevel'))~='function'
    or type(get(state,'EventOnScrollConfirmBtnClick'))~='function' then fail('客户端缺少原生配卡入口') end
  -- Scroll confirmation only keeps the card selection; EventOnUpgradeBtnClick is separate.
  local ok,view=pcall(function()
    bean:SwitchToScrollMode(false)
    local current=prop:GetValueNotNull()
    if get(current,'isScrollMode')~=true or get(current,'isCounting')~=false then fail('未进入原生滚轮') end
    current:TryModifyScrollToLevel(opts.targetLevel)
    current=prop:GetValueNotNull()
    if get(current,'isCounting')~=false or int(get(current,'targetLevel'),1,100)~=opts.targetLevel
      or get(current,'isScrollMode')~=true then fail('原生算量未得到精确目标') end
    state:EventOnScrollConfirmBtnClick()
    return preview()
  end)
  if not ok then fail('未能核实原生配卡结果；未提交升级，请检查当前升级页') end
  return view
end
local function planView(uid,root)
  if not plan or plan.uid~=uid then return {status='idle'} end
  local receipt=plan.receipt
  if plan.waiting and last==plan.waiting then
    receipt=status(uid,root)
    plan.receipt=receipt
    if plan.state=='running' then
      if receipt.status=='confirmed' then
        plan.index=plan.index+1
        plan.waiting=nil
        plan.message=nil
        if plan.index>#plan.steps then plan.state='completed' end
      elseif receipt.status~='pending' then
        plan.state='stopped'
        plan.message='原生结果未确认或状态已变化，计划已停止'
      end
    end
  end
  local caps={}
  for id,left in pairs(plan.caps) do caps[id]=left end
  local state=plan.state
  if state=='running' then state=plan.waiting and 'pending' or 'ready' end
  local next=state=='ready' and plan.steps[plan.index] or nil
  local step
  if next then
    step={action=next.action,targetLevel=next.targetLevel,expectedElite=next.expectedElite,
      targetElite=next.targetElite,skillRank=next.skillRank}
  end
  return {status=state,operatorId=plan.operatorId,instanceId=plan.instanceId,totalSteps=#plan.steps,
    completedSteps=plan.index-1,nextStep=step,receipt=receipt,remainingGold=plan.gold,
    remainingMaterialCaps=caps,message=plan.message}
end
function M.startPlan(opts)
  local uid,root=session()
  if plan and plan.state=='running' then
    planView(uid,root)
    if plan.state=='running' then fail('已有养成计划，请先完成或停止它') end
  end
  if last then
    local phase=status(uid,root).status
    if phase~='confirmed' and phase~='changed' then fail('上次养成结果仍未核实') end
  end
  local char=owned(root,opts.instanceId,opts.operatorId)
  local elite=progress(char,true)
  local level=int(get(char,'level'),1,100)
  local rank=int(get(char,'mainSkillLvl'),1,7)
  for i,s in ipairs(opts.steps) do
    if s.action=='evolve' then
      if s.targetElite~=elite+1 then fail('第 '..i..' 步必须晋升到下一精英阶段') end
      elite=s.targetElite
      level=1
    elseif s.action=='level_up' then
      if s.expectedElite~=elite or not level or s.targetLevel<=level then
        fail('第 '..i..' 步的阶段或目标等级与计划顺序不符')
      end
      level=s.targetLevel
    elseif s.action=='upgrade_skill' then
      if not rank or s.skillRank~=rank+1 then fail('第 '..i..' 步必须只升一级通用技能') end
      rank=s.skillRank
    end
  end
  plan={uid=uid,operatorId=opts.operatorId,instanceId=opts.instanceId,steps=opts.steps,index=1,state='running',
    gold=opts.maxGold,caps=opts.materialCaps}
  return planView(uid,root)
end
function M.planAction(action)
  local uid,root=session()
  local view=planView(uid,root)
  if action=='plan_status' or view.status=='idle' then return view end
  if action=='plan_stop' and plan.state=='running' then
    plan.state='stopped'
    plan.message='计划已停止；已发出的原生操作不会撤销'
    return planView(uid,root)
  end
  if action~='plan_next' or view.status~='ready' then return view end
  local step=plan.steps[plan.index]
  local opts={operatorId=plan.operatorId,instanceId=plan.instanceId,skillRank=step.skillRank,targetElite=step.targetElite,
    targetLevel=step.targetLevel,expectedElite=step.expectedElite,maxGold=plan.gold,materialCaps=plan.caps,preview=false}
  plan.message=nil
  plan.arming=true
  local ok,err=pcall(function()
    if step.action=='level_up' then
      local selected=M.selectLevel({operatorId=opts.operatorId,instanceId=opts.instanceId,
        targetLevel=opts.targetLevel,expectedElite=opts.expectedElite,preview=true})
      if not selected.requirementsMet then fail('当前作战记录选择不满足原生升级条件') end
      M.levelUp(opts)
    else M.upgrade(opts) end
  end)
  plan.arming=false
  if not ok and not plan.waiting then plan.message=tostring(err):sub(1,480) end
  return planView(session())
end
DTNEXT_MAA_PROGRESS=M
