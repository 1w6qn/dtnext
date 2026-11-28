-- Explicit main-thread RNG tools. No hooks, background sampling or automatic rewinds.
local B,R=DTNEXT_BATTLE,DTNEXT_RNG
local M={name='battle-rng',enabled=false,intervalMs=500,options={},checkpoints={}}
local function integer(n,lo,hi)
  return type(n)=='number' and n==n and n%1==0 and n>=lo and n<=hi
end
local function fail(message) error(message,0) end
function M:clear()
  self.controller,self.ui,self.important,self.trivial,self.session=nil,nil,nil,nil,nil
  self.lastFrame,self.lastTime=nil,nil; self.checkpoints={}
end
function M:configure(options) self.options=options or {}; self.error=nil end
function M:enable() self.enabled=true; self.error=nil; self:clear() end
function M:disable()
  self.enabled=false; self:clear(); self.error=nil
  -- An explicit RNG edit is not undone when the feature is disabled.
end
function M:context()
  if not self.enabled then self:clear(); return nil,'请先启用随机序列查看' end
  local c,ui=B.context()
  if not c or not ui or B.get(c,'isFinished',true)~=false or B.get(c,'isPlaying',false)~=true then
    self:clear(); return nil,'等待进行中的普通战斗'
  end
  local kind=CS.Torappu.Battle.BattleController
  local important,trivial=B.get(kind,'randomImp'),B.get(kind,'randomTrivial')
  local time,frame=B.time(c)
  local changed=c~=self.controller or ui~=self.ui or important~=self.important or trivial~=self.trivial
    or (frame and self.lastFrame and frame<self.lastFrame) or (time and self.lastTime and time<self.lastTime)
  if changed or not self.session then
    self:clear()
    DTNEXT_RNG_SESSION_COUNTER=(tonumber(DTNEXT_RNG_SESSION_COUNTER) or 0)+1
    self.session=tostring(DTNEXT_RNG_SESSION_COUNTER)..'@'..tostring(B.clock())
    self.controller,self.ui,self.important,self.trivial=c,ui,important,trivial
  end
  self.lastTime,self.lastFrame=time,frame
  local stream=self.options.rngStream or 'important'
  if stream~='important' and stream~='trivial' then return nil,'未知随机数流' end
  local wrapper=self[stream]
  if not wrapper then return nil,'当前战斗没有所选随机数流；特殊模式需要独立适配' end
  local paused=B.get(ui,'isPaused',false)==true
  return {controller=c,ui=ui,wrapper=wrapper,session=self.session,stream=stream,paused=paused,
    canEdit=paused and self.options.rngAllowEdit==true,time=time,frame=frame}
end
function M:update()
  if self.enabled then self:context() end
end
function M:previewOptions()
  local o=self.options
  return {mode=o.rngMode or 'double',count=o.rngCount or 8,
    probability=(o.rngProbabilityPercent or 50)/100,min=o.rngRangeMin or 0,max=o.rngRangeMax or 100}
end
function M:view()
  local context,err=self:context()
  if not context then return {enabled=self.enabled,available=false,message=err,rows={}} end
  local options=self:previewOptions()
  local result={enabled=true,available=false,stream=context.stream,paused=context.paused,canEdit=context.canEdit,
    mode=options.mode,count=options.count,probability=options.probability,min=options.min,max=options.max,
    advanceCount=self.options.rngAdvanceCount or 1,checkpoint=self.checkpoints[context.stream]~=nil,
    time=context.time,frame=context.frame,rows={}}
  local ok,state=pcall(R.capture,context.wrapper)
  if not ok then result.message=tostring(state); result.canEdit=false; return result end
  result.available=true; result.kind=state.kind; result.fingerprint=R.fingerprint(state)
  local cursor=state.legacy or state.base
  result.cursor,result.cursorP=cursor.inext,cursor.inextp
  local predicted,rows=pcall(R.preview,state,options)
  if predicted then result.rows=rows else result.message='预测不可用：'..tostring(rows) end
  return result
end
local mutations={rngRestore=true,rngAdvance=true,rngReseed=true,rngPaste=true}
local function clipboard()
  local value=CS.UnityEngine.GUIUtility.systemCopyBuffer
  if type(value)~='string' then fail('剪贴板中没有文本') end
  return value
end
function M:perform(key)
  local context,err=self:context(); if not context then fail(err) end
  local state=R.capture(context.wrapper)
  if mutations[key] then
    if self.options.rngAllowEdit~=true then fail('请先在战斗设置中开启“允许修改随机状态”') end
    if not context.paused then fail('请先通过游戏原生暂停功能暂停战斗') end
  end
  if key=='rngCheckpoint' then
    self.checkpoints[context.stream]={session=context.session,wrapper=context.wrapper,state=state}
    return '已保存所选流检查点；恢复仅改变随机状态，不回退战场'
  elseif key=='rngCopy' then
    CS.UnityEngine.GUIUtility.systemCopyBuffer=B.json({format='dtnext-battle-rng',version=1,
      session=context.session,stream=context.stream,state=state})
    return '已复制本场所选流的完整状态；编辑 JSON 后可在暂停时导入'
  elseif key=='rngRestore' then
    local saved=self.checkpoints[context.stream]
    if not saved or saved.session~=context.session or saved.wrapper~=context.wrapper then fail('本场所选流尚无有效检查点') end
    if saved.state.kind~=state.kind then fail('随机数实现已改变，检查点已失效') end
    R.apply(context.wrapper,saved.state)
    return '已恢复所选流随机状态；单位、技能、PRD 与战场时间未回退'
  elseif key=='rngAdvance' then
    local count=self.options.rngAdvanceCount or 1
    if not integer(count,1,10000) then fail('推进次数须为 1～10000 的整数') end
    local advanced=R.advance(state,count)
    R.apply(context.wrapper,advanced)
    return '已推进 '..tostring(count)..' 次 NextDouble 原始抽样'
  elseif key=='rngReseed' then
    local value=clipboard()
    if #value>64 then fail('种子须为有符号 32 位十进制整数') end
    local digits=value:match('^%s*([+-]?%d+)%s*$')
    local seed=digits and tonumber(digits)
    if not integer(seed,-2147483648,2147483647) then fail('种子须为有符号 32 位十进制整数') end
    R.seed(context.wrapper,seed)
    return '已将所选流重置为种子 '..string.format('%.0f',seed)..'；另一条流与 PRD 未重置'
  elseif key=='rngPaste' then
    local value=clipboard()
    if #value>16384 then fail('随机状态 JSON 超过 16 KiB') end
    local data,decodeError=dtnext.json_decode(value)
    if type(data)~='table' then fail('无效随机状态 JSON：'..tostring(decodeError or '需要对象')) end
    for field in pairs(data) do
      if field~='format' and field~='version' and field~='session' and field~='stream' and field~='state' then
        fail('随机状态含未知字段：'..tostring(field))
      end
    end
    if data.format~='dtnext-battle-rng' or data.version~=1 then fail('不支持的随机状态格式') end
    if data.session~=context.session or data.stream~=context.stream then fail('只可导入本场战斗、当前所选流的状态') end
    R.validate(data.state)
    if data.state.kind~=state.kind then fail('随机状态实现不匹配') end
    R.apply(context.wrapper,data.state)
    return '已导入所选流完整状态；未回退单位、技能、PRD 或战场时间'
  end
  fail('未知随机序列操作')
end
function M:action(key)
  local ok,result=pcall(self.perform,self,key)
  if not ok then return nil,tostring(result) end
  return result
end
return B.register(M)
