-- One lifecycle and catalog entry; legacy sections retain their saved options.
local B=DTNEXT_BATTLE
local M={name='battle',enabled=false,intervalMs=100,nextRun={},frameChildren={}}
local ids={'enemy-hp','battle-tools','enemy-inspector','battle-truth','battle-training','battle-rng','battle-camera','battle-stats','battle-buffs','battle-timeline'}
local flags={'hpEnabled','controlsEnabled','inspectorEnabled','recordingEnabled','trainingEnabled','rngEnabled','cameraEnabled','statsEnabled','buffsEnabled','timelineEnabled'}
function M:refreshFrames()
  self.frameChildren={}; self.needsInput=false
  for _,id in ipairs(ids) do
    local child=DTNEXT_PLUGINS[id]
    if child and child.enabled and child.frame and (not child.wantsFrame or child:wantsFrame()) then
      self.frameChildren[#self.frameChildren+1]=child
      self.needsInput=self.needsInput or child.needsInput==true
    end
  end
end
function M:configure(options)
  self.options=options; self.error=nil
  for i,id in ipairs(ids) do
    local child=DTNEXT_PLUGINS[id]
    if child then
      child:configure(options)
      if self.enabled and options[flags[i]] then
        if not child.enabled then child:enable() end
      elseif child.enabled or child.installed then child:disable() end
      if child.error then self.error=id..': '..tostring(child.error) end
    end
  end
  self.nextRun={}; self:refreshFrames()
end
function M:enable() self.enabled=true; self:configure(self.options) end
function M:disable()
  self.enabled=false
  if DTNEXT_CLIENT_SOLVER then DTNEXT_CLIENT_SOLVER.stop() end
  if DTNEXT_BATTLE_VIDEO then DTNEXT_BATTLE_VIDEO:stop('战斗插件已停用') end
  for _,id in ipairs(ids) do
    local child=DTNEXT_PLUGINS[id]
    if child and (child.enabled or child.installed) then child:disable() end
  end
  self:refreshFrames()
end
function M:wantsFrame()
  return #self.frameChildren>0 or (DTNEXT_CLIENT_SOLVER and DTNEXT_CLIENT_SOLVER.active())
    or (DTNEXT_BATTLE_VIDEO and DTNEXT_BATTLE_VIDEO.session~=nil) or false
end
function M:frame(input)
  if DTNEXT_BATTLE_VIDEO then DTNEXT_BATTLE_VIDEO:frame() end
  if DTNEXT_CLIENT_SOLVER and DTNEXT_CLIENT_SOLVER.active() then
    DTNEXT_CLIENT_SOLVER.frame()
    if not DTNEXT_CLIENT_SOLVER.active() then DTNEXT_MANAGER:RefreshFrames() end
  end
  for _,child in ipairs(self.frameChildren) do
    local ok,err=pcall(child.frame,child,input)
    if not ok then child:disable(); self:refreshFrames(); error(child.name..': '..tostring(err),0) end
  end
end
function M:update()
  local now=B.clock()
  for _,id in ipairs(ids) do
    local child=DTNEXT_PLUGINS[id]
    if child and child.enabled and child.update and now>=(self.nextRun[id] or 0) then
      local config=DTNEXT_MANAGER:Get(id) or {}
      self.nextRun[id]=now+(child.intervalMs or config.scanIntervalMs or 2000)/1000
      child:update()
      if child.error then self.error=id..': '..tostring(child.error) end
    end
  end
  self.error=nil
  for _,id in ipairs(ids) do
    local child=DTNEXT_PLUGINS[id]
    if child and (child.enabled or child.installed) and child.error then self.error=id..': '..tostring(child.error) end
  end
end
return B.register(M)
