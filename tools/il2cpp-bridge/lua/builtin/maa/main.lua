-- Native MAA integration. The old modules are subcomponents, not plugins.
local B=DTNEXT_BATTLE
local M={name='maa',enabled=false,intervalMs=200,options={}}
local T,D,H,E,P=DTNEXT_MAA_THEME,DTNEXT_MAA_CLOSE,DTNEXT_MAA_SHIFT,DTNEXT_MAA_RERUN,DTNEXT_MAA_PARADOX
local C,R,F,Q,S,V,I=DTNEXT_MAA_COPILOT,DTNEXT_MAA_RECRUIT_VIEW,DTNEXT_MAA_FIGHT,DTNEXT_MAA_RECRUIT_BATCH,DTNEXT_MAA_MALL,DTNEXT_MAA_CREDIT,DTNEXT_MAA_INFRAST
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
  if P then P.stop(self.paradox) end
  if E then E.stop(self.rerun) end
  Q.stop(self.recruit)
  S.stop(self.mall)
  V.stop(self.credit)
  I.stop(self.infrast)
  if H then H.stop(self.shift) end
  if T then T.stop(self.theme) end
  if D then D.stop(self.close) end
  self.closeArm=nil
  -- Release both subcomponents even if the first reports a cleanup failure.
  local a,e=pcall(C.disable,C); local b,f=pcall(R.disable,R)
  if not a or not b then error(tostring(not a and e or f),0) end
end
function M:update()
  if self:rerunBusy() then E.tick(self.rerun); return end
  if self:paradoxBusy() then
    P.tick(self.paradox)
    if not self:paradoxBusy() and DTNEXT_MANAGER then DTNEXT_MANAGER:RefreshFrames() end
    return
  end
  if D then D.tick(self.close) end
  if self:closeBusy() then return end
  if H then H.tick(self.shift) end
  if self:shiftBusy() then return end
  F.tick(self.fight)
  S.tick(self.mall)
  V.tick(self.credit)
  I.tick(self.infrast)
  if T then T.tick(self.theme) end
  local recruitWasBusy=Q.pending(self.recruit)
  if recruitWasBusy then Q.tick(self.recruit,DTNEXT_AUTOMATION.recruitPlan) end
  local copilotOK,copilotErr=true,nil
  if not recruitWasBusy then copilotOK,copilotErr=pcall(C.update,C) end
  local recruitOK,recruitErr=true,nil
  if R.enabled and B.clock()>=(self.nextRecruit or 0) then
    self.nextRecruit=B.clock()+(R.intervalMs or 500)/1000
    recruitOK,recruitErr=pcall(R.update,R)
  end
  if not copilotOK then self.error=tostring(copilotErr)
  elseif not recruitOK then self.error=tostring(recruitErr)
  else self.error=(self.infrast and self.infrast.status=='error' and self.infrast.message)
    or (self.credit and self.credit.status=='error' and self.credit.message)
    or (self.mall and self.mall.status=='error' and self.mall.message)
    or (self.recruit and self.recruit.status=='error' and self.recruit.message)
    or (self.fight and self.fight.status=='error' and self.fight.message) or C.error end
end
function M:wantsFrame() return self.enabled and not self:rerunBusy() and (self:paradoxBusy() or C:wantsFrame()) end
function M:frame()
  if self:paradoxBusy() then P.frame(self.paradox)
  elseif not self:rerunBusy() then C:frame() end
end
function M:view()
  local result=C:view()
  result.fight=F.view(self.fight)
  result.recruit=Q.view(self.recruit)
  result.mall=S.view(self.mall)
  result.credit=V.view(self.credit)
  result.infrast=I.view(self.infrast)
  if H then result.shift=H.view(self.shift) end
  if T then result.theme=T.view(self.theme) end
  if D then result.close=D.view(self.close) end
  if E then result.rerun=E.view(self.rerun) end
  if P then result.paradox=P.view(self.paradox) end
  return result
end
-- Expose only the active local job identity, its safe stop action and a label
-- to the common task ledger. Never publish the job object to the UI or API.
local owners={
  {'paradox','maaParadoxStop','悖论模拟'}, {'rerun','maaRerunStop','复刻活动'},
  {'fight','maaFightStop','代理作战'}, {'recruit','maaRecruitBatchStop','公招'},
  {'shift','maaShiftStop','基建换班'}, {'infrast','maaInfrastStop','基建'},
  {'credit','maaCreditStop','信用访问'}, {'mall','maaMallStop','信用商店'},
  {'theme','maaThemeStop','主题切换'}, {'close','maaCloseStop','退出倒计时'}}
