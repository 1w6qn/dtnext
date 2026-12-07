-- Experimental original-client runner. It owns only the operations it issues,
-- never enters a stage or touches the replay queue.
local B,P,V,S=DTNEXT_BATTLE,DTNEXT_TICK_POLICY,DTNEXT_CLIENT_SOLVER_REPLAY,DTNEXT_CLIENT_SOLVER_SPEED
local M={job=nil}
local function get(o,k) return B.get(o,k) end
local function same(a,b)
  return a~=nil and b~=nil and (a==b or CS.System.Object.ReferenceEquals(a,b))
end
local function count(xs) return B.number(get(xs,'Count')) end
local function integer(v) return B.number(v) or B.enum(v) end
local function endpoint()
  local service=DTNEXT_PLUGINS['local-service']
  assert(service and service.enabled and service.ready and service.synced and service.localLicense
    and service.phase=='synced' and type(service.endpoint)=='string'
    and service.endpoint:match('^http://127%.0%.0%.1:%d+$')
    and get(get(service.owner,'networkConfig'),'gameServerUrl')==service.endpoint,'requires synced local private server')
  local uid=get(service.owner,'uid')
  assert(type(uid)=='string' and uid~='','requires a bound local save')
  return service.endpoint,service.owner,uid
end
local function context(stage,difficulty,rechecking)
  local currentEndpoint=endpoint()
  local plugins=DTNEXT_PLUGINS
  local hostClass=CS.Torappu.Battle.BattleInOut
  B.privateAccess(hostClass)
  local host=get(hostClass,'instance')
  local input=get(host,'input')
  local controller,ui=B.context()
  assert(controller and ui and get(host,'hasInput')==true and get(input,'isPractise')==true
    and get(input,'isMultipleBattle')==false and get(input,'isFastBattle')==false
    and ((rechecking and get(controller,'isAutoReplayOn')==true)
      or (not rechecking and get(input,'isAutoBattle')==false and get(controller,'isAutoReplayOn')==false))
    and get(controller,'isMultiActivePlayers')==false and count(get(input,'playerDataList'))==1,
    'requires a manual single-player practice')
  local mode=get(controller,'gameMode')
  local modeType=get(mode,'gameModeType')
  assert(modeType and modeType:ToString()=='DEFAULT' and get(mode,'isOnline')==false
    and get(mode,'isInCommonGameStage')==true and get(ui,'isGuideMode')==false
    and same(get(ui,'controller'),controller),'unsupported native mode or guide')
  local level=get(input,'levelData')
  local info=get(input,'stageInfo')
  local battleId=get(input,'battleId')
  assert(get(info,'stageId')==stage and integer(get(input,'difficulty') or get(info,'difficulty'))==difficulty
    and get(level,'levelId')==get(controller,'levelId')
    and same(level,get(controller,'levelData') or get(controller,'m_levelData'))
    and type(battleId)=='string' and battleId~='','practice stage or input mismatch')
  local timeline=plugins['battle-timeline']
  local training=plugins['battle-training']
  local rng=plugins['battle-rng']
  local maa=plugins.maa
  assert(not (timeline and timeline.enabled) and not (training and training.enabled)
    and not (rng and rng.enabled and get(rng.options,'rngAllowEdit'))
    and not (maa and maa.enabled),'disable competing battle plugins')
  B.privateAccess(CS.Torappu.Battle.BattleLogger)
  local logs=get(get(controller,'logger'),'m_logs')
  local _,tick=B.time(controller)
  assert(tick and tick>=0 and tick%1==0 and count(logs),'native clock or operation journal unavailable')
  return controller,ui,level,battleId,logs,tick,currentEndpoint,host
end
local function complete(j,status,reason)
  local speedError=S.release(j)
  if j.verification then
    speedError=S.release(j.verification) or speedError
    if status~='replayed_match' then
      local cleanup=V.cancel(j.verification)
      if cleanup then reason=(reason or 'recheck stopped')..'; '..cleanup end
    end
    j.verification=nil
  end
  if speedError then
    if status=='replayed_match' then status='recheck_blocked' end
    reason=(reason and (reason..'; ') or '')..speedError
  end
  j.status,j.reason=status,reason
  j.policy,j.controller,j.logs,j.pending,j.owner,j.uid=nil,nil,nil,nil,nil,nil
end
function M.state()
  local j=M.job
  if not j then return {status='idle'} end
  return {experimental=true,status=j.status,reason=j.reason,stage=j.stage,difficulty=j.difficulty,tick=j.tick,
    seed=j.seed,clientVersion=j.clientVersion,missedTicks=j.missedTicks,
    life=j.life,kills=j.kills,leaks=j.leaks,verified=j.status=='replayed_match',operations=j.operations,
    replayTick=j.replayTick,requestedSpeed=j.requestedSpeed,searchSpeed=j.searchSpeed,replaySpeed=j.replaySpeed,canVerify=j.status=='observed_finish' and j.nativeResult==1 and #j.operations>0,
    presentation=j.presentation,storySkips=j.storySkips,nativeResult=j.nativeResult,nativeRank=j.nativeRank}
