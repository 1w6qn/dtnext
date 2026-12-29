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
