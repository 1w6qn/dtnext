-- One record owns each generation's lifecycle, callback faults and schedule.
local Host={}
Host.__index=Host
local Record={}
Record.__index=Record

function Host.new()
  return setmetatable({
    revision=1, records={}, callbackDepth=0, cursor=1, framePlugins={},
    budgetMs=dtnext.metrics().updateBudgetMs,
  },Host)
end

function Host:Changed(message)
  if message~=nil then self.message=tostring(message) end
  self.revision=self.revision+1
end

function Host:NewRecord(id,kind,instance)
  return setmetatable({id=id,kind=kind,instance=instance,phase='stopped',nextRun=0},Record)
end

function Host:Attach(record)
  assert(not self.records[record.id],'插件已注册：'..record.id)
  self.records[record.id]=record
  if record.kind=='package' then self.localOrder=nil end
end

function Host:DetachPackage(record)
  assert(record.kind=='package' and self.records[record.id]==record and record.phase=='stopped')
  self.records[record.id]=nil
  self.localOrder=nil
end

function Host:Instance(id)
  local record=self.records[id]
  -- 本地包只经 dependency() 提供导出，卸载顺序和代次检查依赖声明的关系。
  if record and (record.kind=='builtin' or record.kind=='child') then return record.instance end
end

function Host:Ids()
  local ids={}
  for id,r in pairs(self.records) do
    if r.instance and (r.kind=='builtin' or r.kind=='child') then ids[#ids+1]=id end
  end
  table.sort(ids)
  return ids
end

function Host:HasInstances()
  for _,r in pairs(self.records) do
    if r.instance then return true end
  end
  return false
end

function Record:changing()
  return self.phase=='starting' or self.phase=='stopping'
end

function Record:pending()
  return self.phase=='cleanup' or (self.kind~='package' and self.instance and self.instance.cleanupPending==true) or false
end

function Record:begin(action)
  assert(not self:changing(),'插件正在切换：'..self.id)
  self.phase=action
  self.applied=false
  self.nextRun,self.polling=0,nil
  self.updateError,self.frameError=nil,nil
end

function Record:finish(phase,err,applied)
  self.phase,self.error,self.applied=phase,err,applied==true
  if phase~='cleanup' then self.cause=nil end
end

function Record:ready(now)
  return not self:changing() and not self:pending() and (not now or now>=self.nextRun)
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
function Host:Poll(id,interval,...)
  local r=assert(self.records[id])
  local started=self:Now()
  if type(interval)~='number' or not (interval>=0 and interval<math.huge) then
    r.nextRun=started+1
    if r.updateError~='无效的更新间隔' then r.updateError='无效的更新间隔'; self:Changed() end
    return false,r.updateError
  end
  local sample=r.polling
  if not sample then
    sample={overruns=0,streak=0,backoffMs=0}
    r.polling=sample
  end
  local ok,err=self:Invoke(r.instance,'update',...)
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
  r.nextRun=started+(interval+sample.backoffMs)/1000
  local fault=not ok and err or nil
  if r.updateError~=fault then r.updateError=fault; self:Changed() end
  return ok,err
end

function Host:DescribePoll(id,row)
  local r=self.records[id]
  local sample=r and r.polling
  row.costMs=sample and sample.costMs or 0
  row.overruns=sample and sample.overruns or 0
  row.backoffMs=sample and sample.backoffMs or 0
  return row
end

-- A battle child can be referenced by its group before its entry has loaded.
function Host:ChildRecord(id)
  local r=self.records[id]
  if not r then
    r=self:NewRecord(id,self:IsBattleChild(id) and 'child' or 'resource')
    self:Attach(r)
  end
  return r
end

function Host:Register(plugin,expected)
  assert(self.callbackDepth==0 and not self.inLifecycle,'切换或回调中不能注册插件')
  local id=plugin.name
  assert(not expected or id==expected,'入口与插件 ID 不匹配')
  assert(self.config.plugins[id],'未声明的插件：'..tostring(id))
  if self:IsBattleChild(id) then
    local r=self:ChildRecord(id)
    assert(not r.instance,'插件已注册：'..id)
    r.instance=plugin
  else
    self:Attach(self:NewRecord(id,'builtin',plugin))
  end
  if not self:IsBattleChild(id) or self:Instance('battle') then
    local ok,err=self:Apply(id)
    if not ok then dtnext.emit(id,'error',tostring(err)) end
  end
  return plugin
end

function Host:Controller(id)
  local r=self.records[id]
  return r and r.controller
end

function Host:Owner(id)
  return self:IsBattleChild(id) and 'battle' or id
end

function Host:Busy(id)
  local owner=self:Owner(id)
  local r=self.records[owner]
  local group=owner=='battle' and r and r.instance
  return (r and r:changing()) or self.refreshing or (self.inLifecycle and self.callbackDepth>0)
    or (group and group.transitioning and group:transitioning())
end

function Host:CleanupPending(id)
  local r=self.records[id]
  return r and r:pending() or false
end

function Host:FrameFailed(id)
  local r=self.records[id]
  return r~=nil and r.frameError~=nil
end

function Host:Blocked(id)
  local owner=self:Owner(id)
  if self:Busy(id) or self.inLifecycle=='shutdown' then return '插件正在切换：'..owner end
  local group=self.records[owner]
  if group and group:pending() then return group.error or '插件等待清理：'..owner end
  local r=self.records[id]
  if r and (r.kind=='child' or r.kind=='resource' or r.kind=='package') then
    if r.error or r.updateError then return r.error or r.updateError end
    if r:pending() then return '插件等待清理：'..id end
  end
end

function Host:RuntimeState(id)
  local r=self.records[id]
  local plugin=r and r.instance
  local pending=r and r:pending() or false
  local isLocal=r and r.kind=='package'
  local running=isLocal and r.phase=='running' or (not isLocal and plugin and plugin.enabled==true) or false
  local fault=not isLocal and plugin and (running or pending) and plugin.error
  local controller=r and r.controller
  local err=(controller and controller.error) or (id=='battle' and fault)
    or (r and (r.frameError or r.error or fault or r.updateError or r.controllerError)) or self:Blocked(id)
  local phase=pending and 'cleanup' or self:Busy(id) and 'transition' or err and 'error'
    or not plugin and 'unloaded' or running and 'running' or 'stopped'
  return self:DescribePoll(id,{id=id,phase=phase,running=running,reloadPolicy=self:ReloadPolicy(id),
    installed=not isLocal and plugin and plugin.installed==true or false,
    applied=not pending and r~=nil and r.applied==true and not (controller and (controller:deferApply() or controller.error)),
    cleanupPending=pending,rollbackPending=r~=nil and r.rollback~=nil,error=err})
end

local function stop(self,r,force,cause)
  local plugin=r.instance
  local needed=force or r:pending() or (plugin and (plugin.enabled or plugin.installed))
  cause=cause or r.cause
  r:begin('stopping')
  if plugin and needed then
    local ok,err=self:Invoke(plugin,'disable')
    if not ok or plugin.enabled or plugin.installed or plugin.cleanupPending then
      local reason=not ok and err or '插件未完成停用'
      r.cause=cause
      r:finish('cleanup',cause and (cause..'; cleanup: '..reason) or reason)
      return false,r.error
    end
  end
  if r.rollback then r.instance,r.rollback=r.rollback,nil end
  r:finish('stopped')
  return true
end

local function start(self,r,settings)
  if r:pending() or r.rollback then
    local ok,err=stop(self,r)
    if not ok then return false,err end
  end
  r:begin('starting')
  local plugin=r.instance
  local running=plugin.enabled
  local ok,err=true,nil
  if plugin.configure then ok,err=self:Invoke(plugin,'configure',settings) end
  if ok and not plugin.enabled then ok,err=self:Invoke(plugin,'enable') end
  if ok and plugin.enabled and not r:pending() then
    r:finish('running',nil,true)
    return true
  end
  local reason=not ok and err or (plugin.cleanupPending and '插件仍待清理' or '插件未进入启用状态')
  r:finish('error',reason)
  -- Keep healthy siblings and live reconfigurations running. A failed first
  -- configuration can own resources even when enable was never reached.
  if r.kind=='builtin' and plugin.enabled and (running or (r.id=='battle' and plugin.hasFaults)) then
    return false,reason
  end
  local stopped,detail=stop(self,r,true,reason)
  if not stopped then return false,detail end
  r:finish('error',reason)
  return false,reason
end

function Host:ApplyChild(id,enabled,settings)
  local r=self:ChildRecord(id)
  if not r.instance then
    if enabled then r:finish('error','子模块未加载') else r:finish('stopped',nil,true) end
  elseif enabled then
    start(self,r,settings)
  elseif stop(self,r) then
    r.applied=true
  end
end

function Host:StopChild(id,cause)
  local r=self:ChildRecord(id)
  local ok=stop(self,r,true,cause)
  if ok and cause then r:finish('error',cause) end
  return ok
end

local function transition(self,id,apply,settings,force)
  if self:Busy(id) then return false,'插件正在切换：'..id end
  local r=self.records[id]
  if not r or r.kind~='builtin' then
    if not apply then return true end
    return false,'插件尚未加载：'..tostring(id)
  end
  if apply and not settings then return false,'插件缺少配置：'..id end
  local ok,err
  if settings and settings.enabled then
    ok,err=self:Call(start,self,r,settings)
  else
    ok,err=self:Call(stop,self,r,force)
    if ok and settings and r.controller and r.instance.configure then
      r:begin('starting')
      ok,err=self:Invoke(r.instance,'configure',settings)
      if ok then r:finish('stopped') else r:finish('error',err) end
    end
    if ok then r.applied=apply end
  end
  if r:changing() then r:finish('cleanup',err) end
  self:Changed()
  local refreshed,detail=pcall(self.RefreshFrames,self)
  if not refreshed then
    r.frameError=self:ErrorText(detail)
    r.applied=false
  end
  if r.frameError then return false,r.frameError end
  if ok and id=='battle' and r.instance.hasFaults then
    r:finish('error',r.instance.error or '战斗子模块异常')
    return false,r.error
  end
  if not ok then return false,err end
  return true
end

function Host:StopBuiltin(id,force)
  return transition(self,self:Owner(id),false,nil,force)
end

function Host:Apply(id)
  if self.inLifecycle=='shutdown' then return false,'插件正在关闭' end
  local controller=self:Controller(id)
  if controller and controller:deferApply() then return true end
  local owner=self:Owner(id)
  return transition(self,owner,true,self:Get(owner))
end

-- A controller suppresses login callbacks before the game's native reset.
-- Actual cleanup follows only once it has released the old session.
function Host:Suspend(id)
  local r=assert(self.records[id])
  assert(r.controller and not self:Busy(id))
  r.instance.enabled=false
  r:finish('stopped')
  self:Changed()
end

function Host:ApplyControlled(id,settings)
  assert(self:Controller(id))
  return transition(self,id,true,settings)
end

-- A callback fault suspends this worker until Apply. Never tear down a live
-- service route here. Battle child faults are already handled by the group.
local function pauseWorker(self,r,err)
  if r.id~='local-service' then
    local ok=stop(self,r,true,err)
    if ok then r:finish('error',err) end
  end
  r.applied=false
  self:Changed()
end

local function frameError(self,plugin,err)
  local r=self.records[plugin.name]
  local message=self:ErrorText(err)
  pauseWorker(self,r,message)
  r.frameError=message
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
    local r=self.records[id]
    local plugin=r and r.instance
    if plugin and not r:pending() and not r.frameError and not r.updateError then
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
    if plugin.enabled and not self:FrameFailed(plugin.name) and not self:CleanupPending(plugin.name) then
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
    local r=self.records[id]
    local controller=r and r.controller
    if controller and not self.resumeAfterPoll then
      local ok,err=self:Invoke(controller,'poll')
      local fault=not ok and err or nil
      if r.controllerError~=fault then
        r.controllerError=fault
        self:Changed()
      end
      if self:Due(deadline) then
        self.resumeAfterPoll=true
        self.cursor=(self.cursor-2)%#self.catalog+1
        return false
      end
    end
    self.resumeAfterPoll=nil
    local plugin=r and r.instance
    if plugin and plugin.enabled and plugin.update and not r.updateError and not r.frameError and r:ready(self:Now()) then
      local interval=tonumber(plugin.intervalMs or self:Get(id).scanIntervalMs) or 2000
      if not (interval>=0 and interval<math.huge) then interval=2000 end
      local ok,err=self:Poll(id,interval,deadline)
      if not ok then
        pauseWorker(self,r,err)
        self:RefreshFrames()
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
