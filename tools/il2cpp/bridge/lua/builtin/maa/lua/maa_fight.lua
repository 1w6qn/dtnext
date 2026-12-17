-- Run saved auto-deploy on the current or explicitly routed stage.
-- Sanity recovery is off unless the task explicitly opts into a recovery policy.
local B=DTNEXT_BATTLE
local F={}
local function fail(message) error(message,0) end
local function get(o,k) return B.get(o,k) end
local function sameContext(j,c)
  return c.stageId==j.stageId and c.difficulty==j.difficulty
end
local function preparePreview(c,j)
  if c.screen~='stage' or not sameContext(j,c) then fail('关卡已切换，停止原生代理') end
  local activity=j.selection and j.selection.activityId
  if activity and not DTNEXT_MAA_NAVIGATION.inActivity(activity) then fail('当前关卡预览不属于本期复刻，停止开战') end
  local cfg=get(c.bean,'previewConfigProperty')
  cfg=cfg and cfg:GetValueNotNull()
  if not cfg or get(cfg,'canAutoBattle')~=true then fail('该关卡没有可用的原生代理指挥') end
  local supply=get(c.model,'etCost')
  local ticket=get(c.model,'etItemId')
  if (supply~=0 and supply~=-1) or (ticket~=nil and ticket~='') then fail('当前只支持没有门票消耗的理智关卡') end
  local cost=CS.Torappu.StageDataUtil.GetStageApCost(c.model,1)
  if type(cost)~='number' or cost<=0 then fail('当前关卡不是已支持的理智关卡') end
  local p=get(get(CS.Torappu.PlayerData,'instance'),'data')
  local ap=B.number(get(get(p,'status'),'ap'))
  if not ap then fail('无法核实当前理智') end
  if ap<cost and not (j.pauseForSanity or j.medicine) then fail('理智不足，未使用药剂或源石') end
  return cfg,ap,cost
end
local function configuredRounds(cfg)
  local multi=get(cfg,'isMultipleBattleTwiceAndMore')
  if multi==false then return 1 end
  local n=tonumber(get(cfg,'multipleBattleTimes'))
  if multi==true and n and n>=2 and n<=10 and n==math.floor(n) then return n end
end
local function checkPreview(c,j)
  local cfg,ap,cost=preparePreview(c,j)
  if get(cfg,'isAutoBattle')~=true then fail('请先在关卡预览中启用已有的原生代理指挥') end
  if configuredRounds(cfg)~=(j.batch or 1) then fail('原生连战次数与本批计划不符') end
  return ap,cost
end
local function snapshot(job)
  local ctx,err=job.nav:snapshot()
  if not ctx then fail(err or '原生关卡状态不可读') end
  if ctx.screen=='blocked' and not (job.phase=='sanity' and ctx.blockKind=='sanity' and ctx.apConfirmedOpen==true) then
    fail(ctx.message or '原生页面阻止了自动作战')
  end
  return ctx
end
local function phase(job,name,timeout)
  job.phase=name; job.deadline=B.clock()+timeout; job.sent=false
end
local function navigate(j)
  j.routeTicket={}
  j.endingAt=nil; j.failurePages=nil
  phase(j,'navigate',45)
end
local function preview(j)
  j.autoSent=false; j.repeatSent=false; j.batch=nil
  j.endingAt=nil; j.failurePages=nil
  phase(j,(j.selection or j.batchSize>1) and 'configure' or 'preview',20)
