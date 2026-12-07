local B,R,P=DTNEXT_BATTLE,DTNEXT_RNG,DTNEXT_BATTLE_FRAME_PREVIEW
local M={name='battle-timeline',enabled=false,intervalMs=200,points={}}
local MAX_POINTS,MAX_TICKS,MAX_LOGS=24,18000,4096

local function practice()
  local service=(DTNEXT_PLUGINS or {})['local-service']
  if not service or not service.enabled or not service.ready or not service.synced or not service.localLicense or service.phase~='synced'
    or type(service.endpoint)~='string' or not service.endpoint:match('^http://127%.0%.0%.1:%d+$')
    or B.get(B.get(service.owner,'networkConfig'),'gameServerUrl')~=service.endpoint then return end
  local kind=CS.Torappu.Battle.BattleInOut
  B.privateAccess(kind)
  local host=B.get(kind,'instance')
  local input=B.get(host,'input')
  local id=B.get(input,'battleId')
  if B.get(host,'hasInput')==true and B.get(input,'isPractise')==true
    and B.get(input,'isMultipleBattle')==false and B.get(input,'isFastBattle')==false
    and type(id)=='string' and id~='' then return host,input,id end
end

local function compatible(controller,ui,input)
  local mode=B.get(controller,'gameMode')
  local name=B.get(mode,'gameModeType')
  return B.get(ui,'controller')==controller and B.get(ui,'isGuideMode')==false
    and B.get(controller,'isMultiActivePlayers')==false and name and name:ToString()=='DEFAULT'
    and B.get(mode,'isOnline')==false and B.get(mode,'isInCommonGameStage')==true
    and B.get(B.get(input,'levelData'),'levelId')==B.get(controller,'levelId')
    and B.get(B.get(input,'playerDataList'),'Count')==1
end

local function conflict()
  local plugins=DTNEXT_PLUGINS or {}
  local training,rng=plugins['battle-training'],plugins['battle-rng']
  return (training and training.enabled) or (rng and rng.enabled and B.get(rng.options,'rngAllowEdit'))
    or (plugins.maa and plugins.maa.enabled) or (DTNEXT_CLIENT_SOLVER and DTNEXT_CLIENT_SOLVER.active())
end

local function rngState(kind)
  local state=R.capture(CS.Torappu.Battle.BattleController[kind])
  -- LegacyRandom seeds its unused System.Random base independently on each load.
  return B.json({kind=state.kind,state=state.legacy or state.base})
end

local function fingerprint(controller)
  return {hash=assert(B.number(controller:TakeSnapshotAsHashCode())),
    cost=controller:GetCost(controller.playerSide),life=controller:GetLifePoint(controller.playerSide),
    important=rngState('randomImp'),trivial=rngState('randomTrivial')}
end

local function nativeLogs(controller)
  B.privateAccess(CS.Torappu.Battle.BattleLogger)
  return assert(controller.logger.m_logs,'原生战斗日志不可用')
end

function M:clear()
  if self.preview then P.cancel(self.preview); self.preview=nil end
  for _,point in ipairs(self.points) do P.destroy(point.texture) end
  self.controller,self.ui,self.battleId,self.sessionId=nil,nil,nil,nil
  self.branchId,self.lastBranch,self.lastTick=1,1,nil
  self.points={}; self.message=nil; self.saveBlocked=false
end

function M:configure() end
function M:enable() self.enabled=true; self:clear() end

