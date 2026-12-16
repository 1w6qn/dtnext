-- Normal-client MAA navigation. No forged requests or battle-result writes.
-- Each transition goes through the same native UI handler as a user action.
local B=DTNEXT_BATTLE
local N={}
local A={}; A.__index=A
local function get(o,k,d) return B.get(o,k,d) end
local function number(v) return B.number(v) or (B.enum and B.enum(v)) end
local function fail(s) error('MAA 自动流程：'..s,0) end
local function integer(v,lo,hi)
  local n=number(v); return n and n%1==0 and n>=lo and n<=hi and n or nil
end
local function text(v) return type(v)=='string' and v~='' and v or nil end
local function same(a,b)
  if a==b then return true end
  if a==nil or b==nil then return false end
  local ok,value=pcall(function() return a:Equals(b) end)
  return ok and value==true
end
local function typeName(o)
  local ok,value=pcall(function() return o:GetType().FullName end)
  return ok and value or nil
end
local function each(list,limit,fn)
  local count=integer(get(list,'Length',get(list,'Count',get(list,'count'))),0,limit)
  if not count then fail('原生列表长度缺失或超过上限') end
  for i=0,count-1 do fn(list[i],i) end
  return count
end
local function dict(value,limit,fn)
  if not value then fail('客户端数据尚未就绪') end
  if type(value)=='table' and get(value,'GetEnumerator')==nil then
    local count=0
    for k,v in pairs(value) do count=count+1; if count>limit then fail('客户端字典超过上限') end; fn(k,v) end
    return
  end
  local it=value:GetEnumerator()
  local ok,err=pcall(function()
    local count=0
    while it:MoveNext() do
      count=count+1; if count>limit then fail('客户端字典超过上限') end
      fn(it.Current.Key,it.Current.Value)
    end
  end)
  pcall(function() it:Dispose() end)
  if not ok then error(err,0) end
end
local function staticData(class)
  local data=get(class,'data')
  if data then return data end
  local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
  local kind=typeof(class)
  for _=1,8 do
    if not kind then break end
    local property=kind:GetProperty('data',flags)
    if property and property:GetGetMethod(true).IsStatic then return property:GetValue(nil,nil) end
    kind=kind.BaseType
  end
end
N.staticData=staticData
local function active(o,state)
  return B.alive(o) and get(get(o,'gameObject'),'activeInHierarchy')==true
    and (not state or get(o,'isResumed')==true)
end
local function prepareTypes()
  local U=CS.Torappu.UI
  B.privateAccess(U.State)
  for _,class in ipairs({CS.Torappu.CharacterDB,U.Stage.StageBuyApView,U.Stage.StagePreviewState,U.Stage.StageStateBean,U.Stage.StagePage,
    U.Squad.SquadHomeState,U.Squad.SquadHomeStateBean,U.Squad.SquadGroupViewModel,
    U.Squad.SquadViewModel,U.Squad.SquadItemStruct,U.UISquadEditCharModel,U.CharacterCardViewModel,
    U.BattleFinish.BattleFinishHomeState,U.BattleFinish.BattleFinishHomeStateBean,
    U.BattleFinish.BattleFinishHomeView,U.BattleFinish.BattleFinishSceneManager}) do B.privateAccess(class) end
end
function N.new() return setmetatable({cache={},nextProbe=0},A) end
function A:find(key,class,state,probe)
  local old=self.cache[key]
  if active(old,state) then return old end
  self.cache[key]=nil
  if not probe then return nil end
  local found
  local objects=CS.UnityEngine.Object.FindObjectsOfType(typeof(class))
  each(objects,64,function(candidate)
    if active(candidate,state) then
      if found then fail('当前存在多个活动界面：'..key) end
      found=candidate
    end
  end)
  self.cache[key]=found; return found
end
local function playerData()
  local player=get(CS.Torappu.PlayerData,'instance')
  local data=get(player,'data')
  if not data or not get(data,'troop') or not get(data,'status') then fail('当前玩家数据尚未就绪') end
  return data
end
local function isSupportedStage(stage)
  local T=CS.Torappu.StageType; local kind=get(stage,'stageType')
  return same(kind,T.MAIN) or same(kind,T.DAILY) or same(kind,T.ACTIVITY) or same(kind,T.SUB) or same(kind,T.TRAINING)
end
local function difficulty(stage) local value=number(get(stage,'difficulty')); return (value==1 or value==2) and value or nil end
local function levelMatch(a,b)
  local function key(v) return type(v)=='string' and v:gsub('\\','/'):lower():gsub('^.-/level_',''):gsub('^level_','') end
  return key(a)~=nil and key(a)==key(b)
