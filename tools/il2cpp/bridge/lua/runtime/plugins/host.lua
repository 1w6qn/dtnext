-- The manager owns scheduling and resource lifetimes for one Lua environment.
local Host={}
Host.__index=Host

function Host.new()
  return setmetatable({
    revision=1, instances={}, controllers={}, applied={}, errors={}, cleanup={}, updateErrors={},
    costs={}, nextRun={}, framePlugins={}, frameFault={}, cursor=1,
  },Host)
end

function Host:Now() return dtnext.monotonic() end
function Host:Due(deadline) return deadline~=nil and self:Now()>=deadline end

-- Legacy callbacks return nothing. An explicit false is a refusal, even under pcall.
function Host:Invoke(plugin,method,...)
  local ok,value,reason=pcall(plugin[method],plugin,...)
  if not ok then return false,tostring(value) end
  if value==false then return false,tostring(reason or method..' refused') end
  return true,value
end

function Host:Register(plugin,expected)
  local id=plugin.name
  assert(not expected or id==expected,'入口与插件 ID 不匹配')
  assert(self.config.plugins[id],'未声明的插件：'..tostring(id))
  local old=self.instances[id]
  if old and old~=plugin then assert(self:StopBuiltin(id)) end
  self.instances[id]=plugin
  if not self:IsBattleChild(id) or self.instances.battle then
    local ok,err=self:Apply(id)
    if not ok then dtnext.emit(id,'error',tostring(err)) end
  end
  return plugin
end

function Host:StopBuiltin(id)
  local plugin=self.instances[id]
  if not plugin then return true end
  if plugin.enabled or plugin.installed or plugin.cleanupPending or self.cleanup[id] then
    local ok,err=self:Invoke(plugin,'disable')
    if not ok or plugin.enabled or plugin.installed or plugin.cleanupPending then
      self.cleanup[id]=true
      self.errors[id]=not ok and err or '插件未完成停用'
      self.applied[id]=nil
      self.revision=self.revision+1
      self:RefreshFrames()
      return false,self.errors[id]
    end
  end
  self.cleanup[id],self.applied[id],self.frameFault[id]=nil,nil,nil
  self.errors[id],self.updateErrors[id]=nil,nil
  self.revision=self.revision+1
  self:RefreshFrames()
  return true
end

local function start(self,id,plugin,settings)
  if self.cleanup[id] or plugin.cleanupPending then
    local ok,err=self:StopBuiltin(id)
    if not ok then return false,err end
  end
  if plugin.configure then
    local ok,err=self:Invoke(plugin,'configure',settings)
    if not ok then return false,err end
  end
  if plugin.enabled then return true end
  local ok,err=self:Invoke(plugin,'enable')
  if ok and plugin.enabled then return true end
  local reason=not ok and err or '插件未进入启用状态'
  -- A partially active group keeps its healthy children running.
  if not (plugin.enabled and plugin.faults and next(plugin.faults)) then
    self.cleanup[id]=true
    local stopped,detail=self:StopBuiltin(id)
    if not stopped then reason=reason..'；清理失败：'..detail end
  end
  return false,reason
end

function Host:Apply(id)
  local controller=self.controllers[id]
  if controller and controller:deferApply() then return true end
  if self:IsBattleChild(id) then id='battle' end
  local plugin,settings=self.instances[id],self:Get(id)
  if not plugin or not settings then return false,'插件尚未加载：'..tostring(id) end
  local ok,err
  if settings.enabled then
    ok,err=start(self,id,plugin,settings)
  else
    ok,err=self:StopBuiltin(id)
  end
  self.applied[id]=ok or nil
  self.errors[id]=not ok and err or nil
  self.updateErrors[id]=nil
  self.frameFault[id]=nil
  self.nextRun[id]=0
  self.revision=self.revision+1
  self:RefreshFrames()
  if self.frameFault[id] then return false,self.errors[id] end
  return ok,err
end

local function frameError(self,plugin,err)
  local id=plugin.name
  self.frameFault[id]=true
  self.applied[id]=nil
  self.errors[id]=tostring(err)
  self.revision=self.revision+1
end

function Host:RefreshFrames()
  local frames,needsInput={},false
  for _,def in ipairs(self.catalog) do
    local id=def.id
    local plugin=self.instances[id]
    if plugin and plugin.enabled and plugin.frame and not self.cleanup[id] and not self.frameFault[id] then
      local ok,wants=true,true
      if plugin.wantsFrame then ok,wants=pcall(plugin.wantsFrame,plugin) end
      if not ok then frameError(self,plugin,wants)
      elseif wants then
        frames[#frames+1]=plugin
        needsInput=needsInput or plugin.needsInput==true
      end
    end
  end
  self.framePlugins,self.needsInput=frames,needsInput
  dtnext.frame_enabled(#frames>0)
end

function Host:Frame()
  local ok,frame=pcall(function() return CS.UnityEngine.Time.frameCount end)
  if ok and frame~=nil then
    if frame==self.lastFrame then return end
    self.lastFrame=frame
  end
  local input=self.needsInput and dtnext.input() or {}
  local changed=false
  for _,plugin in ipairs(self.framePlugins) do
    if plugin.enabled and not self.frameFault[plugin.name] and not self.cleanup[plugin.name] then
      local success,err=self:Invoke(plugin,'frame',input)
      if not success then
        frameError(self,plugin,err)
        changed=true
      end
    end
  end
  if changed then self:RefreshFrames() end
end

function Host:UpdateBuiltins(deadline)
  for _=1,#self.catalog do
    if self:Due(deadline) then return false end
    local id=self.catalog[self.cursor].id
    self.cursor=self.cursor%#self.catalog+1
    local controller=self.controllers[id]
    if controller then
      local ok,err=self:Invoke(controller,'poll')
      local fault=not ok and err or nil
      if controller.pollError~=fault then
        controller.pollError=fault
        self.revision=self.revision+1
      end
      if self:Due(deadline) then return false end
    end
    local plugin=self.instances[id]
    if plugin and plugin.enabled and plugin.update and not self.cleanup[id] then
      local now=self:Now()
      if now>=(self.nextRun[id] or 0) then
        self.nextRun[id]=now+(plugin.intervalMs or self:Get(id).scanIntervalMs or 2000)/1000
        local ok,err=self:Invoke(plugin,'update',deadline)
        self.costs[id]=(self:Now()-now)*1000
        local nextError=not ok and err or nil
        if self.updateErrors[id]~=nextError then
          self.updateErrors[id]=nextError
          self.revision=self.revision+1
        end
      end
    end
  end
  return true
end

function Host:Update(deadline)
  -- Alternate the first group so an expensive callback cannot starve the other.
  self.localFirst=not self.localFirst
  if self.localFirst then self:UpdateLocal(deadline) end
  self:UpdateBuiltins(deadline)
  if not self.localFirst then self:UpdateLocal(deadline) end
end

DTNEXT_PLUGIN_HOST=Host
return Host