function M:context()
  if not self.enabled then return nil,'帧存档已停用' end
  local host,input,id=practice()
  local controller,ui=B.context()
  if not host or not controller or not ui or not compatible(controller,ui,input)
    or B.get(controller,'isFinished')~=false or B.get(controller,'isPlaying')~=true
    or B.get(controller,'isAutoReplayOn')~=false or B.get(input,'isAutoBattle')~=false then
    self:clear()
    return nil,'请进入本机私服的普通单人演习'
  end
  local time,tick=B.time(controller)
  if not tick or not time then return nil,'战斗时钟未就绪' end
  if controller~=self.controller or ui~=self.ui or id~=self.battleId or tick<(self.lastTick or 0) then
    self:clear()
    DTNEXT_TIMELINE_SESSION=(DTNEXT_TIMELINE_SESSION or 0)+1
    self.controller,self.ui,self.battleId,self.sessionId=controller,ui,id,DTNEXT_TIMELINE_SESSION
  end
  self.lastTick=tick
  return {controller=controller,ui=ui,host=host,input=input,time=time,tick=tick}
end

function M:view()
  local ctx,reason
  if not self.travel then ctx,reason=self:context() end
  local points={}
  for i,point in ipairs(self.points) do
    points[i]={id=point.id,branchId=point.branchId,tick=point.tick,time=point.time}
  end
  local ready=ctx and not self.preview and not conflict()
  local paused=ctx and B.get(ctx.ui,'isPaused')==true and B.get(ctx.controller,'isPaused')==true
  local canAct=not not (ready and paused)
  return {sessionId=self.sessionId,branchId=self.sessionId and self.branchId,tick=self.lastTick,points=points,capturing=self.preview~=nil,limit=MAX_POINTS,
    available=ctx~=nil,busy=self.travel~=nil,canAct=canAct,canSave=canAct and not self.saveBlocked and #points<MAX_POINTS,
    canPause=not not (ready and not paused),
    message=self.travel and ('正在重演至第 '..self.travel.point.tick..' 帧')
      or reason or (conflict() and '请先停用 MAA、训练、随机序列修改或求解') or self.message}
end

local function restoreInput(travel)
  if not travel.inputPending then return end
  local input=travel.host.input
  if input.battleId==travel.battleId and input.isAutoBattle then
    local sameLogs=CS.System.Object.ReferenceEquals(input.autoBattleJournal.logs,travel.point.journal.logs)
    assert(sameLogs,'演习入口已被另一项回放占用')
    input.autoBattleJournal=travel.originalJournal
    input.isAutoBattle=false
    travel.host.input=input
    assert(travel.host.input.isAutoBattle==false,'恢复原演习入口失败')
  end
  travel.inputPending=false
end

local function pause(ui,controller,value)
  ui:SetPaused(value,true,true)
  assert(ui.isPaused==value and controller.isPaused==value,'原生战斗暂停状态不可控')
end

function M:abort(message)
  local travel=self.travel
  if travel then
    local restored,reason=pcall(restoreInput,travel)
    if not restored then message=message..'；'..tostring(reason) end
    if B.alive(travel.controller) and B.alive(travel.ui) then
      local stopped,err=pcall(function()
        if travel.controller.isAutoReplayOn then travel.controller:CancelAutoReplayIfOn() end
        if travel.controller.isPlaying and not travel.controller.isFinished then
          pause(travel.ui,travel.controller,true)
          travel.controller.speedLevel=travel.speed
        end
      end)
      if not stopped then message=message..'；'..tostring(err) end
      if travel.compatible then
        self.controller,self.ui=travel.controller,travel.ui
        local _,tick=B.time(self.controller)
        self.lastTick=tick
        self.saveBlocked=true
        message=message..'；可重新选择已保存的检查点'
      end
    end
  end
  self.travel=nil; self.message=message
end

function M:disable()
  if self.travel then self:abort('穿梭已取消') end
  self.enabled=false; self:clear()
end

function M:thumbnail(id)
  for _,point in ipairs(self.points) do
    if point.id==id then
      if P.valid(point.texture) then return point.texture,point.previewWidth,point.previewHeight end
      return nil,nil,nil,point.previewStatus
    end
  end
end