end
function A:resolveStage(plan)
  local rows={}; local exact={}
  local stages=get(staticData(CS.Torappu.StageDB),'stages')
  local function collect(key,stage)
    local id=text(get(stage,'stageId')) or text(key)
    if id then
      local matches=id==plan.stage_name or get(stage,'code')==plan.stage_name or get(stage,'name')==plan.stage_name or levelMatch(get(stage,'levelId'),plan.stage_name)
      local d=difficulty(stage)
      if matches and isSupportedStage(stage) and d and (plan.difficulty==nil or plan.difficulty==0 or plan.difficulty==3 or plan.difficulty==d) then
        local row={stageId=id,stage=stage,difficulty=d}
        rows[#rows+1]=row; if id==plan.stage_name then exact[#exact+1]=row end
      end
    end
  end
  if plan.exactStage then
    local lookup=get(stages,'TryGetValue')
    if type(lookup)=='function' then
      local found,row=lookup(stages,plan.stage_name)
      if found then collect(plan.stage_name,row) end
    elseif stages and stages:ContainsKey(plan.stage_name) then
      collect(plan.stage_name,stages[plan.stage_name])
    end
  else dict(stages,20000,collect) end
  if #exact>0 then rows=exact end
  if #rows>1 and (not plan.difficulty or plan.difficulty==0 or plan.difficulty==3) then
    local normal={}; for _,row in ipairs(rows) do if row.difficulty==1 then normal[#normal+1]=row end end
    if #normal>0 then rows=normal end
  end
  if #rows~=1 then fail(#rows==0 and '找不到唯一可适配的普通关卡／难度' or '关卡名称或别名不唯一，请使用 stageId') end
  local selected=rows[1]; local stage=selected.stage
  if get(stage,'isStoryOnly')~=false or get(stage,'isPredefined')~=false or get(stage,'isHardPredefined')==true then fail('不支持剧情关或预设编队关卡') end
  if not text(get(stage,'levelId')) or not text(get(stage,'zoneId')) then fail('关卡缺少地图／区域标识') end
  if CS.Torappu.StageDataUtil.CheckIfPlayerStageAvail(selected.stageId)~=true
    or CS.Torappu.StageDataUtil.CheckIfStageUnlocked(selected.stageId)~=true
    or not CS.Torappu.StageDataUtil.GetStageOrNull(selected.stageId) then fail('关卡尚未解锁、未开放或不可用') end
  local ap=integer(get(stage,'apCost'),0,2147483647)
  local et=integer(get(stage,'etCost'),-1,2147483647)
  if not ap or not et then fail('无法核实关卡消耗') end
  if et>0 or text(get(stage,'etItemId')) then fail('暂不自动进入消耗门票／特殊道具的关卡') end
  selected.zoneId=get(stage,'zoneId'); selected.stageName=get(stage,'code') or selected.stageId; selected.apCost=ap
  return selected
end
function A:batchBounds()
  local data=staticData(CS.Torappu.GameDataConstsDB)
  if get(data,'multipleActionOpen')~=true then return 1,1 end
  local lo=integer(get(data,'defaultMinMultipleBattleTimes'),1,10)
  local hi=integer(get(data,'defaultMaxMultipleBattleTimes'),1,10)
  if not lo or not hi or hi<lo then fail('无法核实原生连战次数范围') end
  return math.max(lo,2),hi
end
-- MAA 的编号按模组类型排列，同一干员的开放顺序和 ID 后缀都不能替代类型。
local moduleCodes={X=1,Y=2,A=3,D=4,B=5}
-- 区分确实未佩戴和客户端属性读取失败，后者不能匹配 module=0。
local missingEquip={}
local function readEquipId(owner)
  local ok,id=pcall(function() return owner.equipId end)
  if not ok or (id~=nil and type(id)~='string') then return missingEquip end
  return id
end
local function equipped(model,equipId,battle)
  local id,level=equipId,nil
  if battle then
    local queries=get(model,'uniEquipQueries')
    local count=integer(get(queries,'Count'),0,1)
    if count==0 then return 0,0 end
    if count~=1 then return nil end
    local item=queries[0]
    id,level=text(get(item,'key')),integer(get(item,'level'),1,3)
  else
    if not model or id==missingEquip then return nil end
    if id==nil or id=='' then return 0,0 end
    local found,item=get(model,'equips'):TryGetValue(id)
    if not found or get(item,'locked')~=false or get(item,'hide')~=false then return nil end
    level=integer(get(item,'level'),1,3)
  end
  if not id or not level then return nil end
  local infoTable=get(staticData(CS.Torappu.UniEquipDB),'equipDict')
  local found,info=infoTable:TryGetValue(id)
  if not found or get(info,'uniEquipId')~=id then return nil end
  local kind=number(get(info,'type'))
  if not kind then return nil end
  if kind==number(CS.Torappu.UniEquipType.INITIAL) and level==1 then return 0,0 end
  if kind~=number(CS.Torappu.UniEquipType.ADVANCED) then return nil end
  return moduleCodes[get(info,'typeName2')],level
end
function N.checkTraining(req,model,skill,equipId,battle)
  if (req.potential or 0)>0 then
    local rank=integer(get(model,'potentialRank'),0,5)
    if not rank or rank+1<req.potential then return false,'潜能不足或无法核实' end
  end
  if (req.skill_level or 0)>0 then
    local level
    if battle then
      if get(skill,'isValid')~=false then level=integer(get(skill,'level'),1,10) end
    else
      local base=integer(get(model,'mainSkillLvl'),1,7)
      local mastery=integer(get(skill,'specializeLevel'),0,3)
      if base and mastery and (base==7 or mastery==0) then level=base+mastery end
    end
    if not level or level<req.skill_level then return false,'携带技能等级不足或无法核实' end
  end
  local wanted=req.module or -1
  if wanted>=0 or (req.module_level or 0)>0 then
    local ok,code,level=pcall(equipped,model,equipId,battle)
    if not ok or not code then return false,'无法核实实际携带的模组' end
    if wanted>=0 and code~=wanted then return false,'携带模组类型不匹配' end
    if level<(req.module_level or 0) then return false,'携带模组等级不足' end
  end
  return true
end
-- 预览与自动编队用当前形态，已编队的技能和模组由实际槽位决定。
function N.checkCard(card,oper,source,selectedIndex)
  if oper.role then
    local expected=get(CS.Torappu.ProfessionCategory,oper.role)
    if expected==nil or not same(get(card,'profession'),expected) then return false end
  end
  local req=oper.requirements or {}
  local elite,level=integer(get(card,'evolvePhase'),0,2),integer(get(card,'level'),1,90)
  if elite==nil or level==nil or elite<(req.elite or 0) or level<(req.level or 0) then return false end
  local index=selectedIndex or integer(get(card,'defaultSkillIndex'),0,2)
  if (oper.skill or 0)>0 then
    if selectedIndex and selectedIndex~=oper.skill-1 then return false end
    index=oper.skill-1
  end
  local skills=get(card,'skills'); local length=integer(get(skills,'Length'),0,3)
  local skill=index and length and index<length and skills[index] or nil
  local equipId=readEquipId(source)
  if equipId==missingEquip then return false end
  if not N.checkTraining(req,card,skill,equipId,false) then return false end
  if length==0 and (oper.skill or 0)==0 and (oper.skill_usage or 0)==0 then return true,0,nil,equipId end
  if not skill or get(skill,'unlock')~=true or not text(get(skill,'skillId')) then return false end
  return true,index,get(skill,'skillId'),equipId
end
function N.eachOwned(data,include,visit)
  local keys={}
  dict(get(get(data or playerData(),'troop'),'chars'),4096,function(storedKey,player)
    if not include(player) then return end
    local key=integer(get(player,'instId'),1,2147483647)
    if not key or keys[key] then fail('玩家干员实例标识缺失或重复') end
    keys[key]=true
    visit(key,player,storedKey)
  end)
end
function N.ownedCard(key,player)
  local card=CS.Torappu.UI.CharacterCardViewModel()
  if card:FillViewModel(player,true)~=true or number(get(card,'chrInstId'))~=key then fail('无法构建自有干员模型') end
  return card
end
function A:resolveRoster(plan,data)
  local wanted,deployed={},{}
  for _,oper in ipairs(plan.opers or {}) do wanted[oper.name]=true end
  for _,group in ipairs(plan.groups or {}) do for _,oper in ipairs(group.opers) do wanted[oper.name]=true end end
  for _,action in ipairs(plan.actions or {}) do if action.type=='Deploy' and action.name then deployed[action.name]=true end end
  local declared={}; for _,oper in ipairs(plan.opers or {}) do declared[oper.name]=true end
  for _,group in ipairs(plan.groups or {}) do declared[group.name]=true end
  for name in pairs(deployed) do if not declared[name] then wanted[name]=true end end
  -- Scan plain table records, then construct native card models only for
  -- requested candidates rather than every owned character on a large account.
  local needed,aliases={},{}
  dict(get(get(CS.Torappu.CharacterDB,'instance'),'data'),20000,function(id,record)
    if type(id)=='string' and id:match('^char_') and (wanted[id] or wanted[get(record,'name')] or wanted[get(record,'appellation')]) then
      needed[id]=true; aliases[id]=get(record,'appellation')
    end
  end)
  local cards={}
  N.eachOwned(data,function(player)
    return needed[get(player,'charId')] or needed[get(player,'currentTmpl')]
  end,function(key,player)
    local card=N.ownedCard(key,player)
    cards[#cards+1]={key=key,card=card,player=player,alias=aliases[get(card,'tmplId')] or aliases[get(card,'charId')]}
  end)
  table.sort(cards,function(a,b)
    local ae,be=number(get(a.card,'evolvePhase')) or -1,number(get(b.card,'evolvePhase')) or -1
    if ae~=be then return ae>be end
    local al,bl=number(get(a.card,'level')) or -1,number(get(b.card,'level')) or -1
    if al~=bl then return al>bl end
    return a.key<b.key
  end)
  local requests,names={},{}
  local function choices(oper)
    local out={}
    for _,row in ipairs(cards) do
      local card=row.card
      if get(card,'name')==oper.name or get(card,'charId')==oper.name or get(card,'tmplId')==oper.name or row.alias==oper.name then
        local valid,index,id,equipId=N.checkCard(card,oper,card)
        if valid then out[#out+1]={key=row.key,card=card,player=row.player,skillIndex=index,skillId=id,equipId=equipId,config=oper} end
      end
    end
    return out
  end
  for _,oper in ipairs(plan.opers or {}) do requests[#requests+1]={name=oper.name,choices=choices(oper)}; names[oper.name]=true end
  for _,group in ipairs(plan.groups or {}) do
    local request={name=group.name,choices={}}; local seen={}
    for _,oper in ipairs(group.opers) do for _,row in ipairs(choices(oper)) do if not seen[row.key] then seen[row.key]=true; request.choices[#request.choices+1]=row end end end
    table.sort(request.choices,function(a,b)
      local ae,be=number(get(a.card,'evolvePhase')) or -1,number(get(b.card,'evolvePhase')) or -1
      if ae~=be then return ae>be end
      local al,bl=number(get(a.card,'level')) or -1,number(get(b.card,'level')) or -1
      return al~=bl and al>bl or al==bl and a.key<b.key
    end)
    requests[#requests+1]=request; names[group.name]=true
  end
  local owners,chosen={},{}
  local function match(index,seen)
    for _,row in ipairs(requests[index].choices) do
      if not seen[row.key] then
        seen[row.key]=true
        if not owners[row.key] or match(owners[row.key],seen) then owners[row.key]=index; chosen[index]=row; return true end
      end
    end
    return false
  end
  for i,request in ipairs(requests) do if not match(i,{}) then fail('自有干员／技能／练度不满足且不能一一分配：'..request.name) end end
  local selected,bindings,used={},{},{}
  for i,request in ipairs(requests) do local row=chosen[i]; selected[#selected+1]=row; bindings[request.name]=row; used[row.key]=true end
  for name in pairs(deployed) do
    if not names[name] then
      local values=choices({name=name,skill=0})
      if #values~=1 then fail('未声明目标无法唯一绑定自有干员：'..name..'；动态召唤物暂不推断') end
      local row=values[1]; bindings[name]=row
      if not used[row.key] then selected[#selected+1]=row; used[row.key]=true end
    end
  end
  if #selected<1 or #selected>12 then fail('自动编队需要 1～12 名自有干员') end
  return selected,bindings
end
function A:_prepare(plan,options)
  prepareTypes()
  local ctx=self:_snapshot()
  if ctx.screen=='battle' or ctx.screen=='result' then fail('请在非战斗／非结算界面开始自动选关') end
  if ctx.screen=='blocked' then fail(ctx.message) end
  local selection=self:resolveStage(plan)
  if ctx.screen=='squad' and ctx.stageId~=selection.stageId then fail('当前为其他关卡编队，请先返回关卡页再自动选关') end
  local data=playerData()
  if (integer(get(get(data,'status'),'ap'),0,2147483647) or -1)<selection.apCost then fail('理智不足；不会使用药剂或源石恢复') end
  selection.squadIndex=integer(options.maaSquadIndex or 4,1,4)
  if not selection.squadIndex then fail('编队编号无效') end
  selection.autoSquad=options.maaAutoSquad~=false
  selection.rows,selection.bindings=self:resolveRoster(plan,data)
  local maximum=integer(get(selection.stage,'maxSlot'),-1,12)
  if maximum==-1 then maximum=12 end
  if not maximum or #selection.rows>maximum then fail('作业人数超过关卡原生编队上限') end
  selection.maximum=maximum; selection.playerData=data
  selection.requirements={'第 '..selection.squadIndex..' 编队'..(selection.autoSquad and '：自动配置并在开战时保存' or '：保留现有成员并核对技能')}
  local names={}; for name in pairs(selection.bindings) do names[#names+1]=name end; table.sort(names)
  for _,name in ipairs(names) do
    local row=selection.bindings[name]
    selection.requirements[#selection.requirements+1]=name..' → '..tostring(get(row.card,'name') or get(row.card,'charId'))..
      (row.skillId and ('，技能 '..(row.skillIndex+1)) or '，无主动技能')
  end
  return selection
end
function A:prepare(plan,options)
  local ok,result=pcall(self._prepare,self,plan,options or {})
  if ok then return result end
  return nil,tostring(result)
end
function A:_snapshot()
  prepareTypes()
  local now=B.clock(); local probe=now>=self.nextProbe
  if probe then self.nextProbe=now+.5 end
  local U=CS.Torappu.UI
  local blocked=self:find('buyAp',U.Stage.StageBuyApView,false,probe)
  if blocked then
    local opened=get(blocked,'m_isOpen')
    if opened~=false then
      return {clock=now,screen='blocked',blockKind='sanity',apConfirmedOpen=opened==true,sanityView=opened==true and blocked or nil,message=opened==true
        and '出现理智恢复界面；自动流程已停止，不使用药剂或源石'
        or '无法核实理智恢复界面是否关闭；自动流程已停止'}
    end
  end
  local finish=self:find('result',U.BattleFinish.BattleFinishHomeState,true,probe)
  local io=get(CS.Torappu.Battle.BattleInOut,'instance')
  local input=get(io,'input'); local stageInfo=get(input,'stageInfo')
  local battleId=get(input,'battleId')
  if finish then
    local bean=get(finish,'_stateBean'); local model=get(bean,'battleFinishModel'); local info=get(model,'battleInfoModel')
    local rank=get(info,'battleRank'); local rankType=CS.Torappu.PlayerBattleRank
    local output=get(io,'output'); local response=get(output,'finishResponse')
    local initialized=get(bean,'isInited')==true and get(model,'isInited')==true
    if get(output,'isGiveUp')==true then return {clock=now,screen='blocked',message='本场战斗已放弃，停止自动刷关'} end
    if get(output,'isServiceSucceed')==false and (initialized or response~=nil) then return {clock=now,screen='blocked',message='原生战斗结算服务失败，停止自动刷关'} end
    local view=get(finish,'m_view'); local host=get(view,'m_host')
    local ready=initialized and get(output,'isServiceSucceed')==true and get(output,'isGiveUp')==false and response~=nil
      and host~=nil and get(host,'state')~=nil and get(host,'battleFinishModel')~=nil
    if ready and (not same(get(host,'state'),finish) or not same(get(host,'battleFinishModel'),model)) then return {clock=now,screen='blocked',message='当前结算视图与原生结果模型身份不一致'} end
    local outputRank=get(output,'battleRank')
    if ready and (not same(rank,outputRank) or number(get(info,'difficulty'))~=number(get(output,'difficulty'))
      or number(get(info,'difficulty'))~=number(get(input,'difficulty'))) then return {clock=now,screen='blocked',message='原生结算难度／评级与战斗输入不一致'} end
    local result=ready and same(rank,outputRank) and (same(rank,rankType.FAIL) and 'defeat' or ((same(rank,rankType.PASS) or same(rank,rankType.COMPLETE)) and 'victory' or nil)) or nil
    return {clock=now,screen='result',result=result,resultPending=not ready,resultToken=ready and response or nil,resultState=finish,battleId=battleId,resultBattleId=battleId,
      stageId=get(stageInfo,'stageId'),difficulty=number(get(input,'difficulty')),owner=finish,view=view,
      batchResult=ready and {isMultiple=get(info,'isMultipleBattle'),rounds=number(get(info,'curMultipleTimes'))} or nil,message=result and '等待正常结算返回' or '等待可核实结算结果'}
  end
  local c,ui=B.context()
  if c and ui and get(c,'isFinished')==true and get(c,'isPlaying')==false
    and type(battleId)=='string' and battleId~='' then
    local F=CS.Torappu.Battle.UI
    B.privateAccess(F.UIBattleFailedState); B.privateAccess(F.UIBattleFailedPanel)
    local node=self:find('battleFailed',F.UIBattleFailedState,false,probe)
    local panel=get(node,'_failedPanel')
    local page=get(panel,'m_currentPage')
    local button=get(panel,'_raycastBtn')
    local ready=get(node,'isActiveNode')==true and active(panel,false) and active(page,false)
      and active(button,false) and get(button,'interactable')==true and get(panel,'m_isPageSwitching')==false
      and (same(page,get(panel,'_defaultPage')) or same(page,get(panel,'_apProtectPage')))
    return {clock=now,screen=ready and 'failure_prompt' or 'battle_ending',battleId=battleId,stageId=get(stageInfo,'stageId'),
      difficulty=number(get(input,'difficulty')),failurePanel=ready and panel or nil,failurePage=ready and page or nil}
  end
  if c and get(c,'isPlaying')==true then return {clock=now,screen='battle',battleToken=c,battleId=battleId,
    stageId=get(stageInfo,'stageId'),difficulty=number(get(input,'difficulty')),finished=get(c,'isFinished'),controller=c,ui=ui} end
  local squad=self:find('squad',U.Squad.SquadHomeState,true,probe)
  if squad then
    local bean=get(squad,'_stateBean'); local id=get(bean,'stageId')
    local stage=text(id) and CS.Torappu.StageDataUtil.GetStageOrNull(id) or nil
    return {clock=now,screen='squad',stageId=id,difficulty=stage and difficulty(stage),owner=squad,bean=bean}
  end
  local preview=self:find('preview',U.Stage.StagePreviewState,true,probe)
  if preview then
    local bean=get(preview,'_stateBean'); local model=get(bean,'selectedStageModel')
    return {clock=now,screen='stage',stageId=get(model,'id'),difficulty=number(get(model,'stageDifficulty')),owner=preview,bean=bean,model=model}
  end
  local supported=U.UIRouteUtil.IsRouteToStageSupported()
  return {clock=now,screen=supported==true and 'menu' or 'loading',message=supported==true and '可自动前往目标关卡' or '等待原生界面就绪'}
end
function A:snapshot()
  local ok,result=pcall(self._snapshot,self)
  if ok then return result end
  return nil,tostring(result)
end
local function checkStage(selection,ctx)
  if ctx.stageId~=selection.stageId then fail('当前原生关卡与作业目标不一致') end
end
function A:squadContext(selection,ctx)
  checkStage(selection,ctx)
  local home,bean=ctx.owner,ctx.bean
  local S=CS.Torappu.UI.Squad
  if typeName(home)~='Torappu.UI.Squad.SquadHomeState' or get(bean,'isSquadImmutable')~=false
    or not same(get(bean,'squadMode'),S.SquadMode.NORMAL) then fail('只支持普通可编辑编队') end
  local group=home:GetSquadGroupViewModel()
  if typeName(group)~='Torappu.UI.Squad.SquadGroupViewModel' or not same(get(group,'squadMode',get(group,'mode')),S.SquadMode.NORMAL)
    or get(get(bean,'squadGroupProperty'),'Value')~=group then fail('编队绑定不是普通原生模型') end
  local squads=get(group,'squads'); local count=integer(get(squads,'Length'),1,4)
  if not count or selection.squadIndex>count then fail('指定编队不存在') end
  local squad=squads[selection.squadIndex-1]
  local members=get(squad,'members'); local length=integer(get(members,'Length'),1,24)
  if not length or typeName(squad)~='Torappu.UI.Squad.SquadViewModel' then fail('原生编队槽位不可读取') end
  return home,bean,group,squad,members,length
end
local function memberKey(member) return integer(get(get(member,'editModel'),'charInstId'),1,2147483647) end
function A:verifyMembers(selection,members,length,exact)
  if not integer(length,1,24) then fail('原生编队槽位不可读取') end
  local actual={}; local count=0
  for i=0,length-1 do
    local member=members[i]; local key=memberKey(member)
    if key then
      if actual[key] then fail('编队中存在重复干员，无法自动匹配') end
      actual[key]=member; count=count+1
    elseif selection.verifyMember and member:IsEmpty()~=true then
      fail('编队中存在无法核实实例的成员')
    end
  end
  if exact and count~=#selection.rows then fail('原生编队人数与目标不符') end
  for _,row in ipairs(selection.rows) do
    local member=actual[row.key]
    if not member then fail('指定编队缺少自有干员 '..row.key) end
    if selection.verifyMember then selection.verifyMember(row,member)
    elseif number(get(member,'skillIndex'))~=row.skillIndex then fail('指定编队未包含作业要求的携带技能')
    elseif row.config then
      local card=get(member,'cardModel')
      local valid,_,id=N.checkCard(card,row.config,member,row.skillIndex)
      if not valid or id~=row.skillId then fail('编队槽位的技能、练度或模组无法核实或不符合要求') end
    end
  end
  return true
end
function A:applyFormation(selection,ctx,ticket)
  if ctx.screen=='stage' then
    checkStage(selection,ctx)
    if ticket.opened then return 'pending','等待原生编队界面' end
    local config=get(get(ctx.bean,'previewConfigProperty'),'Value')
    if get(config,'isAutoBattle')~=false then
      if get(config,'isAutoBattle')~=true then fail('无法核实原生代理开关') end
      if ticket.replayToggled then return 'pending','等待代理开关关闭确认' end
      ticket.replayToggled=true; ctx.owner:OnAutoBattleSwitchClick()
      return 'pending','正在关闭原生代理，改用 MAA 作业'
    end
    if integer(get(config,'multipleBattleTimes'),0,6)~=1 then fail('请将原生连续代理次数设为 1；MAA 自行管理循环') end
    local ap=integer(get(get(playerData(),'status'),'ap'),0,2147483647)
    if not ap or ap<selection.apCost then return 'error','理智不足；不会自动恢复理智' end
    -- Native preview checks costs and starts only the squad-page transition.
    ticket.opened=true; ctx.owner:OnStartBattleClick()
    return 'pending','正在打开原生编队界面'
  end
  if ctx.screen~='squad' then return 'wait','等待目标关卡编队界面' end
  return self:editSquad(selection,ctx,ticket)
end
function A:editSquad(selection,ctx,ticket)
  local home,bean,group,squad,members,length=self:squadContext(selection,ctx)
  if number(get(group,'selectedIndex'))~=selection.squadIndex-1 then
    if ticket.selected then return 'pending','等待编队编号切换确认' end
    ticket.selected=true; home:EventOnSquadTabClick(selection.squadIndex-1)
    return 'pending','正在切换指定编队'
  end
  if ticket.applied or not selection.autoSquad then self:verifyMembers(selection,members,length,selection.autoSquad); return 'done' end
  if #selection.rows>math.min(length,selection.maximum) then fail('作业人数超过当前编队上限') end
  local desired=CS.System.Array.CreateInstance(typeof(CS.Torappu.UI.Squad.SquadItemStruct),length)
  for i=0,length-1 do desired[i]=CS.Torappu.UI.Squad.SquadItemStruct.EMPTY end
  for i,row in ipairs(selection.rows) do
    if group:CheckIfSquadSlotLocked(squad,i-1)~=false then fail('原生编队槽位被锁定') end
    desired[i-1]=CS.Torappu.UI.Squad.SquadItemStruct.CreateFromCardModel(row.card,row.skillId,row.equipId,nil)
  end
  self:verifyMembers(selection,desired,length,true)
  local before=members:Clone(); local beforeCount=get(squad,'cachedMemberCount')
  local record={home=home,bean=bean,group=group,squad=squad,before=before,beforeCount=beforeCount,desired=desired,length=length,selection=selection}
  self.edit=record
  local ok,err=pcall(function()
    if not selection.noAssist then home:CleanAssist() end
    squad.members=desired
    if squad:CountValidMembers()~=#selection.rows then fail('原生编队人数校验失败') end
    self:verifyMembers(selection,squad.members,length,true)
    bean.squadGroupProperty:NotifyUpdate()
  end)
  if not ok then
    local restored,restoreError=pcall(function() squad.members=before; squad.cachedMemberCount=beforeCount; bean.squadGroupProperty:NotifyUpdate() end)
    if restored then self.edit=nil else fail('编队修改失败且回退待处理：'..tostring(restoreError)) end
    fail('编队修改失败，已回退：'..tostring(err))
  end
  ticket.applied=true
  return 'pending','已写入原生编队，等待回读；正常开战时提交保存'
end
function N.inActivity(id)
  local A=CS.Torappu.UI.ActivityStage.ActivityStageController
  local a=A.FindInstanceInPage()
  return B.alive(a) and get(a,'activityId')==id
    and get(a,'page')==get(CS.Torappu.UI.UIPageController,'activePage')
end
function A:_perform(kind,selection,ctx,ticket)
  if ctx.screen=='blocked' then return 'error',ctx.message or '原生界面要求人工处理' end
  if kind=='navigate' then
    local sameEdition=not selection.activityId or N.inActivity(selection.activityId)
    if sameEdition and (ctx.screen=='stage' or ctx.screen=='squad') and ctx.stageId==selection.stageId then
      if ctx.difficulty~=selection.difficulty then return 'error','目标关卡难度无法核实' end
      return 'done'
    end
    if sameEdition and ctx.screen=='stage' and ((selection.difficulty==2 and get(ctx.model,'hardStageId')==selection.stageId)
      or (selection.difficulty==1 and get(get(ctx.bean,'selectedNormalStageModel'),'id')==selection.stageId)) then
      if ticket.difficultySent then return 'pending','等待普通／突袭切换确认' end
      ticket.difficultySent=true
      if selection.difficulty==2 then ctx.owner:OnBeSpecial() else ctx.owner:OnBeNormal() end
      return 'pending','正在切换原生关卡难度'
    end
    if ticket.sent then return 'pending','等待目标关卡预览界面' end
    if ctx.screen~='menu' and ctx.screen~='stage' then return 'wait','等待可选关界面' end
    if CS.Torappu.UI.UIRouteUtil.IsRouteToStageSupported()~=true then return 'wait','原生路由暂不可用' end
    ticket.sent=true; CS.Torappu.UI.UIRouteUtil.RouteToStage(selection.zoneId,selection.stageId)
    return 'pending','正在前往 '..selection.stageName
  elseif kind=='formation' then return self:applyFormation(selection,ctx,ticket)
  elseif kind=='start' then
    if ctx.screen=='battle' then checkStage(selection,ctx); return 'done' end
    if ticket.sent then return 'pending','原生开战请求已发送，等待战斗载入' end
    if ctx.screen~='squad' then return 'wait','等待编队准备完成' end
    local home,bean,group,squad,members,length=self:squadContext(selection,ctx)
    if number(get(group,'selectedIndex'))~=selection.squadIndex-1 then fail('开战前编队编号被修改') end
    self:verifyMembers(selection,members,length,selection.autoSquad)
    if get(bean,'allowStartBattle')~=true or get(bean,'isSquadValid')~=true then fail('原生编队规则不允许开战') end
    local ap=integer(get(get(playerData(),'status'),'ap'),0,2147483647)
    if not ap or ap<selection.apCost then return 'error','理智不足；不会自动恢复理智' end
    ticket.sent=true
    -- This native handler validates squad constraints, saves formation, sends
    -- the real start service, and transitions scenes. Never invoke service twice.
    home:EventOnStartBattleClick()
    self.edit=nil
    return 'pending','正在通过原生流程保存编队并开战'
  elseif kind=='settle' then
    if ctx.screen=='stage' or ctx.screen=='menu' then return 'done' end
    if ctx.screen~='result' then return 'wait','等待正常战斗结算界面' end
    if not ctx.result or not ctx.resultToken then return 'wait','等待可核实的结算结果' end
    if not active(ctx.view,false) then return 'wait','等待结算按钮可用' end
    if ticket.resultToken and not same(ticket.resultToken,ctx.resultToken) then return 'error','结算响应已变化，未继续点击旧结算' end
    ticket.resultToken=ctx.resultToken
    local meta=get(ctx.view,'m_metaDisplayView')
    if active(meta,false) then
      if ticket.metaSent then return 'pending','等待原生结算附加展示关闭' end
      ticket.metaSent=true; meta:EventOnCloseBtnClick()
      return 'pending','已关闭原生结算附加展示'
    end
    if ticket.homeSent then return 'pending','等待原生结算界面返回' end
    local ended=number(get(ctx.view,'m_animEndTime')); local now=number(get(CS.UnityEngine.Time,'unscaledTime'))
    -- Current native EventOnViewClicked inlines a 2-second guard. PASTTIME is
    -- a different 0.2-second constant and must not be used for this gate.
    if not get(ctx.view,'m_host') or get(ctx.view,'m_isLoadingAnimEnd')~=true or not ended or not now or now-ended<2.1 then
      return 'wait','等待原生结算动画结束并可点击'
    end
    ticket.homeSent=true; ctx.view:EventOnViewClicked()
    return 'pending','已点击原生结算界面'
  end
  return 'error','未知自动流程操作：'..tostring(kind)
end
function A:perform(kind,selection,ctx,ticket)
  local ok,status,message=pcall(self._perform,self,kind,selection,ctx,ticket)
  if ok then return status,message end
  return 'error',tostring(status)
end
function A:finish()
  local edit=self.edit
  if edit and B.alive(edit.home) and same(get(edit.squad,'members'),edit.desired) then
    local owns=pcall(self.verifyMembers,self,edit.selection,edit.squad.members,edit.length,true)
    if owns then
      edit.squad.members=edit.before; edit.squad.cachedMemberCount=edit.beforeCount
      edit.bean.squadGroupProperty:NotifyUpdate()
    end
  end
  self.edit=nil; self.cache={}; self.nextProbe=0
  return true
end
DTNEXT_MAA_NAVIGATION=N
return N
