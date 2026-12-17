-- Native rerun missions. Use the player's actual mission state and stock UI,
-- never upload battle results directly or fill in task progress locally.
local B,F,N,S=DTNEXT_BATTLE,DTNEXT_MAA_FIGHT,DTNEXT_MAA_NAVIGATION,DTNEXT_MAA_MALL
local R={}
local get=B.get
local function fail(s) error(s,0) end
local function str(v) return type(v)=='string' and v~='' and v or nil end
local function int(v)
  local n=B.number(v)
  return n and n>=0 and n<9007199254740992 and n%1==0 and n or nil
end
local function sameEnum(a,b)
  local n=B.enum(a)
  return n~=nil and n==B.enum(b)
end
local function list(value,limit,fn)
  local n=int(get(value,'Count',get(value,'Length')))
  if not n or n>limit then fail('复刻任务：原生列表未就绪或超限') end
  for i=0,n-1 do fn(value[i]) end
  return n
end
local function item(dict,id)
  if not dict then return end
  local lookup=get(dict,'TryGetValue')
  if type(lookup)=='function' then
    local found,value=lookup(dict,id)
    if found then return value end
  elseif dict:ContainsKey(id) then return dict[id] end
end
local function visible(o)
  return B.alive(o) and get(get(o,'gameObject'),'activeInHierarchy')==true
end
local function page()
  local P=CS.Torappu.UI.UIPageController
  local p=get(P,'activePage')
  -- StagePage.isReady can remain false even with a live, idle activity controller.
  if get(P,'isTransiting')~=false or not B.alive(p) or get(p,'isClosed')~=false then return end
  -- Home exposes IsStateTransiting; the activity page inherits StateEnginePage.
  local busy=get(p,'IsStateTransiting') or get(p,'IsStateEngineTransiting')
  if type(busy)=='function' and busy(p)==false then return p end
end
local function controller(p)
  local A=CS.Torappu.UI.ActivityStage.ActivityStageController
  local a=A.FindInstanceInPage()
  if visible(a) and get(a,'page')==p then return a end
end
local function now()
  return int(get(CS.Torappu.DateTimeUtil,'timeStampNow')) or fail('无法核实服务器时间')
end
local function session()
  local T=CS.Torappu
  B.privateAccess(T.Network.Networker)
  local uid=str(get(get(T.Network.Networker,'instance'),'uid'))
  local data=get(get(T.PlayerData,'instance'),'data')
  if not uid or not data then fail('玩家数据尚未就绪') end
  return uid,data
end
local function readPlan(j,data,t)
  local T=CS.Torappu
  local states=get(get(get(data,'mission'),'missions'),'Activity')
  local pending,ready,values={},{},{}
  local remaining=0
  for _,m in ipairs(j.missions) do
    local state=item(states,m.id)
    local held=get(state,'state')
    local flags=T.MissionHoldingState
    if not sameEnum(held,flags.FINISHED) then
      remaining=remaining+1
      local progress=get(state,'progress')
      local count=int(get(progress,'Count',get(progress,'Length')))
      if sameEnum(held,flags.CONFIRMED) and count and count>0 then
        local full=true
        list(progress,32,function(row)
          local target,value=int(get(row,'target')),int(get(row,'value'))
          if not target or target<1 or not value or value<target then full=false end
        end)
        local first=get(progress,0)
        local target,value=int(get(first,'target')),int(get(first,'value'))
        if target and value then values[m.id]=value end
        if full then ready[m.id]=true
        elseif count==1 and target and value and value<target and (not m.ends or m.ends==0 or t<m.ends) then
          pending[m.id]=true
        end
      end
    else values[m.id]=false end  -- false specifically denotes stock FINISHED.
  end
  return {ready=ready,pending=pending,values=values,remaining=remaining}
end
local function missionStages(m)
  local p=get(m,'param')
  local count=int(get(p,'Length'))
  if not count or count<3 or count>32 then return end
  local mode,ids=p[0],str(p[1])
  local kind=get(m,'template')
  local function rank(v) local n=tonumber(v); return n==2 or n==3 end
  if not ids then return end
  if kind=='CompleteAnyStage' and mode=='0' then
    if not rank(p[2]) then return end
  elseif kind=='CompleteStageAct' and (mode=='0' or mode=='1') then
    if not tonumber(p[2]) or (mode=='1' and (count<4 or not rank(p[3]))) then return end
  elseif kind=='EnemyKill' and mode=='0' then
    if not tonumber(p[2]) then return end
  else return end
  local rows={}
  for id in ids:gmatch('[^^]+') do if #rows>=256 then return end; rows[#rows+1]=id end
  return rows