function M:save(ctx)
  assert(not self.saveBlocked,'请先成功回到一个检查点')
  assert(#self.points<MAX_POINTS,'本场演习最多保存 '..MAX_POINTS..' 个检查点')
  assert(ctx.tick<=MAX_TICKS,'当前战斗帧超过可重演上限')
  local controller=ctx.controller
  local journal=controller.logger:AchieveJournal(controller)
  local logs=assert(journal.logs,'战斗日志不可用')
  assert(logs.Count<=MAX_LOGS and journal.randomSeed==controller.randomSeed,'战斗日志超限或种子已改变')
  local copy=CS.System.Activator.CreateInstance(logs:GetType())
  for i=0,logs.Count-1 do copy:Add(logs[i]) end
  journal.logs=copy
  local metadata=journal.metadata
  -- Keep the native auto-finish callback outside the bounded replay window.
  metadata.standardPlayTime=86400
  journal.metadata=metadata
  local state=fingerprint(controller)
  DTNEXT_TIMELINE_POINT=(DTNEXT_TIMELINE_POINT or 0)+1
  local point={id=DTNEXT_TIMELINE_POINT,branchId=self.branchId,tick=ctx.tick,time=ctx.time,
    journal=journal,state=state}
  self.points[#self.points+1]=point
  self.message='已保存第 '..ctx.tick..' 帧'
  local request={point=point,ui=ctx.ui,deadline=B.clock()+2.5,canvas=DTNEXT_OVERLAY and DTNEXT_OVERLAY.canvas}
  self.preview=request
  request.stillValid=function()
    local host,input,id=practice()
    local c,ui=B.context()
    if self.preview~=request or not self.enabled or conflict() or host~=ctx.host or id~=self.battleId
      or c~=ctx.controller or ui~=ctx.ui or not compatible(c,ui,input)
      or B.get(ui,'isPaused')~=true or B.get(c,'isPaused')~=true or B.get(c,'isFinished')~=false then return false end
    local _,tick=B.time(c)
    if tick~=point.tick or B.get(c,'isAutoReplayOn')~=false or B.get(input,'isAutoBattle')~=false then return false end
    local current=fingerprint(c)
    for key,value in pairs(point.state) do if current[key]~=value then return false end end
    return true
  end
  P.start(request)
  if request.done then self.preview=nil end
end

function M:begin(ctx,point,fork)
  local travel={host=ctx.host,originalJournal=ctx.input.autoBattleJournal,battleId=self.battleId,point=point,fork=fork,
    oldController=ctx.controller,oldUi=ctx.ui,deadline=B.clock()+35,speed=ctx.controller.speedLevel}
  local input=ctx.host.input
  input.autoBattleJournal=point.journal
  input.isAutoBattle=true
  self.travel=travel
  travel.inputPending=true
  -- The scene loader restores initial unit IDs and uses the journal seed before building the map.
  ctx.host.input=input
  assert(ctx.host.input.isAutoBattle==true,'无法为原生场景装载回放')
  ctx.ui:PrepareThenRestartGame()
  self.message=nil
end

function M:action(kind,id)
  if self.travel then return false,'正在读档' end
  if self.preview then return false,'正在获取存档画面' end
  local ctx,reason=self:context()
  if not ctx then return false,reason end
  if conflict() then return false,'请先停用 MAA、训练、随机序列修改或求解' end
  if kind=='pause' then
    local ok,err=pcall(pause,ctx.ui,ctx.controller,true)
    if ok then self.message='已暂停，可以保存当前帧'; return true,self.message end
    return false,tostring(err)
  end
  if not ctx.ui.isPaused or not ctx.controller.isPaused then return false,'请先暂停战斗' end
  local ok,err=pcall(function()
    if kind=='save' then self:save(ctx); return end
    assert(kind=='jump' or kind=='fork' or kind=='delete','未知的存档操作')
    for i,point in ipairs(self.points) do
      if point.id==id then
        if kind=='delete' then
          P.destroy(point.texture); table.remove(self.points,i)
          self.message='已删除第 '..point.tick..' 帧存档'
        else self:begin(ctx,point,kind=='fork') end
        return
      end
    end
    error('检查点已失效',0)
  end)
  if not ok then
    if not self.travel then return false,tostring(err) end
    self:abort(tostring(err))
    return false,self.message
  end
  return true,self.message
end

function M:advance(travel)
  local host,input,id=practice()
  assert(host==travel.host and id==travel.battleId,'演习会话已改变')
  local native=CS.Torappu.Battle
  local ui=B.get(native.UI.UIController,'instance')
  local controller=B.get(ui,'controller')
  if B.alive(ui) and B.alive(controller) and ui~=travel.oldUi and controller~=travel.oldController
    and B.get(controller,'haveGameLoaded')==true then travel.controller,travel.ui=controller,ui end
  assert(B.clock()<travel.deadline,'重演超时')
  assert(not conflict(),'战斗修改插件已启用')
  if controller~=travel.controller or ui~=travel.ui or not travel.controller then return end
  assert(compatible(controller,ui,input),'重开的场景与原演习不匹配')
  travel.compatible=true
  restoreInput(travel)
  if not controller.isPlaying then assert(not controller.isFinished,'战斗已结束'); return end
  assert(controller.isAutoReplayOn and controller.randomSeed==travel.point.journal.randomSeed,'原生回放未使用检查点种子')
  local _,tick=B.time(controller)
  local point=travel.point
  assert(tick and tick<=point.tick,'原生回放已越过检查点')
  if tick<point.tick then
    B.privateAccess(native.BattleController)
    pause(ui,controller,false)
    local sliceEnd=B.clock()+.006
    local through=math.min(point.tick,tick+64)
    repeat
      -- ManualFrameTick reaches the same native tick routine but is disabled in normal gameplay.
      controller:OnTick()
      local _,nextTick=B.time(controller)
      assert(nextTick==tick+1 and controller.isPlaying and not controller.isFinished,'原生重演未按帧推进')
      tick=nextTick
    until tick==through or B.clock()>=sliceEnd
  end
  pause(ui,controller,true)
  self.lastTick=tick
  assert(not controller:IsAutoBattleUnsync(),'原生操作日志失步')
  if tick~=point.tick then return end

  local replay=assert(controller.replayController,'原生回放控制器不可用')
  local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
  local replayType=replay:GetType()
  assert(replayType:GetField('m_pendingLogs',flags):GetValue(replay).Count==0
    and replayType:GetField('m_readyLogs',flags):GetValue(replay).Count==0,'检查点仍有未消费的操作')
  local current=fingerprint(controller)
  for key,value in pairs(point.state) do
    assert(current[key]==value,'重演状态与检查点不一致（'..key..'）')
  end
  controller:CancelAutoReplayIfOn()
  assert(not controller.isAutoReplayOn,'未能恢复手动操作')
  controller.speedLevel=travel.speed
  local logs=nativeLogs(controller)
  logs:Clear()
  for i=0,point.journal.logs.Count-1 do logs:Add(point.journal.logs[i]) end
  self.controller,self.ui=controller,ui
  if travel.fork then
    self.lastBranch=self.lastBranch+1; self.branchId=self.lastBranch
  else self.branchId=point.branchId end
  self.travel=nil; self.saveBlocked=false
  self.message='已读档至第 '..point.tick..' 帧，解除暂停即可继续'
end

function M:frame()
  local request=self.preview
  if request then
    if not request.done and B.clock()>=request.deadline then P.cancel(request) end
    if request.done then
      self.preview=nil
      local overlay=DTNEXT_OVERLAY
      if overlay then overlay.dirty=true; overlay.nextRefresh=0 end
    end
  end
  if self.travel then
    local ok,err=pcall(self.advance,self,self.travel)
    if not ok then self:abort(tostring(err)) end
  end
end

function M:update()
  if self.sessionId and not self.travel then self:context() end
end

return B.register(M)
