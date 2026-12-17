-- The manager owns scheduling and resource lifetimes for one Lua environment.
local Host={}
Host.__index=Host

function Host.new()
  return setmetatable({
    revision=1, instances={}, controllers={}, busy={}, rollback={}, callbackDepth=0, applied={}, errors={}, cleanup={}, updateErrors={},
    polling={}, budgetMs=dtnext.metrics().updateBudgetMs, nextRun={}, framePlugins={}, frameFault={}, cursor=1,
  },Host)
end

function Host:Now() return dtnext.monotonic() end
function Host:Due(deadline) return deadline~=nil and self:Now()>=deadline end

function Host:ErrorText(err)
  local ok,text=pcall(tostring,err)
  return ok and text or '插件异常（错误对象无法显示）'
end

-- Methods may return nothing. Explicit refusal and exceptions carry the same error contract.
function Host:Call(fn,...)
  self.callbackDepth=self.callbackDepth+1
  local ok,value,reason=pcall(fn,...)
  if not ok then value=self:ErrorText(value)
  elseif value==false then ok=false; value=self:ErrorText(reason or 'callback refused') end
  self.callbackDepth=self.callbackDepth-1
  return ok,value
end

local function callMethod(plugin,method,...)
  return plugin[method](plugin,...)
end

function Host:Invoke(plugin,method,...)
  return self:Call(callMethod,plugin,method,...)
end

-- Measure each leaf separately. Throttling the battle group would delay healthy siblings.
function Host:Poll(id,plugin,interval,...)
  if type(interval)~='number' or not (interval>=0 and interval<math.huge) then
    return false,'无效的更新间隔',1
  end
  local sample=self.polling[id]
  if not sample then
    sample={overruns=0,streak=0,backoffMs=0}
    self.polling[id]=sample
  end
  local started=self:Now()
  local ok,err=self:Invoke(plugin,'update',...)
  sample.costMs=(self:Now()-started)*1000
  if sample.costMs>=self.budgetMs then
    sample.overruns=sample.overruns+1
    sample.streak=sample.streak+1
  else
    sample.streak=0
  end
  -- Login and automation have their own deadlines. Frame callbacks never use this delay.
  local throttle=id~='battle' and id~='local-service' and id~='maa' and sample.streak>=3
  sample.backoffMs=throttle and math.min(400,100*(sample.streak-2)) or 0
  return ok,err,(interval+sample.backoffMs)/1000
end

function Host:DescribePoll(id,row)
  local sample=self.polling[id]
  row.costMs=sample and sample.costMs or 0
  row.overruns=sample and sample.overruns or 0
  row.backoffMs=sample and sample.backoffMs or 0
  return row
end

function Host:Register(plugin,expected)
  assert(self.callbackDepth==0 and not self.inLifecycle,'切换或回调中不能注册插件')
  local id=plugin.name
  assert(not expected or id==expected,'入口与插件 ID 不匹配')
  assert(self.config.plugins[id],'未声明的插件：'..tostring(id))
  assert(not self.instances[id],'插件已注册：'..id)
  self.instances[id]=plugin
  if not self:IsBattleChild(id) or self.instances.battle then
    local ok,err=self:Apply(id)
    if not ok then dtnext.emit(id,'error',tostring(err)) end
  end
  return plugin
end

function Host:Owner(id)
  return self:IsBattleChild(id) and 'battle' or id
end

function Host:Busy(id)
  local owner=self:Owner(id)
  local group=self.instances.battle
  return self.busy[owner] or self.refreshing or (self.inLifecycle and self.callbackDepth>0)
    or (owner=='battle' and group and group.transitioning and group:transitioning())
end

function Host:CleanupPending(id)
  local plugin=self.instances[id]
  if self.cleanup[id] or (plugin and plugin.cleanupPending) then return true end
  local group=self.instances.battle
  return self:IsBattleChild(id) and group~=nil and group.pending~=nil and group.pending[id]~=nil
end

function Host:Blocked(id)
  local owner=self:Owner(id)
  if self:Busy(id) or self.inLifecycle=='shutdown' then return '插件正在切换：'..owner end
  if self:CleanupPending(owner) then return self.errors[owner] or '插件等待清理：'..owner end
  if owner~=id then
    local group=self.instances[owner]
    if group and group.faults and group.faults[id] then return group.faults[id] end
    if self:CleanupPending(id) then return '子模块等待清理：'..id end
  end
end

function Host:RuntimeState(id)
  local plugin=self.instances[id]
  local pending=self:CleanupPending(id)
  local running=plugin and plugin.enabled==true or false
  local fault=plugin and (running or pending) and plugin.error
  local err=(id=='battle' and fault) or self.errors[id] or fault or self.updateErrors[id] or self:Blocked(id)
  local phase=pending and 'cleanup' or self:Busy(id) and 'transition' or err and 'error'
    or not plugin and 'unloaded' or running and 'running' or 'stopped'
  return self:DescribePoll(id,{id=id,phase=phase,running=running,installed=plugin and plugin.installed==true or false,
    cleanupPending=pending,rollbackPending=self.rollback[id]~=nil,error=err})
end

