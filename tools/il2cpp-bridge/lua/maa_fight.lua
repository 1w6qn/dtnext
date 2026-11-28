-- Run saved auto-deploy on the current or explicitly routed stage.
-- No replay synthesis, stamina recovery, squad editing or victory injection.
local B=DTNEXT_BATTLE
local F={}
local function fail(message) error(message,0) end
local function get(o,k) return B.get(o,k) end
local function sameContext(j,c)
  return c.stageId==j.stageId and c.difficulty==j.difficulty
end
local function preparePreview(c,j)
  if c.screen~='stage' or not sameContext(j,c) then fail('关卡已切换，停止原生代理') end
  local cfg=get(c.bean,'previewConfigProperty')
  cfg=cfg and cfg:GetValueNotNull()
  if not cfg or get(cfg,'canAutoBattle')~=true then fail('该关卡没有可用的原生代理指挥') end
  local supply=get(c.model,'etCost')
  if supply~=0 then fail('当前只支持没有门票消耗的理智关卡') end
  local cost=CS.Torappu.StageDataUtil.GetStageApCost(c.model,1)
  if type(cost)~='number' or cost<=0 then fail('当前关卡不是已支持的理智关卡') end
  local p=get(get(CS.Torappu.PlayerData,'instance'),'data')
  local ap=B.number(get(get(p,'status'),'ap'))
  if not ap or ap<cost then fail('理智不足，未使用药剂或源石') end
  return cfg
end
local function checkPreview(c,j)
  local cfg=preparePreview(c,j)
  if get(cfg,'isAutoBattle')~=true then fail('请先在关卡预览中启用已有的原生代理指挥') end
  if get(cfg,'isMultipleBattleTwiceAndMore')~=false then fail('请先把游戏内连战设为 1 次，由 MAA 管理重复次数') end
end
local function snapshot(job)
  local ctx,err=job.nav:snapshot()
  if not ctx then fail(err or '原生关卡状态不可读') end
  if ctx.screen=='blocked' then fail(ctx.message or '原生页面阻止了自动作战') end
  return ctx
end
local function phase(job,name,timeout)
  job.phase=name; job.deadline=B.clock()+timeout; job.sent=false
end
local function navigate(j)
  j.routeTicket={}
  phase(j,'navigate',45)
end
local function preview(j)
  j.autoSent=false; j.repeatSent=false
  phase(j,j.selection and 'configure' or 'preview',20)
end
function F.start(times,stage,difficulty)
  if type(times)~='number' or times~=math.floor(times) or times<1 or times>99 then fail('原生代理次数必须为 1～99') end
  local j={status='running',completed=0,total=times,nav=DTNEXT_MAA_NAVIGATION.new()}
  local c=snapshot(j)
  if stage then
    if c.screen~='menu' and c.screen~='stage' then fail('请从可选关的非战斗页面开始') end
    local picked=j.nav:resolveStage({stage_name=stage,difficulty=difficulty})
    if not picked.apCost or picked.apCost<=0 then fail('仅支持消耗理智的普通作战关卡') end
    j.selection=picked
    j.stageId,j.difficulty=picked.stageId,picked.difficulty
    navigate(j)
  else
    if c.screen~='stage' or type(c.stageId)~='string' or not c.difficulty then fail('请先打开目标关卡的预览页') end
    j.stageId,j.difficulty=c.stageId,c.difficulty
    checkPreview(c,j); preview(j)
  end
  return j
end
function F.stop(j,reason)
  if j and j.status=='running' then j.status='stopped'; j.message=reason or '已停止，不会启动下一场' end
end
local function verifyReplay(j,c)
  if not sameContext(j,c) then fail('观察到其他关卡的战斗／结算') end
  local input=get(get(CS.Torappu.Battle.BattleInOut,'instance'),'input')
  local multi=get(input,'isMultipleBattle')
  if not input or get(input,'isAutoBattle')~=true or (multi~=false and not (multi==true and get(input,'multipleBattleTimes')==1)) then
    fail('当前战斗不是单场原生代理')
  end
  if type(c.battleId)~='string' or c.battleId=='' or c.battleId==j.lastBattleId then fail('无法确认新的原生战斗 ID') end
  if j.battleId and j.battleId~=c.battleId then fail('战斗 ID 已变化') end
  j.battleId=c.battleId