local running={running=true,stopping=true,queued=true,paused=true,pending=true,requested=true}
function M:clientOwner()
  for _,d in ipairs(owners) do
    local job=self[d[1]]
    if job and running[job.status] then
      return job,d[2],d[3]
    end
  end
  local cp=C.search or C.campaign or C.engine
  if C.search or C.importing or running[(cp or C).status] then return cp or C,'maaStop','MAA 作业' end
  if DTNEXT_MAA_PROGRESS and DTNEXT_MAA_PROGRESS.pendingReceipt and DTNEXT_MAA_PROGRESS.pendingReceipt() then
    return DTNEXT_MAA_PROGRESS,nil,'养成回执'
  end
end
function M:paradoxBusy() return P and P.pending(self.paradox) or false end
function M:paradoxAction(action)
  if not self.enabled or not P then return nil,'悖论模拟模块不可用' end
  if action=='status' then return P.view(self.paradox) end
  if action=='stop' then
    P.stop(self.paradox)
    if DTNEXT_MANAGER then DTNEXT_MANAGER:RefreshFrames() end
    return P.view(self.paradox)
  end
  if action~='start' and action~='inspect' then return nil,'未知悖论操作' end
  if action=='start' then
    local cp=C:view()
    if self:paradoxBusy() or self:rerunBusy() or self:closeBusy() or self:shiftBusy() or self:themeBusy()
      or (self.shift and self.shift.sent) or I.pending(self.infrast) or self:creditBusy()
      or (self.mall and self.mall.inFlight) or self:recruitBusy() or F.view(self.fight).status=='running'
      or cp.busy or cp.status=='running' or cp.status=='paused'
      or (DTNEXT_MAA_PROGRESS and DTNEXT_MAA_PROGRESS.status().status=='pending') then return nil,'请先结束当前 MAA 任务' end
  end
  local ok,job=pcall(P.start,action=='inspect')
  if not ok then return nil,tostring(job) end
  if action=='inspect' then return job end
  self.paradox=job
  if DTNEXT_MANAGER then DTNEXT_MANAGER:RefreshFrames() end
  return P.view(job)
end
function M:rerunBusy() return E and E.pending(self.rerun) or false end
function M:rerunAction(action)
  if not self.enabled or not E then return nil,'复刻任务模块不可用' end
  if action=='status' then return E.view(self.rerun) end
  if action=='stop' then E.stop(self.rerun); return E.view(self.rerun) end
  if action~='start' then return nil,'未知复刻活动任务操作' end
  local cp=C:view()
  if self:paradoxBusy() or self:rerunBusy() or self:closeBusy() or self:themeBusy() or self:shiftBusy()
    or (self.shift and self.shift.sent) or I.pending(self.infrast)
    or self:creditBusy() or (self.mall and self.mall.inFlight) or self:recruitBusy()
    or (self.fight and self.fight.status=='running') or cp.busy or cp.status=='running' or cp.status=='paused'
    or (DTNEXT_MAA_PROGRESS and DTNEXT_MAA_PROGRESS.status().status=='pending') then
    return nil,'请先结束当前 MAA 任务并核对回执'
  end
  local ok,result=pcall(function()
    if E.outstanding(self.rerun) then error('上一次复刻任务领奖尚无回执；不会再次提交，请返回活动重新核对',0) end
    return E.start()
  end)
  if not ok then return nil,tostring(result) end
  self.rerun=result
  return E.view(result)
end
function M:fightAction(action,times,stage,difficulty,dropTargets,pauseForSanity,medicine,batchSize)
  if not self.enabled then return nil,'请先启用 MAA 集成' end
  if action=='status' then return F.view(self.fight) end
  if action=='stop' then
    F.stop(self.fight); return F.view(self.fight)
  elseif action=='start' then
    if I.pending(self.infrast) then return nil,'请先停止基建任务' end
    if self:creditBusy() or (self.mall and self.mall.inFlight) then return nil,'请先停止信用商店任务并等待回执' end
    if self:recruitBusy() then return nil,'请先停止公招队列' end
    if self.fight and self.fight.status=='running' then return nil,'已有原生代理任务正在运行' end
    local cp=C:view()
    if cp.searching or cp.status=='running' or cp.status=='paused' then return nil,'请先停止当前作业' end
    local ok,result=pcall(F.start,times or self.options.fightTimes or 1,stage,difficulty,dropTargets,pauseForSanity,medicine,batchSize)
    if not ok then return nil,tostring(result) end
    self.fight=result
    return F.view(self.fight)
  end
  return nil,'未知原生代理操作'
