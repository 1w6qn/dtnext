local Context=assert(DTNEXT_CONTEXT)
-- Imports/enabling never start gameplay. Current-battle Start and automatic
-- campaign Start are separate explicit actions; campaign limits are frozen.
local B,S,E,N=DTNEXT_BATTLE,DTNEXT_MAA_SCHEMA,DTNEXT_MAA_RUNNER,DTNEXT_MAA_NATIVE
local M={enabled=false,intervalMs=200,options={},status='empty',nextFrame=0}
local function frames()
  Context.refreshFrames()
end
local function io(action,payload)
  if not dtnext or not dtnext.copilot_import then return nil,'当前桥 DLL 尚未包含 MAA 导入接口，请正常退出游戏完成更新' end
  local ok,value,err=pcall(dtnext.copilot_import,action,B.json(payload or {}))
  if not ok then return nil,tostring(value) end
  return value,err
end
local function loginData()
  local T=CS.Torappu
  B.privateAccess(T.Network.Networker)
  return B.get(B.get(T.Network.Networker,'instance'),'uid'),B.get(B.get(T.PlayerData,'instance'),'data')
end
local function active(self)
  if self.campaign and (self.campaign.status=='running' or self.campaign.status=='paused') then return true end
  return self.engine and (self.engine.status=='running' or self.engine.status=='paused')
end
local function pending(self)
  return self.campaign and self.campaign.cleanupPending or self.engine and self.engine.cleanupPending
end
local function cleanupError(self)
  return self.campaign and self.campaign.cleanupError or self.engine and self.engine.cleanupError
end
function M:syncCampaign()
  local campaign=self.campaign
  if not campaign then return end
  self.engine=campaign.engine; self.status=campaign.status; self.message=campaign.message
  self.error=campaign.status=='error' and campaign.message or campaign.cleanupError
  self.installed=active(self) or pending(self) or false
end
function M:navigationContext()
  local ok,context,err=pcall(self.navigation.snapshot,self.navigation)
  if not ok then return nil,tostring(context) end
  if context then self.lastNavigationContext=context end
  return context,err
end
function M:configure(options)
  self.options=options or {}
  if self.engine then self.engine.options.waitTimeoutSeconds=self.options.maaWaitTimeoutSeconds or 300 end
end
function M:enable()
  self.enabled=true; self.adapter=self.adapter or N.new(); self.error=nil
  self.nextFrame=0
end
function M:disable()
  self.enabled=false
  if self.campaign then self.campaign:stop(self.lastNavigationContext,'MAA 作业模块已停用；不会启动下一场')
  elseif self.engine then self.engine:stop(self.lastContext,'MAA 作业模块已停用；不回滚已执行操作') end
  if self.importing or self.search then io('clear'); self.importing=false; self.importId=nil; self.search=nil end
  self.error=cleanupError(self)
  self.installed=pending(self) or false
  if self.error then error(self.error,0) end
end
function M:accept(result)
  self.importId=nil; self.importing=false
  if result.status~='ready' then
    self.status='error'; self.error=tostring(result.error or 'MAA 作业导入失败')
    self.plan=nil; self.engine=nil; self.campaign=nil; return nil,self.error
  end
  local plan,err=S.compile(result.content,N.supported)
  if not plan then self.status='error'; self.error=err; self.plan=nil; self.engine=nil; self.campaign=nil; return nil,err end
  self.plan=plan; self.engine=nil; self.campaign=nil; self.status='ready'; self.error=nil; self.source=result.source
  self.message='作业已导入；可执行当前战斗，或按所选队伍与次数自动选关开刷'
  io('clear') -- release the worker's raw JSON; the validated plan is owned here.
  return self.message
end
function M:import(kind,provided)
  if active(self) then return nil,'作业执行／暂停中，请先停止再导入' end
  if pending(self) then return nil,cleanupError(self) end
  local text=provided
  if provided==nil then text=CS.UnityEngine.GUIUtility.systemCopyBuffer end
  if type(text)~='string' then return nil,'作业代码必须是文本' end
  if #text>512*1024 then return nil,'作业文本超过 512 KiB' end
  if #text==0 or text:match('^%s*$') then return nil,'请输入或复制 MAA 分享码、作业 JSON 或本地文件路径' end
  local result,err=io('load',{kind=kind,input=text})
  if not result then return nil,err end
  self.plan=nil; self.engine=nil; self.campaign=nil; self.error=nil; self.source=result.source
  if result.status=='loading' then
    self.importId=result.id; self.importing=true; self.status='loading'; self.message='正在后台导入作业…'
    return self.message
  end
  return self:accept(result)
