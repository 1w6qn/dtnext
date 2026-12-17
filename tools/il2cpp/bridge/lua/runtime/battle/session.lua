-- Owns child schedules, frame subscriptions and shutdown order.
-- Typed artifact modules retain their native object lifetimes and payloads.
local B=DTNEXT_BATTLE
local Session={}
Session.__index=Session
function Session.new()
  return setmetatable({name='battle',enabled=false,intervalMs=100,nextRun={},cursor=1,
    frameChildren={},faults={},pending={}},Session)
end

local function summarize(self)
  local errors={}
  for id,err in pairs(self.faults) do errors[#errors+1]=id..': '..err end
  if self.enabled then
    for _,id in ipairs(DTNEXT_MANAGER.battleChildren) do
      local child=DTNEXT_PLUGINS[id]
      if child and not self.faults[id] and (child.enabled or child.installed) and child.error then
        errors[#errors+1]=id..': '..tostring(child.error)
      end
    end
  end
  table.sort(errors)
  self.error=#errors>0 and table.concat(errors,'; ') or nil
end

-- A failed disable can leave native resources alive even after enabled was cleared.
local function stop(self,id,child,cause)
  -- Native stop callbacks can refresh frame subscriptions synchronously.
  self.faults[id]=cause
  local ok,err
  if id=='client-solver' then ok,err=DTNEXT_MANAGER:Invoke(child,'stop')
  elseif id=='battle-video' then ok,err=DTNEXT_MANAGER:Invoke(child,'stop','战斗插件已停用')
  else ok,err=DTNEXT_MANAGER:Invoke(child,'disable') end
  if ok then
    self.pending[id]=nil
  else
    self.pending[id]=child
    self.faults[id]=(cause and cause..'; ' or '')..'cleanup: '..tostring(err)
  end
  return ok
end

local function invoke(self,id,child,method,...)
  local ok,err=DTNEXT_MANAGER:Invoke(child,method,...)
  if not ok then stop(self,id,child,method..': '..tostring(err)) end
  return ok
end

function Session:refreshFrames()
  self.frameChildren={}; self.needsInput=false
  if not self.enabled then return end
  for _,id in ipairs(DTNEXT_MANAGER.battleChildren) do
    local child=DTNEXT_PLUGINS[id]
    if child and child.enabled and child.frame and not self.faults[id] then
      local ok,wants=true,true
      if child.wantsFrame then ok,wants=pcall(child.wantsFrame,child) end
      if not ok then
        stop(self,id,child,'wantsFrame: '..tostring(wants))
      elseif wants then
        self.frameChildren[#self.frameChildren+1]=id
        self.needsInput=self.needsInput or child.needsInput==true
      end
    end
  end
  summarize(self)
end

local function configureChild(self,id,child)
  if self.pending[id] and not stop(self,id,self.pending[id]) then return end
  self.faults[id]=nil
  if not child then
    if self.options[DTNEXT_MANAGER.battleEnableKeys[id]] then self.faults[id]='子模块未加载' end
    return
  end
  if not self.options[DTNEXT_MANAGER.battleEnableKeys[id]] then
    if child.enabled or child.installed or child.cleanupPending then stop(self,id,child) end
    return
  end
  if child.configure and not invoke(self,id,child,'configure',self.options) then return end
  if not child.enabled and invoke(self,id,child,'enable') and not child.enabled then
    stop(self,id,child,'子模块未进入启用状态')
  end
end

function Session:configure(options)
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
  self.enabled=true
  return self:configure(self.options)
end
function Session:disable()
  self.enabled=false
  self:refreshFrames()
  self.faults={}
  local solver=self.pending['client-solver'] or (not self.cleanupPending and DTNEXT_CLIENT_SOLVER)
  local video=self.pending['battle-video'] or (not self.cleanupPending and DTNEXT_BATTLE_VIDEO)
  if solver then stop(self,'client-solver',solver) end
  if video then stop(self,'battle-video',video) end
  for _,id in ipairs(DTNEXT_MANAGER.battleChildren) do
    local child=self.pending[id] or DTNEXT_PLUGINS[id]
    if child and (self.pending[id] or child.enabled or child.installed or child.cleanupPending) then
      stop(self,id,child)
    end
  end
  self.cleanupPending=next(self.pending)~=nil
  summarize(self)
  return not self.cleanupPending,self.error
end

local function solverActive(self)
  if not DTNEXT_CLIENT_SOLVER or self.faults['client-solver'] then return false end
  local ok,active=pcall(DTNEXT_CLIENT_SOLVER.active)
  if ok then return active end
  stop(self,'client-solver',DTNEXT_CLIENT_SOLVER,'active: '..tostring(active))
  summarize(self)
  return false,true
end
function Session:wantsFrame()
  if not self.enabled then return false end
  return #self.frameChildren>0 or solverActive(self)
    or (not self.faults['battle-video'] and DTNEXT_BATTLE_VIDEO and DTNEXT_BATTLE_VIDEO.session~=nil) or false
end
local function refresh(self)
  self:refreshFrames()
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
  if DTNEXT_BATTLE_VIDEO and not self.faults['battle-video'] then
    changed=not invoke(self,'battle-video',DTNEXT_BATTLE_VIDEO,'frame')
  end
  local active,failed=solverActive(self)
  if active then
    invoke(self,'client-solver',DTNEXT_CLIENT_SOLVER,'frame')
    if not solverActive(self) then changed=true end
  elseif failed then changed=true end
  for _,id in ipairs(self.frameChildren) do
    local child=DTNEXT_PLUGINS[id]
    if child and child.enabled and not self.faults[id] and not invoke(self,id,child,'frame',input) then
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
    local id=ids[self.cursor]
    self.cursor=self.cursor%#ids+1
    local child=DTNEXT_PLUGINS[id]
    if child and child.enabled and not self.faults[id] and child.update and now>=(self.nextRun[id] or 0) then
      local config=DTNEXT_MANAGER:Get(id) or {}
      self.nextRun[id]=now+(child.intervalMs or config.scanIntervalMs or 2000)/1000
      if not invoke(self,id,child,'update') then changed=true end
      if deadline and DTNEXT_MANAGER:Due(deadline) then break end
    end
  end
  if changed then refresh(self) else summarize(self) end
end
DTNEXT_BATTLE_SESSION=Session
return Session