end
function M:recruitView() return R end
function M:fightView() return F.view(self.fight) end
function M:fightReport(offset,limit) return F.report(self.fight,offset,limit) end
function M:recruitBusy() return Q.pending(self.recruit) end
function M:recruitStatus() return Q.view(self.recruit) end
function M:creditBusy() return S.pending(self.mall) or V.pending(self.credit) end
function M:closeBusy()
  return self.close and (self.close.status=='queued' or self.close.status=='requested')
end
function M:closeAction(action,client,enabled,confirm)
  if not self.enabled then return nil,'请先启用 MAA 集成' end
  if action=='status' then return D.view(self.close) end
  if action=='stop' then
    self.closeArm=nil; D.stop(self.close); return D.view(self.close)
  end
  if action~='start' then return nil,'未知关停操作' end
  if enabled and client and client~='' then
    local cp=C:view()
    if self:shiftBusy() or (self.shift and self.shift.sent) or self:themeBusy() or I.pending(self.infrast) or self:creditBusy() or self:recruitBusy()
      or (self.mall and self.mall.inFlight)
      or (self.fight and self.fight.status=='running') or cp.busy or cp.status=='running' or cp.status=='paused' then
      return nil,'请先结束当前 MAA 任务并核对回执'
    end
    local progress=DTNEXT_MAA_PROGRESS
    if progress and progress.status().status=='pending' then return nil,'请等待干员养成回执' end
  end
  local job=D.start(self.close,client,enabled,confirm)
  if job.status=='queued' then self.close=job; self.closeArm=nil end
  return D.view(job)
end
function M:themeBusy() return T and T.pending(self.theme) end
function M:themeAction(action,names)
  if not self.enabled then return nil,'请先启用 MAA 集成' end
  if action=='status' then return T.view(self.theme) end
  if action=='stop' then T.stop(self.theme); return T.view(self.theme) end
  if action=='list' then return T.list() end
  if action~='start' then return nil,'未知主题任务操作' end
  local cp=C:view()
  if self:themeBusy() or I.pending(self.infrast) or self:recruitBusy() or self:creditBusy()
    or (self.fight and self.fight.status=='running') or cp.busy or cp.status=='running' or cp.status=='paused' then
    return nil,'请先停止当前 MAA 任务'
  end
  self.theme=T.start(names==nil and self.options.themeCandidates or names)
  return T.view(self.theme)
end
function M:shiftBusy() return H and H.pending(self.shift) end
function M:shiftAction(action,opts)
  if not H or not self.enabled then return nil,'请先启用 MAA 集成' end
  if action=='shift_status' then return H.view(self.shift,true) end
  if action=='shift_stop' then H.stop(self.shift); return H.view(self.shift) end
  local cp=C:view()
  if self:closeBusy() or self:themeBusy() or self:shiftBusy() or I.pending(self.infrast)
    or (self.infrast and self.infrast.sent and self.infrast.status~='completed')
    or self:creditBusy() or self:recruitBusy() or (self.fight and self.fight.status=='running')
    or cp.busy or cp.status=='running' or cp.status=='paused' then
    return nil,'请先结束其它 MAA 任务并核对基建回执'
  end
  if action=='shift_plan' then self.shift=H.plan(self.shift,opts)
  elseif action=='shift_apply' then H.apply(self.shift,opts.planId)
  else return nil,'未知换班操作' end
  return H.view(self.shift,true)
end
function M:infrastStatus() return I.view(self.infrast) end
function M:infrastAction(action,opts)
  if not self.enabled then return nil,'请先启用 MAA 集成' end
  if action=='inspect' then return I.inspect() end
  if action=='presets' then return I.presets(opts.slotId) end
  if action=='status' then return I.view(self.infrast) end
  if action=='stop' then I.stop(self.infrast); return I.view(self.infrast) end
  if I.pending(self.infrast) or self:creditBusy() or self:recruitBusy() or (self.fight and self.fight.status=='running') then
    return nil,'请先停止当前 MAA 队列'
  end
  local cp=C:view()
  if cp.searching or cp.status=='running' or cp.status=='paused' then return nil,'请先停止当前作业' end
  if self.shift and self.shift.sent then return nil,'请先核对上一次基建换班回执' end
  local job,result=I.start(action,opts,self.infrast)
  if result then return result end
  self.infrast=job
  return I.view(job)