end
function M:startSearch()
  if active(self) or pending(self) or self.importing or self.search then return nil,'请先结束当前作业操作' end
  if not DTNEXT_MAA_NAVIGATION or not DTNEXT_MAA_CAMPAIGN then return nil,'自动作战模块尚未加载' end
  if self.options.maaAutoSquad==false then return nil,'自动找作业需要先允许 MAA 自动编队' end
  self.navigation=self.navigation or DTNEXT_MAA_NAVIGATION.new()
  local ctx,err=self:navigationContext()
  if not ctx or (ctx.screen~='stage' and ctx.screen~='squad') or type(ctx.stageId)~='string'
      or (ctx.difficulty~=1 and ctx.difficulty~=2) then
    return nil,err or '请先打开目标关卡的准备或编队界面，并选择难度'
  end
  local uid,data=loginData()
  if type(uid)~='string' or uid=='' or data==nil then return nil,'未能核实当前登录账号' end
  local selection=self.navigation:resolveStage({stage_name=ctx.stageId,difficulty=ctx.difficulty,exactStage=true})
  if (B.number(B.get(B.get(data,'status'),'ap')) or -1)<selection.apCost then
    return nil,'理智不足；不会自动使用药剂或源石'
  end
  local options={}; for key,value in pairs(self.options) do options[key]=value end
  local result,requestError=io('search',{stage=ctx.stageId})
  if not result then return nil,requestError end
  self.search={id=result.id,phase='list',uid=uid,stage=ctx.stageId,difficulty=ctx.difficulty,options=options,cursor=0,
    expires=B.clock()+180,code=selection.stageName,level=B.get(selection.stage,'levelId')}
  self.campaign=nil; self.engine=nil; self.status='searching'; self.message='正在检索 PRTS Plus 作业…'; self.error=nil
  return self.message
end
function M:finishSearch(status,message)
  io('clear'); self.search=nil; self.status=status; self.message=message
  self.error=status=='error' and message or nil
end
local function stageAlias(value)
  return type(value)=='string' and value:lower():gsub(string.char(92),'/'):gsub('^.-/level_',''):gsub('^level_','') or nil