local function stop(self,id,force)
  local plugin=self.instances[id]
  if not plugin then return true end
  if force or plugin.enabled or plugin.installed or self:CleanupPending(id) then
    local ok,err=self:Invoke(plugin,'disable')
    if not ok or plugin.enabled or plugin.installed or plugin.cleanupPending then
      self.cleanup[id]=true
      return false,not ok and err or '插件未完成停用'
    end
  end
  self.cleanup[id]=nil
  if self.rollback[id] then
    self.instances[id]=self.rollback[id]
    self.rollback[id]=nil
  end
  return true
end

local function start(self,id,settings)
  if self:CleanupPending(id) or self.rollback[id] then
    local ok,err=stop(self,id)
    if not ok then return false,err end
  end
  local plugin=self.instances[id]
  local running=plugin.enabled
  local ok,err=true,nil
  if plugin.configure then ok,err=self:Invoke(plugin,'configure',settings) end
  if ok and not plugin.enabled then ok,err=self:Invoke(plugin,'enable') end
  if ok and plugin.enabled and not self:CleanupPending(id) then return true end
  local reason=not ok and err or (plugin.cleanupPending and '插件仍待清理' or '插件未进入启用状态')
  -- A failed first configuration can already own resources. Live reconfiguration
  -- and a partially active group must keep their healthy callbacks running.
  if not (plugin.enabled and (running or (plugin.faults and next(plugin.faults)))) then
    local stopped,detail=stop(self,id,true)
    if not stopped then reason=reason..'；清理失败：'..detail end
  end
  return false,reason
end

local function transition(self,id,apply)
  if self:Busy(id) then return false,'插件正在切换：'..id end
  if not self.instances[id] then
    if not apply then return true end
    return false,'插件尚未加载：'..tostring(id)
  end
  local settings=apply and self:Get(id)
  if apply and not settings then return false,'插件缺少配置：'..id end
  self.busy[id]=true
  local ok,err
  if settings and settings.enabled then
    ok,err=self:Call(start,self,id,settings)
  else
    ok,err=self:Call(stop,self,id)
  end
  self.applied[id]=apply and ok or nil
  self.errors[id]=not ok and err or nil
  self.updateErrors[id],self.frameFault[id]=nil,nil
  self.nextRun[id],self.polling[id]=0,nil
  self.revision=self.revision+1
  local refreshed,detail=pcall(self.RefreshFrames,self)
  self.busy[id]=nil
  if not refreshed then
    self.errors[id]=self:ErrorText(detail)
    self.applied[id]=nil
    return false,self.errors[id]
  end
  if self.frameFault[id] then return false,self.errors[id] end
  local group=self.instances.battle
  if ok and id=='battle' and group and group.faults and next(group.faults) then
    self.applied[id]=nil
    self.errors[id]=group.error or '战斗子模块异常'
    return false,self.errors[id]
  end
  if not ok then return false,err end
  return true
end

function Host:StopBuiltin(id)
  return transition(self,self:Owner(id),false)
end

function Host:Apply(id)
  if self.inLifecycle=='shutdown' then return false,'插件正在关闭' end
  local controller=self.controllers[id]
  if controller and controller:deferApply() then return true end
  return transition(self,self:Owner(id),true)
end

local function frameError(self,plugin,err)
  local id=plugin.name
  self.frameFault[id]=true
  self.applied[id]=nil
  self.errors[id]=self:ErrorText(err)
  self.revision=self.revision+1
end

local function frameSubscription(plugin)
  if plugin and plugin.enabled and plugin.frame and (not plugin.wantsFrame or plugin:wantsFrame()) then
    return plugin.needsInput and 'input' or 'frame'
  end
end

function Host:RefreshFrames()
  if self.refreshing then return end
  self.refreshing=true
  local frames,needsInput={},false
  for _,def in ipairs(self.catalog) do
    local id=def.id
    local plugin=self.instances[id]
    if plugin and not self:CleanupPending(id) and not self.frameFault[id] then
      local ok,kind=self:Call(frameSubscription,plugin)
      if not ok then frameError(self,plugin,kind)
      elseif kind then
        frames[#frames+1]=plugin
        needsInput=needsInput or kind=='input'
      end
    end
  end
  self.framePlugins,self.needsInput=frames,needsInput
  self.refreshing=nil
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
    if plugin.enabled and not self.frameFault[plugin.name] and not self:CleanupPending(plugin.name) then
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
    if controller and not self.resumeAfterPoll then
      local ok,err=self:Invoke(controller,'poll')
      local fault=not ok and err or nil
      if controller.pollError~=fault then
        controller.pollError=fault
        self.revision=self.revision+1
      end
      if self:Due(deadline) then
        self.resumeAfterPoll=true
        self.cursor=(self.cursor-2)%#self.catalog+1
        return false
      end
    end
    self.resumeAfterPoll=nil
    local plugin=self.instances[id]
    if plugin and plugin.enabled and plugin.update and not self:CleanupPending(id) then
      local now=self:Now()
      if now>=(self.nextRun[id] or 0) then
        local interval=plugin.intervalMs or self:Get(id).scanIntervalMs or 2000
        local ok,err,delay=self:Poll(id,plugin,interval,deadline)
        self.nextRun[id]=now+delay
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