end
function M:mallStatus()
  if V.pending(self.credit) or (self.credit and not S.pending(self.mall)) then return V.view(self.credit) end
  return S.view(self.mall)
end
function M:mallAction(action,opts)
  if not self.enabled then return nil,'请先启用 MAA 集成' end
  if action=='list' then return S.list() end
  if action=='status' then return S.view(self.mall) end
  if action=='batch_stop' then S.stop(self.mall); return S.view(self.mall) end
  if action=='friends' then return V.friends() end
  if action=='credit_status' then return V.view(self.credit) end
  if action=='credit_stop' then V.stop(self.credit); return V.view(self.credit) end
  if I.pending(self.infrast) or self:creditBusy() or self:recruitBusy() or (self.fight and self.fight.status=='running') then
    return nil,'请先停止当前 MAA 队列'
  end
  local cp=C:view()
  if cp.searching or cp.status=='running' or cp.status=='paused' then return nil,'请先停止当前作业' end
  if action=='claim' or action=='visit_start' then
    local job,result=V.start(action=='claim' and 'claim' or 'visit',opts,self.credit)
    if result then return result end
    self.credit=job
    return V.view(job)
  end
  if action=='buy' then
    if self.mall and self.mall.inFlight then return nil,'请回到信用商店列表核对上次采购，再使用批量入口' end
    return S.buy(opts)
  end
  if action=='batch_start' then
    local job,preview=S.start(opts,self.mall)
    if preview then return preview end
    self.mall=job
    return S.view(job)
  end
  return nil,'未知信用商店操作'
end
function M:recruitAction(action,opts)
  if not self.enabled then return nil,'请先启用 MAA 集成' end
  if action=='slots' then return {rows=Q.list()} end
  if action=='status' then return Q.view(self.recruit) end
  if action=='batch_stop' then Q.stop(self.recruit); return Q.view(self.recruit) end
  if I.pending(self.infrast) then return nil,'请先停止基建任务' end
  if self:creditBusy() then return nil,'请先停止信用商店任务' end
  if self:recruitBusy() then return nil,'已有公招任务正在运行' end
  local cp=C:view()
  if cp.searching or cp.status=='running' or cp.status=='paused' or (self.fight and self.fight.status=='running') then
    return nil,'请先停止作战任务'
  end
  if action=='refresh' then
    Q.refresh(DTNEXT_AUTOMATION.recruitPlan)
    return {requested=true,message='请在游戏里确认或取消刷新；尚未提交'}
  end
  self.recruit=Q.start(action,opts)
  return Q.view(self.recruit)