end
function M:pollSearch()
  local job=self.search
  if B.clock()>=job.expires then self:finishSearch('error','检索作业超时；未开战'); return end
  local ctx=self:navigationContext()
  local uid=loginData()
  if uid~=job.uid or not ctx or (ctx.screen~='stage' and ctx.screen~='squad')
    or ctx.stageId~=job.stage or ctx.difficulty~=job.difficulty then
    self:finishSearch('stopped','登录账号、关卡或难度已改变；没有开战'); return
  end
  local result,err=io('status')
  if not result or result.id~=job.id then self:finishSearch('error',err or '作业检索已被取消或替换'); return end
  if result.status=='loading' then return end
  if job.phase=='list' then
    if result.status~='ready' then self:finishSearch('error',result.error or '作业站检索失败'); return end
    job.ids=result.content and result.content.ids or {}
  elseif result.status=='ready' then
    local plan,why=S.compile(result.content,N.supported)
    local named=plan and (plan.stage_name==job.stage or plan.stage_name==job.code
      or (job.level and stageAlias(plan.stage_name)==stageAlias(job.level)))
    local difficultyOK=plan and (plan.difficulty==3 or plan.difficulty==job.difficulty
      or (plan.difficulty==0 and job.difficulty==1))
    if named and difficultyOK and #plan.actions>0 then
      plan.stage_name=job.stage; plan.difficulty=job.difficulty; plan.exactStage=true
      local campaign=DTNEXT_MAA_CAMPAIGN.new(plan,self.navigation,self.adapter,job.options)
      local started,startError=campaign:start(ctx)
      if started then
        self.plan=plan; self.source='MAA 作业 '..job.candidate
        self:finishSearch('ready',''); self.campaign=campaign; self:syncCampaign()
        self.message='已选中 maa://'..job.candidate..'，开始自动作战'; self.nextFrame=0; frames()
        return
      end
      job.last=startError
    else job.last=why or '关卡、难度或动作不匹配' end
  else job.last=result.error or '作业下载失败' end
  job.cursor=job.cursor+1
  local id=job.ids[job.cursor]
  if type(id)~='number' or job.cursor>24 then
    self:finishSearch('error',job.cursor==1 and '作业站没有返回可用公开作业；未开战'
      or string.format('已检查 %d 份作业，没有找到可执行的自有干员方案；未开战%s',
        job.cursor-1,job.last and ('。最近一份：'..tostring(job.last)) or ''))
    return
  end
  local request,requestError=io('load',{kind='text',input=tostring(id)})
  if not request then self:finishSearch('error',requestError or '无法请求作业详情'); return end
  job.id=request.id; job.phase='candidate'; job.candidate=id
  self.message=string.format('正在核对第 %d / %d 份作业 · maa://%d',job.cursor,math.min(#job.ids,24),id)
end
function M:update()
  if self.campaign and self.campaign.cleanupPending then
    self.campaign:cleanup(self.lastNavigationContext); self:syncCampaign()
  elseif self.engine and self.engine.cleanupPending then
    self.engine:cleanup(self.lastContext); self.error=self.engine.cleanupError
    self.installed=self.engine.cleanupPending
  end
  if not self.enabled then return end
  if self.search then
    local ok,err=pcall(self.pollSearch,self)
    if not ok then self:finishSearch('error','无法继续核对作业：'..tostring(err)) end
    return
  end
  if self.importing then
    local result,err=io('status')
    if not result then self:accept({status='error',error=err})
    elseif result.id~=self.importId then self:accept({status='error',error='作业导入已被取消或替换'})
    elseif result.status~='loading' then self:accept(result) end
  end
  if self.campaign and (self.campaign.status=='running' or self.campaign.status=='paused') then
    local wasFrame=self:wantsFrame()
    local context,err=self:navigationContext()
    if not context then self.campaign:finish('error',err or '自动作战导航状态读取失败',self.lastNavigationContext)
    else self.campaign:tick(context) end
    self:syncCampaign()
    if wasFrame~=self:wantsFrame() then frames() end
    return
  end
  if self.engine and self.engine.status=='paused' then
    local ok,context,err=pcall(self.adapter.snapshot,self.adapter)
    if not ok or not context or context.token~=self.engine.token or context.finished
      or (self.engine.map and context.map~=self.engine.map) then
      self.engine:finish('error','暂停期间战斗已结束或切换；不会在下一场自动继续',self.lastContext)
      self.error=self.engine.message; frames()
    end
  end
end
function M:wantsFrame()
  if not self.enabled then return false end
  if self.campaign then return self.campaign:wantsFrame() end
  return self.engine~=nil and self.engine.status=='running'
end
function M:frame()
  if not self:wantsFrame() then return end
  local now=B.clock()
  if now<self.nextFrame then return end
  self.nextFrame=now+(self.options.maaIntervalMs or 50)/1000
  local ok,context,err=pcall(self.adapter.snapshot,self.adapter)
  if self.campaign then
    self.campaign:battleTick(ok and context or nil,not ok and tostring(context) or err)
    self:syncCampaign()
    if not self:wantsFrame() then frames() end
    return
  end
  if not ok or not context then
    self.engine:finish('error','战斗状态读取失败：'..tostring(not ok and context or err or '上下文消失'),self.lastContext)
  else self.lastContext=context; self.engine:tick(context) end
  self.status=self.engine.status; self.message=self.engine.message
  self.error=self.engine.status=='error' and self.engine.message or self.engine.cleanupError
  if not self:wantsFrame() then frames() end
end
function M:performAction(key,payload)
  if not self.enabled then return nil,'请先启用 MAA 作业模块' end
  if self.search then
    if key~='maaStop' then return nil,'正在自动找作业，请等待或停止' end
    self:finishSearch('stopped','已停止自动找作业；没有开战')
    return self.message
  end
  if key=='maaSearchStart' then return self:startSearch()
  elseif key=='maaImport' then return self:import('text')
  elseif key=='maaImportText' then
    if type(payload)~='string' then return nil,'作业代码必须是文本' end
    return self:import('text',payload)
  elseif key=='maaFile' then return self:import('file')
  elseif key=='maaClear' then
    if active(self) then return nil,'请先停止作业再清除' end
    if pending(self) then return nil,cleanupError(self) end
    io('clear'); self.importing=false; self.importId=nil; self.plan=nil; self.engine=nil; self.campaign=nil
    self.status='empty'; self.error=nil; self.message='作业已清除'; return self.message
  elseif key=='maaStop' then
    if self.campaign then
      local ok,err=self.campaign:stop(self.lastNavigationContext); self:syncCampaign(); frames()
      return ok and self.message or nil,err
    end
    if self.engine then self.engine:stop(self.lastContext) end
    self.status=self.engine and self.engine.status or 'stopped'
    self.error=self.engine and self.engine.cleanupError or nil
    self.message=self.engine and self.engine.message or '没有运行中的作业'
    frames(); return not self.error and self.message or nil,self.error
  elseif key=='maaPause' then
    if self.campaign then
      local ok,err=self.campaign:pause(B.clock()); self:syncCampaign(); frames()
      return ok and self.message or nil,err
    end
    if not self.engine then return nil,'当前没有运行中的作业' end
    local ok,err=self.engine:pause(B.clock())
    frames(); return ok and self.engine.message or nil,err
  elseif key=='maaResume' then
    if self.campaign then
      local context,err=self:navigationContext(); if not context then return nil,err end
      local ok,resumeError=self.campaign:resume(context); self:syncCampaign(); self.nextFrame=0; frames()
      return ok and self.message or nil,resumeError
    end
    if not self.engine then return nil,'当前没有可继续的作业' end
    local ok,context,err=pcall(self.adapter.snapshot,self.adapter)
    if not ok or not context then return nil,tostring(not ok and context or err or '当前没有战斗') end
    if context.token~=self.engine.token or context.finished or (self.engine.map and context.map~=self.engine.map) then
      self.engine:finish('error','战斗已切换或结束，禁止继续旧作业',self.lastContext)
      frames(); return nil,self.engine.message
    end
    local resumed,resumeError=self.engine:resume(B.clock())
    self.nextFrame=0; frames(); return resumed and self.engine.message or nil,resumeError
  elseif key=='maaStart' or key=='maaAutoStart' then
    if self.importing then return nil,'作业仍在后台导入' end
    if not self.plan then return nil,'请先导入 MAA 作业' end
    if active(self) then return nil,'作业已在运行／暂停，请先停止或继续' end
    if pending(self) then return nil,cleanupError(self) end
    if key=='maaAutoStart' then
      if not DTNEXT_MAA_CAMPAIGN or not DTNEXT_MAA_NAVIGATION then return nil,'自动选关模块尚未加载，请正常退出游戏更新桥 DLL' end
      self.navigation=self.navigation or DTNEXT_MAA_NAVIGATION.new()
      local context,err=self:navigationContext(); if not context then return nil,err end
      local campaign=DTNEXT_MAA_CAMPAIGN.new(self.plan,self.navigation,self.adapter,self.options)
      local started,startError=campaign:start(context); if not started then return nil,startError end
      self.campaign=campaign; self.engine=nil; self:syncCampaign(); self.nextFrame=0; frames()
      return string.format('自动作战已开始：队伍 %d，最多 %d 次；不自动补充理智',self.options.maaSquadIndex or 4,self.options.maaRunCount or 1)
    end
    local ok,context,err=pcall(self.adapter.snapshot,self.adapter)
    if not ok or not context then return nil,tostring(not ok and context or err or '请先手动进入作业目标关卡') end
    local engine=E.new(self.plan,self.adapter,{waitTimeoutSeconds=self.options.maaWaitTimeoutSeconds or 300})
    local started,startError=engine:start(context)
    if not started then return nil,startError end
    self.campaign=nil; self.engine=engine; self.lastContext=context; self.status='running'; self.error=nil
    self.installed=true
    self.message=engine.message; self.nextFrame=0; frames()
    return '作业开始：只控制当前战斗，不会自动选关、修改编队或重复开战'
  end
  return nil,'未知 MAA 作业操作'
end
function M:action(key,payload)
  local ok,value,err=pcall(self.performAction,self,key,payload)
  if not ok then return nil,tostring(value) end
  return value,err
end
function M:view()
  local engine,plan,campaign=self.engine,self.plan,self.campaign
  local result={enabled=self.enabled,loaded=plan~=nil,busy=self.importing==true or self.search~=nil,searching=self.search~=nil,source=self.source,
    status=campaign and campaign.status or engine and engine.status or self.status,title=plan and plan.doc.title or '',
    stageName=plan and plan.stage_name,total=plan and #plan.actions or 0,index=engine and engine.index or 1,
    phase=campaign and campaign.phase or engine and engine.phase,message=campaign and campaign.message or engine and engine.message or self.message,
    error=self.error or cleanupError(self),warnings=plan and plan.warnings or {},
    logs=campaign and campaign.logs or engine and engine.logs or {},
    requirements=engine and engine.bindings and engine.bindings.requirements or campaign and campaign.selection and campaign.selection.requirements or {},
    campaign=campaign~=nil,runIndex=campaign and campaign.runIndex,runCount=campaign and campaign.runCount,
    completedRuns=campaign and campaign.completedRuns,campaignPhase=campaign and campaign.phase,
    rows={}}
  if plan then
    local start=math.max(1,math.min(result.index,#plan.actions-7))
    for index=start,math.min(#plan.actions,start+7) do
      local a=plan.actions[index]
      local where=a.location and string.format(' [%d,%d]',a.location[1],a.location[2]) or ''
      result.rows[#result.rows+1]=string.format('%s%03d  %s  %s%s%s',index==result.index and '▶ ' or '   ',
        index,a.type,a.name or '',where,a.direction and (' '..a.direction) or '')
    end
  end
  result.canStart=self.enabled and plan~=nil and #plan.actions>0 and not self.importing and not self.search and not active(self)
    and not pending(self)
  return result
end
DTNEXT_MAA_COPILOT=M
return M
