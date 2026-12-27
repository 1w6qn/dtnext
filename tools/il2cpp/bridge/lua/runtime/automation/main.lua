local Context=assert(DTNEXT_CONTEXT)
-- Structured, on-demand automation. Called by the native main-thread queue only.
-- No screen capture, coordinate guessing, background scans or Update hook.
local A={}
local handlers={}
local function fail(message) error(tostring(message),0) end
local function get(value,key,default)
  local ok,result=pcall(function() return value[key] end)
  if ok and result~=nil then return result end
  return default
end
local function alive(value)
  if value==nil then return false end
  local ok,result=pcall(function() return CS.UnityEngine.Object.op_Implicit(value) end)
  if ok then return result==true end
  return pcall(function() return value.name end)
end
local function array(value) return setmetatable(value or {},{__jsonArray=true}) end
local function integer(value,minimum,maximum,label,default)
  if value==nil then return default end
  if type(value)~='number' or value~=math.floor(value) or value<minimum or value>maximum then
    fail(label..' must be an integer in '..minimum..'..'..maximum)
  end
  return value
end
local function stringValue(value,label,maximum,optional)
  if optional and value==nil then return nil end
  if type(value)~='string' or #value>(maximum or 1024) or (not optional and value=='') then
    fail(label..' must be bounded text')
  end
  return value
end
local function bool(value,label,default)
  if value==nil then return default end
  if type(value)~='boolean' then fail(label..' must be boolean') end
  return value
end
local function fields(params,allowed)
  if type(params)~='table' then fail('parameters must be an object') end
  for key in pairs(params) do
    if type(key)~='string' or not allowed[key] then fail('unknown parameter: '..tostring(key)) end
  end
end
local function safeCall(label,fn,...)
  local ok,result,reason=pcall(fn,...)
  if not ok then fail(label..': '..tostring(result)) end
  return result,reason
end
local function manager()
  if not DTNEXT_MANAGER then fail('plugin manager is not ready') end
  return DTNEXT_MANAGER
end
local function plugin(id,method)
  local blocked=manager():Blocked(id)
  if blocked then fail(blocked) end
  local result=manager():Instance(id)
  if not result or (method and type(result[method])~='function') then fail(id..' is not available') end
  return result
end
-- Copy model data, excluding runtime references. Limits also reject cycles.
local function data(value,depth,budget,seen)
  depth=depth or 0; budget=budget or {left=30000}; seen=seen or {}
  budget.left=budget.left-1
  if depth>24 or budget.left<0 then fail('structured result limit exceeded') end
  local kind=type(value)
  if kind=='nil' or kind=='boolean' then return value end
  if kind=='string' then return #value<=65536 and value or value:sub(1,65536) end
  if kind=='number' then return value==value and value~=math.huge and value~=-math.huge and value or nil end
  if kind~='table' then return nil end
  if seen[value] then fail('cyclic structured result') end
  seen[value]=true
  local output={}
  local isArray=(getmetatable(value) or {}).__jsonArray or #value>0
  if isArray then
    setmetatable(output,{__jsonArray=true})
    for i=1,#value do output[i]=data(value[i],depth+1,budget,seen) end
  else
    for key,item in pairs(value) do
      if type(key)=='string' or type(key)=='number' then
        local converted=data(item,depth+1,budget,seen)
        if converted~=nil then output[tostring(key)]=converted end
      end
    end
  end
  seen[value]=nil
  return output
end
local function managedAction(key,payload,id)
  local mgr=manager()
  local ok,message=safeCall('plugin action',mgr.Action,mgr,id or 'battle',key,payload)
  if not ok then fail(message or mgr.message or 'plugin action failed') end
  return {accepted=true,message=message or mgr.message}
end
local function snapshot()
  local mgr=manager()
  local result=safeCall('plugin snapshot',mgr.Snapshot,mgr)
  if type(result)~='table' then fail('plugin snapshot is not available') end
  return result