end
function F.start(times,stage,difficulty,dropTargets,pauseForSanity,medicine,batchSize,preparedStage)
  if type(times)~='number' or times~=math.floor(times) or times<1 or times>99 then fail('原生代理次数必须为 1～99') end
  local j={status='running',completed=0,total=times,nav=DTNEXT_MAA_NAVIGATION.new(),
    batchSize=batchSize or 1,pauseForSanity=pauseForSanity==true,sanityPrompts=0,dropTargets=dropTargets,dropCounts={},dropKinds=0,dropReadFailures=0,seen={},settlements=B.array()}
  if medicine then
    j.medicine=medicine
    j.medicineAccount=DTNEXT_MAA_MALL.session()
    j.medicineUsed=0
    DTNEXT_MAA_MEDICINE.checkOutstanding(j.medicineAccount)
  end
  local c=snapshot(j)
  if stage then
    if c.screen~='menu' and c.screen~='stage' then fail('请从可选关的非战斗页面开始') end
    -- A trusted activity runner may supply the native rerun zone for a shared stage.
    local picked=preparedStage or j.nav:resolveStage({stage_name=stage,difficulty=difficulty})
    if preparedStage and (picked.stageId~=stage or picked.difficulty~=difficulty) then fail('复刻关卡身份不符') end
    if not picked.apCost or picked.apCost<=0 then fail('仅支持消耗理智的普通作战关卡') end
    j.selection=picked
    j.stageId,j.difficulty=picked.stageId,picked.difficulty
    navigate(j)
  else
    if c.screen~='stage' or type(c.stageId)~='string' or not c.difficulty then fail('请先打开目标关卡的预览页') end
    j.stageId,j.difficulty=c.stageId,c.difficulty
    if j.batchSize==1 then checkPreview(c,j) else preparePreview(c,j) end
    preview(j)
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
  local expected=j.batch or 1
  local n=tonumber(get(input,'multipleBattleTimes'))
  if not input or get(input,'isAutoBattle')~=true
    or (expected==1 and not (multi==false or (multi==true and n==1)))
    or (expected>1 and (multi~=true or n~=expected)) then
    fail('当前战斗不是已提交的原生代理批次')
  end
  if type(c.battleId)~='string' or c.battleId=='' or j.seen[c.battleId] then fail('无法确认新的原生战斗 ID') end
  if j.battleId and j.battleId~=c.battleId then fail('战斗 ID 已变化') end
  j.battleId=c.battleId
end
local function listLength(list)
  local n=tonumber(get(list,'Count') or get(list,'Length'))
  return n and n>=0 and n<=128 and n==math.floor(n) and n or nil
end
local function nativeDrops(response)
  local alternative=get(response,'overrideRewards')
  if alternative~=nil and listLength(alternative)~=0 then
    return nil,'原生结算含替代奖励，无法核实普通掉落'
  end
  local rewards=get(response,'rewards')
  local n=listLength(rewards)
  if not n then return nil,'普通掉落列表缺失或超限' end
  local counts={}
  for i=0,n-1 do
    local row=get(rewards,i)
    local id=get(row,'id')
    local qty=tonumber(get(row,'count'))
    if type(id)~='string' or id=='' or #id>128 or not qty or qty<0 or qty>2147483647 or qty~=math.floor(qty) then
      return nil,'普通掉落条目不可核实'
    end
    if qty>0 then counts[id]=(counts[id] or 0)+qty end
  end
  return counts
