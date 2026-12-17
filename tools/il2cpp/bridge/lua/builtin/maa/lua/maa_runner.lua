-- Bounded, deterministic MAA scheduling. All observations and game commands
-- belong to an injected adapter; this module never accesses CS or global time.
local E={}
local Runner={}; Runner.__index=Runner
local function number(value) return type(value)=='number' and value==value and math.abs(value)<math.huge end
local function brief(value)
  value=tostring(value or ''):gsub('%c',' ')
  local stop=math.min(#value,480)
  while stop>0 and value:byte(stop+1) and value:byte(stop+1)>=128 and value:byte(stop+1)<192 do stop=stop-1 end
  return value:sub(1,stop)..(#value>stop and '…' or '')
end
function E.new(plan,adapter,options)
  return setmetatable({plan=plan,adapter=adapter,options=options or {},status='ready',index=1,
    phase='idle',logs={},usages={},message='作业已导入，尚未开始'},Runner)
end
function Runner:log(message)
  self.logs[#self.logs+1]=brief(message)
  while #self.logs>40 do table.remove(self.logs,1) end
end
function Runner:cleanup(context)
  if not self.cleanupPending then return true end
  local ok,result,err=pcall(self.adapter.finish,self.adapter,context,self.message)
  if not ok or result==false or (result==nil and err~=nil) then
    self.cleanupError='作业控制参数尚未恢复：'..tostring(not ok and result or err or '未知错误')
    return nil,self.cleanupError
  end
  self.cleanupPending=false; self.cleanupError=nil
  return true
end
function Runner:finish(status,message,context)
  self.status=status; self.message=brief(message); self.phase=status
  self:log(self.message)
  self.cleanupPending=true
  local ok,err=self:cleanup(context)
  if not ok then self.status='error'; self.message=err end
  return status=='completed'
end
function Runner:start(context)
  if self.status=='running' or self.status=='paused' then return nil,'作业正在执行，请先停止' end
  if self.cleanupPending then return nil,self.cleanupError end
  if not self.plan or #self.plan.actions==0 then return nil,'作业没有可执行步骤' end
  if not context or context.token==nil or not number(context.clock) then return nil,'当前没有可核实的战斗时钟／身份' end
  if context.playing~=true or context.finished~=false then return nil,'请先手动进入目标战斗' end
  local ok,bindings,err=pcall(self.adapter.bind,self.adapter,self.plan,context)
  if not ok or not bindings then return nil,tostring(not ok and bindings or err or '编队校验失败') end
  self.bindings=bindings; self.token=context.token; self.map=context.map; self.levelId=context.levelId
  self.startedAt=context.clock; self.lastClock=context.clock; self.pauseShift=0
  self.ms=0; self.waitClock=0; self.lastGamePaused=context.paused
  self.index=1; self.phase='conditions'; self.status='running'; self.logs={}
  self.lastFrame=context.frame; self.stopwatch=nil; self.daemon=false; self.bulletHold=false
  self.step={baseCost=context.cost,started=0,waitStart=0,ticket={}}; self.usages={}; self.autoCursor=0
  for _,oper in ipairs(bindings.operators or {}) do
    self:usePolicy({name=oper.name,location=oper.location,skill_usage=oper.skill_usage or 0,
      skill_times=oper.skill_times or 1},context)
  end
  self.message='已开始；等待首个步骤条件'; self:log(self.message)
  return true
end
function Runner:pause(now)
  if self.status~='running' then return nil,'当前没有运行中的作业' end
  if not number(now) or now<self.lastClock then return nil,'暂停时钟不可核实' end
  self.status='paused'; self.pauseAt=now; self.message='作业已暂停；游戏仍由原生暂停控制'
  return true
end
function Runner:resume(now)
  if self.status~='paused' then return nil,'当前作业未暂停' end
  if not number(now) or now<self.pauseAt then return nil,'继续时钟不可核实' end
  self.pauseShift=self.pauseShift+now-self.pauseAt; self.lastClock=now
  self.status='running'; self.pauseAt=nil; self.message='继续执行作业'
  return true
end
function Runner:stop(context,reason)
  if self.status=='running' or self.status=='paused' or self.cleanupPending then
    self:finish('stopped',reason or '作业已停止；已执行的战斗操作不会回滚',context)
  end
  return not self.cleanupPending,self.cleanupError
end
function Runner:conditions(action,context)
  local function observed(key) if not number(context[key]) then error('无法读取 '..key..'，未忽略作业条件',0) end; return context[key] end
  if action.kills>0 and observed('kills')<action.kills then return false,'等待击杀数 ≥ '..action.kills end
  if action.costs>0 and observed('cost')<action.costs then return false,'等待费用 ≥ '..action.costs end
  if action.cost_changes~=0 then
    if not number(self.step.baseCost) then error('无法读取本步骤起点费用',0) end
    local delta=observed('cost')-self.step.baseCost
    if (action.cost_changes>0 and delta<action.cost_changes) or (action.cost_changes<0 and delta>action.cost_changes) then
      return false,'等待费用变化 '..action.cost_changes
    end
  end
  if action.cooling>=0 and observed('cooling')~=action.cooling then return false,'等待冷却中干员数 = '..action.cooling end
  if action.time_elapsed>0 then
    if not self.stopwatch then error('全局计时器尚未重置',0) end
    if self.ms-self.stopwatch<action.time_elapsed then return false,'等待全局计时 '..action.time_elapsed..' ms' end
  end
  if action.type=='Deploy' and self.adapter.ready then
    local ready,reason=self.adapter:ready(action,self.bindings,context)
    if ready==nil then error(reason or '无法核实部署就绪状态',0) end
    if not ready then return false,reason or '等待部署费用／冷却' end
  end
  return true
end
function Runner:targetKey(target,context)
  if target.key~=nil then return target.key end
  local binding=target.name and self.bindings.names and self.bindings.names[target.name]
  if binding then return binding.key end
  if not target.name and target.location then
    if not number(context.height) or type(context.units)~='table' then error('无法核实技能策略地块的当前干员',0) end
    local row,col=context.height-1-target.location[2],target.location[1]
    local found
    for _,unit in ipairs(context.units) do
      if unit.row==row and unit.col==col then
        if found~=nil then error('技能策略地块的目标干员不唯一',0) end
        if unit.key==nil then error('无法核实技能策略干员身份',0) end
        found=unit.key
      end
    end
    return found
  end
end
function Runner:sameTarget(a,b,context)
  local ak,bk=self:targetKey(a,context),self:targetKey(b,context)
  if ak~=nil and bk~=nil then return ak==bk end
  return a.name~=nil and a.name==b.name
    or (a.location and b.location and a.location[1]==b.location[1] and a.location[2]==b.location[2])
end
function Runner:autoSkills(context,action)
  if context.paused or self.bulletHold or #self.usages==0 then return end
  -- At most one automatic attempt per tick, round-robin without starving later
  -- operators. Explicit Skill calls do not debit automatic skill_times.
  for _=1,#self.usages do
    self.autoCursor=self.autoCursor%#self.usages+1
    local policy=self.usages[self.autoCursor]
    if (policy.pending or policy.usage==1 or (policy.usage==2 and policy.remaining>0)) and self.ms>=policy.nextAt
      and (policy.pending or not (action and (action.type=='Skill' or action.type=='Retreat') and self:sameTarget(policy,action,context))) then
      policy.ticket=policy.ticket or {auto=true,version=policy.version or 0}
      local request={type='Skill',name=policy.name,key=policy.key,location=policy.key==nil and policy.location or nil}
      local ok,status,message=pcall(self.adapter.perform,self.adapter,request,self.bindings,context,policy.ticket)
      if not ok or status=='error' or status==nil then
        error('自动技能失败：'..tostring(not ok and status or message or '无返回状态'),0)
      elseif status=='done' then
        if policy.usage==2 and policy.ticket.version==(policy.version or 0) then policy.remaining=policy.remaining-1 end
        policy.ticket=nil; policy.pending=false; policy.nextAt=self.ms+1500
        self:log('自动技能：'..tostring(policy.name or '指定地块'))
      elseif status=='wait' then
        policy.ticket=nil; policy.pending=false; policy.nextAt=self.ms+100
      elseif status=='pending' then policy.pending=true
      else error('自动技能返回未知状态：'..tostring(status),0) end
      return
    end
  end
end
function Runner:usePolicy(action,context)
  local key=self:targetKey(action,context)
  if action.location and key==nil then return 'wait','等待技能策略地块出现可核实的干员' end
  for _,policy in ipairs(self.usages) do
    if self:sameTarget(policy,action,context) then
      policy.usage=action.skill_usage; policy.remaining=action.skill_times or 1
      policy.key=key or policy.key
      policy.version=(policy.version or 0)+1; policy.nextAt=0
      if not policy.pending then policy.ticket=nil end
      return 'done'
    end
  end
  self.usages[#self.usages+1]={name=action.name,location=action.location,key=key,
    usage=action.skill_usage,remaining=action.skill_times or 1,nextAt=0}
  return 'done'
end
function Runner:perform(action,context)
  if self.bulletHold and action.type~='BulletTime' then
    if self.adapter.releaseBullet then
      local ok,err=self.adapter:releaseBullet(context)
      if not ok then return 'error',err or '无法退出本作业的子弹时间' end
    end
    self.bulletHold=false
  end
  if action.type=='ResetStopwatch' then self.stopwatch=self.ms; return 'done'
  elseif action.type=='Output' then self:log(action.doc); return 'done'
  elseif action.type=='SkillUsage' then return self:usePolicy(action,context)
  elseif action.type=='SkillDaemon' then self.daemon=true; return 'done' end
  return self.adapter:perform(action,self.bindings,context,self.step.ticket)
end
function Runner:advance(context)
  local action=self.plan.actions[self.index]
  self:log(string.format('%d/%d %s 完成%s',self.index,#self.plan.actions,action.type,action.doc~='' and (' · '..action.doc) or ''))
  self.index=self.index+1; self.step={baseCost=context.cost,started=self.ms,waitStart=self.waitClock,ticket={}}; self.phase='conditions'
  if self.daemon or self.index>#self.plan.actions then
    self.phase='daemon'; self.message='动作已完成，按技能策略挂机至本场战斗结束'
  end
end
function Runner:tickInner(context)
  if context.token~=self.token then return self:finish('error','战斗已切换，作业停止；不会在下一场自动重跑',context) end
  if (self.map and context.map~=self.map) or (self.levelId and context.levelId~=self.levelId) then
    return self:finish('error','地图／关卡已切换，作业停止',context)
  end
  if not number(context.clock) or context.clock<self.lastClock then return self:finish('error','战斗时钟发生倒退，作业停止',context) end
  if self.lastFrame and context.frame and context.frame<self.lastFrame then return self:finish('error','战斗帧数重置，作业停止',context) end
  if not context.paused and self.lastGamePaused==false then
    self.waitClock=self.waitClock+(context.clock-self.lastClock)*1000
  end
  self.lastGamePaused=context.paused
  self.lastClock=context.clock; self.lastFrame=context.frame
  self.ms=(context.clock-self.startedAt-self.pauseShift)*1000
  if context.finished then
    return self:finish('completed','本场战斗已结束；作业不会自动重开或选择下一关',context)
  end
  if context.playing~=true then return self:finish('error','当前战斗状态不可执行，作业停止',context) end
  if self.phase=='daemon' then self:autoSkills(context); return end
  local action=self.plan.actions[self.index]
  if not action then self.phase='daemon'; return end
  if not self.step then
    self.step={baseCost=context.cost,started=self.ms,waitStart=self.waitClock,ticket={}}
    self.phase='conditions'
  end
  local step=self.step
  if self.phase=='post_delay' then
    if self.ms>=step.postUntil then self:advance(context) else self.message='等待后置延时' end
    self:autoSkills(context,action); return
  end
  -- Optional local guard is explicit in UI. Wall-clock delays retain MAA's
  -- speed-independent units; pausing this runner freezes its own clock.
  local guard=(self.options.waitTimeoutSeconds or 0)*1000
  if guard>0 and self.phase~='pre_delay' and self.waitClock-step.waitStart>guard then
    return self:finish('error','步骤 '..self.index..' 等待超时：'..self.message,context)
  end
  if self.phase=='conditions' then
    local met,reason=self:conditions(action,context)
    if not met then self.message=reason; self:autoSkills(context,action); return end
    step.preUntil=self.ms+action.pre_delay; self.phase='pre_delay'
  end
  if self.phase=='pre_delay' then
    if self.ms<step.preUntil then self.message='等待前置延时'; self:autoSkills(context,action); return end
    self.phase='execute'; step.executeAt=self.ms; step.started=self.ms; step.waitStart=self.waitClock
  end
  if context.paused then self.message='游戏已暂停，等待原生战斗继续'; return end
  local status,message=self:perform(action,context)
  if status=='error' or status==nil then error(message or '原生动作失败',0) end
  if status=='done' then
    self.bulletHold=action.type=='BulletTime'
    step.postUntil=self.ms+action.post_delay; self.phase='post_delay'
    self.message='动作已确认，等待后置延时'
    if action.post_delay==0 then self:advance(context) end
  elseif status=='wait' then
    self.message=message or '等待动作就绪'
    if action.type=='Skill' and action.skip_if_not_ready then
      self:log('技能尚未就绪，按 skip_if_not_ready 跳过步骤 '..self.index)
      step.postUntil=self.ms+action.post_delay; self.phase='post_delay'
      if action.post_delay==0 then self:advance(context) end
    elseif action.timeout>=0 and action.timeout<2147483647 and self.ms-step.executeAt>=action.timeout then
      self:log('显式 timeout 到达，跳过步骤 '..self.index)
      step.postUntil=self.ms+action.post_delay; self.phase='post_delay'
      if action.post_delay==0 then self:advance(context) end
    end
  elseif status=='pending' then self.message=message or '原生命令已接受，等待战斗状态确认'
  else error('未知动作执行状态：'..tostring(status),0) end
  if self.status=='running' then self:autoSkills(context,action) end
end
function Runner:tick(context)
  if self.status~='running' then return end
  if not context then self:finish('error','战斗上下文已消失，作业停止',nil); return end
  local ok,err=pcall(self.tickInner,self,context)
  if not ok then self:finish('error','步骤 '..self.index..'：'..tostring(err),context) end
end
DTNEXT_MAA_RUNNER=E
return E
