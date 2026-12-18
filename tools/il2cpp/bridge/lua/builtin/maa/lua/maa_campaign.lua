-- Explicit, bounded multi-run orchestration. Native menu actions are delegated
-- to navigation; only the battle runner may issue battle operations.
local C={}
local R={}; R.__index=R
local function number(v) return type(v)=='number' and v==v and math.abs(v)<math.huge end
local function live(self) return self.status=='running' or self.status=='paused' end
local function call(object,method,...)
  local ok,value,reason=pcall(object[method],object,...)
  if not ok then return nil,tostring(value) end
  return value,reason
end
function C.new(plan,navigation,battle,options)
  local frozen={}
  for key,value in pairs(options or {}) do frozen[key]=value end
  return setmetatable({plan=plan,navigation=navigation,battle=battle,options=frozen,status='ready',
    phase='idle',completedRuns=0,runIndex=1,runCount=frozen.maaRunCount or 1,logs={},seenResults={}},R)
end
function R:log(value)
  self.logs[#self.logs+1]=tostring(value):sub(1,600)
  if #self.logs>40 then table.remove(self.logs,1) end
end
function R:change(phase,now)
  self.phase=phase; self.phaseStarted=now; self.ticket={}; self.missingBattleAt=nil
  local labels={navigate='自动选择关卡',formation='自动准备编队',start='等待原生开战',battle='执行战斗作业',
    await_result='等待原生结算',settle='确认结算并返回关卡'}
  self.message=string.format('第 %d/%d 次：%s',self.runIndex,self.runCount,labels[phase] or phase)
  self:log(self.message)
end
function R:cleanup(context)
  if not self.cleanupPending then return true end
  local errors={}
  if self.engine and self.engine.cleanupPending then
    local ok,err=self.engine:cleanup(self.lastBattleContext)
    if not ok then errors[#errors+1]=tostring(err) end
  end
  local ok,err=call(self.navigation,'finish',context or self.lastContext)
  if ok==false or (ok==nil and err~=nil) then errors[#errors+1]=tostring(err or '导航清理失败') end
  if #errors>0 then self.cleanupError=table.concat(errors,'；'); return nil,self.cleanupError end
  self.cleanupPending=false; self.cleanupError=nil; return true
end
function R:finish(status,message,context)
  self.status=status; self.message=tostring(message); self:log(self.message)
  if self.engine and (self.engine.status=='running' or self.engine.status=='paused') then
    self.engine:stop(self.lastBattleContext,self.message)
  end
  self.cleanupPending=true
  local ok,err=self:cleanup(context)
  if not ok then self.status='error'; self.message='作战已停止，清理待恢复：'..tostring(err) end
  return status=='completed' and ok or nil,self.status=='error' and self.message or nil
end
function R:start(context)
  if live(self) or self.cleanupPending then return nil,self.cleanupError or '自动作战正在运行' end
  if not context or not number(context.clock) then return nil,'无法核实当前界面与时钟' end
  if context.screen~='menu' and context.screen~='stage' and context.screen~='squad' then
    return nil,'请在主界面、关卡准备或编队界面启动自动作战'
  end
  if not number(self.runCount) or self.runCount%1~=0 or self.runCount<1 or self.runCount>999 then return nil,'作战次数必须为 1～999' end
  local selection,err=call(self.navigation,'prepare',self.plan,self.options)
  if not selection then return nil,err or '关卡／编队预检失败' end
  if type(selection.stageId)~='string' or selection.stageId=='' then return nil,'无法核实目标关卡身份' end
  self.selection=selection; self.lastContext=context; self.lastClock=context.clock
  self.status='running'; self.completedRuns=0; self.runIndex=1; self.seenResults={}; self.logs={}
  self.engine=nil; self.runToken=nil; self.runBattleId=nil; self:change('navigate',context.clock)
  return true
end
function R:stop(context,reason)
  if live(self) or self.cleanupPending then self:finish('stopped',reason or '自动作战已停止；不会启动下一场',context) end
  return not self.cleanupPending,self.cleanupError
end
function R:pause(now)
  if self.status~='running' or not number(now) or now<self.lastClock then return nil,'当前无法暂停自动作战' end
  if self.engine and self.engine.status=='running' then
    local ok,err=self.engine:pause(now); if not ok then return nil,err end
  end
  self.status='paused'; self.pauseAt=now; self.message='自动作战已暂停；不再发送新的选关／编队／战斗操作'
  return true
end
function R:resume(context)
  if self.status~='paused' then return nil,'自动作战未暂停' end
  if not context or not number(context.clock) or context.clock<self.pauseAt then return nil,'无法核实继续时的界面／时钟' end
  if self.engine and self.engine.status=='paused' then
    if context.screen=='battle' and (context.battleToken==nil or context.battleToken==self.runToken) then
      local ok,err=self.engine:resume(context.clock); if not ok then return nil,err end
    elseif context.screen=='result' then self.phase='await_result'
    else return self:finish('error','暂停期间离开或切换战斗，已停止自动作战',context) end
  end
  self.phaseStarted=self.phaseStarted+context.clock-self.pauseAt
  self.lastClock=context.clock; self.pauseAt=nil; self.status='running'; self.message='自动作战继续'
  return true
end
function R:acceptResult(context)
  if context.screen~='result' then return false end
  if not self.runToken then error('尚未观察到本轮战斗，拒绝接管无关结算',0) end
  if context.battleToken~=nil and context.battleToken~=self.runToken then error('结算战斗对象与本轮不一致',0) end
  if self.runBattleId~=nil and context.battleId~=nil and self.runBattleId~=context.battleId then error('结算战斗编号与本轮不一致',0) end
  local sameToken=context.battleToken~=nil and context.battleToken==self.runToken
  local sameId=self.runBattleId~=nil and context.battleId~=nil and self.runBattleId==context.battleId
  if not sameToken and not sameId then error('无法将结算关联到本轮战斗，自动作战停止',0) end
  if context.stageId~=self.selection.stageId then error('结算关卡与作业不符',0) end
  if context.resultToken==nil then error('无法核实结算唯一身份',0) end
  if self.seenResults[context.resultToken] then error('重复结算身份，未启动下一场',0) end
  if context.result~='victory' then error(context.result=='defeat' and '本轮战斗失败，已停止连续作战' or '无法核实战斗胜利结果',0) end
  if self.engine and self.engine.status=='error' then error(self.engine.message,0) end
  if self.engine and self.engine.status~='completed' then
    self.engine:finish('completed','原生结算已确认本轮战斗结束',self.lastBattleContext)
  end
  if self.engine and self.engine.cleanupPending then error(self.engine.cleanupError,0) end
  self.seenResults[context.resultToken]=true; self.completedRuns=self.completedRuns+1
  self:change('settle',context.clock)
  return true
end
function R:tickInner(context)
  if not context or not number(context.clock) or context.clock<self.lastClock then error('导航状态消失或时钟倒退',0) end
  self.lastContext=context; self.lastClock=context.clock
  if context.screen=='blocked' then error(context.message or '原生界面阻止继续作战',0) end
  if self.status=='paused' then
    if self.runToken and context.screen=='battle' and context.battleToken~=nil and context.battleToken~=self.runToken then
      error('暂停期间战斗已切换',0)
    end
    return
  end
  if self.phase=='battle' or self.phase=='await_result' then
    if context.screen=='result' and context.resultPending==true then
      if self.phase~='await_result' then self:change('await_result',context.clock)
      elseif context.clock-self.phaseStarted>90 then error('等待原生结算数据超时',0) end
      self.message=context.message or '等待原生结算数据完成，不提前计入胜场'
      return
    end
    if self:acceptResult(context) then return end
    -- The native controller can finish before the settlement view is mounted.
    -- This is only a bounded wait for the same battle, never a result receipt.
    if context.screen=='battle_ending' and self.runBattleId~=nil and context.battleId==self.runBattleId
      and context.stageId==self.selection.stageId then
      if self.phase~='await_result' then self:change('await_result',context.clock) end
      if context.clock-self.phaseStarted>90 then error('等待原生结算超时',0) end
      return
    end
    if self.missingBattleAt and context.clock-self.missingBattleAt>90 then error('战斗／结算状态持续不可读，等待超时',0) end
    if context.screen=='battle' then
      if self.runToken and context.battleToken~=nil and context.battleToken~=self.runToken then error('当前战斗已被替换',0) end
      if self.runBattleId and context.battleId and context.battleId~=self.runBattleId then error('本轮战斗身份已改变',0) end
      self.runToken=self.runToken or context.battleToken; self.runBattleId=self.runBattleId or context.battleId
      if self.phase=='battle' and self.missingBattleAt and context.clock-self.missingBattleAt>15 then error('无法读取本轮原生战斗状态',0) end
    elseif context.screen~='loading' then error('战斗期间离开预期流程，自动作战停止',0) end
    if self.phase=='await_result' and context.clock-self.phaseStarted>90 then error('等待原生结算超时',0) end
    if self.phase=='battle' and not self.engine and context.clock-self.phaseStarted>90 then error('等待战斗加载超时',0) end
    return
  end
  if context.clock-self.phaseStarted>90 then error('自动作战 '..self.phase..' 超时，未重发已接受的操作',0) end
  if context.screen=='battle' and self.phase~='start' then error('尚未完成本轮准备就进入了其他战斗',0) end
  local status,reason=call(self.navigation,'perform',self.phase,self.selection,context,self.ticket)
  if status==nil or status=='error' then error(reason or '原生导航失败',0) end
  if status=='wait' or status=='pending' then self.message=reason or self.message; return end
  if status~='done' then error('未知导航执行状态：'..tostring(status),0) end
  if self.phase=='navigate' then self:change('formation',context.clock)
  elseif self.phase=='formation' then self:change('start',context.clock)
  elseif self.phase=='start' then
    self.runToken=context.battleToken; self.runBattleId=context.battleId
    self:change('battle',context.clock)
  elseif self.phase=='settle' then
    if self.completedRuns>=self.runCount then self:finish('completed','已完成 '..self.completedRuns..' 次自动作战',context)
    else
      self.runIndex=self.completedRuns+1; self.engine=nil; self.lastBattleContext=nil
      self.runToken=nil; self.runBattleId=nil; self:change('navigate',context.clock)
    end
  end
end
function R:tick(context)
  if not live(self) then return end
  local ok,err=pcall(self.tickInner,self,context)
  if not ok then self:finish('error',tostring(err),context) end
end
function R:wantsFrame() return self.status=='running' and self.phase=='battle' end
function R:battleTick(context,reason)
  if not self:wantsFrame() then return end
  if not context then self.missingBattleAt=self.missingBattleAt or self.lastClock; self.message=reason or '等待战斗／结算切换'; return end
  self.missingBattleAt=nil
  if self.runToken and context.token~=self.runToken then return self:finish('error','本轮战斗身份不匹配，已停止',self.lastContext) end
  self.runToken=context.token; self.runBattleId=self.runBattleId or context.battleId; self.lastBattleContext=context
  if not self.engine then
    self.engine=DTNEXT_MAA_RUNNER.new(self.plan,self.battle,{waitTimeoutSeconds=self.options.maaWaitTimeoutSeconds or 300})
    local ok,err=self.engine:start(context)
    if not ok then return self:finish('error',err or '本轮编队／关卡校验失败',self.lastContext) end
  end
  self.engine:tick(context); self.message=self.engine.message
  if self.engine.status=='error' then self:finish('error',self.engine.message,self.lastContext)
  elseif self.engine.status=='completed' then self:change('await_result',context.clock) end
end
DTNEXT_MAA_CAMPAIGN=C
return C