end
local function family(data)
  return (str(get(data,'tokenItemId')) or ''):match('^(.+)_token_')
end
local function resolve(j,id,saved)
  local T=CS.Torappu
  local raw=item(j.stageData,id)
  if not raw or not sameEnum(get(raw,'stageType'),T.StageType.ACTIVITY) then return end
  local original,suffix=(str(get(raw,'zoneId')) or ''):match('^([^_]+)_(.+)$')
  if not original or item(j.zoneOwners,raw.zoneId)~=original then return end
  local zone=raw.zoneId
  if original~=j.activityId then
    local token=family(item(j.editions,original))
    if not token or token~=family(item(j.editions,j.activityId)) then return end
    zone=j.activityId..'_'..suffix
  end
  if item(j.zoneOwners,zone)~=j.activityId or T.StageDataUtil.CheckIfZoneValid(zone)~=true then return end
  if not sameEnum(T.StageDataUtil.GetStagePlayerState(id),T.PlayerStageState.COMPLETE) then return end
  local ok,sel=pcall(j.nav.resolveStage,j.nav,{stage_name=id,exactStage=true})
  if not ok or not sel.apCost or sel.apCost<1 then return end
  -- PlayerStage is authoritative for whether a replay has been saved.
  -- Fight also rechecks the live preview before toggling or spending sanity.
  if get(item(saved,id),'hasBattleReplay')~=true then return end
  sel.zoneId=zone
  sel.activityId=j.activityId
  return sel
end
local function battlePlan(j,plan,data)
  local candidates,unique={},0
  local ap=int(get(get(data,'status'),'ap'))
  local saved=get(get(data,'dungeon'),'stages')
  local cheapest
  for _,m in ipairs(j.missions) do
    if plan.pending[m.id] then
      for _,id in ipairs(m.stages or {}) do
        if candidates[id]==nil then
          unique=unique+1
          if unique>256 then fail('复刻任务候选关卡超过安全上限') end
          local selection=not (j.failedStages and j.failedStages[id]) and resolve(j,id,saved)
          candidates[id]=selection and {selection=selection,ids={},specific=0} or false
        end
        local c=candidates[id]
        if c and not c.ids[m.id] then
          c.ids[m.id]=true
          if m.specific then c.specific=c.specific+1 end
        end
      end
    end
  end
  local best
  for id,c in pairs(candidates) do
    if c then
      local cost=c.selection.apCost
      cheapest=math.min(cheapest or cost,cost)
      if ap and cost<=ap then
        local score=0
        for _ in pairs(c.ids) do score=score+1 end
        c.score=score
        if not best or c.specific>best.specific
          or (c.specific==best.specific and (score*best.selection.apCost>best.score*cost
            or (score*best.selection.apCost==best.score*cost and (cost<best.selection.apCost
              or (cost==best.selection.apCost and id<best.selection.stageId))))) then best=c end
      end
    end
  end
  return best,cheapest
end
local function state(j,p)
  local U=CS.Torappu.UI
  local family=CS.Torappu.Activity.Act9D0
  local M=U.TemplateMission
  local template=j.nav:find('rerunTemplate',M.TemplateMissionState,true,true)
  local legacy=j.nav:find('rerunLegacy',family.Act9D0MissionState,true,true)
  local popup=template or legacy
  if not popup or (template and legacy) or popup:GetPage()~=p
    or popup:GetSupportStateEngine():GetFrontState()~=popup then return end
  return popup,template~=nil
end
local function open(j,p,a)
  local U=CS.Torappu.UI
  local A=U.ActivityStage
  local entry=get(a,'entry')
  if not visible(entry) then return end
  if entry:GetType().FullName=='Torappu.Activity.Act9D0.Act9D0StageEntry' then
    local btn=get(entry,'_buttonMission')
    if not visible(btn) or btn.interactable~=true then return end
    entry:EventOnMissionClicked()
    return true
  end
  local found
  for _,class in ipairs({A.TemplateActivityEntryCommonMissionPlugin,A.TemplateActivityEntryMissionPlugin}) do
    list(entry:GetComponentsInChildren(typeof(class),false),128,function(plugin)
      local owner=get(plugin,'actController')
      if visible(plugin) and owner and owner:GetActId()==j.activityId then
        if found then fail('复刻任务入口不唯一') end
        found=plugin
      end
    end)
  end
  if found then found:OnMissionClick(); return true end
