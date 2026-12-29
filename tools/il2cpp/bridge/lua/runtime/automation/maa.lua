-- Bounded native reads and explicit one-shot MAA tasks; no screenshot/OCR.
local maaTaskKinds={'Fight','RerunMissions','Paradox','Award','Recruit','Mall','Depot','OperBox','OperProgress','Infrast','SwitchTheme','CloseDown'}
handlers.maa_capabilities=function(p)
  fields(p,{})
  return {tasks=array(maaTaskKinds),copilot=true,
    scope={Fight='native_proxy_with_stage_routing',RerunMissions='native_rerun_replay_and_verified_claims',Paradox='native_handbook_first_clears',Award='individual_native_claims',Recruit='native_slot_queue_and_current_slot',Mall='native_priority_queue_claim_and_friend_visits',Depot='native_inventory',OperBox='native_roster',OperProgress='native_active_form_inspect_bounded_upgrades_and_record_selection',Infrast='native_todo_factory_and_receipt_gated_shift',SwitchTheme='native_home_theme',CloseDown='native_graceful_exit'}}
end
local function nativeRows(dict,callback)
  if not dict then fail('native collection is not available') end
  local expected=tonumber(get(dict,'Count')) or (type(dict)=='table' and get(dict,'count'))
  if expected and expected>4096 then fail('native collection exceeds 4096 rows') end
  local seen=0
  dictPairs(dict,4097,function(k,v) seen=seen+1; callback(k,v) end)
  if seen>4096 or (expected and seen~=expected) then fail('native collection changed or could not be fully read') end
