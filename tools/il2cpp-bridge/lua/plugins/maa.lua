-- Native MAA integration. The old modules are subcomponents, not plugins.
local B=DTNEXT_BATTLE
local M={name='maa',enabled=false,intervalMs=200,options={}}
local C,R,F=DTNEXT_MAA_COPILOT,DTNEXT_MAA_RECRUIT_VIEW,DTNEXT_MAA_FIGHT
function M:configure(options)
  self.options=options
  self.error=nil
  C:configure(options)
  R:configure(options)
  if self.enabled then
    if options.copilotEnabled and not C.enabled then C:enable()
    elseif not options.copilotEnabled and C.enabled then C:disable() end
    if options.recruitOverlay and not R.enabled then R:enable()
    elseif not options.recruitOverlay and R.enabled then R:disable() end
  end
end
function M:enable() self.enabled=true; self:configure(self.options) end
function M:disable()
  self.enabled=false
  F.stop(self.fight)
  -- Release both subcomponents even if the first reports a cleanup failure.
  local a,e=pcall(C.disable,C); local b,f=pcall(R.disable,R)
  if not a or not b then error(tostring(not a and e or f),0) end
end
function M:update()
  F.tick(self.fight)
  local copilotOK,copilotErr=pcall(C.update,C)
  local recruitOK,recruitErr=true,nil
  if R.enabled and B.clock()>=(self.nextRecruit or 0) then
    self.nextRecruit=B.clock()+(R.intervalMs or 500)/1000
    recruitOK,recruitErr=pcall(R.update,R)
  end
  if not copilotOK then self.error=tostring(copilotErr)
  elseif not recruitOK then self.error=tostring(recruitErr)
  else self.error=(self.fight and self.fight.status=='error' and self.fight.message) or C.error end
end
function M:wantsFrame() return self.enabled and C:wantsFrame() end
function M:frame() C:frame() end
function M:view()
  local result=C:view()
  result.fight=F.view(self.fight)
  return result
end
function M:fightAction(action,times)
  if not self.enabled then return nil,'请先启用 MAA 集成' end
  if action=='stop' then
    F.stop(self.fight); return F.view(self.fight)
  elseif action=='start' then
    if self.fight and self.fight.status=='running' then return nil,'已有原生代理任务正在运行' end
    local cp=C:view()
    if cp.status=='running' or cp.status=='paused' then return nil,'请先停止当前作业' end
    local ok,result=pcall(F.start,times or self.options.fightTimes or 1)
    if not ok then return nil,tostring(result) end
    self.fight=result
    return F.view(self.fight)
  end
  return nil,'未知原生代理操作'
end
function M:recruitView() return R end
function M:fightView() return F.view(self.fight) end
local taskActions={
  maaAwardDaily={task='Award',kind='daily'}, maaAwardWeekly={task='Award',kind='weekly'},
  maaAwardMail={task='Award',kind='mail'}, maaAwardCheckIn={task='Award',kind='checkin'},
  maaRecruitPreview={task='Recruit',dryRun=true}, maaCopyDepot={task='Depot'}, maaCopyOperBox={task='OperBox'},
}
local function runTask(p)
  local auto=DTNEXT_AUTOMATION
  if not auto then return nil,'等待原生任务接口加载' end
  if p.task=='Depot' or p.task=='OperBox' then
    local offset=0
    local result={source='native_player_model',rows=B.array()}
    repeat
      local page=auto.dispatch('maa_task',{task=p.task,offset=offset,limit=256})
      for _,row in ipairs(page.rows) do result.rows[#result.rows+1]=row end
      result.currencies=page.currencies
      offset=page.nextOffset
    until not offset
    CS.UnityEngine.GUIUtility.systemCopyBuffer=B.json(result)
    return string.format('已复制 %d 条%s数据',#result.rows,p.task=='Depot' and '仓库' or '干员')
  end
  local result=auto.dispatch('maa_task',p)
  if p.task=='Recruit' then
    if #(result.offeredSpecialTagIds or {})>0 then return '发现特殊标签，保留此槽位，请手动处理' end
    return result.minRarity and string.format('预计至少 %d 星：%s（未提交）',result.minRarity,table.concat(result.targetTagNames,' / '))
      or '未找到满足星级的组合（未提交）'
  end
  if not result.accepted then return nil,'当前没有可提交的领取操作' end
  return '已调用原生领取，请在游戏内确认到账'
end
function M:action(key,payload)
  if not self.enabled then return nil,'请先启用 MAA 集成' end
  if key=='maaFightStart' or key=='maaFightStop' then
    local result,err=self:fightAction(key=='maaFightStart' and 'start' or 'stop')
    if not result then return nil,err end
    return key=='maaFightStart' and ('原生代理已排程：'..result.stageId..' × '..result.total)
      or (result.message or '未运行原生代理')
  end
  if (key=='maaStart' or key=='maaAutoStart') and self.fight and self.fight.status=='running' then
    return nil,'请先停止原生代理任务'
  end
  local task=taskActions[key]
  if task then return runTask(task) end
  return C:action(key,payload)
end
return B.register(M)