end
local function claim(j,p,popup,isTemplate,plan)
  local U=CS.Torappu.UI
  local a=controller(p)
  if not a or get(a,'activityId')~=j.activityId then fail('界面已离开本期活动，未领取') end
  if isTemplate then
    local M=U.TemplateMission
    local bean=get(popup,'m_missionStateBean')
    local param=get(bean,'inputParam')
    if not sameEnum(get(param,'source'),M.TemplateMissionDisplaySource.ACT) then fail('当前不是活动任务面板') end
    if list(get(param,'missionGroupList'),128,function(row)
      if not sameEnum(get(row,'source'),M.TemplateMissionDataSource.ACT) or get(row,'groupId')~=j.activityId then
        fail('原生面板含其他任务组，未自动领取')
      end
    end)<1 then fail('活动任务组未就绪') end
    local view=get(popup,'m_missionController')
    local property=get(bean,'property')
    local vm=property and property:GetValueNotNull()
    if not vm or not view or type(get(view,'_CheckIfCanReact'))~='function' then fail('复刻任务面板类型不受支持') end
    if view:_CheckIfCanReact()~=true then return end
    local ids={}
    list(vm:GetCanClaimMissionList(),512,function(id)
      if not plan.ready[id] then fail('原生可领取清单与实际进度不符，未领取') end
      ids[id]=true
    end)
    if not next(ids) then return end
    j.claimedIds=ids
    view:_EventOnClaimAllClick()
  else
    local bean=get(popup,'m_stateBean')
    local chosen
    list(get(bean,'missionModelList'),512,function(row)
      local id=get(get(row,'data'),'id')
      if id and plan.ready[id] and not chosen then chosen=id end
    end)
    if not chosen then fail('活动面板没有显示已达标任务') end
    j.claimedIds={[chosen]=true}
    popup:EventOnMissionObjClicked(chosen)
  end
  j.phase='receipt'; j.deadline=B.clock()+20
end
local function setupNative()
  local U=CS.Torappu.UI
  local M=U.TemplateMission
  for _,class in ipairs({U.State,M.TemplateMissionState,M.TemplateMissionCommonViewController,
    CS.Torappu.Activity.Act9D0.Act9D0StageEntry,CS.Torappu.Activity.Act9D0.Act9D0MissionState}) do B.privateAccess(class) end
