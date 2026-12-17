-- Owns child schedules, frame subscriptions and shutdown order.
-- Typed artifact modules retain their native object lifetimes and payloads.
local B=DTNEXT_BATTLE
local Session={}
Session.__index=Session
function Session.new()
  return setmetatable({name='battle',enabled=false,intervalMs=100,nextRun={},cursor=1,
    frameChildren={},faults={},pending={},pendingCause={},stopping={}},Session)
end

function Session:transitioning()
  return self.refreshing or self.pollingSolver or next(self.stopping)~=nil
end

local function summarize(self)
  local errors={}
  for id,err in pairs(self.faults) do errors[#errors+1]=id..': '..err end
  if self.enabled then
    for _,id in ipairs(DTNEXT_MANAGER.battleChildren) do
      local child=DTNEXT_PLUGINS[id]
      if child and not self.faults[id] and (child.enabled or child.installed) and child.error then
        errors[#errors+1]=id..': '..DTNEXT_MANAGER:ErrorText(child.error)
      end
    end
  end
  table.sort(errors)
  local err=#errors>0 and table.concat(errors,'; ') or nil
  if self.error~=err then
    self.error=err
    DTNEXT_MANAGER.revision=DTNEXT_MANAGER.revision+1
  end
end

local function needsStop(child)
  return child.enabled or child.installed or child.cleanupPending
end

-- A failed disable can leave native resources alive even after enabled was cleared.
local function stop(self,id,child,cause)
  -- Native stop callbacks can refresh frame subscriptions synchronously.
  if self.stopping[id] then return false end
  self.stopping[id]=true
  local ok,err
  if id=='client-solver' then
    ok,err=DTNEXT_MANAGER:Invoke(child,'stop')
    if ok then
      local checked,active=pcall(child.active)
      if not checked or active then ok,err=false,checked and '求解任务未停止' or DTNEXT_MANAGER:ErrorText(active) end
    end
  elseif id=='battle-video' then
    ok,err=DTNEXT_MANAGER:Invoke(child,'stop','战斗插件已停用')
    if ok and child.session~=nil then ok,err=false,'录制会话未停止' end
  else
    ok,err=DTNEXT_MANAGER:Invoke(child,'disable')
    if ok and needsStop(child) then ok,err=false,'子模块未完成停用' end
  end
  self.stopping[id]=nil
  if ok then
    self.pending[id],self.pendingCause[id],self.faults[id]=nil,nil,cause
  else
    cause=cause or self.pendingCause[id]
    self.pending[id],self.pendingCause[id]=child,cause
    self.faults[id]=(cause and cause..'; ' or '')..'cleanup: '..err
  end
  return ok
end

local function invoke(self,id,child,method,...)
  local ok,err=DTNEXT_MANAGER:Invoke(child,method,...)
  if not ok then stop(self,id,child,method..': '..err) end
  return ok
end

local function available(self,id)
  return self.enabled and not self.stopping[id] and not self.faults[id]
end

function Session:refreshFrames(keepSubscriptions)
  if self.refreshing then return end
  if not self.enabled then self.frameChildren={}; self.needsInput=false; return end
  self.refreshing=true
  local frames,needsInput={},false
  for _,id in ipairs(keepSubscriptions and self.frameChildren or DTNEXT_MANAGER.battleChildren) do
    local child=DTNEXT_PLUGINS[id]
    if child and child.enabled and child.frame and available(self,id) then
      local ok,wants=true,true
      if not keepSubscriptions and child.wantsFrame then ok,wants=pcall(child.wantsFrame,child) end
      if not ok then
        stop(self,id,child,'wantsFrame: '..DTNEXT_MANAGER:ErrorText(wants))
      elseif wants then
        frames[#frames+1]=id
        needsInput=needsInput or child.needsInput==true
      end
    end
  end
  self.frameChildren,self.needsInput=frames,needsInput
  self.refreshing=nil
  summarize(self)
end

local function configureChild(self,id,child)
  local pending=self.pending[id] or (child and child.cleanupPending and child)
  if pending and not stop(self,id,pending) then return end
  self.faults[id]=nil
  if not child then
    if self.options[DTNEXT_MANAGER.battleEnableKeys[id]] then self.faults[id]='子模块未加载' end
    return
  end
  if not self.options[DTNEXT_MANAGER.battleEnableKeys[id]] then
    if needsStop(child) then stop(self,id,child) end
    return
  end
  if child.configure and not invoke(self,id,child,'configure',self.options) then return end
  if not child.enabled and not invoke(self,id,child,'enable') then return end
  if child.cleanupPending then stop(self,id,child,'子模块仍待清理')
  elseif not child.enabled then stop(self,id,child,'子模块未进入启用状态') end
end

function Session:configure(options)
  if self:transitioning() then return false,'战斗子模块正在切换状态' end
  self.options=options
  if not self.enabled then return true end
  for _,id in ipairs({'client-solver','battle-video'}) do
    self.faults[id]=nil
    if self.pending[id] then stop(self,id,self.pending[id]) end
  end
  for _,id in ipairs(DTNEXT_MANAGER.battleChildren) do
    configureChild(self,id,DTNEXT_PLUGINS[id])
  end
  self.nextRun={}; self:refreshFrames()
  if next(self.faults) then return false,self.error end
  return true
end
function Session:enable()
  if self:transitioning() then return false,'战斗子模块正在切换状态' end
  if self.cleanupPending and not self:disable() then return false,self.error end
  self.enabled=true
  return self:configure(self.options)
end
function Session:disable()
  if self:transitioning() then return false,'战斗子模块正在切换状态' end
  self.enabled=false
  self:refreshFrames()
  self.faults={}
  local solver=self.pending['client-solver'] or (not self.cleanupPending and DTNEXT_CLIENT_SOLVER)
  local video=self.pending['battle-video'] or (not self.cleanupPending and DTNEXT_BATTLE_VIDEO)
  if solver then stop(self,'client-solver',solver) end
  if video then stop(self,'battle-video',video) end
  for _,id in ipairs(DTNEXT_MANAGER.battleChildren) do
    local child=self.pending[id] or DTNEXT_PLUGINS[id]
    if child and (self.pending[id] or needsStop(child)) then
      stop(self,id,child)
    end
  end
  self.cleanupPending=next(self.pending)~=nil
  summarize(self)
  return not self.cleanupPending,self.error
end

local function solverActive(self)
  if not DTNEXT_CLIENT_SOLVER or self.pollingSolver or not available(self,'client-solver') then return false end
  self.pollingSolver=true
  local ok,active=pcall(DTNEXT_CLIENT_SOLVER.active)
  self.pollingSolver=nil
  if ok then return active end
  stop(self,'client-solver',DTNEXT_CLIENT_SOLVER,'active: '..DTNEXT_MANAGER:ErrorText(active))
  summarize(self)
  return false,true
end
function Session:wantsFrame()
  if not self.enabled then return false end
  return #self.frameChildren>0 or solverActive(self)
    or (available(self,'battle-video') and DTNEXT_BATTLE_VIDEO and DTNEXT_BATTLE_VIDEO.session~=nil) or false
end
local function refresh(self)
  -- A failed callback only removes subscriptions. Do not poll healthy siblings
  -- again, especially after the update budget has expired.
  self:refreshFrames(true)
  DTNEXT_MANAGER:RefreshFrames()
end
function Session:frame(input)
  if not self.enabled then return end
  B.pointerBlocked=false
  local hud=DTNEXT_OVERLAY and DTNEXT_OVERLAY.inline
  if hud and input.focused and (input.left or input.Z) then
    local ok,blocked=pcall(hud.block,hud,input)
    B.pointerBlocked=ok and blocked==true
  end
  local changed=false
  if DTNEXT_BATTLE_VIDEO and available(self,'battle-video') then
    changed=not invoke(self,'battle-video',DTNEXT_BATTLE_VIDEO,'frame')
  end
  local active,failed=solverActive(self)
  if active then
    invoke(self,'client-solver',DTNEXT_CLIENT_SOLVER,'frame')
    if not solverActive(self) then changed=true end
  elseif failed then changed=true end
  for _,id in ipairs(self.frameChildren) do
    local child=DTNEXT_PLUGINS[id]
    if child and child.enabled and available(self,id) and not invoke(self,id,child,'frame',input) then
      changed=true
    end
  end
  if changed then refresh(self) end
end
function Session:update(deadline)
  if not self.enabled then return end
  local now,ids=B.clock(),DTNEXT_MANAGER.battleChildren
  local changed=false
  for _=1,#ids do
    if not self.enabled or (deadline and DTNEXT_MANAGER:Due(deadline)) then break end
    local id=ids[self.cursor]
    self.cursor=self.cursor%#ids+1
    local child=DTNEXT_PLUGINS[id]
    if child and child.enabled and available(self,id) and child.update and now>=(self.nextRun[id] or 0) then
      local config=DTNEXT_MANAGER:Get(id) or {}
      local interval=child.intervalMs or config.scanIntervalMs or 2000
      if type(interval)~='number' or not (interval>=0 and interval<math.huge) then
        stop(self,id,child,'update: 无效的更新间隔')
        changed=true
      else
        self.nextRun[id]=now+interval/1000
        if not invoke(self,id,child,'update') then changed=true end
      end
    end
  end
  if changed then refresh(self) else summarize(self) end
end
DTNEXT_BATTLE_SESSION=Session
return Session