end
local function step(j)
  if B.clock()>=j.deadline then fail('等待原生战斗状态超时；未重发操作') end
  local c=snapshot(j)
  if j.phase=='navigate' then
    if c.screen=='squad' or c.screen=='battle' or c.screen=='result' then fail('选关期间检测到外部编队或开战') end
    if DTNEXT_MAA_MALL.blocked() then return end
    local status,reason=j.nav:perform('navigate',j.selection,c,j.routeTicket)
    if status=='error' then fail(reason or '原生选关失败') end
    if status=='done' then
      if c.screen~='stage' or not sameContext(j,c) then fail('无法核实目标预览') end
      preview(j)
    end
  elseif j.phase=='configure' then
    if DTNEXT_MAA_MALL.blocked() then return end
    local cfg=preparePreview(c,j)
    local auto,multi=get(cfg,'isAutoBattle'),get(cfg,'isMultipleBattleTwiceAndMore')
    if auto==false and not j.autoSent then
      j.autoSent=true
      c.owner:OnAutoBattleSwitchClick()
    elseif auto~=true then
      -- The native settings update asynchronously on some client builds.
      if not j.autoSent or auto~=false then fail('无法核实原生代理开关') end
    elseif multi==true and not j.repeatSent then
      if get(cfg,'canMultipleBattle')~=true then fail('无法将原生连战设为 1 次') end
      j.repeatSent=true
      c.owner:_OnSelectedMultipleBattleTimes(1)
    elseif multi==false then
      phase(j,'preview',20)
    elseif not j.repeatSent or multi~=true then
      fail('无法核实原生连战次数')
    end
  elseif j.phase=='preview' then
    if c.screen=='squad' and j.sent then phase(j,'squad',20); return end
    if c.screen~='stage' and j.sent then return end -- Native transition animation.
    checkPreview(c,j)
    if not j.sent and (not j.selection or not DTNEXT_MAA_MALL.blocked()) then j.sent=true; c.owner:OnStartBattleClick() end
  elseif j.phase=='squad' then
    if c.screen=='battle' or c.screen=='result' then
      if not j.sent then fail('检测到外部开战') end
      verifyReplay(j,c); phase(j,'battle',1800); return
    end
    if c.screen~='squad' then return end
    if not sameContext(j,c) then fail('原生编队页面的关卡不匹配') end
    local kind=get(c.bean,'squadMode')
    local auto=CS.Torappu.UI.Squad.SquadMode.AUTO_BATTLE
    if auto==nil or kind==nil or B.enum(auto)==nil or B.enum(auto)~=B.enum(kind) then fail('编队页面未进入原生代理指挥模式') end
    if get(c.bean,'allowStartBattle')~=true or get(c.bean,'isSquadValid')~=true then return end
    if not j.sent and (not j.selection or not DTNEXT_MAA_MALL.blocked()) then j.sent=true; c.owner:EventOnStartBattleClick() end
  elseif j.phase=='battle' then
    if c.screen=='battle' then verifyReplay(j,c); return end
    if c.screen~='result' then return end
    verifyReplay(j,c)
    if c.resultPending then return end
    if c.result~='victory' then fail('原生代理未获胜，已停止') end
    j.ticket={}; phase(j,'settle',30)
  elseif j.phase=='settle' then
    if c.screen=='result' then verifyReplay(j,c)
    elseif (c.screen=='stage' or c.screen=='menu') and not j.ticket.homeSent then fail('结算界面在确认前消失') end
    local status,reason=j.nav:perform('settle',{},c,j.ticket)
    if status=='error' then fail(reason) end
    if status=='done' then
      j.completed=j.completed+1; j.lastBattleId=j.battleId; j.battleId=nil
      if j.completed>=j.total then j.status='completed'; j.message='原生代理全部完成'; return end
      phase(j,'return',20)
    end
  elseif j.phase=='return' then
    if c.screen=='stage' then
      if j.selection and not sameContext(j,c) then navigate(j)
      else
        if not j.selection then checkPreview(c,j) end
        preview(j)
      end
    elseif c.screen=='menu' and j.selection then navigate(j) end
  end
end
function F.tick(j)
  if not j or j.status~='running' then return end
  local ok,err=pcall(step,j)
  if not ok then j.status='error'; j.message=tostring(err) end
end
function F.view(j)
  return j and {status=j.status,phase=j.phase,total=j.total,completed=j.completed,
    message=j.message,stageId=j.stageId,difficulty=j.difficulty,automaticSelection=j.selection~=nil} or {status='idle'}
end
DTNEXT_MAA_FIGHT=F
return F
