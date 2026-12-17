local B=DTNEXT_BATTLE
local M={name='battle-tools',enabled=false,needsInput=true,options={},mode='normal',keys={},nextHud=0,hud={},
  panel={}}
-- A 32x lease is deliberately restricted to the active self battle of a
-- synced loopback session. Neither preparation nor settlement may inherit it.
local function strongholdSolo(controller)
  local service=(DTNEXT_PLUGINS or {})['local-service']
  local source=DTNEXT_STRONGHOLD_SOURCE
  if not service or type(service.endpoint)~='string' or
      not service.endpoint:match('^http://127%.0%.0%.1:%d+$') or not source or not source.localSession() then return end
  local training=(DTNEXT_PLUGINS or {})['battle-training']
  if training and training.enabled then return end
  local ctx=source.context()
  if not ctx or ctx.controller~=controller or B.get(ctx.center,'actId')~='act3autochess'
      or B.get(ctx.phase,'inSelfBattleState')~=true or B.get(controller,'isPlaying')~=true
      or B.get(controller,'isFinished')~=false or B.get(ctx.center,'inObMode')~=false then return end
  local selfIndex=B.number(B.get(ctx.center,'selfPlayerIndex'))
  if selfIndex==nil or selfIndex~=B.number(B.get(ctx.center,'playerViewIndex')) then return end
  local mode=B.get(ctx.center,'modeId')
  local round=B.number(B.get(ctx.center,'currentRound'))
  if type(mode)=='string' and mode:match('^mode_single_[%w_]+$') and round and round>=1 then return ctx.center,round end
end
-- One fail-closed policy for the scene toolbar, shortcuts and immediate actions.
-- A regular solo stage is not evidence of a rehearsal; inspect the active input.
function B.controlScope(c)
  local mode=B.get(c,'gameMode')
  if not c or B.get(c,'isFinished')~=false or B.get(c,'isMultiActivePlayers')~=false
    or B.get(c,'isOnline')==true or B.get(mode,'isOnline')~=false
    or B.get(c,'isAutoChessMode')==true then
    return false,false,'联机、卫戍或状态未确认：仅显示信息'
  end
  local host=B.get(B.get(B.get(CS.Torappu,'Battle'),'BattleInOut'),'instance')
  local input=B.get(host,'input')
  if B.get(host,'hasInput')~=true or B.get(input,'isMultipleBattle')~=false
    or B.get(B.get(input,'playerDataList'),'Count')~=1 or B.get(input,'isAutoBattle')~=false
    or B.get(c,'isAutoReplayOn')~=false or B.get(input,'isFastBattle')~=false
    or not B.get(c,'levelId') or B.get(B.get(input,'levelData'),'levelId')~=B.get(c,'levelId') then
    return false,false,'仅手动单人作战可控制，代理与未知状态只读'
  end
  if B.get(input,'isPractise')~=true or B.get(mode,'isInCommonGameStage')~=true
    or B.enum(B.get(mode,'gameModeType'))~=0 then
    return true,false,'逐帧与帧存档仅限普通单人演习'
  end
  return true,true
end
local function pause(self,value)
  local ui=self.ui; if not B.alive(ui) then return false end
  if self.originalPause==nil then self.originalPause=ui.isPaused end
  if ui.isPaused~=value then ui:SetPaused(value,false,false) end
  self.appliedPause=ui.isPaused
  return ui.isPaused==value
end
function M:restore()
  self.speed32Lease=nil
  local c=self.controller
  if B.alive(c) then
    if self.appliedScale~=nil and c.timeScale==self.appliedScale then c.timeScale=self.originalScale end
    if self.appliedSpeed~=nil and c.speedLevel==self.appliedSpeed then c.speedLevel=self.originalSpeed end
  end
  if self.originalPause~=nil and B.alive(self.ui) and self.ui.isPaused==self.appliedPause then
    self.ui:SetPaused(self.originalPause,false,false)
  end
  self.originalPause,self.appliedPause,self.originalScale,self.appliedScale,self.originalSpeed,self.appliedSpeed=nil,nil,nil,nil,nil,nil
  self.remaining=nil; self.mode='normal'; self.keys={}
end
function M:beginSpeed32()
  local c=self.controller
  local center,round=strongholdSolo(c)
  if not center then return false,'requires a synced local Regulation single-player self battle' end
  if self.speed32Lease then return false,'32x is already active' end
  local scale=B.number(B.get(c,'timeScale'))
  if not scale or scale<=0 then return false,'native timescale is unavailable' end
  if self.appliedScale~=nil then return false,'reset the existing custom speed first' end
  local battleTime,tick=B.time(c)
  if not tick or not battleTime then return false,'native battle clock is unavailable' end
  self.originalScale=scale
  c.timeScale=32
  self.appliedScale=B.number(B.get(c,'timeScale'))
  if self.appliedScale~=32 then
    if self.appliedScale~=nil then c.timeScale=scale end
    self.originalScale,self.appliedScale=nil,nil
    return false,'native engine did not accept 32x'
  end
  self.speed32Lease={center=center,round=round,start=B.clock(),tick=tick,battleTime=battleTime}
  return true
end
function M:stopSpeed32()
  local lease=self.speed32Lease
  if not lease then return end
  local c=self.controller
  local battleTime,tick=B.time(c)
  self.speed32Lease=nil
  if B.alive(c) and B.get(c,'timeScale')==self.appliedScale then c.timeScale=self.originalScale end
  self.originalScale,self.appliedScale=nil,nil
  local elapsed=B.clock()-lease.start
  if type(tick)=='number' and tick>=lease.tick and elapsed>0 then
    local ratio=type(battleTime)=='number' and battleTime>=lease.battleTime and
        (battleTime-lease.battleTime)/elapsed or nil
    pcall(dtnext.emit,'stronghold-lab','battle-speed-32x',B.json({
      round=lease.round,requestedScale=32,elapsedSeconds=elapsed,advancedTicks=tick-lease.tick,
      measuredClockRatio=ratio,
    }))
  end