end
local function lines(counts)
  local result=B.array()
  for id,qty in pairs(counts or {}) do result[#result+1]={itemId=id,count=qty} end
  table.sort(result,function(a,b) return a.itemId<b.itemId end)
  return result
end
local function recordDrops(j)
  local counts=j.pendingDrops
  local new=0
  for id in pairs(counts or {}) do if not j.dropCounts[id] then new=new+1 end end
  if counts and j.dropKinds+new>256 then
    counts=nil; j.pendingDropError='普通掉落累计种类超过上限'
  end
  if not counts then
    j.lastDrops=nil
    j.dropReadFailures=j.dropReadFailures+1
    j.lastDropError=j.pendingDropError
  else
    for id,qty in pairs(counts) do j.dropCounts[id]=(j.dropCounts[id] or 0)+qty end
    j.dropKinds=j.dropKinds+new
    j.lastDrops=lines(counts)
    j.lastDropError=nil
  end
  j.pendingDrops=nil; j.pendingDropError=nil
  return counts~=nil
end
local function batchCost(c,n)
  local cost=tonumber(CS.Torappu.StageDataUtil.GetStageApCost(c.model,n))
  if not cost or cost<=0 or cost~=math.floor(cost) then fail('无法核实原生连战理智消耗') end
  return cost
end
local function chooseBatch(j,c,cfg,ap)
  if j.batchSize==1 or get(cfg,'canMultipleBattle')~=true then return 1 end
  local min,max=j.nav:batchBounds()
  for n=math.min(j.batchSize,j.total-j.completed,max),min,-1 do
    if batchCost(c,n)<=ap then return n end
  end
  return 1
end
local function settledRounds(j,c)
  local expected=j.batch or 1
  if expected==1 then
    local result=c.batchResult
    if result and result.isMultiple==true and result.rounds~=1 then fail('单场任务却收到非单场原生回执') end
    return 1
  end
  local result=c.batchResult
  local n=result and result.rounds
  if not result or result.isMultiple~=true or type(n)~='number' or n<1 or n>expected or n~=math.floor(n) then
    fail('原生连战结算场次不可核实；不会按计划值计数')
  end
  return n
end
local function step(j)
  if B.clock()>=j.deadline then
    if j.phase=='sanity' then
      j.stopReason='sanity_timeout'
      fail(j.medicine and '未能确认药剂扣除和理智入账；不会重发' or '等待手动补理智超时；没有重开弹窗')
    end
    fail('等待原生战斗状态超时；未重发操作')
  end
  if j.medicine and DTNEXT_MAA_MALL.session()~=j.medicineAccount then fail('自动用药任务期间切换了游戏账号') end
  local c=snapshot(j)
  if j.phase=='sanity' then
    if j.medicine then
      if j.medicineReceipt and not j.medicineConfirmed and DTNEXT_MAA_MEDICINE.receipt(j.medicineReceipt) then
        j.medicineConfirmed=true
        j.medicineUsed=j.medicineUsed+1
      end
      if c.screen=='blocked' then
        if DTNEXT_MAA_MALL.blocked() then return end
        if j.medicineConfirmed or j.medicineNoSpend then
          if c.sanityView~=j.medicineView then fail('原生理智窗口已被替换；停止续刷') end
          if not j.medicineDismissed then
            j.medicineDismissed=true
            c.sanityView:Dismiss()
          end
        elseif not j.medicineReceipt then
          j.medicineView=c.sanityView
          j.medicineReceipt=DTNEXT_MAA_MEDICINE.submit(c.sanityView,j.sanityPage,j.sanityCost,j.medicine,j.medicineAccount)
          j.medicineNoSpend=j.medicineReceipt==nil
          j.deadline=B.clock()+25
        end
        return
      end
      if c.screen~='stage' or not sameContext(j,c) or c.owner~=j.sanityOwner then fail('用药期间离开了原关卡预览；已停止') end
      local ap,cost=checkPreview(c,j)
      if not DTNEXT_MAA_MALL.blocked() and (j.medicineConfirmed or j.medicineNoSpend) then
        if ap<cost then fail('理智仍不足；不会重发') end
        j.message=nil
        j.sanityOwner=nil;j.sanityPage=nil;j.medicineView=nil
        if j.batchSize>1 then preview(j) else phase(j,'preview',20) end
      end
      return
    end
    if c.screen=='blocked' then
      j.sanityOpened=true; j.sanityClosedAt=nil
      return
    end
    if c.screen~='stage' or not sameContext(j,c) or c.owner~=j.sanityOwner then fail('补理智期间离开了原关卡预览；已停止') end
    local ap,cost=checkPreview(c,j)
    if DTNEXT_MAA_MALL.blocked() then return end
    if ap>=cost and ap>j.sanityBefore then
      j.sanityOwner=nil; j.message=nil
      if j.batchSize>1 then preview(j) else phase(j,'preview',20) end
    elseif j.sanityOpened then
      j.sanityClosedAt=j.sanityClosedAt or B.clock()
      if B.clock()-j.sanityClosedAt>=4 then
        j.stopReason='sanity_not_restored'
        fail('理智恢复界面已关闭，理智仍不足；已停止')
      end
    end
  elseif j.phase=='navigate' then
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
    local cfg,ap=preparePreview(c,j)
    local auto=get(cfg,'isAutoBattle')
    if auto==false and not j.autoSent then
      j.autoSent=true
      c.owner:OnAutoBattleSwitchClick()
    elseif auto~=true then
      -- The native settings update asynchronously on some client builds.
      if not j.autoSent or auto~=false then fail('无法核实原生代理开关') end
    else
      j.batch=j.batch or chooseBatch(j,c,cfg,ap)
      local configured=configuredRounds(cfg)
      if configured==j.batch then phase(j,'preview',20)
      elseif configured and not j.repeatSent and get(cfg,'canMultipleBattle')==true then
        j.repeatSent=true
        c.owner:_OnSelectedMultipleBattleTimes(j.batch)
      elseif not configured or not j.repeatSent then fail('无法设置本批原生连战次数') end
    end
  elseif j.phase=='preview' then
    if c.screen=='squad' and j.sent then phase(j,'squad',20); return end
    if j.sent then return end -- Native transition; the old preview may coexist with the next page.
    local ap,cost=checkPreview(c,j)
    if (j.selection or j.pauseForSanity or j.medicine) and DTNEXT_MAA_MALL.blocked() then return end
    if ap<cost then
      if j.medicine and j.medicineUsed>=j.medicine.maxUses then
        j.stopReason='medicine_limit'; fail('已达到本次药剂用量上限；未继续开战')
      end
      local U=CS.Torappu.UI
      local open=get(U.Stage.StageBuyApView,'InitRender')
      local page=c.owner:GetPage()
      if type(open)~='function' or not page or page~=get(U.UIPageController,'activePage') then
        fail('无法核实当前关卡的原生补理智界面')
      end
      j.sanityBefore=ap; j.sanityOwner=c.owner; j.sanityOpened=false; j.sanityClosedAt=nil
      j.sanityPage=page;j.sanityCost=cost
      j.medicineReceipt=nil;j.medicineConfirmed=false;j.medicineDismissed=false;j.medicineNoSpend=false
      j.sanityPrompts=j.sanityPrompts+1
      j.message=j.medicine and '理智不足，核对已授权的游戏内药剂' or '理智不足，请在原生窗口手动处理；不会自动消耗资源'
      phase(j,'sanity',j.medicine and 25 or 120)
      j.nav.nextProbe=0
      open(page,cost) -- Display only; never invoke either native spend handler.
      return
    end
    if (j.batch or 1)>1 then
      cost=batchCost(c,j.batch)
      if ap<cost then fail('理智已变化，无法安全提交原生连战') end
    end
    j.cost=cost; j.sent=true; c.owner:OnStartBattleClick()
  elseif j.phase=='squad' then
    if c.screen=='battle' or c.screen=='result' or c.screen=='failure_prompt' or c.screen=='battle_ending' then
      if not j.sent then fail('检测到外部开战') end
      verifyReplay(j,c); phase(j,'battle',1800*(j.batch or 1)); return
    end
    if c.screen~='squad' then return end
    if not sameContext(j,c) then fail('原生编队页面的关卡不匹配') end
    local kind=get(c.bean,'squadMode')
    local auto=CS.Torappu.UI.Squad.SquadMode.AUTO_BATTLE
    if auto==nil or kind==nil or B.enum(auto)==nil or B.enum(auto)~=B.enum(kind) then fail('编队页面未进入原生代理指挥模式') end
    if get(c.bean,'allowStartBattle')~=true or get(c.bean,'isSquadValid')~=true then return end
    if not j.sent and (not (j.selection or j.pauseForSanity or j.medicine) or not DTNEXT_MAA_MALL.blocked()) then
      local player=get(get(CS.Torappu.PlayerData,'instance'),'data')
      local ap=B.number(get(get(player,'status'),'ap'))
      if not ap or ap<j.cost then fail('编队阶段理智不足；未提交开战') end
      j.sent=true; c.owner:EventOnStartBattleClick()
    end
  elseif j.phase=='battle' then
    if c.screen=='battle' then verifyReplay(j,c); return end
    if c.screen=='failure_prompt' or c.screen=='battle_ending' then
      verifyReplay(j,c)
      j.endingAt=j.endingAt or B.clock()
      if B.clock()-j.endingAt>=30 then fail('战斗已结束，但未收到原生结算；没有重开') end
      if c.failurePage then
        j.failurePages=j.failurePages or {}
        local id=c.failurePage:GetInstanceID()
        if not j.failurePages[id] then
          j.failurePages[id]=true
          c.failurePanel:OnPanelClicked() -- one native acknowledgement per distinct page.
        end
      end
      return
    end
    if c.screen~='result' then
      if j.endingAt and B.clock()-j.endingAt>=30 then fail('未收到原生结算；没有重开') end
      return
    end
    verifyReplay(j,c)
    if c.resultPending then return end
    if c.result~='victory' then
      if c.result~='defeat' then fail('原生代理结算无法核实；没有重开') end
      j.ticket={resultToken=c.resultToken}; phase(j,'defeat_return',30); return
    end
    j.pendingRounds=settledRounds(j,c)
    j.pendingDrops,j.pendingDropError=nativeDrops(c.resultToken)
    j.ticket={resultToken=c.resultToken}
    phase(j,'settle',30)
  elseif j.phase=='defeat_return' then
    if c.screen=='result' then
      verifyReplay(j,c)
      if c.result~='defeat' then fail('原生失败结算已变化；没有重开') end
    elseif (c.screen=='stage' or c.screen=='menu') and not j.ticket.homeSent then fail('失败结算在确认前消失') end
    local status,reason=j.nav:perform('settle',{},c,j.ticket)
    if status=='error' then fail(reason) end
    if status=='done' then
      j.settlements[#j.settlements+1]={index=#j.settlements+1,result='defeat',plannedRounds=j.batch or 1,
        confirmedRounds=0,completedAfter=j.completed,returnedFromSettlement=true}
      j.status='defeat'; j.stopReason='defeat'; j.message='原生代理未获胜，已退出失败结算；未重打'
    end
  elseif j.phase=='settle' then
    if c.screen=='result' then
      verifyReplay(j,c)
      if c.result~='victory' or settledRounds(j,c)~=j.pendingRounds then fail('原生结算结果已变化') end
    elseif (c.screen=='stage' or c.screen=='menu') and not j.ticket.homeSent then fail('结算界面在确认前消失') end
    local status,reason=j.nav:perform('settle',{},c,j.ticket)
    if status=='error' then fail(reason) end
    if status=='done' then
      local confirmed=j.pendingRounds
      j.pendingRounds=nil
      j.completed=j.completed+confirmed; j.seen[j.battleId]=true; j.battleId=nil
      j.lastBatchRounds=confirmed
      local read=recordDrops(j)
      j.settlements[#j.settlements+1]={index=#j.settlements+1,result='victory',plannedRounds=j.batch or 1,
        confirmedRounds=confirmed,completedAfter=j.completed,returnedFromSettlement=true,
        dropsVerified=read,drops=j.lastDrops,dropError=j.lastDropError}
      if confirmed<(j.batch or 1) then
        j.stopReason='partial_batch'; fail('原生连战只确认了部分场次；未继续开战')
      end
      if j.dropTargets then
        if not read then
          j.stopReason='drops_unverified'
          fail((j.lastDropError or '普通掉落不可核实')..'；已停止，未开启下一场')
        end
        for id,target in pairs(j.dropTargets) do
          if (j.dropCounts[id] or 0)>=target then
            j.status='completed'; j.stopReason='target_reached'; j.message='已达到至少一项掉落目标'; return
          end
        end
      end
      if j.completed>=j.total then
        j.status='completed'; j.stopReason='limit_reached'
        j.message=j.dropTargets and '已达到场次上限，未达到掉落目标' or '原生代理全部完成'
        return
      end
      phase(j,'return',20)
    end
  elseif j.phase=='return' then
    if c.screen=='stage' then
      if j.selection and not sameContext(j,c) then navigate(j)
      else
        if not j.selection and j.batchSize==1 then checkPreview(c,j) end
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
  local targets=j and j.dropTargets and lines(j.dropTargets)
  for _,row in ipairs(targets or {}) do
    row.obtained=j.dropCounts[row.itemId] or 0
    row.reached=row.obtained>=row.count
  end
  return j and {status=j.status,phase=j.phase,total=j.total,completed=j.completed,
    message=j.message,stageId=j.stageId,difficulty=j.difficulty,automaticSelection=j.selection~=nil,batchSize=j.batchSize,currentBatch=j.batch,lastBatchRounds=j.lastBatchRounds,
    stopReason=j.stopReason,pauseForSanity=j.pauseForSanity,sanityPrompts=j.sanityPrompts,medicineUsed=j.medicineUsed,medicineLimit=j.medicine and j.medicine.maxUses,drops=lines(j.dropCounts),lastDrops=j.lastDrops,dropReadFailures=j.dropReadFailures,
    lastDropError=j.lastDropError,dropTargets=targets} or {status='idle'}
end
function F.report(j,offset,limit)
  local rows=B.array()
  if not j then return nil end
  local n=#j.settlements
  local last=math.min(n,offset+limit)
  for i=offset+1,last do rows[#rows+1]=j.settlements[i] end
  local job=F.view(j)
  job.lastDrops=nil; job.message=nil -- Native exceptions may contain internal request details.
  return {version=1,source='native_fight',job=job,rows=rows,totalBatches=n,offset=offset,
    nextOffset=last<n and last or nil}
end
DTNEXT_MAA_FIGHT=F
return F
