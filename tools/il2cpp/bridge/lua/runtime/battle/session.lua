-- Battle owns the order of child callbacks and specialized native resources.
local B=DTNEXT_BATTLE
local Session={}
Session.__index=Session
local resources={'client-solver','battle-video'}

function Session.new(host)
  return setmetatable({host=host,name='battle',enabled=false,intervalMs=100,cursor=1,frameChildren={}},Session)
end

function Session:transitioning()
  return self.refreshing or self.pollingSolver or self.stopping
end

local function summarize(self)
  local errors={}
  self.hasFaults=false
  for _,ids in ipairs({resources,self.host.battleChildren}) do
    for _,id in ipairs(ids) do
      local r=self.host:ChildRecord(id)
      local child=r.instance
      if r.error then
        self.hasFaults=true
        errors[#errors+1]=id..': '..r.error
      elseif self.enabled and child and (child.enabled or child.installed) and child.error then
        errors[#errors+1]=id..': '..self.host:ErrorText(child.error)
      end
    end
  end
  table.sort(errors)
  local err=#errors>0 and table.concat(errors,'; ') or nil
  if self.error~=err then
    self.error=err
    self.host:Changed()
  end
end

local function stopResource(self,id,child,cause)
  local r=self.host:ChildRecord(id)
  cause=cause or r.cause
  r:begin('stopping')
  local ok,err
  if id=='client-solver' then
    ok,err=self.host:Invoke(child,'stop')
    if ok then
      local checked,active=pcall(child.active)
      if not checked or active then ok,err=false,checked and '求解任务未停止' or self.host:ErrorText(active) end
    end
  else
    ok,err=self.host:Invoke(child,'stop','战斗插件已停用')
    if ok and child.session~=nil then ok,err=false,'录制会话未停止' end
  end
  if ok then
    r.instance=nil
    r:finish('stopped')
  else
    r.instance,r.cause=child,cause
    r:finish('cleanup',(cause and cause..'; ' or '')..'cleanup: '..err)
  end
  return ok
end

-- Native stop callbacks can refresh subscriptions synchronously.
local function stop(self,id,child,cause)
  local r=self.host:ChildRecord(id)
  if r:changing() then return false end
  local previous=self.stopping
  self.stopping=true
  local ok
  if r.kind=='resource' then
    ok=stopResource(self,id,child,cause)
    if ok and cause then r:finish('error',cause) end
  else
    ok=self.host:StopChild(id,cause)
  end
  self.stopping=previous
  return ok
end

local function invoke(self,id,child,method,...)
  local ok,err=self.host:Invoke(child,method,...)
  if not ok then stop(self,id,child,method..': '..err) end
  return ok
end

local function available(self,id,now)
  local r=self.host:ChildRecord(id)
  return self.enabled and not r.error and r:ready(now)
end

function Session:refreshFrames(keepSubscriptions)
  if self.refreshing then return end
  if not self.enabled then self.frameChildren={}; self.needsInput=false; return end
  self.refreshing=true
  local frames,needsInput={},false
  for _,id in ipairs(keepSubscriptions and self.frameChildren or self.host.battleChildren) do
    local child=self.host:Instance(id)
    if child and child.enabled and child.frame and available(self,id) then
      local ok,wants=true,true
      if not keepSubscriptions and child.wantsFrame then ok,wants=pcall(child.wantsFrame,child) end
      if not ok then
        stop(self,id,child,'wantsFrame: '..self.host:ErrorText(wants))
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

local function settleResources(self,closing)
  for _,id in ipairs(resources) do
    local r=self.host:ChildRecord(id)
    local child=r.instance
    if not child and closing and not self.cleanupPending then
      if id=='client-solver' then child=DTNEXT_CLIENT_SOLVER else child=DTNEXT_BATTLE_VIDEO end
    end
    if child then stop(self,id,child) else r:finish('stopped') end
  end
end

function Session:configure(options)
  if self:transitioning() then return false,'战斗子模块正在切换状态' end
  self.options=options
  if not self.enabled then return true end
  settleResources(self,false)
  for _,id in ipairs(self.host.battleChildren) do
    self.host:ApplyChild(id,options[self.host.battleEnableKeys[id]],options)
  end
  self:refreshFrames()
  if self.hasFaults then return false,self.error end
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
  settleResources(self,true)
  for _,id in ipairs(self.host.battleChildren) do
    self.host:ApplyChild(id,false)
  end
  summarize(self)
  self.cleanupPending=self.hasFaults
  return not self.cleanupPending,self.error
end

local function solverActive(self)
  if not DTNEXT_CLIENT_SOLVER or self.pollingSolver or not available(self,'client-solver') then return false end
  self.pollingSolver=true
  local ok,active=pcall(DTNEXT_CLIENT_SOLVER.active)
  self.pollingSolver=nil
  if ok then return active end
  stop(self,'client-solver',DTNEXT_CLIENT_SOLVER,'active: '..self.host:ErrorText(active))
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
  self.host:RefreshFrames()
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
    local child=self.host:Instance(id)
    if child and child.enabled and available(self,id) and not invoke(self,id,child,'frame',input) then
      changed=true
    end
  end
  if changed then refresh(self) end
end
function Session:update(deadline)
  if not self.enabled then return end
  local now,ids=self.host:Now(),self.host.battleChildren
  local changed=false
  for _=1,#ids do
    if not self.enabled or (deadline and self.host:Due(deadline)) then break end
    local id=ids[self.cursor]
    self.cursor=self.cursor%#ids+1
    local child=self.host:Instance(id)
    if child and child.enabled and child.update and available(self,id,now) then
      local config=self.host:Get(id) or {}
      local interval=child.intervalMs or config.scanIntervalMs or 2000
      local ok,err=self.host:Poll(id,interval)
      if not ok then
        stop(self,id,child,'update: '..err)
        changed=true
      end
    end
  end
  if changed then refresh(self) else summarize(self) end
end
DTNEXT_BATTLE_SESSION=Session
return Session