end
handlers.plugin_list=function(p)
  fields(p,{})
  local mgr=manager(); local result=snapshot(); result.runtime=array()
  for _,name in ipairs(mgr:Ids()) do
    local item=mgr:Instance(name)
    local row=mgr:RuntimeState(name)
    row.enabled,row.config=row.running,mgr:Get(name)
    row.hasView,row.hasAction=type(item.view)=='function',type(item.action)=='function'
    result.runtime[#result.runtime+1]=row
  end
  result.hotkeySettings=mgr.hotkeySettings; result.uiSettings=mgr.uiSettings
  return result
end
handlers.plugin_set_enabled=function(p)
  fields(p,{id=true,enabled=true}); stringValue(p.id,'id',128); bool(p.enabled,'enabled')
  if p.enabled==nil then fail('enabled is required') end
  local mgr=manager(); local ok,reason=safeCall('set enabled',mgr.SetEnabled,mgr,p.id,p.enabled)
  if not ok then fail(reason or mgr.message or 'configuration was not saved') end
  return {id=p.id,config=mgr:Get(p.id),message=mgr.message}
end
handlers.plugin_set_option=function(p)
  fields(p,{id=true,key=true,value=true}); stringValue(p.id,'id',128); stringValue(p.key,'key',128)
  local kind=type(p.value)
  if kind~='boolean' and kind~='number' and kind~='string' then fail('value must be a scalar configuration value') end
  local mgr=manager(); local ok,reason=safeCall('set option',mgr.SetOption,mgr,p.id,p.key,p.value)
  if not ok then fail(reason or mgr.message or 'configuration was not saved') end
  return {id=p.id,key=p.key,config=mgr:Get(p.id),message=mgr.message}
end
handlers.plugin_reset=function(p)
  fields(p,{id=true}); stringValue(p.id,'id',128)
  local mgr=manager(); local ok,reason=safeCall('reset configuration',mgr.Reset,mgr,p.id)
  if not ok then fail(reason or mgr.message or 'configuration was not saved') end
  return {id=p.id,config=mgr:Get(p.id),message=mgr.message}
end
handlers.plugin_action=function(p)
  fields(p,{id=true,key=true,payload=true}); stringValue(p.id,'id',128); stringValue(p.key,'key',128)
  if not manager():HasAction(p.id,p.key) then fail('unsupported plugin action') end
  return managedAction(p.key,p.payload,p.id)
end
handlers.hotkey_list=function(p)
  fields(p,{})
  local mgr=manager(); return {bindings=mgr:Get('hotkeys'),settings=mgr.hotkeySettings}
end
handlers.hotkey_set=function(p)
  fields(p,{key=true,binding=true}); stringValue(p.key,'key',128); stringValue(p.binding,'binding',64)
  return handlers.plugin_set_option({id='hotkeys',key=p.key,value=p.binding})
end
handlers.hotkey_reset=function(p)
  fields(p,{key=true})
  if p.key==nil then return handlers.plugin_reset({id='hotkeys'}) end
  stringValue(p.key,'key',128)
  for _,setting in ipairs(manager().hotkeySettings or {}) do
    if setting.key==p.key then return handlers.hotkey_set({key=p.key,binding=setting.default}) end
  end
  fail('unknown hotkey action')
end
handlers.overlay_state=function(p)
  fields(p,{})
  local overlay=DTNEXT_OVERLAY
  return {available=overlay~=nil,visible=overlay and overlay.visible==true or false,
    built=overlay and (alive(overlay.root) or (overlay.inline~=nil and alive(overlay.font))) or false,page=overlay and overlay.selected,
    importOpen=overlay and overlay.importOpen==true or false,error=overlay and overlay.error,
    hud=overlay and overlay.inline and overlay.inline:status() or nil}
end
handlers.overlay_set=function(p)
  fields(p,{visible=true,page=true}); bool(p.visible,'visible')
  local overlay=DTNEXT_OVERLAY
  if not overlay or type(overlay.SetVisible)~='function' then fail('overlay is not available') end
  if p.page~=nil then
    stringValue(p.page,'page',128)
    local allowed=p.page=='ui' or p.page=='logs' or p.page=='home'
      or (p.page=='hotkeys' and not overlay.touchEnabled)
      or (overlay.IsQuickPage and overlay:IsQuickPage(p.page))
    for _,entry in ipairs(manager().catalog or {}) do if entry.id==p.page then allowed=true end end
    if not allowed then fail('unknown overlay page') end
  end
  -- Validate first, then let an explicit page override the open-on-home preference.
  if p.visible~=nil then
    local accepted=safeCall('set overlay visibility',overlay.SetVisible,overlay,p.visible)
    if p.visible and accepted==false then fail('Open the game home or settings page first') end
  end
  if overlay.inline and p.page and not overlay.visible and (overlay.inline.waitSettings or overlay.inline.settingsOpen) then
    overlay.inline.requestedPage=p.page
  end
  if p.page~=nil and overlay.selected~=p.page then
    safeCall('select overlay page',overlay.Select,overlay,p.page)
  end
  return handlers.overlay_state({})
end
handlers.battle_state=function(p)
  fields(p,{})
  local B=DTNEXT_BATTLE
  if not B or type(B.context)~='function' then return {available=false,reason='battle module is not ready'} end
  local controller,ui=safeCall('battle context',B.context)
  if not controller then return {available=false,inBattle=false} end
  local time,frame
  if type(B.time)=='function' then time,frame=safeCall('battle clock',B.time,controller) end
  local tools=Context.plugin('battle-tools')
  return {available=true,inBattle=true,playing=get(controller,'isPlaying'),finished=get(controller,'isFinished'),
    paused=get(ui,'isPaused'),time=time,frame=frame,timeScale=get(controller,'timeScale'),
    speedLevel=B.enum and B.enum(get(controller,'speedLevel')) or tonumber(get(controller,'speedLevel')),
    mode=tools and tools.mode}
end
handlers.client_solver_probe=function(p)
  fields(p,{action=true,stage=true,difficulty=true,ticks=true,skipStory=true,speed=true,expectedPid=true,
    plan=true,attemptId=true,planId=true,team=true})
  if p.expectedPid~=nil then
    local pid=integer(p.expectedPid,1,4294967295,'expectedPid')
    if dtnext.metrics().pid~=pid then fail('running client process does not match expected PID') end
  end
  local solver=DTNEXT_CLIENT_SOLVER
  if not solver then fail('client solver probe not loaded') end
  local arm=p.action=='arm'
  if arm or p.action=='apply' or p.action=='check' then
    local plan=p.plan
    local team=integer(p.team,1,4,'team')
    if not team or not p.expectedPid or type(plan)~='table' or plan.format~='dtnext-practice-v1'
      or (plan.difficulty~=1 and plan.difficulty~=2) or plan.planId~=stringValue(p.planId,'planId',64)
      or not stringValue(p.attemptId,'attemptId',64) then fail('missing practice identity') end
    local mgr=manager()
    if solver.active() or mgr:FrameFailed('battle') or not Context.enabled('battle') then
      fail('practice requires an idle working battle plugin')
    end
    local formation=DTNEXT_CLIENT_SOLVER_FORMATION
    if p.action=='apply' then return formation.apply(plan,team) end
    local result=formation.check(plan,team)
    if not arm or result.status~='formation_ready' then return result end
    p.stage,p.difficulty=plan.stageId,plan.difficulty
  elseif p.plan~=nil then fail('unexpected practice plan')
  elseif p.attemptId~=nil or p.planId~=nil then
    local current=solver.state()
    if not p.expectedPid or not p.attemptId or not p.planId or current.attemptId~=p.attemptId
      or current.planId~=p.planId then fail('another practice attempt owns the client') end
  end
  if p.action=='status' then return solver.state() end
  if p.action=='stop' then
    local result=solver.stop()
    manager():RefreshFrames()
    return result
  end
  if p.action=='verify' then
    local m=manager()
    if m:FrameFailed('battle') or not Context.enabled('battle') then
      fail('battle plugin must be enabled with working frame loop')
    end
    local result=solver.verify()
    m:RefreshFrames()
    return result
  end
  if not arm and p.action~='start' then fail('unknown client solver action') end
  stringValue(p.stage,'stage',128)
  if type(p.stage)~='string' or p.stage=='' then fail('exact stage ID is required') end
  local hub=Context.plugin('battle')
  if not hub or not hub.enabled then fail('battle plugin must be enabled') end
  local mgr=manager()
  if mgr:FrameFailed('battle') then fail('battle plugin frame loop is disabled after a fault') end
  local result=solver.start(p.stage,integer(p.ticks,60,18000,'ticks',9000),
    integer(p.difficulty,1,2,'difficulty',1),bool(p.skipStory,'skipStory',false),integer(p.speed,2,32,'speed',4),p.plan)
  if arm then
    solver.job.attemptId=p.attemptId
    result=solver.state()
  end
  mgr:RefreshFrames()
  return result
end
handlers.battle_dismiss_defeat=function(p)
  fields(p,{stageId=true,battleId=true})
  stringValue(p.stageId,'stageId',128); stringValue(p.battleId,'battleId',128)
  local service=handlers.game_state({}).localService
  if not service or not service.enabled or not service.synced or service.remote then fail('仅支持本机测试服') end
  local nav=DTNEXT_MAA_NAVIGATION.new()
  local ctx=nav:_snapshot(true)
  if ctx.screen~='result' or ctx.resultPending then return {sent=false,screen=ctx.screen} end
  if ctx.result~='defeat' or ctx.battleId~=p.battleId or ctx.stageId~=p.stageId then fail('本次失败结算与指定战斗不匹配') end
  local ticket={resultToken=ctx.resultToken}
  local status,reason=nav:perform('settle',{},ctx,ticket)
  if status=='error' then fail(reason) end
  return {sent=ticket.homeSent==true,screen=ctx.screen,message=reason}
end
handlers.battle_action=function(p)
  fields(p,{action=true}); stringValue(p.action,'action',64)
  local allowed={normal=true,single=true,double=true,hold=true,release=true,step=true,speed3=true,speed16=true,speed32=true,['speed-reset']=true}
  if not allowed[p.action] then fail('unknown battle action') end
  local item=plugin('battle-tools','action')
  if not item.enabled then fail('battle tools are disabled') end
  local B=DTNEXT_BATTLE; local controller=B and B.context and B.context()
  if not controller or not alive(controller) then fail('no active battle') end
  if (p.action=='speed3' and get(item.options,'allow3x')~=true) or (p.action=='speed16' and get(item.options,'allow16x')~=true) then fail('requested custom speed is not enabled') end
  local accepted,err=safeCall('battle action',item.action,item,p.action)
  if accepted==false then fail(err or 'battle control unavailable in current scene') end
  if p.action=='speed32' and accepted~=true then fail(err or '32x was not accepted') end
  return {accepted=true,action=p.action,state=handlers.battle_state({})}
end
handlers.maa_state=function(p) fields(p,{}); local item=plugin('maa','view'); return safeCall('MAA state',item.view,item) end
handlers.maa_import=function(p)
  fields(p,{text=true}); stringValue(p.text,'text',512*1024)
  if p.text:match('^%s*$') then fail('job code is empty') end
  return managedAction('maaImportText',p.text,'maa')
end
handlers.maa_action=function(p)
  fields(p,{action=true}); local actions={start='maaStart',auto_start='maaAutoStart',search_start='maaSearchStart',pause='maaPause',resume='maaResume',stop='maaStop',clear='maaClear'}
  if not actions[p.action] then fail('unknown MAA action') end
  return managedAction(actions[p.action],nil,'maa')
end
handlers.stronghold_state=function(p) fields(p,{}); local item=plugin('stronghold-helper','view'); return safeCall('stronghold state',item.view,item) end
handlers.battle_stats=function(p)
  fields(p,{order=true,offset=true,limit=true})
  if p.order~=nil and p.order~='damage' and p.order~='healing' then fail('unknown combat stats order') end
  local item=plugin('battle-stats','view')
  return item:view(p.order,integer(p.offset,0,256,'offset',0),integer(p.limit,1,64,'limit',32))
end
handlers.battle_skill_stats=function(p)
  fields(p,{offset=true,limit=true})
  local item=plugin('battle-stats','skillView')
  return item:skillView(integer(p.offset,0,512,'offset',0),integer(p.limit,1,64,'limit',32))
end
handlers.rng_state=function(p) fields(p,{}); local item=plugin('battle-rng','view'); return safeCall('RNG state',item.view,item) end
handlers.rng_action=function(p)
  fields(p,{action=true}); local actions={checkpoint='rngCheckpoint',restore='rngRestore',advance='rngAdvance',copy='rngCopy',paste='rngPaste',reseed='rngReseed'}
  if not actions[p.action] then fail('unknown RNG action') end
  return managedAction(actions[p.action])
end
local function recruitContext()
  local source=DTNEXT_RECRUIT_SOURCE
  if not source or type(source.context)~='function' then fail('recruitment source is not available') end
  return safeCall('recruitment context',source.context,source)
end
handlers.recruit_state=function(p)
  fields(p,{summary=true})
  local summary=bool(p.summary,'summary',false)
  local context,reason=recruitContext(); local hub=Context.plugin('maa')
  local item=hub and hub:recruitView()
  local output={available=context~=nil,reason=reason,enabled=item and item.enabled==true or false,
    tagIds=context and array(context.tagIds),selectedTagIds=context and array(context.selectedTagIds),
    durationSeconds=context and context.durationSeconds,slotId=context and context.slotId,
    unsupportedReason=context and context.unsupportedReason,error=item and item.error}
  if not summary then output.result=item and item.result end
  return output
end
handlers.recruit_calculate=function(p)
  fields(p,{tagIds=true,selectedTagIds=true,durationSeconds=true})
  local source=DTNEXT_RECRUIT_SOURCE; local calculator=DTNEXT_RECRUIT_CALCULATOR
  if not source or type(source.load)~='function' or not calculator or type(calculator.calculate)~='function' then fail('recruitment calculator is not available') end
  local context,reason
  if p.tagIds~=nil or p.durationSeconds~=nil then
    if type(p.tagIds)~='table' then fail('tagIds must be an array') end
    integer(p.durationSeconds,0,86400,'durationSeconds'); if p.durationSeconds==nil then fail('durationSeconds is required with tagIds') end
    context={tagIds=p.tagIds,selectedTagIds=p.selectedTagIds or {},durationSeconds=p.durationSeconds}
  else
    context,reason=recruitContext(); if not context then fail(reason or 'recruitment screen is not open') end
    if context.unsupportedReason then fail(context.unsupportedReason) end
    if p.selectedTagIds~=nil then context={tagIds=context.tagIds,selectedTagIds=p.selectedTagIds,durationSeconds=context.durationSeconds} end
  end
  if context.unsupportedReason then fail(context.unsupportedReason) end
  local pool,poolError=safeCall('recruitment data',source.load,source)
  if not pool then fail(poolError or 'recruitment pool is not ready') end
  return safeCall('recruitment calculation',calculator.calculate,pool,context)
end
local function recruitTagSet(ids)
  local set={}
  for _,id in ipairs(ids or {}) do set[tostring(id)]=true end
  return set
end
local function recruitSelected(context)
  local ids={}
  for _,view in ipairs(context.tagViews or {}) do
    if view.selected then ids[#ids+1]=view.tagId end
  end
  table.sort(ids)
  return ids
end
local function recruitRefresh()
  local context,reason=recruitContext()
  if not context then fail(reason or 'recruitment screen is closed or unreadable') end
  return context
end
local function recruitToggle(context,view)
  local owner,bean=context.owner,context.bean
  if owner and type(get(owner,'EventOnTagClick'))=='function' then
    return safeCall('toggle recruitment tag',owner.EventOnTagClick,owner,view.index)
  end
  if bean and type(get(bean,'TryToggleTag'))=='function' then
    return safeCall('toggle recruitment tag',bean.TryToggleTag,bean,view.index)
  end
  fail('the client has no native recruitment tag toggle entry')
end
local function recruitRequest(context,expectedSeconds)
  local bean=context.bean
  if not bean or type(get(bean,'ParseNormalGachaRequest'))~='function' then return nil end
  local ok,request=pcall(function() return bean:ParseNormalGachaRequest() end)
  if not ok or not request then return nil end
  local tags={}
  local list=get(request,'tagList')
  local count=tonumber(get(list,'Length',get(list,'Count',0))) or 0
  for index=0,math.min(count,8)-1 do
    local value=tonumber(get(list,index))
    if value~=nil then tags[#tags+1]=value end
  end
  local raw=tonumber(get(request,'duration'))
  -- The native config uses milliseconds; the server contract uses seconds.
  local seconds=raw==expectedSeconds and raw or (raw and raw/1000)
  return {slotId=get(request,'slotId'),durationSeconds=seconds,
    tagIds=array(tags),specialTagId=get(request,'specialTagId')}
end
local function recruitAuto(p,expected)
  fields(p,{dryRun=true,durationSeconds=true,minRarity=true})
  local dryRun=bool(p.dryRun,'dryRun',true)
  local duration=integer(p.durationSeconds,3600,32400,'durationSeconds',32400)
  local minRarity=integer(p.minRarity,3,6,'minRarity',4)
  local function current()
    local c=recruitRefresh()
    if expected and (c.owner~=expected.owner or c.bean~=expected.bean or c.slotId~=expected.slotId
      or #c.tagIds~=#expected.tagIds) then fail('recruitment slot changed before submission') end
    if expected then
      for i,id in ipairs(expected.tagIds) do
        if c.tagIds[i]~=id then fail('recruitment tags changed before submission') end
      end
    end
    return c
  end
  local context=current()
  if context.unsupportedReason then fail(context.unsupportedReason) end
  local source=DTNEXT_RECRUIT_SOURCE; local calculator=DTNEXT_RECRUIT_CALCULATOR
  if not source or type(source.load)~='function' or not calculator or type(calculator.calculate)~='function' then
    fail('recruitment data or calculator is not available')
  end
  local pool,poolError=safeCall('recruitment data',source.load,source)
  if not pool then fail(poolError or 'recruitment pool is not ready') end
  local calculation=safeCall('recruitment calculation',calculator.calculate,pool,
    {tagIds=context.tagIds,selectedTagIds=context.selectedTagIds,durationSeconds=duration})
  if type(calculation)~='table' or calculation.available~=true then
    fail(calculation and calculation.reason or 'recruitment calculation is unavailable')
  end
  local special={}
  for id in pairs(pool.specialRules or {}) do special[tostring(id)]=true end
  local plan=nil
  for _,row in ipairs(calculation.rows or {}) do
    local blocked=false
    for _,id in ipairs(row.tagIds or {}) do
      if special[tostring(id)] then blocked=true; break end
    end
    if not blocked and (row.minRarity or 0)>=minRarity then plan=row; break end
  end
  local targetIds,targetNames={},{}
  if plan then
    for _,id in ipairs(plan.tagIds) do targetIds[#targetIds+1]=tonumber(id) or id end
    for _,name in ipairs(plan.tagNames or {}) do targetNames[#targetNames+1]=name end
  end
  local offeredSpecial={}
  for _,id in ipairs(context.tagIds) do if special[tostring(id)] then offeredSpecial[#offeredSpecial+1]=id end end
  local sample={}
  if plan then
    for index=1,math.min(#plan.candidates,8) do sample[#sample+1]=plan.candidates[index] end
  end
  local output={dryRun=dryRun,slotId=context.slotId,currentDurationSeconds=context.durationSeconds,
    durationSeconds=duration,offeredTagIds=array(context.tagIds),selectedTagIds=array(recruitSelected(context)),
    targetTagIds=array(targetIds),targetTagNames=array(targetNames),
    minRarity=plan and plan.minRarity,maxRarity=plan and plan.maxRarity,
    candidateCount=plan and plan.count,candidateSample=array(sample),
    offeredSpecialTagIds=array(offeredSpecial),
    condition=calculation.condition,poolCount=calculation.poolCount}
  if dryRun then return output end
  if #offeredSpecial>0 then fail('special recruitment tag present; slot left untouched') end
  if not plan then fail('no tag combination meets the requested minimum rarity; slot left untouched') end
  if not context.owner or not context.bean then fail('recruitment screen model is not ready') end
  if duration~=context.durationSeconds then
    local bean=context.bean
    if type(get(bean,'ModifyTime'))~='function' then fail('the client has no native recruitment duration entry') end
    safeCall('adjust recruitment duration',bean.ModifyTime,bean,(duration-context.durationSeconds)*1000)
    context=current()
    if context.durationSeconds~=duration then
      fail('recruitment duration was not accepted: current '..tostring(context.durationSeconds)..' seconds')
    end
  end
  local target=recruitTagSet(targetIds)
  for _,view in ipairs(context.tagViews or {}) do
    if view.selected and not target[tostring(view.tagId)] then recruitToggle(context,view) end
  end
  context=current()
  for _,view in ipairs(context.tagViews or {}) do
    if not view.selected and target[tostring(view.tagId)] then recruitToggle(context,view) end
  end
  context=current()
  local actual=recruitSelected(context); local actualSet=recruitTagSet(actual)
  if #actual~=#targetIds then fail('recruitment tag count did not match; nothing was submitted') end
  for _,id in ipairs(targetIds) do
    if not actualSet[tostring(id)] then fail('recruitment tag selection did not apply; nothing was submitted') end
  end
  local bean=context.bean
  local check=get(bean,'CheckResourceToBuild')
  if type(check)~='function' then fail('the client has no native recruitment resource check') end
  local reason=safeCall('verify recruitment resources',check,bean)
  if type(reason)~='string' then fail('native recruitment resource check returned an unexpected value') end
  if reason~='' then fail('recruitment resources are insufficient: '..reason) end
  output.request=recruitRequest(context,duration)
  local request=output.request
  local specialTag=request and tonumber(request.specialTagId)
  if not request or request.slotId~=context.slotId or request.durationSeconds~=duration
    or (specialTag~=0 and specialTag~=-1) or #request.tagIds~=#targetIds then
    fail('native recruitment request does not match the plan; nothing was submitted')
  end
  local requestTags=recruitTagSet(request.tagIds)
  for _,id in ipairs(targetIds) do
    if not requestTags[tostring(id)] then fail('native recruitment request has unexpected tags') end
  end
  local confirm=get(context.owner,'EventOnConfirmClick')
  if type(confirm)~='function' then fail('the client has no native recruitment start entry') end
  safeCall('start recruitment',context.owner.EventOnConfirmClick,context.owner)
  output.started=true
  output.confirmed=get(bean,'isConfirmed')==true
  output.note='The native start entry was invoked; verify the slot state.'
  return output
end
handlers.recruit_auto=function(p)
  local hub=Context.plugin('maa')
  if p.dryRun==false and hub and hub:recruitBusy() then fail('a native recruitment queue is running') end
  return recruitAuto(p)
end
function A.recruitPlan(p,expected) return recruitAuto(p,expected) end
local storyPrevious,storyOwner=nil,nil
local function storyController()
  local ok,value=pcall(function() return CS.Torappu.AVG.AVGController.instanceOrNull end)
  if ok and alive(value) then return value end
  ok,value=pcall(function() return CS.Torappu.AVG.AVGController.instance end)
  if ok and alive(value) then return value end
  local list=CS.UnityEngine.Object.FindObjectsOfType(typeof(CS.Torappu.AVG.AVGController))
  local count=tonumber(get(list,'Length')) or 0
  for index=0,math.min(count,8)-1 do
    local item=get(list,index)
    if alive(item) then return item end
  end
end
local function storyModeName(value)
  local enum=CS.Torappu.AVG.AVGStoryCache.AVGAutoMode
  if value==enum.QUICK_PLAY then return 'QUICK_PLAY' end
  if value==enum.BUTTON_AUTO then return 'BUTTON_AUTO' end
  return 'DEFAULT'
end
handlers.story_state=function(p)
  fields(p,{})
  local controller=storyController()
  if not controller then return {available=false,running=false,mode='NONE'} end
  return {available=true,running=get(controller,'isRunning')==true,mode=storyModeName(controller.autoPlayMode)}
end
handlers.story_skip=function(p)
  fields(p,{enabled=true})
  if p.enabled==nil then fail('enabled is required') end
  local enabled=bool(p.enabled,'enabled')
  local controller=storyController()
  if not controller then
    if not enabled then return {enabled=false,changed=false} end
    fail('no active story controller')
  end
  if get(controller,'isRunning')~=true then fail('story playback is not running') end
  local enum=CS.Torappu.AVG.AVGStoryCache.AVGAutoMode
  if storyOwner~=controller then storyPrevious=nil; storyOwner=controller end
  if enabled then
    if controller.autoPlayMode==enum.QUICK_PLAY then
      return {enabled=true,changed=false,mode='QUICK_PLAY'}
    end
    storyPrevious=controller.autoPlayMode
    controller.autoPlayMode=enum.QUICK_PLAY
    if controller.autoPlayMode~=enum.QUICK_PLAY then error('native story mode did not accept QUICK_PLAY',0) end
    return {enabled=true,changed=true,mode='QUICK_PLAY'}
  end
  controller.autoPlayMode=storyPrevious or enum.DEFAULT
  storyPrevious=nil
  return {enabled=false,changed=true,mode=storyModeName(controller.autoPlayMode)}
end
local function activeState(kind)
  local list=CS.UnityEngine.Object.FindObjectsOfType(typeof(kind))
  local count=tonumber(get(list,'Length')) or 0
  for index=0,math.min(count,16)-1 do
    local item=get(list,index)
    if alive(item) and get(get(item,'gameObject'),'activeInHierarchy',false)==true then return item end
  end
end
handlers.mission_claim=function(p)
  fields(p,{kind=true})
  local kinds={daily='DAILY',weekly='WEEKLY',main='MAIN'}
  if not kinds[p.kind] then fail('kind must be daily, weekly or main') end
  local enum=CS.Torappu.MissionType
  local kind=enum[kinds[p.kind]]
  if kind==nil then fail('the client has no MissionType enum') end
  if type(CS.Torappu.UI.Mission.MissionState.SendAutoConfirmMissionsRequest)~='function' then
    fail('the client has no native auto-confirm mission request')
  end
  safeCall('claim mission rewards',CS.Torappu.UI.Mission.MissionState.SendAutoConfirmMissionsRequest,kind)
  return {accepted=true,kind=p.kind,note='The native auto-confirm request was submitted; verify rewards in-game.'}
end
handlers.mail_action=function(p)
  fields(p,{action=true})
  local actions={receive_all='EventOnReceiveAllClick',remove_all='EventOnRemoveAllClick'}
  local method=actions[p.action]
  if not method then fail('action must be receive_all or remove_all') end
  local state=activeState(CS.Torappu.UI.Home.HomeMailState)
  if not state then fail('the mail screen is not open') end
  if type(get(state,method))~='function' then fail('the client has no native mail action entry') end
  safeCall('mail action',get(state,method),state)
  return {accepted=true,action=p.action,note='The native mail action was invoked; verify the mailbox in-game.'}
end
handlers.checkin_claim=function(p)
  fields(p,{})
  local state=activeState(CS.Torappu.UI.Home.HomeCheckInState)
  if not state then fail('the check-in screen is not open') end
  local battle=DTNEXT_BATTLE
  if battle and type(battle.privateAccess)=='function' then
    battle.privateAccess(CS.Torappu.UI.Home.HomeCheckInState)
  end
  local method=get(state,'_SendCheckInRequest')
  if type(method)=='function' then
    safeCall('claim check-in',method,state)
  else
    local reflected
    local ok,result=pcall(function()
      local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
      reflected=typeof(CS.Torappu.UI.Home.HomeCheckInState):GetMethod('_SendCheckInRequest',flags)
      if not reflected then error('未找到签到方法',0) end
      return reflected:Invoke(state,nil)
    end)
    if not ok then fail('the client has no native check-in request entry: '..tostring(result)) end
  end
  return {accepted=true,note='The native check-in request was submitted; verify rewards in-game.'}
end
local function dictPairs(dict,limit,fn)
  if dict==nil then return end
  if type(dict)=='table' and get(dict,'GetEnumerator')==nil then
    local count=0
    for k,v in pairs(dict) do
      count=count+1; if count>limit then return end; fn(k,v)
    end
    return
  end
  local iteratorOk,iterator=pcall(function() return dict:GetEnumerator() end)
  if not iteratorOk or iterator==nil then return end
  local ok,err=pcall(function()
    local count=0
    while iterator:MoveNext() do
      count=count+1
      if count>limit then break end
      local pair=iterator.Current
      fn(pair.Key,pair.Value)
    end
  end)
  pcall(function() iterator:Dispose() end)
  if not ok then error(err,0) end
end
local function enumNumber(value)
  if type(value)=='number' then return value end
  local n=tonumber(value); if n then return n end
  local ok,result=pcall(function() return CS.System.Convert.ToInt32(value) end)
  return ok and tonumber(result) or nil
end
local function itemName(id)
  local ok,name=pcall(function() return CS.Torappu.UI.ItemUtil.GetItemName(id, CS.Torappu.ItemType.NONE) end)
  if not ok or type(name)~='string' or name=='' then
    ok,name=pcall(function() return CS.Torappu.UI.ItemUtil.GetItemName(id) end)
  end
  return ok and type(name)=='string' and name~='' and name or id
end
local function playerRoot()
  local ok,root=pcall(function() return CS.Torappu.PlayerData.instance.data end)
  if not ok then return nil,'玩家数据读取失败：'..tostring(root) end
  if not root then return nil,'玩家数据尚未就绪' end
  return root
end
-- Local-only object identity binds a reviewed task to its current player.
-- This context is never returned by an automation command.
function A.taskContext(id)
  local root,why=playerRoot()
  if not root then fail(why) end
  local status=get(root,'status')
  local uid=get(status,'uid') or get(get(get(get(CS.Torappu,'Network'),'Networker'),'instance'),'uid')
  if not status or uid==nil or tostring(uid)=='' then fail('当前档案身份不可确认') end
  local context={root=root,uid=uid}
  if id=='mail' or id=='checkin' then
    local state=activeState(id=='mail' and CS.Torappu.UI.Home.HomeMailState or CS.Torappu.UI.Home.HomeCheckInState)
    if state and get(state,'isResumed')==true then context.page=state
    else
      context.handoff=id=='mail' and '打开原生邮箱，核对附件后手动点「全部领取」'
        or '打开原生签到界面，核对当天奖励后手动签到'
    end
  elseif id=='recruit' then
    local slot=recruitContext()
    if not slot then
      context.handoff='打开原生公招槽位，设为 9 小时，在费用旁点击公招预演'
      return context
    end
    local preview=recruitAuto({dryRun=true,durationSeconds=32400,minRarity=4},slot)
    if not slot.owner or not slot.bean or not preview.minRarity or #preview.offeredSpecialTagIds~=0
      or slot.slotId~=preview.slotId then fail('特殊标签、无可用组合或公招槽已变化，请手动选择') end
    context.owner=slot.owner;context.bean=slot.bean;context.slotId=slot.slotId
    context.offered=table.concat(preview.offeredTagIds,',')
    table.sort(preview.targetTagIds)
    context.tags=table.concat(preview.targetTagIds,',')
    context.labels=table.concat(preview.targetTagNames,' / ')
    context.selection=table.concat(preview.selectedTagIds,',')
    context.duration=preview.currentDurationSeconds
    context.balance=get(status,'gold')
    if type(slot.slotId)~='number' or context.duration~=32400 then fail('请先将原生公招时长设为 9 小时，核对费用再试') end
    if #preview.targetTagNames~=#preview.targetTagIds or not utf8.len(context.labels)
      or utf8.len(context.labels)>32 or context.labels:find('[%c<>]') then fail('无法完整显示标签，请手动核对') end
    context.licenses=get(status,'recruitLicense')
    if type(context.licenses)~='number' or context.licenses<1 then fail('招聘许可不足或不可确认') end
    if #context.labels==0 then context.labels='无标签' end
  end
  return context
end
local function recruitSlotCounts(recruit)
  local normal=recruit and get(recruit,'normal')
  local total,locked,idle,busy,ready=0,0,0,0,0
  dictPairs(normal and get(normal,'slots'),16,function(_,slot)
    total=total+1
    local state=enumNumber(get(slot,'state'))
    if state==0 then locked=locked+1
    elseif state==1 then idle=idle+1
    elseif state==2 then busy=busy+1
    elseif state==3 then ready=ready+1 end
  end)
  return total,locked,idle,busy,ready
end
local function countDict(value,limit)
  local count=0
  dictPairs(value,limit or 64,function() count=count+1 end)
  return count
end
local BLACKSTREAM_BITS={battleNormal=1,battleElite=2,battleBoss=4,shop=8,rest=16,incident=32,
  treasure=64,entertainment=128,unknown=256,wish=512,sacrifice=1024,expedition=2048,battleShop=4096,
  portal=8192,mission=16384,story=32768,storyHidden=65536,alchemy=131072,duel=262144,stashedRecruit=524288,
  specialZone=1048576,scrapShop=2097152,door=4194304,final=8388608,evacuate=16777216,employ=33554432,
  light=67108864,battleSavage=134217728,empty=268435456}
local function bit(value,flag) return value>=flag and math.floor(value/flag)%2==1 end
local function blackstreamType(value)
  if bit(value,BLACKSTREAM_BITS.empty) then return '起点','S' end
  if bit(value,BLACKSTREAM_BITS.final) or bit(value,BLACKSTREAM_BITS.battleBoss) then return '终点/首领','F' end
  if bit(value,BLACKSTREAM_BITS.battleSavage) then return '野蛮作战','Q' end
  if bit(value,BLACKSTREAM_BITS.battleElite) then return '紧急作战','E' end
  if bit(value,BLACKSTREAM_BITS.battleNormal) then return '作战','B' end
  if bit(value,BLACKSTREAM_BITS.battleShop) or bit(value,BLACKSTREAM_BITS.shop) then return '商店','$' end
  if bit(value,BLACKSTREAM_BITS.rest) then return '休整','R' end
  if bit(value,BLACKSTREAM_BITS.incident) then return '不期而遇','?' end
  if bit(value,BLACKSTREAM_BITS.treasure) then return '宝箱','T' end
  if bit(value,BLACKSTREAM_BITS.wish) then return '得偿所愿','W' end
  if bit(value,BLACKSTREAM_BITS.sacrifice) then return '失与得','G' end
  if bit(value,BLACKSTREAM_BITS.expedition) then return '远征','X' end
  if bit(value,BLACKSTREAM_BITS.portal) then return '通道','P' end
  if bit(value,BLACKSTREAM_BITS.mission) then return '任务','M' end
  if bit(value,BLACKSTREAM_BITS.story) or bit(value,BLACKSTREAM_BITS.storyHidden) then return '剧情','Y' end
  if bit(value,BLACKSTREAM_BITS.alchemy) then return '炼金','A' end
  if bit(value,BLACKSTREAM_BITS.duel) then return '对决','D' end
  if bit(value,BLACKSTREAM_BITS.stashedRecruit) then return '暂存招募','K' end
  if bit(value,BLACKSTREAM_BITS.specialZone) then return '特殊区域','Z' end
  if bit(value,BLACKSTREAM_BITS.scrapShop) then return '废品商店','C' end
  if bit(value,BLACKSTREAM_BITS.door) then return '门','O' end
  if bit(value,BLACKSTREAM_BITS.evacuate) then return '撤离','V' end
  if bit(value,BLACKSTREAM_BITS.employ) then return '雇佣','H' end
  if bit(value,BLACKSTREAM_BITS.light) then return '光明','I' end
  if bit(value,BLACKSTREAM_BITS.unknown) then return '未知','U' end
  return '空地','·'
end
local function nodeKey(x,y) return tostring(x)..':'..tostring(y) end
handlers.blackstream_map=function(p)
  fields(p,{})
  local root,reason=playerRoot()
  if not root then return {available=false,reason=reason} end
  local rlv2=get(root,'rlv2')
  local current=rlv2 and get(rlv2,'current')
  if not current then return {available=false,reason='当前没有进行中的集成战略'} end
  local theme=get(get(current,'game'),'theme') or ''
  if theme~='rogue_6' then return {available=false,theme=theme,reason='当前主题不是黑流树海'} end
  local player=get(current,'player') or {}
  local cursor=get(player,'cursor') or {}
  local cursorPos=get(cursor,'position') or {}
  local cx=tonumber(get(cursorPos,'x'))
  local cy=tonumber(get(cursorPos,'y'))
  local cursorZone=tonumber(get(cursor,'zone'))
  local zones={}
  dictPairs(get(get(current,'map'),'zones'),32,function(key,value)
    local n=tonumber(key); if n then zones[n]=value end
  end)
  local zone,zoneKey
  local candidates={cursorZone,cursorZone and cursorZone+999,cursorZone and cursorZone+1000,
    cursorZone and cursorZone-999,cursorZone and cursorZone-1000}
  for _,key in ipairs(candidates) do
    if key and zones[key] then zone=zones[key]; zoneKey=key; break end
  end
  if not zone and cx and cy then
    for key,value in pairs(zones) do
      local found=false
      dictPairs(get(value,'nodes'),256,function(_,node)
        local pos=get(node,'pos') or {}
        if tonumber(get(pos,'x'))==cx and tonumber(get(pos,'y'))==cy then found=true end
      end)
      if found then zone=value; zoneKey=key; break end
    end
  end
  if not zone then
    for key,value in pairs(zones) do if not zoneKey or key>zoneKey then zone=value; zoneKey=key end end
  end
  if not zone then return {available=false,reason='当前层没有可读地图'} end
  local nodes={}; local nodeMap={}; local missingVisibility=0
  dictPairs(get(zone,'nodes'),256,function(index,node)
    local pos=get(node,'pos') or {}
    local x=tonumber(get(pos,'x')); local y=tonumber(get(pos,'y'))
    if x and y then
      local value=enumNumber(get(node,'type')) or 0
      local name,symbol=blackstreamType(value)
      local nextLines={}
      local list=get(node,'next')
      local count=tonumber(get(list,'Count',get(list,'Length',0))) or 0
      for i=0,math.min(count,16)-1 do
        local line=get(list,i)
        if line then
          local lx=tonumber(get(line,'x')); local ly=tonumber(get(line,'y'))
          if lx and ly then nextLines[#nextLines+1]={x=lx,y=ly} end
        end
      end
      -- 旧模型可能没有 visibility。保留“未知”，不能让空值被枚举转换成 0。
      local rawVisibility=get(node,'visibility')
      local visibility=rawVisibility~=nil and enumNumber(rawVisibility) or nil
      if visibility==nil then missingVisibility=missingVisibility+1 end
      local row={index=tonumber(index) or x*100+y,x=x,y=y,type=value,typeName=name,symbol=symbol,
        fts=tonumber(get(node,'fts')) or 0,visibility=visibility,
        stage=tostring(get(node,'stage') or ''),next=nextLines}
      nodes[#nodes+1]=row; nodeMap[nodeKey(x,y)]=row
    end
  end)
  if #nodes==0 then return {available=false,reason='当前层没有地图节点'} end
  table.sort(nodes,function(a,b) if a.x~=b.x then return a.x<b.x end return a.y<b.y end)
  local edgeSet={}; local adjacency={}
  for _,node in ipairs(nodes) do
    local from=nodeKey(node.x,node.y)
    for _,line in ipairs(node.next) do
      local to=nodeKey(line.x,line.y)
      if nodeMap[to] and to~=from then
        local pair=from<to and (from..'>'..to) or (to..'>'..from)
        edgeSet[pair]=true
        adjacency[from]=adjacency[from] or {}; adjacency[from][to]=true
        adjacency[to]=adjacency[to] or {}; adjacency[to][from]=true
      end
    end
  end
  local slots={}; for _,node in ipairs(nodes) do slots[#slots+1]=nodeKey(node.x,node.y) end
  local edges={}; for pair in pairs(edgeSet) do edges[#edges+1]=pair end; table.sort(edges)
  local slotText=table.concat(slots,';'); local edgeText=table.concat(edges,';')
  local signature=slotText..'|'..edgeText
  local template=nil; local approximate=false
  if DTNEXT_BLACKSTREAM then
    template=DTNEXT_BLACKSTREAM.signatures[signature]
    if not template and DTNEXT_BLACKSTREAM.bySlots then
      local best,bestRatio; local actualCount=#edges
      for _,candidate in ipairs(DTNEXT_BLACKSTREAM.bySlots[slotText] or {}) do
        local matched=0; local total=#(candidate.edges or {})
        for _,edge in ipairs(candidate.edges or {}) do if edgeSet[edge] then matched=matched+1 end end
        local union=total+actualCount-matched
        local ratio=union>0 and matched/union or 0
        if not bestRatio or ratio>bestRatio then best=candidate; bestRatio=ratio end
      end
      if best and bestRatio>=0.75 then template=best; approximate=true end
    end
  end
  local startKey
  if template and nodeMap[nodeKey(template.start[1],template.start[2])] then
    startKey=nodeKey(template.start[1],template.start[2])
  else
    for _,node in ipairs(nodes) do if bit(node.type,BLACKSTREAM_BITS.empty) then startKey=nodeKey(node.x,node.y); break end end
  end
  local distance={}
  if startKey and adjacency[startKey] then
    local queue={startKey}; distance[startKey]=0; local head=1
    while head<=#queue do
      local cur=queue[head]; head=head+1
      for nextKey in pairs(adjacency[cur] or {}) do
        if distance[nextKey]==nil then distance[nextKey]=distance[cur]+1; queue[#queue+1]=nextKey end
      end
    end
  end
  local maxX,maxY=0,0
  for _,node in ipairs(nodes) do if node.x>maxX then maxX=node.x end; if node.y>maxY then maxY=node.y end end
  maxX=math.min(maxX,16); maxY=math.min(maxY,10)
  local grid={}; local header={'   '}
  for x=0,maxX do header[#header+1]=string.format('%d ',x%10) end
  grid[#grid+1]=table.concat(header)
  for y=0,maxY do
    local cells={}
    for x=0,maxX do
      local node=nodeMap[nodeKey(x,y)]; local ch=' '
      if node then ch=node.symbol; if node.fts>0 then ch=ch:lower() end
        if cx==x and cy==y then ch='@' end end
      cells[#cells+1]=ch..' '
    end
    grid[#grid+1]=string.format('%d ',y%10)..table.concat(cells)
  end
  local rows={}
  for _,node in ipairs(nodes) do
    local key=nodeKey(node.x,node.y)
    rows[#rows+1]={x=node.x,y=node.y,index=node.index,type=node.type,typeName=node.typeName,symbol=node.symbol,
      distance=distance[key],visited=node.fts>0,current=cx==node.x and cy==node.y,
      stage=node.stage,visibility=node.visibility}
  end
  table.sort(rows,function(a,b)
    local da,db=a.distance or 999,b.distance or 999
    if da~=db then return da<db end
    if a.x~=b.x then return a.x<b.x end
    return a.y<b.y
  end)
  local title=string.format('黑流树海 · 第 %s 层 · %s',tostring(template and (template.layer+1) or '?'),
    template and template.id or '未匹配构造模板')
  local legend='S起点 @当前 F终点/首领 B作战 E紧急 $商店 R休整 ?不期而遇 T宝箱 W得偿 P通道 M任务 O门；小写=已访问'
  local lines={title,table.concat(grid,string.char(10)),legend}
  if missingVisibility>0 then lines[#lines+1]='可见性未知的节点数 '..missingVisibility end
  for i=1,math.min(#rows,16) do
    local row=rows[i]
    lines[#lines+1]=string.format('%s (%d,%d) %s%s',row.symbol,row.x,row.y,row.typeName,
      row.distance and ('  d'..tostring(row.distance)) or '')
  end
  local text=table.concat(lines,string.char(10))
  return {available=true,theme=theme,zone={key=zoneKey,id=get(zone,'id'),nodes=#nodes,edges=#edges},
    cursor={x=cx,y=cy},template=template and {id=template.id,source=template.source,layer=template.layer,
      terminals=template.terminals,terminalType=template.terminalType,fixed=template.fixed,approximate=approximate} or nil,
    grid=array(grid),legend=legend,nodes=array(rows),nodeCount=#nodes,edgeCount=#edges,
    missingVisibility=missingVisibility,text=text}
end
local function listCount(value)
  if not value then return 0 end
  local n=tonumber(get(value,'Count',get(value,'Length',0)))
  return n or 0
end
handlers.run_state=function(p)
  fields(p,{})
  local root,reason=playerRoot()
  if not root then return {available=false,reason=reason} end
  local rlv2=get(root,'rlv2')
  local current=rlv2 and get(rlv2,'current')
  if not current then return {available=false,reason='当前没有进行中的集成战略'} end
  local game=get(current,'game') or {}
  local player=get(current,'player') or {}
  local property=get(player,'property') or {}
  local hp=get(property,'hp') or {}
  local population=get(property,'population') or {}
  local cursor=get(player,'cursor') or {}
  local cursorPos=get(cursor,'position') or {}
  local cx=tonumber(get(cursorPos,'x')); local cy=tonumber(get(cursorPos,'y'))
  local cursorZone=tonumber(get(cursor,'zone'))
  local map=get(current,'map')
  local zones={}
  dictPairs(map and get(map,'zones'),32,function(key,value)
    local n=tonumber(key); if n then zones[n]=value end
  end)
  local zoneCount=0; for _ in pairs(zones) do zoneCount=zoneCount+1 end
  local zone,zoneKey
  local candidates={cursorZone,cursorZone and cursorZone+999,cursorZone and cursorZone+1000,
    cursorZone and cursorZone-999,cursorZone and cursorZone-1000}
  for _,key in ipairs(candidates) do if key and zones[key] then zone=zones[key]; zoneKey=key; break end end
  if not zone then for key,value in pairs(zones) do if not zoneKey or key>zoneKey then zone=value; zoneKey=key end end end
  local inventory=get(current,'inventory') or {}
  local troop=get(current,'troop') or {}
  local module=get(current,'module') or {}
  local gridZone=get(module,'gridZone') or {}
  local scrap=get(module,'scrap') or {}
  local vehicle=get(scrap,'activeVehicle') or {}
  local weather=get(module,'weather') or {}
  local theme=tostring(get(game,'theme') or '')
  local template=nil
  local nodeCount=zone and countDict(get(zone,'nodes')) or 0
  local edgeCount=0
  if theme=='rogue_6' then
    local mapState=handlers.blackstream_map({})
    if mapState and mapState.available then
      nodeCount=mapState.nodeCount or nodeCount; edgeCount=mapState.edgeCount or 0
      template=mapState.template
    end
  end
  local stateNumber=enumNumber(get(player,'state'))
  local stateNames={[0]='NONE',[1]='INIT',[2]='PENDING',[3]='WAIT_MOVE'}
  local result={available=true,theme=theme,mode=tostring(get(game,'mode') or ''),
    modeGrade=tonumber(get(game,'modeGrade')),difficult=tonumber(get(game,'difficult')),
    start=tonumber(get(game,'start')),state=stateNumber,stateName=stateNames[stateNumber] or tostring(stateNumber),
    hp={current=tonumber(get(hp,'current')),max=tonumber(get(hp,'max'))},
    shield=tonumber(get(property,'shield')),gold=tonumber(get(property,'gold')),
    capacity=tonumber(get(property,'capacity')),
    population={cost=tonumber(get(population,'cost')),max=tonumber(get(population,'max'))},
    level=tonumber(get(property,'level')),exp=tonumber(get(property,'exp')),
    cursor={x=cx,y=cy,zone=cursorZone},
    zone={key=zoneKey,id=zone and get(zone,'id') or nil},
    trace=listCount(get(player,'trace')),pending=listCount(get(player,'pending')),
    map={zones=zoneCount,nodes=nodeCount,edges=edgeCount},
    inventory={relics=countDict(get(inventory,'relic')),recruitTickets=countDict(get(inventory,'recruit')),
      consumables=countDict(get(inventory,'consumable')),exploreTools=countDict(get(inventory,'exploreTool'))},
    troop={chars=countDict(get(troop,'chars')),expedition=listCount(get(troop,'expedition'))},
    module={stepRemain=tonumber(get(gridZone,'stepRemain')),
      needConfirmStepZero=get(gridZone,'needConfirmStepZero')==true,
      scrapLimit=tonumber(get(scrap,'limit')),scrapItems=countDict(get(scrap,'inventory')),
      vehicleId=get(vehicle,'instId'),vehicleWalk=get(vehicle,'isWalk')==true,
      weatherMain=get(weather,'currentMain'),weatherSub=get(weather,'currentSub'),
      weatherStep=tonumber(get(weather,'weatherStep'))},
    template=template and {id=template.id,source=template.source,layer=template.layer,approximate=template.approximate} or nil}
  local hpCurrent,hpMax=result.hp.current,result.hp.max
  local lines={
    theme..' · '..result.mode..' · 难度 '..tostring(result.modeGrade or '—')..' · '..result.stateName,
    string.format('HP %s/%s · 护盾 %s · 金币 %s',tostring(hpCurrent or '—'),tostring(hpMax or '—'),
      tostring(result.shield or '—'),tostring(result.gold or '—')),
    string.format('等级 %s · 经验 %s · 人口 %s/%s',tostring(result.level or '—'),tostring(result.exp or '—'),
      tostring(result.population.cost or '—'),tostring(result.population.max or '—')),
    string.format('层 %s · 位置 (%s,%s) · 节点 %s/%s',tostring(zoneKey or '—'),tostring(cx or '—'),tostring(cy or '—'),
      tostring(nodeCount),tostring(edgeCount)),
    string.format('藏品 %s · 招募券 %s · 消耗品 %s',tostring(result.inventory.relics),
      tostring(result.inventory.recruitTickets),tostring(result.inventory.consumables)),
    string.format('步数 %s · 天气 %s/%s',tostring(result.module.stepRemain or '—'),
      tostring(result.module.weatherMain or '—'),tostring(result.module.weatherSub or '—')),
  }
  if template then lines[#lines+1]='构造 '..template.id..(template.approximate and '（近似）' or '') end
  result.text=table.concat(lines,string.char(10))
  return result
end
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
handlers.player_state=function(p)
  fields(p,{limit=true})
  local limit=integer(p.limit,0,24,'limit',8)
  local root,reason=playerRoot()
  if not root then fail(reason) end
  local status=get(root,'status') or {}
  local unique,total,items=0,0,{}
  dictPairs(get(root,'inventory'),4096,function(id,count)
    local n=tonumber(count) or 0
    if n>0 then
      unique=unique+1; total=total+n
      if limit>0 then items[#items+1]={id=tostring(id),count=n} end
    end
  end)
  if limit>0 then
    table.sort(items,function(a,b)
      if a.count~=b.count then return a.count>b.count end
      return a.id<b.id
    end)
    while #items>limit do table.remove(items) end
    for _,item in ipairs(items) do item.name=itemName(item.id) end
  end
  local troop=get(root,'troop') or {}
  local recruit=get(root,'recruit')
  local slotCount,slotLocked,slotIdle,slotBusy,slotReady=recruitSlotCounts(recruit)
  local building=get(root,'building')
  local rooms,assigned=0,0
  dictPairs(building and get(building,'roomSlots'),256,function(_,room)
    rooms=rooms+1
    local count=tonumber(get(get(room,'charInstIds'),'Length')) or 0
    if count>0 then assigned=assigned+count end
  end)
  local roomData=building and get(building,'rooms')
  local buildingRooms={manufacture=countDict(roomData and get(roomData,'manufact')),
    trading=countDict(roomData and get(roomData,'trading')),
    power=countDict(roomData and get(roomData,'power')),
    dorm=countDict(roomData and get(roomData,'dorm'))}
  local sixStars=0
  local charactersOk,characters=pcall(function() return CS.Torappu.CharacterDB.instance.data end)
  if charactersOk and characters then
    local rarity={}
    dictPairs(characters,4096,function(id,value) rarity[tostring(id)]=tonumber(get(value,'rarity')) end)
    dictPairs(get(troop,'chars'),1024,function(id)
      if rarity[tostring(id)]==5 then sixStars=sixStars+1 end
    end)
  end
  local skins=0
  local skin=get(root,'skin')
  dictPairs(skin and get(skin,'characterSkins'),1024,function() skins=skins+1 end)
  local stages,passed,completed=0,0,0
  local dungeon=get(root,'dungeon')
  dictPairs(dungeon and get(dungeon,'stages'),4096,function(_,stage)
    local state=enumNumber(get(stage,'state'))
    stages=stages+1
    if state and state>=2 then passed=passed+1 end
    if state==3 then completed=completed+1 end
  end)
  local checkIn=get(root,'checkIn') or {}
  return {
    available=true,
    status={nickName=get(status,'nickName'),serverName=get(status,'serverName'),
      level=tonumber(get(status,'level')),exp=tonumber(get(status,'exp')),
      ap=tonumber(get(status,'ap')),maxAp=tonumber(get(status,'maxAp')),
      gold=tonumber(get(status,'gold')),diamondShard=tonumber(get(status,'diamondShard')),
      diamond=tonumber(get(status,'diamond')),recruitLicense=tonumber(get(status,'recruitLicense')),
      gachaTicket=tonumber(get(status,'gachaTicket')),tenGachaTicket=tonumber(get(status,'tenGachaTicket')),
      instantFinishTicket=tonumber(get(status,'instantFinishTicket')),practiceTicket=tonumber(get(status,'practiceTicket')),
      hggShard=tonumber(get(status,'hggShard')),lggShard=tonumber(get(status,'lggShard')),
      classicShard=tonumber(get(status,'classicShard')),socialPoint=tonumber(get(status,'socialPoint'))},
    inventory={unique=unique,total=total,top=array(items)},
    troop={characters=tonumber(get(troop,'curCharInstCount')),squads=tonumber(get(troop,'curSquadCount')),
      capacity=tonumber(get(troop,'troopCapacity')),sixStars=sixStars},
    recruit={slots=slotCount,locked=slotLocked,idle=slotIdle,busy=slotBusy,ready=slotReady},
    building={rooms=rooms,assigned=assigned,manufacture=buildingRooms.manufacture,
      trading=buildingRooms.trading,power=buildingRooms.power,dorm=buildingRooms.dorm},
    skins={count=skins},
    dungeon={stages=stages,passed=passed,completed=completed},
    checkIn={canCheckIn=get(checkIn,'canCheckIn')==true,rewardIndex=tonumber(get(checkIn,'checkInRewardIndex'))},
  }
end
handlers.alert_state=function(p)
  fields(p,{})
  local root,reason=playerRoot()
  if not root then return {available=false,reason=reason} end
  local status=get(root,'status') or {}
  local ap=tonumber(get(status,'ap')) or 0
  local maxAp=tonumber(get(status,'maxAp')) or 0
  local checkIn=get(root,'checkIn') or {}
  local total,locked,idle,busy,ready=recruitSlotCounts(get(root,'recruit'))
  return {available=true,ap=ap,maxAp=maxAp,apFull=maxAp>0 and ap>=maxAp,
    canCheckIn=get(checkIn,'canCheckIn')==true,
    recruit={slots=total,locked=locked,idle=idle,busy=busy,ready=ready}}
end
handlers.sync_player_save=function(p)
  fields(p,{uid=true,port=true})
  local uid=stringValue(p.uid,'uid',64)
  local endpoint='http://127.0.0.1:'..integer(p.port,1024,65535,'port')
  local service=manager():Instance('local-service')
  return {requested=service and service:requestSaveSync(uid,endpoint) or false}
end
handlers.game_state=function(p)
  fields(p,{})
  local result={battle=handlers.battle_state({}),overlay=handlers.overlay_state({}),pluginsReady=DTNEXT_MANAGER~=nil}
  local ok,scene=pcall(function() return CS.UnityEngine.SceneManagement.SceneManager.GetActiveScene() end)
  if ok and scene then result.scene={name=get(scene,'name'),buildIndex=get(scene,'buildIndex'),isLoaded=get(scene,'isLoaded')} end
  local okTime,time=pcall(function() return CS.UnityEngine.Time.realtimeSinceStartup end)
  if okTime then result.realtime=time end
  local service=manager():Instance('local-service')
  if service and type(service.state)=='function' then result.localService=service:state() end
  return result
end

-- UI is queried through native Transform/component state, never rendered pixels.
local uiFields={selector=true,path=true,name=true,text=true,exact=true,include_inactive=true,limit=true,max_nodes=true,max_depth=true,root=true}
local function options(p,extra)
  local allowed={}; for key in pairs(uiFields) do allowed[key]=true end; for key in pairs(extra or {}) do allowed[key]=true end
  fields(p,allowed)
  local selector=p.selector or {path=p.path,name=p.name,text=p.text,exact=p.exact}
  fields(selector,{path=true,name=true,text=true,exact=true})
  for _,key in ipairs({'path','name','text'}) do if selector[key]~=nil then stringValue(selector[key],key,4096) end end
  bool(selector.exact,'exact',true)
  return {selector=selector,includeInactive=bool(p.include_inactive,'include_inactive',false),
    limit=integer(p.limit,1,200,'limit',100),maxNodes=integer(p.max_nodes,1,5000,'max_nodes',1500),
    maxDepth=integer(p.max_depth,0,24,'max_depth',24),root=stringValue(p.root,'root',4096,true)}
end
local function pathOf(transform)
  local parts,seen={},{}
  for _=1,64 do
    if not transform then return table.concat(parts,'/') end
    if seen[transform] then return nil end; seen[transform]=true
    local name=get(transform,'name',get(get(transform,'gameObject'),'name'))
    if type(name)~='string' then return nil end
    table.insert(parts,1,name); transform=get(transform,'parent')
  end
  return nil
end
local function uiKind(name)
  local ok,value=pcall(function()
    if name=='TMP_Text' then return CS.TMPro.TMP_Text end
    return CS.UnityEngine.UI[name]
  end)
  return ok and value or nil
end
local function component(go,kind)
  if not kind then return nil end
  local ok,value=pcall(function() return go:GetComponent(typeof(kind)) end)
  return ok and alive(value) and value or nil
end
local function textOf(go)
  for _,kind in ipairs({'Text','TMP_Text','InputField'}) do
    local value=component(go,uiKind(kind)); local text=value and get(value,'text')
    if type(text)=='string' then return text end
  end
end
local function sceneObject(go)
  local scene=get(go,'scene')
  if not scene then return false end
  local ok,valid=pcall(function() return scene:IsValid() end)
  return ok and valid==true and get(scene,'isLoaded',true)==true
end
local function matches(text,wanted,exact)
  if wanted==nil then return true end
  if type(text)~='string' then return false end
  return exact~=false and text==wanted or exact==false and text:find(wanted,1,true)~=nil
end
-- Resolve explicit paths from scene roots, including the persistent UI scene.
-- Unrelated Transform counts must not make a small addressed panel unwritable.
local function rootInventory(opts,shared)
  if shared.inventoryAttempted then return shared.inventory end
  shared.inventoryAttempted=true
  local U=CS.UnityEngine
  local ok,inventory=pcall(function()
    local S=U.SceneManagement.SceneManager
    local sceneCount=tonumber(S.sceneCount)
    if not sceneCount or sceneCount<0 or sceneCount>64 or sceneCount~=math.floor(sceneCount) then return nil end
    local out={roots={},seen={},scenes={}}
    local function addScene(scene)
      if not scene then return end
      local valid=scene:IsValid()
      if not valid or scene.isLoaded~=true then return end
      local key=tostring(get(scene,'handle',scene.name))
      if out.scenes[key] then return end; out.scenes[key]=true
      local roots=scene:GetRootGameObjects(); local n=tonumber(roots.Length)
      if not n or n<0 or n>5000 then fail('scene root enumeration exceeds the node budget') end
      for index=0,n-1 do
        local go=roots[index]; local transform=get(go,'transform')
        if alive(go) and alive(transform) and not out.seen[transform] then
          out.seen[transform]=true; out.roots[#out.roots+1]=transform
          if #out.roots>5000 then fail('scene root enumeration exceeds the node budget') end
        end
      end
    end
    for index=0,sceneCount-1 do addScene(S.GetSceneAt(index)) end
    local overlay=DTNEXT_OVERLAY
    if overlay and alive(overlay.root) then addScene(get(overlay.root,'scene')) end
    -- Canvas discovery is bounded and only needed once for this command/batch.
    -- It finds DontDestroyOnLoad without enumerating every game Transform.
    local canvases
    if opts.includeInactive then canvases=U.Resources.FindObjectsOfTypeAll(typeof(U.Canvas))
    else canvases=U.Object.FindObjectsOfType(typeof(U.Canvas)) end
    local n=tonumber(canvases.Length)
    if not n or n<0 or n>256 then return nil end
    for index=0,n-1 do addScene(get(get(canvases[index],'gameObject'),'scene')) end
    return out
  end)
  if ok then shared.inventory=inventory end
  return shared.inventory
end
local function scopedScan(opts,onlyText,shared,inventory)
  shared.seen=shared.seen or {}; shared.scanned=shared.scanned or 0
  local result={nodes={},scanned=0,truncated=false,depthTruncated=false,scope='scene-roots'}
  local function visit(transform)
    if shared.seen[transform] then return true end
    if shared.scanned>=opts.maxNodes then shared.truncated=true; return false end
    shared.seen[transform]=true; shared.scanned=shared.scanned+1; return true
  end
  local function eachChild(transform,fn)
    local count=tonumber(get(transform,'childCount'))
    if not count or count<0 or count~=math.floor(count) then fail('native Transform children are unavailable') end
    for index=0,count-1 do
      local child=safeCall('read UI child',function() return transform:GetChild(index) end)
      if alive(child) and not visit(child) then break end
      if alive(child) then fn(child) end
    end
  end
  local function resolve(path)
    path=path:gsub('^/+',''):gsub('/+$','')
    if path=='' or path:find('//',1,true) then fail('path must contain exact hierarchy segments') end
    local segments={}; for part in path:gmatch('[^/]+') do segments[#segments+1]=part end
    if #segments>64 then fail('path depth exceeds 64') end
    local parents={}
    for _,root in ipairs(inventory.roots) do
      if not visit(root) then break end
      if get(root,'name')==segments[1] then parents[#parents+1]=root end
    end
    for index=2,#segments do
      local children={}
      for _,parent in ipairs(parents) do
        eachChild(parent,function(child) if get(child,'name')==segments[index] then children[#children+1]=child end end)
      end
      parents=children
      if #parents==0 or shared.truncated then break end
    end
    return parents
  end
  local selector=opts.selector
  local rootPath=opts.root and opts.root:gsub('^/+',''):gsub('/+$','')
  local function emit(transform,depth)
    local go=get(transform,'gameObject')
    if not alive(go) then return end
    local active=get(go,'activeInHierarchy')==true
    if not opts.includeInactive and not active then return end
    local path=pathOf(transform)
    if not path or rootPath and path~=rootPath and path:sub(1,#rootPath+1)~=rootPath..'/' then return end
    local text
    if selector.text~=nil or onlyText then text=textOf(go) end
    if matches(path,selector.path,true) and matches(get(go,'name'),selector.name,selector.exact)
      and matches(text,selector.text,selector.exact) and (not onlyText or type(text)=='string' and text~='') then
      result.nodes[#result.nodes+1]={go=go,transform=transform,path=path,text=text,depth=depth,active=active}
    end
  end
  if selector.path~=nil then
    local path=selector.path:gsub('^/+',''):gsub('/+$','')
    for _,transform in ipairs(resolve(path)) do emit(transform,0) end
  else
    local roots=resolve(rootPath)
    local pending={}
    for index=#roots,1,-1 do pending[#pending+1]={transform=roots[index],depth=0} end
    while #pending>0 and not shared.truncated do
      local item=table.remove(pending)
      if visit(item.transform) then
        emit(item.transform,item.depth)
        if item.depth<opts.maxDepth then
          local children={}; eachChild(item.transform,function(child) children[#children+1]=child end)
          for index=#children,1,-1 do pending[#pending+1]={transform=children[index],depth=item.depth+1} end
        elseif tonumber(get(item.transform,'childCount',0))>0 then
          result.depthTruncated=true; result.truncated=true
        end
      end
    end
  end
  result.scanned=shared.scanned; result.truncated=result.truncated or shared.truncated==true
  return result
end
local function scan(opts,onlyText,shared)
  shared=shared or {}
  if opts.root~=nil or opts.selector.path~=nil then
    local inventory=rootInventory(opts,shared)
    if inventory then return scopedScan(opts,onlyText,shared,inventory) end
  end
  local U=CS.UnityEngine
  local all=safeCall('enumerate UI',function()
    if opts.includeInactive then return U.Resources.FindObjectsOfTypeAll(typeof(U.Transform)) end
    return U.Object.FindObjectsOfType(typeof(U.Transform))
  end)
  local length=tonumber(get(all,'Length'))
  if not length or length<0 or length~=math.floor(length) then fail('UI enumeration did not return a native array') end
  local result={nodes={},scanned=0,truncated=length>opts.maxNodes,depthTruncated=false}
  local root=opts.root and opts.root:gsub('^/+',''):gsub('/+$','')
  for index=0,math.min(length,opts.maxNodes)-1 do
    result.scanned=result.scanned+1
    local transform=get(all,index); local go=transform and get(transform,'gameObject')
    if alive(transform) and alive(go) and (not opts.includeInactive or sceneObject(go)) then
      local active=get(go,'activeInHierarchy')==true
      if opts.includeInactive or active then
        local path=pathOf(transform)
        local inRoot=path and (not root or path==root or path:sub(1,#root+1)==root..'/')
        if inRoot then
          local relative=root and path:sub(#root+1):gsub('^/','') or path
          local _,depth=relative:gsub('/',''); if root and relative~='' then depth=depth+1 end
          if depth>opts.maxDepth then result.depthTruncated=true; result.truncated=true
          else
            local selector=opts.selector; local text
            if selector.text~=nil or onlyText then text=textOf(go) end
            if matches(path,selector.path,true) and matches(get(go,'name'),selector.name,selector.exact)
              and matches(text,selector.text,selector.exact) and (not onlyText or type(text)=='string' and text~='') then
              result.nodes[#result.nodes+1]={go=go,transform=transform,path=path,text=text,depth=depth,active=active}
            end
          end
        end
      end
    end
  end
  return result
end
local function describe(node)
  local result={path=node.path,name=get(node.go,'name'),activeInHierarchy=node.active,activeSelf=get(node.go,'activeSelf'),depth=node.depth}
  local text=node.text or textOf(node.go)
  if text then result.text=text:sub(1,4096); if #text>4096 then result.textTruncated=true end end
  for _,kind in ipairs({'Button','Toggle','InputField','ScrollRect','Slider','Text','TMP_Text'}) do
    local item=component(node.go,uiKind(kind))
    if item then
      result.type=result.type or kind
      if get(item,'interactable')~=nil then result.interactable=get(item,'interactable')==true end
      if kind=='InputField' then result.value=get(item,'text')
      elseif kind=='Toggle' then result.value=get(item,'isOn')
      elseif kind=='Slider' then result.value=get(item,'value')
      elseif kind=='ScrollRect' then result.vertical=get(item,'verticalNormalizedPosition'); result.horizontal=get(item,'horizontalNormalizedPosition') end
    end
  end
  result.type=result.type or 'Transform'
  return result
end
local function scanResult(p,onlyText,key)
  local opts=options(p); local found=scan(opts,onlyText); local rows=array()
  for index=1,math.min(#found.nodes,opts.limit) do rows[#rows+1]=describe(found.nodes[index]) end
  local out={count=#found.nodes,scanned=found.scanned,truncated=found.truncated or #found.nodes>opts.limit,depthTruncated=found.depthTruncated}
  out[key]=rows; return out
end
handlers.ui_find=function(p) return scanResult(p,false,'matches') end
handlers.ui_find_text=function(p)
  local selector=p.selector or p
  if selector.text==nil then fail('text selector is required') end
  return scanResult(p,true,'matches')
end
handlers.ui_texts=function(p) return scanResult(p,true,'items') end
handlers.ui_tree=function(p) return scanResult(p,false,'items') end
local function target(p,extra,kinds)
  local opts=options(p,extra); local selector=opts.selector
  if selector.path==nil and selector.name==nil and selector.text==nil then fail('an explicit UI selector is required') end
  local found=scan(opts,false)
  if found.truncated then fail('UI scan was truncated; narrow root or increase bounded scan budget before writing') end
  if #found.nodes~=1 then fail('UI selector must match exactly one object; matched '..#found.nodes) end
  local node=found.nodes[1]; if not node.active then fail('UI target is inactive') end
  local go=node.go
  local overlay=DTNEXT_OVERLAY
  if overlay and ((overlay.visible and (overlay.selected=='task-queue' or overlay.selected=='local-panels'))
    or (overlay.inline and overlay.inline.view and overlay.inline.view['task-recruit'])) then
    fail('请由玩家本人在工具箱核对，自动化不能操作授权与任务确认页')
  end
  for _=1,25 do
    for _,kind in ipairs(kinds) do
      local item=component(go,uiKind(kind))
      if item then
        if get(item,'enabled',true)==false or get(item,'interactable',true)==false then fail('UI target is not interactable') end
        local ok,value=pcall(function() return item:IsInteractable() end)
        if ok and value==false then fail('UI target is blocked by its parent group') end
        return item,kind,go,node
      end
    end
    local parent=get(get(go,'transform'),'parent'); go=parent and get(parent,'gameObject')
    if not go then break end
  end
  fail('UI target has no supported native control')
end
handlers.ui_click=function(p)
  local item,kind,go,node=target(p,nil,{'Button','Toggle'})
  safeCall('native UI click',function()
    if kind=='Button' then item.onClick:Invoke() else item.isOn=not item.isOn end
  end)
  local result={clicked=true,type=kind,path=pathOf(go.transform),selectedPath=node.path}
  if kind=='Toggle' then result.value=get(item,'isOn') end
  return result
end
handlers.ui_set_text=function(p)
  stringValue(p.value,'value',65536,true); if p.value==nil then fail('value is required') end
  bool(p.submit,'submit',false)
  local item,_,go=target(p,{value=true,submit=true},{'InputField'})
  if get(item,'readOnly',false) then fail('input field is read-only') end
  safeCall('set native UI text',function()
    item.text=p.value
    if p.submit then item.onEndEdit:Invoke(item.text); item:DeactivateInputField() end
  end)
  return {changed=true,path=pathOf(go.transform),value=get(item,'text'),submitted=p.submit==true}
end
handlers.ui_scroll=function(p)
  local function position(value,label)
    if value~=nil and (type(value)~='number' or value~=value or value<0 or value>1) then fail(label..' must be in 0..1') end
  end
  position(p.vertical,'vertical'); position(p.horizontal,'horizontal')
  if p.vertical==nil and p.horizontal==nil then fail('vertical or horizontal is required') end
  local item,_,go=target(p,{vertical=true,horizontal=true},{'ScrollRect'})
  if p.vertical~=nil and get(item,'vertical')==false then fail('vertical scrolling is disabled') end
  if p.horizontal~=nil and get(item,'horizontal')==false then fail('horizontal scrolling is disabled') end
  safeCall('scroll native UI',function()
    item:StopMovement()
    if p.vertical~=nil then item.verticalNormalizedPosition=p.vertical end
    if p.horizontal~=nil then item.horizontalNormalizedPosition=p.horizontal end
  end)
  return {scrolled=true,path=pathOf(go.transform),vertical=get(item,'verticalNormalizedPosition'),horizontal=get(item,'horizontalNormalizedPosition')}
end
handlers.ui_check=function(p)
  fields(p,{items=true,max_nodes=true,max_depth=true,root=true})
  if type(p.items)~='table' or #p.items<1 or #p.items>50 then fail('items must contain 1..50 checks') end
  local count=0; for key in pairs(p.items) do count=count+1; if type(key)~='number' or key~=math.floor(key) or key<1 or key>#p.items then fail('items must be a dense array') end end
  if count~=#p.items then fail('items must be a dense array') end
  local out={pass=true,items=array()}
  -- One bounded scene enumeration serves the whole batch.
  local opts=options({include_inactive=true,max_nodes=p.max_nodes,max_depth=p.max_depth,root=p.root})
  local shared={}; local allPaths=true
  for _,check in ipairs(p.items) do
    if type(check)~='table' or type(check.selector)~='table' or type(check.selector.path)~='string' then allPaths=false end
  end
  local pathBased=allPaths and rootInventory(opts,shared)~=nil
  local found=not pathBased and scan(opts,false,shared) or nil
  out.scanned=found and found.scanned or 0; out.truncated=found and found.truncated or false
  for _,check in ipairs(p.items) do
    fields(check,{selector=true,exists=true,active=true,text=true,text_contains=true,interactable=true,value=true})
    if type(check.selector)~='table' then fail('each check requires a selector') end
    local selector=options({selector=check.selector}).selector
    if selector.path==nil and selector.name==nil and selector.text==nil then fail('each check requires an explicit selector') end
    bool(check.exists,'exists'); bool(check.active,'active'); bool(check.interactable,'interactable')
    stringValue(check.text,'text',4096,true); stringValue(check.text_contains,'text_contains',4096,true)
    local nodes={}; local truncated=found and found.truncated
    if pathBased then
      local query=options({selector=selector,include_inactive=true,max_nodes=p.max_nodes,max_depth=p.max_depth,root=p.root})
      local result=scan(query,false,shared); nodes=result.nodes; truncated=result.truncated
      out.scanned=result.scanned; out.truncated=out.truncated or truncated
    else
      for _,node in ipairs(found.nodes) do
        local text=(selector.text~=nil) and (node.text or textOf(node.go)) or nil
        if matches(node.path,selector.path,true) and matches(get(node.go,'name'),selector.name,selector.exact) and matches(text,selector.text,selector.exact) then nodes[#nodes+1]=node end
      end
    end
    local row={pass=true,count=#nodes,selector=selector}
    local function reject(reason) row.pass=false; row.reason=reason end
    if truncated then reject('scan_truncated')
    elseif #nodes>1 then reject('ambiguous_selector')
    elseif #nodes==0 then
      if check.exists~=false then reject('not_found') end
      if check.active~=nil or check.text~=nil or check.text_contains~=nil or check.interactable~=nil or check.value~=nil then reject('not_found') end
    elseif check.exists==false then reject('still_exists')
    else
      row.actual=describe(nodes[1])
      if check.active~=nil and row.actual.activeInHierarchy~=check.active then reject('active_mismatch')
      elseif check.text~=nil and row.actual.text~=check.text then reject('text_mismatch')
      elseif check.text_contains~=nil and (type(row.actual.text)~='string' or not row.actual.text:find(check.text_contains,1,true)) then reject('text_mismatch')
      elseif check.interactable~=nil and row.actual.interactable~=check.interactable then reject('interactable_mismatch')
      elseif check.value~=nil and row.actual.value~=check.value then reject('value_mismatch') end
    end
    if not row.pass then out.pass=false end
    out.items[#out.items+1]=row
  end
  if out.truncated then
    out.pass=false
    for _,row in ipairs(out.items) do if row.pass then row.pass=false; row.reason='scan_truncated' end end
  end
  return out
end
handlers.task_catalog=function(p)
  fields(p,{})
  return assert(DTNEXT_TASKS,'任务模块未就绪').catalog()
end
handlers.task_propose=function(p)
  fields(p,{capability=true,requestId=true})
  stringValue(p.capability,'capability',48);stringValue(p.requestId,'requestId',64)
  local draft,why=assert(DTNEXT_TASKS,'任务模块未就绪').propose(p.capability,p.requestId)
  if not draft then fail(why) end
  return draft
end
handlers.task_receipts=function(p)
  fields(p,{ticket=true})
  return assert(DTNEXT_TASKS,'任务模块未就绪').receipts(integer(p.ticket,1,2147483647,'ticket'))
end
handlers.capabilities=function(p) fields(p,{}); return {commands=array(A.commands),structured=true,screenshots=false} end
A.commands={}; for name in pairs(handlers) do A.commands[#A.commands+1]=name end; table.sort(A.commands)
function A.dispatch(command,params,manual)
  local handler=handlers[command]
  if not handler then fail('unknown automation command: '..tostring(command)) end
  local args=params or {}
  local result
  if DTNEXT_TASKS then
    result=DTNEXT_TASKS.dispatch(command,args,function() return handler(args) end,manual==true)
  else result=handler(args) end
  return data(result)
end
DTNEXT_AUTOMATION=A
DTNEXT_AUTOMATION_CALL=function(command,params)
  if not DTNEXT_BATTLE or type(DTNEXT_BATTLE.json)~='function' then fail('JSON encoder is not ready') end
  return DTNEXT_BATTLE.json(A.dispatch(command,params))
end
return A
