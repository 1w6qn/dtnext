-- Run the game's own saved auto-deploy for the currently selected stage.
-- No replay synthesis, stamina recovery, squad editing or victory injection.
local B=DTNEXT_BATTLE
local F={}
local function fail(message) error(message,0) end
local function get(o,k) return B.get(o,k) end
local function sameContext(j,c)
  return c.stageId==j.stageId and c.difficulty==j.difficulty
end
local function checkPreview(c,j)
  if c.screen~='stage' or not sameContext(j,c) then fail('关卡已切换，停止原生代理') end
  local cfg=get(c.bean,'previewConfigProperty')
  cfg=cfg and cfg:GetValueNotNull()
  if not cfg or get(cfg,'canAutoBattle')~=true or get(cfg,'isAutoBattle')~=true then
    fail('请先在关卡预览中启用已有的原生代理指挥')
  end
  if get(cfg,'isMultipleBattleTwiceAndMore')~=false then fail('请先把游戏内连战设为 1 次，由 MAA 管理重复次数') end
  local supply=get(c.model,'etCost')
  if supply~=0 then fail('当前只支持没有门票消耗的理智关卡') end
  local cost=CS.Torappu.StageDataUtil.GetStageApCost(c.model,1)
  if type(cost)~='number' or cost<=0 then fail('当前关卡不是已支持的理智关卡') end
  local p=get(get(CS.Torappu.PlayerData,'instance'),'data')
  local ap=B.number(get(get(p,'status'),'ap'))
  if not ap or ap<cost then fail('理智不足，未使用药剂或源石') end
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
function F.start(times)
  if type(times)~='number' or times~=math.floor(times) or times<1 or times>99 then fail('原生代理次数必须为 1～99') end
  local j={status='running',completed=0,total=times,nav=DTNEXT_MAA_NAVIGATION.new()}
  local c=snapshot(j)
  if c.screen~='stage' or type(c.stageId)~='string' or not c.difficulty then fail('请先打开目标关卡的预览页') end
  j.stageId,j.difficulty=c.stageId,c.difficulty
  checkPreview(c,j); phase(j,'preview',20)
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
  if j.phase=='preview' then
    if c.screen=='squad' and j.sent then phase(j,'squad',20); return end
    if c.screen~='stage' and j.sent then return end -- Native transition animation.
    checkPreview(c,j)
    if not j.sent then j.sent=true; c.owner:OnStartBattleClick() end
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
    if not j.sent then j.sent=true; c.owner:EventOnStartBattleClick() end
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
  elseif j.phase=='return' and c.screen=='stage' then
    checkPreview(c,j)
    phase(j,'preview',20)
  end
end
function F.tick(j)
  if not j or j.status~='running' then return end
  local ok,err=pcall(step,j)
  if not ok then j.status='error'; j.message=tostring(err) end
end
function F.view(j)
  return j and {status=j.status,phase=j.phase,total=j.total,completed=j.completed,
    message=j.message,stageId=j.stageId} or {status='idle'}
end
DTNEXT_MAA_FIGHT=F
return F
