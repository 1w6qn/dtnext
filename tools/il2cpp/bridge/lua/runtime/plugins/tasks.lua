-- Local player task ledger. The remote surface can only inspect or propose.
-- No executable text, arbitrary argument bag or approval command crosses this API.
local manager=assert(DTNEXT_MANAGER)
local T={rows={},nextId=0,requests={},requestCount=0,manual=false}
local specs,byId={},{}
local function entry(id,title,area,prerequisite,impact,nextStep,kind)
  local d={id=id,title=title,area=area,prerequisite=prerequisite,impact=impact,nextStep=nextStep,kind=kind}
  specs[#specs+1]=d;byId[id]=d
end
entry('stats_on','显示输出统计','内置','已启用战斗辅助','启用击杀区统计，不改战斗结果','战斗 → 战斗辅助 → 输出统计 · 原位预览','setting')
entry('stats_off','关闭输出统计','内置','统计模块可用','停用统计，当场记录可能中断','战斗 → 战斗辅助 → 输出统计 · 原位预览','setting')
entry('daily','领取日常奖励','内置','当前账号已就绪','提交日常任务领取，不消耗理智','总览 → 今日速办；领取后在游戏核对','claim')
entry('weekly','领取周常奖励','内置','当前账号已就绪','提交周常任务领取，不消耗理智','总览 → 今日速办；领取后在游戏核对','claim')
entry('main','领取主线奖励','内置','当前账号已就绪','仅领取可领取的主线任务奖励','总览 → 今日速办；领取后在游戏核对','claim')
entry('mail','领取邮件','内置','已打开原生邮箱','领取全部可领取附件，不删除邮件','总览 → 今日速办；回邮箱核对附件','claim')
entry('checkin','签到','内置','已打开原生签到页','仅提交当天签到，不补签','总览 → 今日速办；回签到页核对','claim')
entry('recruit','公招当前槽位','内置','原生公招设为 9 小时，确认费用与标签，至少 1 张许可','9 小时，至少 4 星；占用 1 张招聘许可及游戏显示的费用','原生公招费用旁 → 预演；提交后核对槽位','consume')
entry('shift','按已预览方案换班','MAA','已完成本次基建换班预览','按已核对的方案覆盖对应房间进驻人员','日常 → MAA 集成 → 基建 → 预览换班','overwrite')
entry('switch_save','切换存档','桌面','在桌面选择目标存档','离开当前档，未保存进度可能丢失；此处不写盘','回桌面存档页核对当前档、目标档与备份后手动切换','handoff')
entry('fight','选择代理关卡','MAA','已有可用代理记录及足够理智','可能消耗理智；本入口不选关、开战或补充理智','日常 → MAA 集成 → 核对关卡、次数与理智再开始','handoff')
local function copy(source)
  local out={}
  for k,v in pairs(source) do out[k]=v end
  return out
end
local function array()return setmetatable({},{__jsonArray=true})end
local function safe(text)
  text=tostring(text or ''):gsub('[%c<>]',' ')
  if not utf8.len(text) then return '请检查本地错误详情' end
  return utf8.len(text)>86 and text:sub(1,utf8.offset(text,87)-1)..'…' or text
end
local terminal={confirmed=true,failed=true,cancelled=true,expired=true,handoff=true,unconfirmed=true}
local function change(row,state,note)
  row.status=state;row.note=safe(note)
  row.history[#row.history+1]={status=state,note=row.note,at=os.time()}
  if terminal[state] then row.context=nil;row.job=nil;row.owner=nil end
  manager:Changed()
end
local function public(row)
  local out=copy(row.spec)
  out.ticket=row.id;out.source=row.source;out.status=row.status;out.note=row.note
  if row.handoff then out.kind='handoff';out.nextStep=row.handoff end
  out.preview=row.preview;out.created=row.created;out.history=array()
  for _,v in ipairs(row.history) do out.history[#out.history+1]=copy(v) end
  return out
end
local function new(spec,source)
  while #T.rows>=32 do
    local slot
    for i,r in ipairs(T.rows) do if terminal[r.status] then slot=i;break end end
    if not slot then return nil,'队列已满，请先核对或取消旧任务' end
    table.remove(T.rows,slot)
  end
  T.nextId=T.nextId+1
  local r={id=T.nextId,spec=spec,source=source,created=os.time(),history={},preview=spec.impact}
  T.rows[#T.rows+1]=r
  return r
end
local function find(id)
  for _,r in ipairs(T.rows) do if id==r.id then return r end end
end
local function owner()
  local p=manager:Instance('maa')
  if p and p.enabled and p.clientOwner then
    local ok,job,stop,label=pcall(p.clientOwner,p)
    if not ok then return p,nil,'MAA 状态不可用' end
    if job then return job,stop,label end
  end
end
local function finishedCopilot(row)
  local job=row.job
  if row.spec.id~='maa.maaStart' or not job or job.status~='completed' or job.cleanupPending then return false end
  local actions=job.plan and job.plan.actions
  return actions and job.index==#actions+1 and job.skipped==false
end
local function importReady()
  local maa=manager:Instance('maa')
  if not maa or not maa.enabled then return false end
  local ok,view=pcall(maa.view,maa)
  return ok and view and view.status=='ready' and view.loaded and not view.busy
end
local function sync()
  local now=os.time()
  for _,r in ipairs(T.rows) do
    if (r.status=='proposed' or r.status=='queued') and (now<r.created or now>=r.created+300) then
      change(r,'expired','预览已过期；未执行，请重新预览')
    end
  end
  local job,stop,label=owner()
  if T.stopping and T.stopping~=job then T.stopping=nil end
  local r=T.active
  if r and (r.status=='executing' or r.status=='stopping') and r.job~=job then
    local status=r.job and r.job.status
    if status=='error' or status=='failed' then change(r,'failed','客户端报告失败，未重试')
    elseif status=='stopped' or status=='cancelled' then change(r,'cancelled','已停下后续操作，已提交部分未撤销')
    elseif r.spec.id=='maa.maaImportText' and status=='ready' and r.job.plan and not r.job.importing then
      change(r,'confirmed','作业已解析并载入，尚未开战')
    elseif finishedCopilot(r) then change(r,'confirmed','本场作业步骤均已执行，胜负以关卡结算为准')
    elseif r.spec.id=='shift' and status=='completed' and not r.job.sent and
      type(r.job.steps)=='table' and r.job.completed==#r.job.steps then change(r,'confirmed','换班回执与预览房间全部一致')
    else change(r,'awaiting','任务已离开执行队列，请核对客户端结果') end
    T.active=nil
  end
  return job,stop,label
end
function T.catalog()
  local _,_,label=sync()
  local rows=array()
  for _,d in ipairs(specs) do rows[#rows+1]=copy(d) end
  return {actions=rows,manual=T.manual,busy=label,approval='玩家在工具箱 → 日常 → 任务队列手动确认；公招请在原生费用旁确认'}
end
function T.receipts(ticket)
  local _,_,label=sync()
  local rows=array()
  for _,r in ipairs(T.rows) do if not ticket or ticket==r.id then rows[#rows+1]=public(r) end end
  return {rows=rows,manual=T.manual,busy=label}
end
-- Cheap HUD indicator: do not copy receipt histories every paint.
function T.summary()
  local _,_,busy=sync()
  local count,first,recruit=0
  for _,row in ipairs(T.rows) do
    if row.status=='proposed' or row.status=='queued' then
      count=count+1;first=first or row.id
      if row.spec.id=='recruit' and row.context and row.context.slotId then recruit=recruit or row end
    end
  end
  return count,first,busy,recruit and public(recruit)
end
-- A plan ID alone is not an immutable preview. Bind the current room sequence,
-- outgoing/incoming seats and preset choice without publishing operator IDs.
local function shiftPreview(plan)
  local rooms,signature={},{}
  local function roster(roster)
    local out={}
    for room,ids in pairs(roster) do out[#out+1]=room..'='..table.concat(ids,',') end
    table.sort(out);return table.concat(out,';')
  end
  if #plan.steps==0 then error('方案没有可变更的房间',0) end
  for i,step in ipairs(plan.steps) do
    local room=step.roomSlotId
    assert(type(room)=='string' and #room<=96 and room:match('^[%w_%-]+$'))
    signature[i]=table.concat({room,tostring(step.presetIndex),tostring(step.product),
      table.concat(step.operators,','),roster(step.before),roster(step.after)},'|')
    if i<=3 then rooms[i]=room end
  end
  return table.concat(signature,'\n'),table.concat(rooms,'、')..(#plan.steps>3 and ' 等' or '')
end
function T.recruitView(ticket,slot)
  local r=find(ticket)
  local ctx=r and r.context
  if not ctx or r.spec.id~='recruit' or not slot or ctx.owner~=slot.owner
    or ctx.bean~=slot.bean or ctx.slotId~=slot.slotId or ctx.duration~=slot.durationSeconds then return end
  return ctx.labels
end
local function prepare(r)
  local d=r.spec
  if d.kind=='handoff' then return {} end
  if d.kind=='setting' then
    local cfg=manager:Get('battle-stats')
    if not cfg or (d.id=='stats_on' and not manager:Get('battle').enabled) then error('请先在战斗辅助中启用总开关',0) end
    return {before=cfg.enabled}
  end
  local api=assert(DTNEXT_AUTOMATION,'任务模块未就绪')
  local context=api.taskContext(d.id)
  if context.handoff then
    r.handoff=context.handoff
    r.preview='当前没有打开对应页面，不会发送请求'
  elseif d.id=='shift' then
    local maa=DTNEXT_CONTEXT.plugin('maa')
    local plan=maa and maa.enabled and maa.shift
    if not plan or plan.status~='preview' or not plan.planId or not plan.steps then error('请先完成 MAA 换班预览',0) end
    context.plan=plan;context.planId=plan.planId
    local signature,rooms=shiftPreview(plan)
    context.signature=signature
    r.preview=string.format('方案 %s · %d 步；覆盖 %s 的进驻人员',safe(plan.planId),#plan.steps,rooms)
  elseif d.id=='recruit' then
    if context.selection~=context.tags then
      r.handoff='按推荐标签手动选好后，重新预演并核对原生费用'
      r.preview=string.format('槽位 %s · 建议 %s；当前选签不同，不消耗许可',context.slotId,context.labels)
    else
      r.preview=string.format('槽位 %s · %s · 9 小时，1 张招聘许可及界面所示费用',context.slotId,context.labels)
    end
  end
  return context
end
local function same(a,b)
  for k,v in pairs(a) do if b[k]~=v then return false end end
  for k,v in pairs(b) do if a[k]~=v then return false end end
  return true
end
function T.propose(id,requestId)
  local active,_,label=sync()
  local spec=byId[id]
  if not spec then return nil,'不支持的任务，只能从任务目录选择' end
  if requestId then
    if T.manual then return nil,'已由玩家接管，不能新建 AI 草案' end
    if type(requestId)~='string' or #requestId>64 or not requestId:match('^[A-Za-z0-9._%-]+$') then return nil,'请求编号无效' end
    local old=T.requests[requestId]
    if old then
      local r=find(old)
      if not r or r.spec.id~=id then return nil,'请求编号已使用，未重复提交' end
      return public(r)
    end
    local pending=0
    for _,row in ipairs(T.rows) do
      if row.source=='AI' and (row.status=='proposed' or row.status=='queued') then pending=pending+1 end
    end
    if pending>=8 then return nil,'请先核对或取消现有 AI 草案' end
    if T.requestCount>=256 then return nil,'本次会话的提议已达上限' end
  end
  local r,why=new(spec,requestId and 'AI' or '手动')
  if not r then return nil,why end
  if requestId then T.requests[requestId]=r.id;T.requestCount=T.requestCount+1 end
  local ok,result=pcall(prepare,r)
  if not ok then
    change(r,'failed','预览未就绪，请核对：'..spec.prerequisite)
    return public(r)
  end
  r.context=result
  change(r,'proposed','仅预览，未提交。'..(r.handoff or spec.nextStep))
  if active then change(r,'queued','等待'..label..'结束，之后仍要人工确认') end
  return public(r)
end
local function run(row,fn)
  T.current=row
  change(row,'submitted','已交给本机任务入口，尚未确认结果')
  local ok,result,message=pcall(fn)
  T.current=nil
  if not ok or not result or (type(result)=='table' and result.accepted==false) then
    change(row,'failed',not ok and '入口报错，核对客户端后再决定是否重试' or '入口拒绝或未提交；不会自动重试')
    return nil,not ok and tostring(result) or message or row.note
  end
  local job=owner()
  change(row,'executing',job and '客户端任务执行中' or '客户端入口已响应')
  row.context=nil
  if job then row.job=job;T.active=row
  elseif row.spec.id=='maa.maaImportText' and importReady() then
    change(row,'confirmed','作业已解析并载入，尚未开战')
  elseif row.spec.id=='battle_action' and result.state and result.state.inBattle
      and ((result.action=='speed3' and result.state.timeScale==3)
        or (result.action=='speed16' and result.state.timeScale==16)) then
    change(row,'confirmed','当前战斗倍速读回一致')
  elseif row.spec.kind=='setting' then
    local saved=manager:Get('battle-stats')
    if saved and saved.enabled==(row.spec.id=='stats_on') and not manager:RuntimeState('battle').error then
      change(row,'confirmed','配置读回一致；是否显示还取决于当前场景')
    else change(row,'unconfirmed','配置或模块状态不一致，请核对开关') end
  elseif row.spec.kind=='read' then change(row,'confirmed','已取得本机结果')
  else change(row,'awaiting','仅确认客户端入口已响应，请核对结果；不会自动重试') end
  return result,message
end
function T.confirm(ticket,slot)
  local job,_,label=sync()
  local r=find(ticket)
  if not r or (r.status~='proposed' and r.status~='queued') then return false,'提议不可执行或已提交' end
  if r.source=='AI' and T.manual then return false,'玩家已接管' end
  if r.handoff or r.spec.kind=='handoff' then
    change(r,'handoff','仅转人工，未执行：'..(r.handoff or r.spec.nextStep));return true,r.note
  end
  if r.spec.id=='recruit' and not T.recruitView(ticket,slot) then
    return false,'请在原生公招费用旁核对并确认；槽位或时长变化需重新预演'
  end
  if job or T.current then
    if r.status~='queued' then change(r,'queued','等待'..tostring(label or '当前操作')..'结束后再确认') end
    return false,r.note
  end
  for _,q in ipairs(T.rows) do
    if q==r then break end
    if q.status=='queued' then return false,'请先处理或取消较早的排队任务' end
  end
  local before=r.preview
  local valid,context=pcall(prepare,r)
  if not valid or not same(context,r.context) or before~=r.preview then
    r.handoff=nil;r.preview=before;change(r,'expired','账号、目标或前置已变化，未执行。请重新预览')
    return false,r.note
  end
  local id=r.spec.id
  local result=run(r,function()
    local api=DTNEXT_AUTOMATION
    if r.spec.kind=='setting' then return manager:SetOption('battle','statsEnabled',id=='stats_on') end
    if id=='shift' then return api.dispatch('maa_task',{task='Infrast',action='shift_apply',planId=context.planId}) end
    if id=='recruit' then
      local v=api.dispatch('recruit_auto',{dryRun=false,durationSeconds=32400,minRarity=4})
      return v.started==true
    end
    if id=='mail' then return api.dispatch('mail_action',{action='receive_all'}) end
    if id=='checkin' then return api.dispatch('checkin_claim',{}) end
    return api.dispatch('mission_claim',{kind=id})
  end)
  return result~=nil,r.note
end
function T.review(ticket,confirmed)
  sync()
  local r=find(ticket)
  if not r then return false,'该记录已过期' end
  if r.status=='awaiting' then
    change(r,confirmed and 'confirmed' or 'unconfirmed',confirmed and '玩家已核对结果' or '玩家未能确认结果，保留记录')
  elseif not confirmed and (r.status=='queued' or r.status=='proposed') then change(r,'cancelled','已取消，未执行')
  else return false,'状态已改变，请重新查看' end
  return true,r.note
end

-- Interlock legacy manual and programmatic actions on the same client. An action
-- that captures dynamic input (e.g. clipboard) cannot be replayed from a queue.
local rawAction=manager.Action
local stopKeys={
  maaStop=true,maaPause=true,maaResume=true,maaFightStop=true,maaRecruitBatchStop=true,
  maaMallStop=true,maaCreditStop=true,maaShiftStop=true,maaInfrastStop=true,
  maaCloseStop=true,maaThemeStop=true,maaRerunStop=true,maaParadoxStop=true}
local maaIntent={maaAwardDaily='daily',maaAwardWeekly='weekly',maaAwardMail='mail',maaAwardCheckIn='checkin',maaShiftApply='shift'}
local reading={predict=true,maaShiftStatus=true,maaThemeStatus=true,maaCloseStatus=true,maaRerunStatus=true,
  maaParadoxStatus=true,maaParadoxInspect=true,maaRecruitPreview=true}
local function manualSpec(area,id,title,kind)
  return {id=id,title=title,area=area,kind=kind or 'direct',prerequisite='客户端空闲，原入口条件仍满足',
    impact='按原界面参数执行；不在队列中重放输入',nextStep='返回原入口核对当前状态'}
end
local function intercept(spec,source,fn,proposal)
  if T.current then return fn() end
  local active,_,label=sync()
  if active then
    if proposal then
      local draft,why=T.propose(proposal)
      if not draft then return nil,why end
      if draft.status=='failed' then return nil,draft.note end
      local queued=find(draft.ticket)
      queued.source=source
      return nil,'当前客户端被占用。已排队 #'..draft.ticket..'，待你在日常 → 任务队列确认'
    end
    local r,why=new(spec,source)
    if r then change(r,'failed','未提交：'..label..'正在运行，动态输入不会自动重放') end
    return nil,why or r.note
  end
  local r,why=new(spec,source)
  if not r then return nil,why end
  change(r,'queued','客户端空闲，按当前入口发起')
  return run(r,fn)
end
function manager:Action(id,key,payload)
  if type(key)~='string' or type(id)~='string' then return false,'未知插件操作' end
  if self:Controller(id) or T.current or stopKeys[key] or reading[key] then return rawAction(self,id,key,payload) end
  if id~='maa' and id~='stronghold-helper' and id~='battle' then return false,'未知插件操作' end
  local label=key
  for _,plugin in ipairs(self.catalog) do if plugin.id==id then
    for _,row in ipairs(plugin.settings) do if row.key==key then label=row.label;break end end
  end end
  if type(key)~='string' or #key>64 or not key:match('^[A-Za-z0-9_]+$') then return false,'未知操作' end
  local spec=manualSpec(id=='maa' and 'MAA' or '内置',id..'.'..key,safe(label))
  local ok,why=intercept(spec,T.source or '手动',function()return rawAction(self,id,key,payload)end,maaIntent[key])
  if not ok then self.message=why end
  return ok or false,why
end

local commands={mission_claim='领取任务',mail_action='邮件操作',checkin_claim='签到',recruit_auto='公招',
  maa_task='MAA 任务',story_skip='剧情播放',battle_action='战斗控制',rng_action='随机序列'}
-- Keep previews available during manual takeover. Unknown task/action pairs
-- are NOT reads: for example, an omitted RerunMissions action starts a job.
local readTask={
  Depot={default=true},OperBox={default=true},
  Recruit={default=true,slots=true,status=true},Paradox={default=true,inspect=true,status=true},
  CloseDown={default=true,start=true,status=true},Fight={status=true,report=true},
  SwitchTheme={list=true,status=true},RerunMissions={status=true},
  Mall={list=true,status=true,friends=true,credit_status=true,batch_start=true},
  Infrast={inspect=true,status=true,shift_status=true,presets=true,refill=true,use_preset=true},
  OperProgress={default=true,inspect=true,status=true,plan_status=true,level_up=true,evolve=true,upgrade_skill=true},
}
local stops={stop=true,batch_stop=true,credit_stop=true,shift_stop=true,plan_stop=true}
local function taskQuery(p)
  local actions=readTask[p.task]
  if not actions then return false end
  if stops[p.action] then return true end
  if p.confirm~=nil and p.confirm~=false or p.dryRun~=nil and p.dryRun~=true then return false end
  return actions[p.action or 'default']==true
end
function T.dispatch(command,p,fn,manual)
  if T.current then return fn() end
  local safeStop=command=='maa_action' and (p.action=='stop' or p.action=='pause')
    or command=='plugin_action' and stopKeys[p.key] and p.key~='maaResume'
  if safeStop then return fn() end
  if command=='maa_task' and taskQuery(p) then return fn() end
  if command=='plugin_action' and p.payload==nil and reading[p.key]
    and (p.id=='maa' and p.key~='predict' or p.id=='stronghold-helper' and p.key=='predict') then return fn() end
  if command=='recruit_auto' and p.dryRun~=false then return fn() end
  if command=='battle_action' and (p.action=='normal' or p.action=='speed-reset') then return fn() end
  local mutating=commands[command] or command=='plugin_action' or command=='plugin_set_enabled'
    or command=='plugin_set_option' or command=='plugin_reset' or command=='hotkey_set' or command=='hotkey_reset'
    or command=='overlay_set' or command=='maa_action' or command=='maa_import' or command=='client_solver_probe'
    or command=='ui_click' or command=='ui_set_text' or command=='ui_scroll' or command=='battle_dismiss_defeat'
  if not mutating then return fn() end
  if T.manual and not manual then error('玩家已接管，外部写入已暂停',0) end
  -- Plugin actions own a second-stage allowlist and route through manager:Action.
  if command=='plugin_action' or command=='maa_action' or command=='maa_import' then
    T.source=manual and '手动' or '本机接口'
    local ok,result=pcall(fn);T.source=nil
    if not ok then error(result,0) end
    return result
  end
  if not commands[command] then
    local busy=owner()
    if busy then error('客户端由正在运行的任务占用，未执行',0) end
    return fn()
  end
  local proposal
  if command=='mission_claim' and (p.kind=='daily' or p.kind=='weekly' or p.kind=='main') then proposal=p.kind
  elseif command=='mail_action' and p.action=='receive_all' then proposal='mail'
  elseif command=='checkin_claim' then proposal='checkin' end
  local isMaa=command=='maa_task'
  local title=proposal and byId[proposal].title or commands[command]
  if isMaa and type(p.task)=='string' and p.task:match('^[A-Za-z]+$') and #p.task<=24 then
    title=title..' · '..p.task
  end
  local spec=manualSpec(isMaa and 'MAA' or '内置',command,title)
  local result,why=intercept(spec,manual and '手动' or '本机接口',fn,proposal)
  if not result then error(why or '任务未提交',0) end
  return result
end

function T.takeover()
  local job,stop,label=sync()
  T.manual=true
  for _,r in ipairs(T.rows) do
    if r.status=='queued' or r.status=='proposed' then change(r,'cancelled','已由玩家接管，不会执行') end
  end
  if not job then return true,'已接管，暂停接收 AI 草案；已提交的操作不会撤销' end
  if T.stopping==job then return false,'已请求停止，等待客户端回执' end
  if not stop or not stopKeys[stop] then return false,'已暂停新提议，请到原入口停止：'..label end
  T.stopping=job
  local ok,accepted=pcall(rawAction,manager,'maa',stop)
  if not ok or not accepted then
    T.stopping=nil
    return false,'未确认已停止，请到原入口核对：'..label
  end
  if T.active then change(T.active,'stopping','已请求停止后续操作；等待客户端回执') end
  sync()
  return true,'已请求停止后续操作，不撤回客户端已经执行的部分'
end
function T.allowDrafts()
  T.manual=false;return true,'允许新草案，已取消的任务不会恢复'
end
DTNEXT_TASKS=T
return T