end
function M.start(stage,ticks,difficulty,skipStory,speed)
  assert(not M.active(),'a client-solver probe is already running')
  local ep,owner,uid=endpoint()
  assert(difficulty==1 or difficulty==2,'unknown difficulty')
  assert(not B.context(),'arm before entering the selected practice')
  M.job={status='armed',stage=stage,difficulty=difficulty,endpoint=ep,owner=owner,uid=uid,maxTick=ticks,
    requestedSpeed=S.validate(speed),operations=B.array(),missedTicks=0,deadline=B.clock()+90,
    skipStory=skipStory==true,storySkips=0,nextStoryCheck=0,
    clientVersion=get(CS.UnityEngine.Application,'version')}
  return M.state()
end
function M.active()
  local j=M.job
  return j~=nil and (j.status=='armed' or j.status=='running' or j.status=='rechecking')
end
function M.verify()
  local j=assert(M.job,'no last solution')
  assert(not M.active() and V,'a client task is still active or replay is unavailable')
  local ep,owner,uid=endpoint()
  local c,ui,level,id,_,_,current,host=context(j.stage,j.difficulty)
  assert(ep==current and ep==j.endpoint,'local practice endpoint changed')
  local v=V.prepare(j,c,ui,level,id,host)
  j.status,j.verification,j.owner,j.uid,j.reason='rechecking',v,owner,uid,nil
  j.presentation,j.storyId,j.storySince,j.storyAttempt,j.nextStoryCheck=nil,nil,nil,nil,0
  j.replaySpeed,j.replayTick=nil,nil
  local ok,err=pcall(V.restart,v)
  if not ok then complete(j,'recheck_blocked',tostring(err):sub(1,320)) end
  return M.state()
end
function M.stop()
  if M.active() then complete(M.job,'cancelled','stopped; any already submitted native operation may still execute') end
  return M.state()