end
local function pageRows(rows,p)
  local offset=integer(p.offset,0,4096,'offset',0)
  local limit=integer(p.limit,1,256,'limit',100)
  local page=array()
  for i=offset+1,math.min(#rows,offset+limit) do page[#page+1]=rows[i] end
  return {source='native_player_model',total=#rows,offset=offset,
    nextOffset=offset+#page<#rows and offset+#page or nil,rows=page}
end
local function depot(p,root)
  local rows={}
  nativeRows(get(root,'inventory'),function(id,count)
    local n=tonumber(count)
    if n and n>0 then rows[#rows+1]={id=tostring(id),count=n} end
  end)
  table.sort(rows,function(a,b) return a.id<b.id end)
  local result=pageRows(rows,p)
  for _,item in ipairs(result.rows) do item.name=itemName(item.id) end
  local status=get(root,'status')
  result.currencies={gold=tonumber(get(status,'gold')),diamondShard=tonumber(get(status,'diamondShard')),
    diamond=tonumber(get(status,'diamond')),socialPoint=tonumber(get(status,'socialPoint')),
    recruitLicense=tonumber(get(status,'recruitLicense')),instantFinishTicket=tonumber(get(status,'instantFinishTicket'))}
  return result
end
-- PlayerCharacter resolves the active Amiya form; progression shared by forms
-- comes from the owning instance, not from the static character table.
local function activeProgress(char)
  local tmpl=get(char,'currentTmpl')
  if type(tmpl)~='string' or tmpl=='' then tmpl=nil end
  local result={activeFormId=tmpl or get(char,'charId'),unavailable=array()}
  local function read(field,fn)
    local ok,value=pcall(fn)
    if ok then result[field]=value
    else result.unavailable[#result.unavailable+1]=field end
  end
  read('skills',function()
    local skills=char:GetCurSkills()
    local size=tonumber(get(skills,'Length'))
    if not size or size<0 or size>16 or size%1~=0 then fail('invalid native skill array') end
    local rows=array()
    for index=0,size-1 do
      local entry=get(skills,index)
      local id=get(entry,'skillId')
      local unlocked=get(entry,'unlock')
      local mastery=tonumber(get(entry,'specializeLevel'))
      if type(id)~='string' or id=='' or type(unlocked)~='boolean' or not mastery or mastery<0 then
        fail('unrecognized native skill entry')
      end
      rows[#rows+1]={index=index,id=id,unlocked=unlocked,mastery=mastery}
    end
    return rows
  end)
  read('modules',function()
    local equips=char:GetEquips(tmpl)
    local size=tonumber(get(equips,'Count'))
    if not size or size<0 or size>64 or size%1~=0 then fail('invalid native module collection') end
    local rows,seen=array(),{}
    nativeRows(equips,function(id,entry)
      local locked,hidden=get(entry,'locked'),get(entry,'hide')
      local level=tonumber(get(entry,'level'))
      if type(id)~='string' or id=='' or seen[id] or type(locked)~='boolean'
        or type(hidden)~='boolean' or not level or level<0 then
        fail('unrecognized native module entry')
      end
      seen[id]=true
      rows[#rows+1]={id=id,locked=locked,hidden=hidden,level=level}
    end)
    table.sort(rows,function(a,b) return a.id<b.id end)
    return rows
  end)
  read('selectedModuleId',function()
    local id=char:GetEquipId(tmpl)
    -- An empty native selection is different from a getter we could not read.
    if id==nil then return '' end
    if type(id)~='string' then fail('unrecognized native module selection') end
    return id
  end)
  return result
end
local function operBox(p,root,progress)
  local rows,models={},{}
  nativeRows(get(get(root,'troop'),'chars'),function(key,char)
    local id=get(char,'charId')
    local instId=tonumber(get(char,'instId')) or tonumber(key)
    if type(id)~='string' or not instId then fail('unrecognized native operator entry') end
    if p.operatorId and p.operatorId~=id and p.operatorId~=get(char,'currentTmpl') then return end
    local row={id=id,instanceId=instId,level=tonumber(get(char,'level')),
      elite=enumNumber(get(char,'evolvePhase')),potentialRank=tonumber(get(char,'potentialRank')),
      favorPoints=tonumber(get(char,'favorPoint')),mainSkillLevel=tonumber(get(char,'mainSkillLvl'))}
    rows[#rows+1]=row
    if progress then models[row]=char end
  end)
  table.sort(rows,function(a,b)
    if a.id~=b.id then return a.id<b.id end
    return a.instanceId<b.instanceId
  end)
  local result=pageRows(rows,p)
  local ok,db=pcall(function() return CS.Torappu.CharacterDB.instance.data end)
  for _,row in ipairs(result.rows) do
    if ok and db then
      local char=get(db,row.id)
      row.name=get(char,'name'); row.rarity=enumNumber(get(char,'rarity'))
    end
    if progress then row.progress=activeProgress(models[row]) end
  end
  return result
end
local function maaMaterialCaps(value)
  if value==nil then return nil end
  if type(value)~='table' then fail('materialCaps must map material IDs to quantities') end
  local caps,size={},0
  for id,quantity in pairs(value) do
    stringValue(id,'material ID',128)
    size=size+1
    if size>16 then fail('materialCaps supports at most 16 IDs') end
    caps[id]=integer(quantity,1,999999,'material cap')
  end
  if size==0 then fail('materialCaps cannot be empty') end
  return caps
end
handlers.maa_task=function(p)
  if type(p)~='table' then fail('parameters must be an object') end
  if not plugin('maa','action').enabled then fail('MAA integration is disabled') end
  local task=p.task
  local maa=plugin('maa','action')
  if task=='Paradox' then
    fields(p,{task=true,action=true})
    local result,err=safeCall('native paradox missions',maa.paradoxAction,maa,p.action or 'inspect')
    if not result then fail(err or 'native paradox missions rejected') end
    return result
  end
  if maa:paradoxBusy() then fail('正在自动清理悖论模拟') end
  if task=='RerunMissions' then
    fields(p,{task=true,action=true})
    local result,err=safeCall('native rerun missions',maa.rerunAction,maa,p.action or 'start')
    if not result then fail(err or 'native rerun missions rejected') end
    return result
  end
  if maa.rerunBusy and maa:rerunBusy() then fail('正在自动完成复刻活动任务') end
  local shift=task=='Infrast' and type(p.action)=='string' and p.action:sub(1,6)=='shift_'
  if maa:shiftBusy() and not shift then fail('正在进行基建换班') end
  if shift then
    local opts={}
    if p.action=='shift_plan' then
      fields(p,{task=true,action=true,mode=true,threshold=true,facility=true,schedule=true,plan_index=true})
      opts.mode=integer(p.mode,0,20000,'mode',0)
      if opts.mode~=0 and opts.mode~=10000 and opts.mode~=20000 then fail('unsupported shift mode') end
      if (opts.mode==10000) ~= (p.schedule~=nil) then fail('schedule is required only for custom shifts') end
      if p.plan_index~=nil and opts.mode~=10000 then fail('plan_index requires a custom shift') end
      opts.schedule=p.schedule;opts.facility=p.facility;opts.threshold=p.threshold
      opts.plan_index=integer(p.plan_index,0,63,'plan_index')
    elseif p.action=='shift_apply' then
      fields(p,{task=true,action=true,planId=true})
      opts.planId=stringValue(p.planId,'planId',32)
    else fields(p,{task=true,action=true}) end
    local result,err=safeCall('native base shift',maa.shiftAction,maa,p.action,opts)
    if not result then fail(err or 'native shift failed') end
    return result
  end
  if task=='CloseDown' then
    local action=p.action or 'start'
    if action=='start' then fields(p,{task=true,action=true,client_type=true,enable=true,confirm=true})
    else fields(p,{task=true,action=true}) end
    local client=stringValue(p.client_type,'client_type',32,true)
    local enabled=bool(p.enable,'enable',true)
    local confirm=bool(p.confirm,'confirm',false)
    local result,err=safeCall('native CloseDown',maa.closeAction,maa,action,client,enabled,confirm)
    if not result then fail(err or 'native CloseDown rejected') end
    return result
  end
  if maa:closeBusy() then fail('已有游戏关停排程') end
  if task=='SwitchTheme' then
    local action=p.action or 'start'
    if action=='start' then fields(p,{task=true,action=true,themes=true})
    else fields(p,{task=true,action=true}) end
    local result,err=safeCall('native SwitchTheme',maa.themeAction,maa,action,p.themes)
    if not result then fail(err or 'native SwitchTheme rejected') end
    return result
  end
  if maa:themeBusy() then fail('请先停止主页主题任务') end
  if task=='Fight' then
    if p.action=='report' then
      fields(p,{task=true,action=true,offset=true,limit=true})
      local item=plugin('maa','fightReport')
      local result=item:fightReport(integer(p.offset,0,99,'offset',0),integer(p.limit,1,5,'limit',5))
      if not result then fail('没有可导出的刷关任务') end
      return result
    end
    if p.action=='start' then fields(p,{task=true,action=true,times=true,stage=true,stageDifficulty=true,drops=true,pauseForSanity=true,medicine=true,batchSize=true})
    else fields(p,{task=true,action=true}) end
    local times=integer(p.times,1,99,'times')
    local stage=stringValue(p.stage,'stage',128,true)
    if stage=='' then fail('stage cannot be empty') end
    local difficulty=integer(p.stageDifficulty,1,2,'stageDifficulty')
    if difficulty and not stage then fail('stageDifficulty requires stage') end
    local target
    if p.drops~=nil then
      if type(p.drops)~='table' then fail('drops must map item IDs to quantities') end
      local size=0
      target={}
      for id,value in pairs(p.drops) do
        stringValue(id,'drop item ID',128)
        size=size+1
        if size>16 then fail('drops supports at most 16 item IDs') end
        target[id]=integer(value,1,999999,'drop quantity')
      end
      if size==0 then fail('drops must contain at least one target') end
    end
    local pause=bool(p.pauseForSanity,'pauseForSanity',false)
    local medicine
    if p.medicine~=nil then
      if pause then fail('choose either medicine or pauseForSanity') end
      fields(p.medicine,{itemIds=true,maxUses=true})
      local ids=p.medicine.itemIds
      if type(ids)~='table' or #ids<1 or #ids>16 then fail('medicine.itemIds requires 1–16 item IDs') end
      local allowed={}
      for key in pairs(ids) do
        if type(key)~='number' or key%1~=0 or key<1 or key>#ids then fail('medicine.itemIds must be an array') end
      end
      for i=1,#ids do
        local id=stringValue(ids[i],'medicine item ID',128)
        if allowed[id] then fail('medicine item IDs must be unique') end
        allowed[id]=true
      end
      local cap=integer(p.medicine.maxUses,1,20,'medicine.maxUses')
      if not cap then fail('medicine requires maxUses') end
      medicine={allowed=allowed,maxUses=cap}
    end
    local batch=integer(p.batchSize,1,6,'batchSize',1)
    if batch>1 and target then fail('drop targets require batchSize=1 for per-run stopping') end
    local item=plugin('maa','fightAction')
    local result,err=safeCall('native Fight',item.fightAction,item,p.action,times,stage,difficulty,target,pause,medicine,batch)
    if not result then fail(err or 'native Fight rejected') end
    return result
  elseif task=='OperProgress' and p.action=='plan_start' then
    fields(p,{task=true,action=true,operatorId=true,instanceId=true,steps=true,maxGold=true,materialCaps=true})
    local id=stringValue(p.operatorId,'operatorId',128)
    local inst=integer(p.instanceId,1,2147483647,'instanceId')
    local gold=integer(p.maxGold,0,999999,'maxGold')
    local raw=p.steps
    if not inst or gold==nil or type(raw)~='table' or #raw<1 or #raw>12 then
      fail('plan_start requires instanceId, maxGold and 1–12 ordered steps')
    end
    for k in pairs(raw) do
      if type(k)~='number' or k%1~=0 or k<1 or k>#raw then fail('steps must be an array') end
    end
    local steps={}
    for i=1,#raw do
      local s=raw[i]
      if type(s)~='table' then fail('each step must be an object') end
      if s.action=='evolve' then
        fields(s,{action=true,targetElite=true})
        local n=integer(s.targetElite,1,2,'targetElite')
        if not n then fail('evolve step requires targetElite') end
        steps[i]={action=s.action,targetElite=n}
      elseif s.action=='level_up' then
        fields(s,{action=true,targetLevel=true,expectedElite=true})
        local n=integer(s.targetLevel,2,100,'targetLevel')
        local elite=integer(s.expectedElite,0,2,'expectedElite')
        if not n or elite==nil then fail('level_up step requires targetLevel and expectedElite') end
        steps[i]={action=s.action,targetLevel=n,expectedElite=elite}
      elseif s.action=='upgrade_skill' then
        fields(s,{action=true,skillRank=true})
        local n=integer(s.skillRank,2,7,'skillRank')
        if not n then fail('upgrade_skill step requires skillRank') end
        steps[i]={action=s.action,skillRank=n}
      else fail('unknown plan step action') end
    end
    return DTNEXT_MAA_PROGRESS.startPlan({operatorId=id,instanceId=inst,steps=steps,maxGold=gold,
      materialCaps=maaMaterialCaps(p.materialCaps) or {}})
  elseif task=='OperProgress' and (p.action=='plan_next' or p.action=='plan_status' or p.action=='plan_stop') then
    fields(p,{task=true,action=true})
    return DTNEXT_MAA_PROGRESS.planAction(p.action)
  elseif task=='OperProgress' and p.action=='status' then
    fields(p,{task=true,action=true})
    return DTNEXT_MAA_PROGRESS.status()
  elseif task=='OperProgress' and p.action=='select_level' then
    fields(p,{task=true,action=true,operatorId=true,instanceId=true,targetLevel=true,expectedElite=true})
    local operatorId=stringValue(p.operatorId,'operatorId',128)
    local inst=integer(p.instanceId,1,2147483647,'instanceId')
    local target=integer(p.targetLevel,2,100,'targetLevel')
    local elite=integer(p.expectedElite,0,2,'expectedElite')
    if not inst or not target or elite==nil then fail('select_level requires instanceId, targetLevel and expectedElite') end
    return DTNEXT_MAA_PROGRESS.selectLevel({operatorId=operatorId,instanceId=inst,targetLevel=target,expectedElite=elite,preview=true})
  elseif task=='OperProgress' and (p.action=='upgrade_skill' or p.action=='evolve' or p.action=='level_up') then
    local evolve,levelUp=p.action=='evolve',p.action=='level_up'
    local allowed={task=true,action=true,operatorId=true,instanceId=true,dryRun=true,materialCaps=true}
    if evolve or levelUp then allowed.maxGold=true end
    if evolve then allowed.targetElite=true
    elseif levelUp then allowed.targetLevel=true; allowed.expectedElite=true
    else allowed.skillRank=true end
    fields(p,allowed)
    local operatorId=stringValue(p.operatorId,'operatorId',128)
    local inst=integer(p.instanceId,1,2147483647,'instanceId')
    local rank,elite,targetLevel,expectedElite,maxGold
    if evolve or levelUp then maxGold=integer(p.maxGold,0,999999,'maxGold') end
    if evolve then elite=integer(p.targetElite,1,2,'targetElite')
    elseif levelUp then
      targetLevel=integer(p.targetLevel,2,100,'targetLevel')
      expectedElite=integer(p.expectedElite,0,2,'expectedElite')
      if expectedElite==nil then fail('level_up requires expectedElite') end
    else rank=integer(p.skillRank,2,7,'skillRank') end
    if not inst or not (rank or elite or targetLevel) then fail(p.action..' requires instanceId and exact target') end
    local preview=bool(p.dryRun,'dryRun',true)
    if (evolve or levelUp) and not preview and maxGold==nil then fail(p.action..' requires maxGold with dryRun=false') end
    local caps=maaMaterialCaps(p.materialCaps)
    if not evolve and not preview and not caps then fail(p.action..' requires materialCaps with dryRun=false') end
    if levelUp then
      return DTNEXT_MAA_PROGRESS.levelUp({operatorId=operatorId,instanceId=inst,targetLevel=targetLevel,
        expectedElite=expectedElite,maxGold=maxGold,preview=preview,materialCaps=caps})
    end
    return DTNEXT_MAA_PROGRESS.upgrade({operatorId=operatorId,instanceId=inst,skillRank=rank,targetElite=elite,
      maxGold=maxGold,preview=preview,materialCaps=caps})
  elseif task=='Depot' or task=='OperBox' or task=='OperProgress' then
    local progress=task=='OperProgress'
    if progress then
      fields(p,{task=true,action=true,operatorId=true,offset=true,limit=true})
      if p.action~=nil and p.action~='inspect' then fail('unsupported OperProgress action') end
      if p.operatorId~=nil then stringValue(p.operatorId,'operatorId',128) end
    else fields(p,{task=true,offset=true,limit=true}) end
    local root,reason=playerRoot(); if not root then fail(reason) end
    if task=='Depot' then return depot(p,root) end
    return operBox(p,root,progress)
  elseif task=='Infrast' then
    local action,opts=p.action,{}
    if action=='collect' then
      fields(p,{task=true,action=true,kind=true})
      if p.kind~='products' and p.kind~='orders' and p.kind~='trust' then fail('Infrast collect needs products, orders or trust') end
      opts.kind=p.kind
    elseif action=='refill' then
      fields(p,{task=true,action=true,roomSlotId=true,recipeId=true,targetCount=true,dryRun=true})
      opts.slotId=stringValue(p.roomSlotId,'roomSlotId',128)
      opts.recipeId=stringValue(p.recipeId,'recipeId',128)
      opts.targetCount=integer(p.targetCount,1,99,'targetCount')
      if not opts.targetCount then fail('Infrast refill requires targetCount') end
      opts.dryRun=bool(p.dryRun,'dryRun',true)
    elseif action=='presets' then
      fields(p,{task=true,action=true,roomSlotId=true})
      opts.slotId=stringValue(p.roomSlotId,'roomSlotId',128)
    elseif action=='use_preset' then
      fields(p,{task=true,action=true,roomSlotId=true,presetIndex=true,dryRun=true})
      opts.slotId=stringValue(p.roomSlotId,'roomSlotId',128)
      opts.presetIndex=integer(p.presetIndex,0,31,'presetIndex')
      if opts.presetIndex==nil then fail('Infrast use_preset requires presetIndex') end
      opts.dryRun=bool(p.dryRun,'dryRun',true)
    elseif action=='inspect' or action=='status' or action=='stop' then
      fields(p,{task=true,action=true})
    else fail('unknown Infrast action') end
    local item=plugin('maa','infrastAction')
    local result,reason=item:infrastAction(action,opts)
    if not result then fail(reason or 'native Infrast rejected') end
    return result
  elseif task=='Mall' then
    local opts={}
    if p.action=='batch_start' then
      fields(p,{task=true,action=true,priorities=true,maxSpend=true,reserve=true,dryRun=true})
      local priorities=p.priorities
      if type(priorities)~='table' or #priorities<1 or #priorities>16 then fail('priorities requires 1–16 entries') end
      local seen={}
      for k in pairs(priorities) do
        if type(k)~='number' or k<1 or k>#priorities or k~=math.floor(k) then fail('priorities must be a dense array') end
      end
      opts.priorities={}
      for i=1,#priorities do
        local rule=priorities[i]
        fields(rule,{goodId=true,maxUnitPrice=true})
        local id=stringValue(rule.goodId,'goodId',128)
        local price=integer(rule.maxUnitPrice,0,999999,'maxUnitPrice')
        if not price or seen[id] then fail('each priority needs an exact, unique goodId and price ceiling') end
        seen[id]=true
        opts.priorities[i]={goodId=id,maxUnitPrice=price}
      end
      opts.maxSpend=integer(p.maxSpend,0,999999,'maxSpend')
      if not opts.maxSpend then fail('Mall batch requires maxSpend') end
      opts.reserve=integer(p.reserve,0,999999,'reserve',0)
      opts.dryRun=bool(p.dryRun,'dryRun',true)
    elseif p.action=='buy' then
      fields(p,{task=true,action=true,goodId=true,maxUnitPrice=true})
      opts.goodId=stringValue(p.goodId,'goodId',128)
      opts.maxUnitPrice=integer(p.maxUnitPrice,0,999999,'maxUnitPrice')
      if not opts.maxUnitPrice then fail('buy requires maxUnitPrice') end
    elseif p.action=='visit_start' then
      fields(p,{task=true,action=true,friendId=true,maxVisits=true})
      opts.friendId=stringValue(p.friendId,'friendId',128,true)
      opts.maxVisits=integer(p.maxVisits,1,10,'maxVisits',10)
    elseif p.action=='list' or p.action=='status' or p.action=='batch_stop' or p.action=='claim'
      or p.action=='friends' or p.action=='credit_status' or p.action=='credit_stop' then
      fields(p,{task=true,action=true})
    else fail('unknown Mall action') end
    local item=plugin('maa','mallAction')
    local result,reason=item:mallAction(p.action,opts)
    if not result then fail(reason or 'native Mall rejected') end
    return result
  elseif task=='Award' then
    fields(p,{task=true,kind=true})
    if p.kind=='daily' or p.kind=='weekly' or p.kind=='main' then return handlers.mission_claim({kind=p.kind})
    elseif p.kind=='mail' then return handlers.mail_action({action='receive_all'})
    elseif p.kind=='checkin' then
      local root,reason=playerRoot(); if not root then fail(reason) end
      if get(get(root,'checkIn'),'canCheckIn')~=true then return {accepted=false,reason='check-in is not currently available'} end
      return handlers.checkin_claim({})
    end
    fail('Award requires kind daily, weekly, main, mail or checkin')
  elseif task=='Recruit' then
    local opts={dryRun=p.dryRun,durationSeconds=p.durationSeconds,minRarity=p.minRarity}
    if p.action==nil then
      fields(p,{task=true,dryRun=true,durationSeconds=true,minRarity=true})
      return handlers.recruit_auto(opts)
    end
    if p.action=='batch_start' then
      fields(p,{task=true,action=true,dryRun=true,durationSeconds=true,minRarity=true,maxSlots=true})
      opts.dryRun=bool(p.dryRun,'dryRun',true)
      opts.durationSeconds=integer(p.durationSeconds,3600,32400,'durationSeconds',32400)
      opts.minRarity=integer(p.minRarity,3,6,'minRarity',4)
      opts.maxSlots=integer(p.maxSlots,1,16,'maxSlots',16)
    elseif p.action=='collect' or p.action=='expedite' then
      fields(p,{task=true,action=true,slotId=true})
      opts.slotId=integer(p.slotId,0,15,'slotId')
      if opts.slotId==nil then fail('slotId is required') end
    elseif p.action=='slots' or p.action=='status' or p.action=='batch_stop' or p.action=='refresh' then
      fields(p,{task=true,action=true})
    else fail('unknown Recruit action') end
    local item=plugin('maa','recruitAction')
    local result,reason=item:recruitAction(p.action,opts)
    if not result then fail(reason or 'native Recruit rejected') end
    return result
  end
  fail('unsupported native MAA task: '..tostring(task))
end
