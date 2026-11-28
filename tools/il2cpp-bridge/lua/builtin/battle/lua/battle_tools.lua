local B=DTNEXT_BATTLE
local M={name='battle-tools',enabled=false,needsInput=true,options={},mode='normal',keys={},nextHud=0,hud={},
  panel=B.panel('BattleTime',0,-84,440,28)}
local function pause(self,value)
  local ui=self.ui; if not B.alive(ui) then return false end
  if self.originalPause==nil then self.originalPause=ui.isPaused end
  if ui.isPaused~=value then ui:SetPaused(value,false,false) end
  self.appliedPause=ui.isPaused
  return ui.isPaused==value
end
function M:restore()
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
function M:speed(level)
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
  if not self.enabled or not B.alive(self.controller) then return end
  if action=='normal' then self:restore()
  elseif action=='single' or action=='double' then self.mode=action; pause(self,true)
  elseif action=='hold' or action=='release' then self.mode=action; pause(self,action=='hold')
  elseif action=='step' then
    if self.mode~='single' and self.mode~='double' then self.mode='single' end
    if pause(self,false) then self.remaining=self.mode=='double' and 2 or 1 end
  elseif action=='speed3' and self.options.allow3x then self:speed(3)
  elseif action=='speed16' and self.options.allow16x then self:speed(16)
  elseif action=='speed-reset' then
    local c=self.controller
    if self.appliedScale~=nil and c.timeScale==self.appliedScale then c.timeScale=self.originalScale end
    if self.appliedSpeed~=nil and c.speedLevel==self.appliedSpeed then c.speedLevel=self.originalSpeed end
    self.originalScale,self.appliedScale,self.originalSpeed,self.appliedSpeed=nil,nil,nil,nil
  elseif action=='hp' or action=='inspect' then
    local key=action=='hp' and 'hpEnabled' or 'inspectorEnabled'
    local manager=DTNEXT_MANAGER
    if manager then manager:SetOption('battle',key,not manager:Get('battle')[key]) end
  elseif action=='settings' and DTNEXT_OVERLAY then
    DTNEXT_OVERLAY:Select('battle'); if not DTNEXT_OVERLAY.visible then DTNEXT_OVERLAY:Toggle() end
  end
end
local function uiAction(action) M:action(action) end
function M:frame(input)
  if not self.enabled then return end
  local c,ui=B.context()
  if c~=self.controller or ui~=self.ui then self:restore(); self.controller,self.ui=c,ui end
  if not c or B.get(c,'isFinished',false) then B.destroy(self.panel); return end
  if input.focused and not (DTNEXT_OVERLAY and DTNEXT_OVERLAY.visible) and ui and B.get(c,'isPlaying',false) then
    local function down(key) return input[key] and not self.keys[key] end
    if down('C') then self:restore()
    elseif down('1') then self.mode='single'; pause(self,true)
    elseif down('2') then self.mode='double'; pause(self,true)
    elseif down('F') then self.mode='hold'; pause(self,true)
    elseif down('R') then self.mode='release'; pause(self,false) end
    if self.remaining then
      self.remaining=self.remaining-1
      if self.remaining<=0 then pause(self,true); self.remaining=nil end
    end
    if down('X') then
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
  B.presentTime(self.panel,self.hud,input,uiAction)
end
return B.register(M)