end
local function receive(j,n,tick)
  local p=j.pending
  if not p then assert(n==#j.operations,'another source wrote a native battle operation'); return true end
  if n==#j.operations then
    assert(tick-p.tick<30,'native operation not logged within 30 battle ticks')
    return false
  end
  assert(n==#j.operations+1,'another source wrote a native battle operation')
  local item=j.logs[n-1]
  local sign,pos=get(item,'signiture'),get(item,'pos')
  assert(integer(get(item,'op'))==p.op and integer(get(sign,'uniqueId'))==p.uid
    and get(sign,'charId')==p.charId and integer(get(pos,'row'))==p.row and integer(get(pos,'col'))==p.col
    and (p.op~=0 or integer(get(item,'direction'))==p.facing),'native operation journal diverged')
  local timestamp=B.number(get(item,'timestamp'))
  assert(timestamp,'native action timestamp unavailable')
  p.observedTick,p.timestamp=tick,timestamp
  j.operations[n],j.pending=p,nil
  j.policy.confirm(p)
  return true
end
local directions={[0]='UP',[1]='RIGHT',[2]='DOWN',[3]='LEFT'}
local function submit(c,cmd)
  local side=c.playerSide
  if cmd.op==0 then
    local facing=get(CS.Torappu.SharedConsts.Direction,directions[cmd.facing])
    local tile=c.map:GetTile(cmd.row,cmd.col)
    assert(tile and facing~=nil and integer(facing)==cmd.facing,'unknown native placement')
    return c:PlayerOp_Spawn(cmd.uid,facing,tile)
  end
  assert(cmd.op==2,'unsupported solver action')
  local units=c.unitManager.characters
  for i=0,math.min(assert(count(units)),2048)-1 do
    local u=units[i]
    if u and u.isAlive and same(u.playerSide,side) and u.data and u.data.uniqueId==cmd.uid and u.data.id==cmd.charId then
      assert(u.skill and u.skill:IsOpTriggerable(side),'skill no longer ready')
      return c:PlayerOp_TrigSkill(u,nil)
    end
  end
  error('skill owner no longer present',0)
end
local function presentation(j,now)
  -- This is checked only after binding the exact local practice. Do not
  -- click or choose through dialogues, tutorials, branches or video screens.
  if now<j.nextStoryCheck then return j.presentation~=nil end
  j.nextStoryCheck=now+0.10
  local ok,avg=pcall(function() return CS.Torappu.AVG.AVGController.instanceOrNull end)
  if not ok then
    ok,avg=pcall(function() return CS.Torappu.AVG.AVGController.instance end)
  end
  if not ok or not avg or get(avg,'isRunning')~=true then
    j.presentation,j.storyId,j.storySince,j.storyAttempt=nil,nil,nil,nil
    return false
  end
  local id=get(avg,'storyId')
  if j.storySince==nil or id~=j.storyId then
    j.storyId,j.storySince,j.storyAttempt=id,now,nil
  end
  j.presentation='waiting_for_story'
  assert(now-j.storySince<45,'native story needs input or did not finish')
  if not j.skipStory or j.storyAttempt or type(id)~='string' or id==''
    or get(avg,'isSkippable')~=true or get(avg,'isRunningTutorial')~=false
    or get(avg,'isVideoOnly')~=false then return true end
  B.privateAccess(CS.Torappu.AVG.AVGController)
  local decisionKnown,decision=pcall(function() return avg.m_currentDecisionCommand end)
  if not decisionKnown or decision~=nil then return true end
  j.storyAttempt=true
  avg:SkipStory()
  j.storySkips=j.storySkips+1
  j.presentation='native_skip_requested'
  return true
end
function M.frame()
  if not M.active() then return end
  local j=M.job
  local ok,err=pcall(function()
    local now=B.clock()
    local current,owner,uid=endpoint()
    assert(current==j.endpoint and same(owner,j.owner) and uid==j.uid,'local private session changed')
    if j.status=='rechecking' then
      local v=j.verification
      assert(now<v.deadline,'native recheck timed out')
      local observed,view=B.context()
      if not observed or not view or same(observed,v.old) or same(view,v.oldUi) then return end
      local c,ui,level,id,_,tick,_,host=context(j.stage,j.difficulty,true)
      if V.advance(j,c,ui,level,id,host,tick,function() return presentation(j,now) end) then
        complete(j,'replayed_match',nil)
      end
      return
    end
    assert(now<j.deadline,'client probe wall timeout')
    if j.status=='armed' then
      local observed,ui=B.context()
      if not observed or not ui then return end
    end
    local c,ui,level,id,logs,tick,ep=context(j.stage,j.difficulty)
    if j.status=='armed' then
      -- Shared controller discovery is rate-limited. An empty journal is mandatory;
      -- any ticks already elapsed are reported, not reconstructed.
      assert(tick<=30 and count(logs)==0 and get(c,'isFinished')==false,
        'did not bind the beginning of an untouched practice')
      j.seed=assert(integer(get(c,'randomSeed')),'native seed not available')
      local map=get(c,'map')
      local w,h=integer(get(map,'width')),integer(get(map,'height'))
      assert(w and h and w>=1 and w<=128 and h>=1 and h<=128,'native map outside supported bounds')
      j.policy=P(c,level,nil,{tickUs=2500,work=2400,decisions=j.maxTick,actions=128},true)
      j.controller,j.id,j.logs=c,id,logs
      j.tick=-1; j.status='running'; j.deadline=B.clock()+600
    end
    assert(id==j.id and ep==j.endpoint and same(c,j.controller) and same(logs,j.logs)
      and tick>=j.tick,'native battle context changed')
    local before=j.tick
    j.tick=tick
    j.missedTicks=j.missedTicks+math.max(0,tick-before-1)
    local confirmed=receive(j,count(logs),tick)
    if get(c,'isFinished')==true then
      j.nativeResult=integer(get(c,'gameResult'))
      j.nativeRank=integer(get(c,'battleRank'))
      j.life=integer(c:GetLifePoint(c.playerSide))
      j.kills=integer(get(get(c,'scheduler'),'killedEnemiesCnt'))
      j.leaks=integer(get(get(c,'scheduler'),'validMissedEnemiesCnt'))
      complete(j,confirmed and 'observed_finish' or 'unconfirmed',nil)
    elseif tick>=j.maxTick then complete(j,'budget_exhausted','native tick budget exhausted')
    else
      local story=presentation(j,now)
      if story or get(ui,'isPaused')~=false or get(c,'isPlaying')~=true then
        local speedError=S.release(j)
        assert(not speedError,speedError)
      elseif get(c,'isPlaying')==true and get(ui,'isPaused')==false then
        j.searchSpeed=S.ensure(j,c,j.requestedSpeed)
        if tick>before and confirmed and #j.operations<128 then
          local cmd,fault=j.policy.step(tick)
          assert(not fault,fault)
          if cmd then
            assert(submit(c,cmd)==true,'native player operation rejected')
            j.pending=cmd
          end
        end
      end
    end
  end)
  if not ok then
    complete(j,j.status=='rechecking' and 'recheck_blocked' or 'blocked',tostring(err):sub(1,320))
  end
end
DTNEXT_CLIENT_SOLVER=M
return M