end
local taskActions={
  maaAwardDaily={task='Award',kind='daily'}, maaAwardWeekly={task='Award',kind='weekly'},
  maaAwardMail={task='Award',kind='mail'}, maaAwardCheckIn={task='Award',kind='checkin'},
  maaRecruitPreview={task='Recruit',dryRun=true}, maaCopyDepot={task='Depot'}, maaCopyOperBox={task='OperBox'}, maaCopyOperProgress={task='OperProgress'},
}
local function runTask(p)
  local auto=DTNEXT_AUTOMATION
  if not auto then return nil,'等待原生任务接口加载' end
  if p.task=='Depot' or p.task=='OperBox' or p.task=='OperProgress' then
    local offset=0
    local result={source='native_player_model',rows=B.array()}
    repeat
      local page=auto.dispatch('maa_task',{task=p.task,offset=offset,limit=256})
      for _,row in ipairs(page.rows) do result.rows[#result.rows+1]=row end
      result.currencies=page.currencies
      offset=page.nextOffset
    until not offset
    local json=B.json(result)
    if #json>1048576 then return nil,'数据太大，请用 API 分页导出' end
    CS.UnityEngine.GUIUtility.systemCopyBuffer=json
    local label=p.task=='Depot' and '仓库' or (p.task=='OperProgress' and '干员养成' or '干员')
    return string.format('已复制 %d 条%s数据',#result.rows,label)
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
  if key=='maaParadoxStart' or key=='maaParadoxStop' or key=='maaParadoxStatus' or key=='maaParadoxInspect' then
    local action=({maaParadoxStart='start',maaParadoxStop='stop',maaParadoxStatus='status',maaParadoxInspect='inspect'})[key]
    local result,err=self:paradoxAction(action)
    if not result then return nil,err end
    if action=='inspect' then return '已解锁、未通关的悖论模拟：'..result.total..' 关' end
    return string.format('悖论模拟 %s (%d/%d)：%s',result.status,result.completed or 0,result.total or 0,result.message or '')
  end
  if self:paradoxBusy() then return nil,'请先停止悖论模拟队列' end
  if key=='maaRerunStart' or key=='maaRerunStop' or key=='maaRerunStatus' then
    local action=({maaRerunStart='start',maaRerunStop='stop',maaRerunStatus='status'})[key]
    local result,err=self:rerunAction(action)
    if not result then return nil,err end
    if action=='start' then return '已开始处理复刻活动：'..result.name end
    if action=='stop' then return result.message or '没有运行中的复刻任务' end
    return string.format('%s：已刷 %d 场，已领 %d 项，剩余 %s。%s',
      result.name or '复刻活动',result.battles or 0,result.claimed or 0,
      tostring(result.remaining or '—'),result.message or (result.phase or '未启动'))
  end
  if self:rerunBusy() then return nil,'请先停止复刻活动任务' end
  if C.search and key~='maaStop' then return nil,'请先停止自动找作业' end
  if key=='maaSearchStart' and (self:closeBusy() or self:themeBusy() or self:shiftBusy()
    or (self.shift and self.shift.sent) or (DTNEXT_MAA_PROGRESS and DTNEXT_MAA_PROGRESS.status().status=='pending')) then
    return nil,'请先结束当前 MAA 任务并核对回执'
  end
  if key=='maaClosePrepare' or key=='maaCloseConfirm' or key=='maaCloseStop' or key=='maaCloseStatus' then
    local result,err
    if key=='maaClosePrepare' then
      self.closeArm=nil
      local client=D.client()
      result,err=self:closeAction('start',client,true,false)
      if result then
        self.closeArm={client=client,expires=B.clock()+10}
        return '请在 10 秒内点击「确认退出游戏」'
      end
    elseif key=='maaCloseConfirm' then
      local arm=self.closeArm; self.closeArm=nil
      if not arm or B.clock()>=arm.expires then return nil,'请先点击「准备退出游戏」' end
      result,err=self:closeAction('start',arm.client,true,true)
    else
      result,err=self:closeAction(key=='maaCloseStop' and 'stop' or 'status')
    end
    if not result then return nil,err end
    return result.message or (key=='maaCloseStop' and '已取消确认；没有关停排程' or '当前没有关停排程')
  end
  if self:closeBusy() then return nil,'已有游戏关停排程' end
  if key=='maaShiftPlan' or key=='maaShiftImport' or key=='maaShiftApply' or key=='maaShiftStatus' or key=='maaShiftStop' then
    local p={task='Infrast',action='shift_plan'}
    if key=='maaShiftImport' then
      local text=CS.UnityEngine.GUIUtility.systemCopyBuffer
      if type(text)~='string' or #text==0 or #text>65536 then return nil,'剪贴板需要不超过 64 KiB 的 MAA 排班 JSON' end
      local schedule,err=dtnext.json_decode(text)
      if type(schedule)~='table' then return nil,tostring(err or '无效排班 JSON') end
      p.mode=10000;p.schedule=schedule
    elseif key=='maaShiftApply' then p.action='shift_apply';p.planId=self.shift and self.shift.planId
    elseif key=='maaShiftStatus' then p.action='shift_status'
    elseif key=='maaShiftStop' then p.action='shift_stop' end
    local result=DTNEXT_AUTOMATION.dispatch('maa_task',p)
    if p.action=='shift_plan' then
      CS.UnityEngine.GUIUtility.systemCopyBuffer=B.json(result)
      return '换班预览已复制：'..result.total..' 次房间进驻；尚未提交'
    end
    return result.message or string.format('换班：%s（%d/%d）',result.status,result.completed or 0,result.total or 0)
  end
  if self:shiftBusy() then return nil,'正在进行基建换班' end
  if key=='maaThemeSave' then
    local names=T.candidates(CS.UnityEngine.GUIUtility.systemCopyBuffer)
    local ok,err=DTNEXT_MANAGER:SetOption('maa','themeCandidates',table.concat(names,'\n'))
    if not ok then return nil,err end
    return '已保存 '..#names..' 个主题候选'
  elseif key=='maaThemeCopy' then
    local result=T.list()
    CS.UnityEngine.GUIUtility.systemCopyBuffer=B.json(result)
    return '已复制 '..#result.themes..' 个原生主题'
  elseif key=='maaThemeStart' or key=='maaThemeStatus' or key=='maaThemeStop' then
    local action=({maaThemeStart='start',maaThemeStatus='status',maaThemeStop='stop'})[key]
    local result,err=self:themeAction(action)
    if not result then return nil,err end
    return result.message or (result.requested and ('目标：'..result.requested..' / '..tostring(result.phase))) or '当前没有主题任务'
  end
  if self:themeBusy() then return nil,'请先停止主页主题任务' end
  if key=='maaFightCopyReport' then
    local report=self:fightReport(0,99)
    if not report then return nil,'没有可导出的刷关任务' end
    local json=B.json(report)
    if #json>1048576 then return nil,'战报太大，请用 API 分页导出' end
    CS.UnityEngine.GUIUtility.systemCopyBuffer=json
    return '已复制 '..report.totalBatches..' 批刷关战报'
  end
  if key=='maaFightStart' or key=='maaFightSelect' or key=='maaFightPauseForSanity' or key=='maaFightStop' then
    local stage
    if key=='maaFightSelect' then
      local clipboard=CS.UnityEngine.GUIUtility.systemCopyBuffer
      stage=type(clipboard)=='string' and clipboard:match('^%s*(.-)%s*$') or nil
      if not stage or #stage>128 or not stage:match('^[%w_%-]+$') then return nil,'请先复制一个关卡代码或关卡 ID' end
    end
    local result,err=self:fightAction(key=='maaFightStop' and 'stop' or 'start',nil,stage,nil,nil,key=='maaFightPauseForSanity')
    if not result then return nil,err end
    return key~='maaFightStop' and ('原生代理已排程：'..result.stageId..' × '..result.total)
      or (result.message or '未运行原生代理')
  end
  local infrastKinds={maaInfrastProducts='products',maaInfrastOrders='orders',maaInfrastTrust='trust'}
  if infrastKinds[key] or key=='maaInfrastStop' then
    local result,err=self:infrastAction(key=='maaInfrastStop' and 'stop' or 'collect',{kind=infrastKinds[key]})
    if not result then return nil,err end
    return result.message or (result.status=='idle' and '没有基建任务' or '已排程基建待办')
  end
  if key=='maaCreditStop' then
    V.stop(self.credit); return self.credit and self.credit.message or '没有信用领取或好友访问任务'
  elseif key=='maaCreditClaim' or key=='maaCreditVisit' then
    local result,err=self:mallAction(key=='maaCreditClaim' and 'claim' or 'visit_start',{maxVisits=10})
    if not result then return nil,err end
    return result.reason or (key=='maaCreditClaim' and '已排程昨日信用领取' or '已排程好友访问（最多 10 人）')
  elseif key=='maaMallStop' then
    S.stop(self.mall)
    return (self.mall and self.mall.message) or '未运行信用采购'
  elseif key=='maaMallCopy' then
    local result=S.list()
    CS.UnityEngine.GUIUtility.systemCopyBuffer=B.json(result)
    return '已复制信用商店商品与余额'
  end
  if key=='maaRecruitCopy' then
    local result=Q.view(self.recruit)
    if result.status=='idle' then return nil,'还没有公招队列结果' end
    CS.UnityEngine.GUIUtility.systemCopyBuffer=B.json(result)
    return '已复制公招结果（'..result.processed..'/'..result.total..'）'
  end
  if key=='maaRecruitBatchPreview' or key=='maaRecruitBatchStart' or key=='maaRecruitBatchStop' then
    local stop=key=='maaRecruitBatchStop'
    local result,err=self:recruitAction(stop and 'batch_stop' or 'batch_start',
      {dryRun=key=='maaRecruitBatchPreview',maxSlots=16})
    if not result then return nil,err end
    return stop and (result.message or '未运行公招队列') or ('公招已排程：'..result.total..' 个空闲槽')
  end
  if key=='maaStart' or key=='maaAutoStart' or key=='maaSearchStart' then
    if I.pending(self.infrast) then return nil,'请先停止基建任务' end
    if self:creditBusy() or (self.mall and self.mall.inFlight) then return nil,'请先停止信用商店任务并等待回执' end
    if self:recruitBusy() then return nil,'请先停止公招队列' end
    if self.fight and self.fight.status=='running' then return nil,'请先停止原生代理任务' end
  end
  local task=taskActions[key]
  if task then return runTask(task) end
  return C:action(key,payload)
end
return B.register(M)