end
local function candidate(db,basic,id,t)
  if get(basic,'isReplicate')~=true then return end
  local first,last,reward=int(get(basic,'startTime')),int(get(basic,'endTime')),int(get(basic,'rewardEndTime'))
  if not first or not last or not reward or first>last or last>reward or t<first or t>=reward then return end
  local group=db:GetMissionGroupData(id)
  local ids=get(group,'missionIds')
  if not ids then return end
  local row={activityId=id,name=str(get(basic,'name')) or id,playEnd=last,rewardEnd=reward,missions={}}
  if list(ids,512,function(mid)
    local m=db:GetActMission(mid)
    if get(m,'id')~=mid or get(m,'missionGroup')~=id then fail('活动任务元数据不一致：'..id) end
    row.missions[#row.missions+1]={id=mid,ends=int(get(m,'countEndTs')),stages=missionStages(m),specific=get(m,'template')=='CompleteAnyStage' or (get(m,'template')=='CompleteStageAct' and get(get(m,'param'),0)=='1')}
  end)==0 then return end
  return row
end
local function bestCandidate(tableData,db,data,t)
  local basics=get(tableData,'basicInfo')
  if not basics then fail('活动目录尚未就绪') end
  local it=basics:GetEnumerator()
  local ok,best=pcall(function()
    local picked,seen=nil,0
    while it:MoveNext() do
      seen=seen+1
      if seen>4096 then fail('活动目录超限，未自动导航') end
      local pair=it.Current
      local id=str(pair.Key)
      local row=id and candidate(db,pair.Value,id,t)
      if row then
        local plan=readPlan(row,data,t)
        local ready=next(plan.ready)~=nil
        -- Do not route to a finished, or an unclaimable reward-only edition.
        if plan.remaining>0 and (t<row.playEnd or ready) then
          row.priority=ready and 2 or (next(plan.pending) and 1 or 0)
          if not picked or row.priority>picked.priority
            or (row.priority==picked.priority and (row.rewardEnd<picked.rewardEnd
              or (row.rewardEnd==picked.rewardEnd and row.activityId<picked.activityId))) then picked=row end
        end
      end
    end
    return picked
  end)
  pcall(function() it:Dispose() end)
  if not ok then error(best,0) end
  return best
end
function R.start()
  setupNative()
  local T=CS.Torappu
  local p=page()
  if not p or S.blocked() then fail('请在大厅或复刻活动页面启动，并先关闭弹窗') end
  local a=controller(p)
  local id=str(get(a,'activityId'))
  local tableData=N.staticData(T.ActivityDB)
  local db=get(T.ActivityDB,'instance')
  if not tableData or not db then fail('活动目录尚未就绪') end
  local t=now()
  local uid,data=session()
  local j=id and candidate(db,item(get(tableData,'basicInfo'),id),id,t)
  if not j then
    local home=get(T.UI.UIPageController,'activePageName')=='home'
    if not home or p:IsInitialState()~=true or T.UI.UIRouteUtil.IsRouteToStageSupported()~=true then
      fail('请返回大厅，再启动自动检测复刻活动')
    end
    j=bestCandidate(tableData,db,data,t)
    if not j then fail('没有开放且仍可作战或领奖的别传复刻活动') end
    j.entryFrom=p
  end
  j.uid,j.nav=uid,N.new()
  j.stageData=get(N.staticData(T.StageDB),'stages')
  j.zoneOwners=get(tableData,'zoneToActivity')
  j.editions=get(get(tableData,'activity'),'typeAct9d0Data')
  j.claimed,j.battles=0,0
  j.status,j.phase,j.deadline='running',j.entryFrom and 'entry' or 'plan',B.clock()+30
  if j.entryFrom then j.message='已检测到复刻活动，等待进入活动首页' end
  return j
end
function R.pending(j) return j and j.status=='running' or false end
function R.outstanding(j)
  if not j or not j.claimedIds then return false end
  local uid,data=session()
  if uid~=j.uid then return false end
  local plan=readPlan(j,data,now())
  for id in pairs(j.claimedIds) do if plan.values[id]~=false then return true end end
  j.claimedIds=nil
  return false
end
function R.stop(j)
  if R.pending(j) then
    if j.phase=='receipt' then j.cancelAfterReceipt=true; j.message='将停止后续任务，等待本次领奖回执'; return end
    F.stop(j.fight); j.status='stopped'; j.message='已停止，不会开启下一场或再次领奖'
  end
end
local function nextPhase(j,phase,seconds)
  j.phase=phase; j.deadline=B.clock()+seconds
end
local function step(j)
  local uid,data=session()
  if uid~=j.uid then fail('活动任务期间游戏账号已变化') end
  local t=now()
  if j.phase=='fight' then
    local f=j.fight
    if t>=j.playEnd and f.phase~='battle' and f.phase~='settle' and not (f.phase=='squad' and f.sent) then
      fail('活动关卡已关闭，不再开战')
    end
    F.tick(f)
    if f.status=='running' then return end
    if f.status=='defeat' then
      j.failedStages=j.failedStages or {}
      j.failedStages[f.stageId]=true
      j.defeats=(j.defeats or 0)+1
      j.message='已跳过未获胜关卡 '..f.stageId..'，继续核对其他任务与可领奖励'
      j.fight=nil; j.previous=nil; nextPhase(j,'plan',20); return
    end
    if f.status~='completed' then fail(f.message or '复刻活动原生代理失败') end
    j.battles=j.battles+1
    nextPhase(j,'progress',8)
    return
  end
  if t>=j.rewardEnd then fail('活动任务领取期已结束') end
  if B.clock()>=j.deadline then
    fail(({receipt='未确认活动奖励入账，不会重试',progress='原生结算后没有确认任务进度，不会继续消耗理智',
      open='未能打开本期任务面板',route='未能回到本期活动首页',entry='未能进入选中的复刻活动，不会重复导航'})[j.phase] or '等待安全的游戏界面超时')
  end
  local plan=readPlan(j,data,t)
  j.remaining=plan.remaining
  if j.phase=='progress' then
    for id in pairs(j.previous.ids) do
      local v=plan.values[id]
      if v==false or (type(v)=='number' and v>(j.previous.values[id] or -1)) then
        j.fight=nil;j.previous=nil;nextPhase(j,'plan',20);return
      end
    end
    return
  end
  local p=page()
  if not p then return end
  if j.phase=='entry' then
    if S.blocked() then return end
    local a=controller(p)
    if a and get(a,'activityId')==j.activityId and visible(get(a,'entry')) then
      j.entryFrom=nil; j.message=nil
      nextPhase(j,'plan',20)
    elseif not j.entrySent then
      local route=CS.Torappu.UI.UIRouteUtil
      if p~=j.entryFrom or get(CS.Torappu.UI.UIPageController,'activePageName')~='home' or p:IsInitialState()~=true then
        fail('启动后已离开大厅，取消活动导航')
      end
      if route.IsRouteToStageSupported()~=true then return end
      j.entrySent=true
      route.RouteToStageActivity(j.activityId)
    end
    return
  end
  if j.phase=='receipt' then
    if p~=j.claimPage then fail('领取回执期间已离开原活动页面') end
    for id in pairs(j.claimedIds) do if plan.values[id]~=false then return end end
    for _ in pairs(j.claimedIds) do j.claimed=j.claimed+1 end
    j.claimedIds=nil
    if j.cancelAfterReceipt then
      j.status='stopped'; j.message='最后一笔任务奖励已确认，后续任务已停止'
      return
    end
    nextPhase(j,'rewardPopup',12)
    j.rewardUntil=B.clock()+1.5
    return
  end
  if j.phase=='rewardPopup' then
    if p~=j.claimPage then fail('活动领奖后页面已变化') end
    local popup=state(j,p)
    if not popup then return end
    local reward=j.nav:find('rerunReward',CS.Torappu.UI.UIGainItemFloatPanel,false,true)
    if reward and not j.dismissedReward then
      j.dismissedReward=true; reward:EventOnConfirmClicked()
    elseif not reward and B.clock()>=j.rewardUntil then
      j.dismissedReward=nil;nextPhase(j,'plan',20)
    end
    return
  end
  if S.blocked() then return end
  local popup,template=state(j,p)
  if j.phase=='open' then
    if popup then j.claimPage=p; claim(j,p,popup,template,plan) end
    return
  end
  if j.phase=='leaving' then
    if not popup then nextPhase(j,'plan',20) end
    return
  end
  local a=controller(p)
  if j.phase=='route' then
    if a and get(a,'activityId')==j.activityId and visible(get(a,'entry')) and open(j,p,a) then
      nextPhase(j,'open',15)
    end
    return
  end
  if plan.remaining==0 then j.status='completed'; j.message='本期复刻活动任务已全部领取'; return end
  local pick,cost
  if t<j.playEnd and j.battles<99 then pick,cost=battlePlan(j,plan,data) end
  if pick then
    if popup then
      if not j.claimPage or p~=j.claimPage then fail('请先关闭当前任务面板') end
      if template then popup:EventOnBackClicked()
      elseif popup:GetSupportStateEngine():RemoveTop()~=true then fail('无法退出复刻任务面板') end
      nextPhase(j,'leaving',12)
      return
    end
    j.previous={ids=pick.ids,values=plan.values}
    j.fight=F.start(1,pick.selection.stageId,pick.selection.difficulty,nil,false,nil,1,pick.selection)
    j.phase='fight'
    return
  end
  if next(plan.ready) then
    if popup then j.claimPage=p; claim(j,p,popup,template,plan)
    elseif a and get(a,'activityId')==j.activityId and visible(get(a,'entry')) and open(j,p,a) then
      nextPhase(j,'open',15)
    else
      local route=CS.Torappu.UI.UIRouteUtil
      if route.IsRouteToStageSupported()~=true then return end
      route.RouteToStageActivity(j.activityId)
      nextPhase(j,'route',30)
    end
    return
  end
  j.status='partial'
  j.message=t>=j.playEnd and '活动关卡已关闭；剩余任务无法推进'
    or j.battles>=99 and '达到单次 99 场上限，未开启下一场'
    or cost and '现有理智不足或无法核实；未使用药剂或源石'
    or (j.defeats and '已跳过未获胜关卡；剩余任务需要手动完成或重新录制代理')
    or '剩余任务没有可用原生代理，或需要解锁、手动首通或特殊玩法'
end
function R.tick(j)
  if R.pending(j) then
    local ok,err=pcall(step,j)
    if not ok then F.stop(j.fight); j.status='error';j.message=tostring(err) end
  end
end
function R.view(j)
  return j and {status=j.status,phase=j.phase,activityId=j.activityId,name=j.name,
    remaining=j.remaining,claimed=j.claimed,battles=j.battles,defeats=j.defeats,message=j.message,
    stageId=j.fight and j.fight.stageId} or {status='idle'}
end
DTNEXT_MAA_RERUN=R
return 'MAA native rerun missions'
