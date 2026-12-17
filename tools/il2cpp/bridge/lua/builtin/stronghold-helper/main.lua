-- Explicitly approximate, read-only stronghold dashboard. Captures only on demand/visible refresh.
local B,S,P=DTNEXT_BATTLE,DTNEXT_STRONGHOLD_SOURCE,DTNEXT_STRONGHOLD_PREDICTOR
local T,C=DTNEXT_STRONGHOLD_TEAMMATES,DTNEXT_STRONGHOLD_TRAINING
local M={name='stronghold-helper',enabled=false,intervalMs=250,options={}}
function M:clear()
  self.snapshot,self.prediction,self.waves,self.sampledAt,self.error=nil,nil,nil,nil,nil
  self.controller,self.center=nil,nil
end
function M:configure(options)
  self.options=options or {}; self.teammateTracker=nil; self:clear()
  C.configure(self.enabled and self.options.trainingCapture==true)
end
function M:enable()
  self.enabled=true; self.teammateTracker=nil; self:clear()
  C.configure(self.options.trainingCapture==true)
end
function M:disable()
  self.enabled=false; self.teammateTracker=nil; self:clear()
  C.configure(false)
end
function M:refresh()
  self:clear(); self.sampledAt=B.clock()
  local discovered,context,reason=pcall(S.context)
  if not discovered then self.error=tostring(context); return nil,self.error end
  if not context then self.snapshot={available=false,reason=reason}; return true end
  self.controller,self.center=context.controller,context.center
  local wavesOk,waves=pcall(S.enemyWaves,context)
  self.waves=wavesOk and waves or {available=false,reason='无法读取本局敌波清单'}
  local ok,snapshot=pcall(S.capture,context)
  if not ok then self.error=tostring(snapshot); return nil,self.error end
  self.snapshot=snapshot
  if snapshot.available then
    if snapshot.forecastBlocked then self.prediction={available=false,reason=snapshot.forecastBlocked}
    else
      local predicted,result=pcall(P.predict,snapshot,{horizonSeconds=self.options.horizonSeconds or 120})
      if predicted then self.prediction=result
      else self.error=tostring(result); return nil,self.error end
    end
  end
  return true
end
function M:teammates(force)
  if not self.enabled then return {reason='请先启用卫戍协议辅助'} end
  local ok,ctx,reason=pcall(S.context)
  if not ok or not ctx then
    self.teammateTracker=nil
    return {reason=ok and reason or '无法读取联机场景'}
  end
  local interval=force and 0 or (self.options.autoRefresh==false and math.huge or (self.options.refreshMs or 1000)/1000)
  local read,tracker,result=pcall(T.sample,self.teammateTracker,ctx,B.clock(),interval)
  if not read then self.teammateTracker=nil; return {reason='无法读取客户端队友状态'} end
  self.teammateTracker=tracker
  return result
end
function M:update()
  C.update()
  local overlay=DTNEXT_OVERLAY
  local inline=overlay and overlay.inline
  local active=inline and inline.enabled and inline.wanted.quickStronghold and inline.view.team
  if not active and not (overlay and overlay.visible and overlay.selected==self.name and overlay.strongholdTeammates) then
    self.teammateTracker=nil
  else
    return
  end
  if not self.enabled or self.options.autoRefresh==false or not overlay or not overlay.visible
    or overlay.selected~=self.name then return end
  if not self.sampledAt or B.clock()-self.sampledAt>=(self.options.refreshMs or 1000)/1000 then self:refresh() end
end
function M:view()
  if not self.enabled then return {enabled=false,available=false,reason='请先启用卫戍协议辅助'} end
  if not self.sampledAt or B.clock()-self.sampledAt>=(self.options.refreshMs or 1000)/1000 then
    if self.options.autoRefresh~=false or not self.sampledAt then self:refresh() end
  end
  local snapshot=self.snapshot
  -- Never retain a completed prediction across a new controller, scene or round.
  if self.center then
    local ok,ctx=pcall(S.context)
    local currentTime,currentFrame
    if ok and ctx then currentTime,currentFrame=B.time(ctx.controller) end
    if not ok or not ctx or ctx.controller~=self.controller or ctx.center~=self.center
      or (self.waves and self.waves.available and (not S.localSession()
        or B.get(ctx.center,'currentRound')~=self.waves.currentRound
        or B.get(ctx.center,'playerViewIndex')~=self.waves.playerViewIndex
        or B.get(ctx.center,'inObMode')==true))
      or (snapshot and snapshot.available and (
        B.get(ctx.center,'currentRound')~=snapshot.round
        or B.get(ctx.controller,'isPlaying')~=snapshot.playing or B.get(ctx.controller,'isFinished')~=snapshot.finished
        or B.get(ctx.center,'playerViewIndex')~=snapshot.playerViewIndex
        or B.get(B.get(ctx.center,'battleStatus'),'battleFinished')~=(snapshot.roundStatus or {}).finished
        or B.get(ctx.center,'inObMode')~=snapshot.spectating or B.get(ctx.center,'inBossRound')~=snapshot.bossRound
        or B.get(ctx.center,'isMultiPlayerHelp')~=snapshot.helping
        or B.get(ctx.phase,'inSelfBattleState')~=snapshot.selfBattle
        or (currentFrame and snapshot.frame and currentFrame<snapshot.frame)
        or (currentTime and snapshot.time and currentTime<snapshot.time))) then
      self:refresh(); snapshot=self.snapshot
    end
  end
  return {enabled=true,available=snapshot and snapshot.available or false,
    reason=self.error or (snapshot and snapshot.reason),sampledAt=self.sampledAt,
    ageSeconds=self.sampledAt and math.max(0,B.clock()-self.sampledAt),snapshot=snapshot,prediction=self.prediction,waves=self.waves,
    stale=self.sampledAt and B.clock()-self.sampledAt>(self.options.refreshMs or 1000)/500,
    scope='current-live-units-only',battleOutcomeAvailable=false,training=C.status()}
end
function M:action(key)
  if key=='copyTrainingPath' and self.enabled then
    local state=C.status()
    if not state.path or state.path=='' then return nil,'暂无训练文件' end
    CS.UnityEngine.GUIUtility.systemCopyBuffer=state.path
    return '已复制训练数据路径'
  end
  if not self.enabled then return nil,'请先启用卫戍协议辅助' end
  if key~='predict' and key~='copy' then return nil,'未知卫戍辅助操作' end
  local ok,err=self:refresh()
  if key=='copy' then
    local view=self:view()
    if view.available or (view.waves and view.waves.available) then
      CS.UnityEngine.GUIUtility.systemCopyBuffer=B.json(view)
      return '已复制卫戍看板数据'
    end
    return nil,view.reason or '卫戍看板数据不可用'
  end
  if self.waves and self.waves.available and (not self.snapshot or not self.snapshot.available) then
    return '已刷新本局出怪清单'
  end
  if not ok then return nil,err end
  if not self.snapshot or not self.snapshot.available then return nil,self.snapshot and self.snapshot.reason or '战场不可用' end
  return self.prediction and (self.prediction.summary or self.prediction.reason) or '已刷新卫戍信息'
end
return B.register(M)