end
function M:speed(level)
  self:stopSpeed32()
  local c=self.controller
  if self.originalSpeed==nil then self.originalSpeed=c.speedLevel; self.originalScale=c.timeScale end
  if level==16 then c.timeScale=16; self.appliedScale=c.timeScale
  else c.speedLevel=CS.Torappu.Battle.SpeedLevel.SUPER_FAST; c.timeScale=3; self.appliedSpeed=c.speedLevel; self.appliedScale=c.timeScale end
end
function M:configure(options)
  local old=self.options; self.options=options
  if self.enabled and ((old.allow16x and not options.allow16x) or (old.allow3x and not options.allow3x)) then self:restore() end
  if not options.showTime then B.destroy(self.panel) end
end
function M:enable() self.enabled=true; self.error=nil; self.nextHud=0 end
function M:disable() self:restore(); self.enabled=false; self.controller,self.ui=nil,nil; B.destroy(self.panel) end
function M:action(action)
  if not self.enabled or not B.alive(self.controller) or B.context()~=self.controller then return false,'当前战斗已变化' end
  -- The pre-existing Regulation-only lease validates its own solo context.
  if action~='normal' and action~='speed-reset' and action~='hp' and action~='inspect' and action~='speed32' then
    local solo,practice,why=B.controlScope(self.controller)
    if not solo or (not practice and action~='speed3' and action~='speed16') then return false,why end
  end
  if action=='normal' then self:restore()
  elseif action=='single' or action=='double' then self.mode=action; pause(self,true)
  elseif action=='hold' or action=='release' then self.mode=action; pause(self,action=='hold')
  elseif action=='step' then
    if self.mode~='single' and self.mode~='double' then self.mode='single' end
    if pause(self,false) then self.remaining=self.mode=='double' and 2 or 1 end
  elseif action=='speed3' and self.options.allow3x then self:speed(3)
  elseif action=='speed16' and self.options.allow16x then self:speed(16)
  elseif action=='speed32' then return self:beginSpeed32()
  elseif action=='speed-reset' then
    self:stopSpeed32()
    local c=self.controller
    if self.appliedScale~=nil and c.timeScale==self.appliedScale then c.timeScale=self.originalScale end
    if self.appliedSpeed~=nil and c.speedLevel==self.appliedSpeed then c.speedLevel=self.originalSpeed end
    self.originalScale,self.appliedScale,self.originalSpeed,self.appliedSpeed=nil,nil,nil,nil
  elseif action=='hp' or action=='inspect' then
    local key=action=='hp' and 'hpEnabled' or 'inspectorEnabled'
    local manager=DTNEXT_MANAGER
    if manager then manager:SetOption('battle',key,not manager:Get('battle')[key]) end
  end
end
function M:frame(input)
  if not self.enabled then return end
  local c,ui=B.context()
  if c~=self.controller or ui~=self.ui then self:stopSpeed32(); self:restore(); self.controller,self.ui=c,ui end
  if self.speed32Lease then
    local center,round=strongholdSolo(c)
    local lease=self.speed32Lease
    if center~=lease.center or round~=lease.round or B.clock()-lease.start>=45
        or B.get(c,'timeScale')~=32 then self:stopSpeed32() end
  end
  if not c or B.get(c,'isFinished',false) then B.destroy(self.panel); return end
  local solo,practice=B.controlScope(c)
  if (not practice and self.mode~='normal') or (not solo and self.appliedScale~=nil and not self.speed32Lease) then self:restore() end
  if solo and input.focused and not (DTNEXT_OVERLAY and DTNEXT_OVERLAY.visible) and ui and B.get(c,'isPlaying',false) then
    local function down(key) return input[key] and not self.keys[key] end
    if down('C') then self:restore()
    elseif practice and down('1') then self.mode='single'; pause(self,true)
    elseif practice and down('2') then self.mode='double'; pause(self,true)
    elseif practice and down('F') then self.mode='hold'; pause(self,true)
    elseif practice and down('R') then self.mode='release'; pause(self,false) end
    if self.remaining then
      self.remaining=self.remaining-1
      if self.remaining<=0 then pause(self,true); self.remaining=nil end
    end
    if practice and down('X') then
      if self.mode=='single' or self.mode=='double' then
        if pause(self,false) then self.remaining=self.mode=='single' and 1 or 2 end
      elseif self.mode=='hold' then pause(self,false)
      elseif self.mode=='release' then pause(self,true)
      else pause(self,not ui.isPaused) end
    elseif self.keys.X and not input.X then
      if self.mode=='hold' then pause(self,true) elseif self.mode=='release' then pause(self,false) end
    end
    if down('3') and self.options.allow3x then self:speed(3) end
    if down('4') and self.options.allow16x then self:speed(16) end
    self.keys=input
  else
    if (self.remaining or (self.keys.X and self.mode=='hold')) and ui then pause(self,true) end
    self.keys={}; self.remaining=nil
  end
  if B.clock()>=self.nextHud then
    self.nextHud=B.clock()+.1
    self.hud.time,self.hud.tick=B.time(c)
  end
  self.hud.mode=self.mode; self.hud.options=self.options
  B.presentTime(self.panel,self.hud)
end
return B.register(M)
