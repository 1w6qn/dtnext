-- Queue only native unlocked, unpassed handbook stages. Never changes roster or submits results itself.
local B,N,S,E=DTNEXT_BATTLE,DTNEXT_MAA_NAVIGATION,DTNEXT_MAA_SCHEMA,DTNEXT_MAA_RUNNER
local P={}
local get=B.get
local PAGE='handbook_info_stage'
local function check(ok,s) if not ok then error(s,0) end return ok end
local function visible(o) return B.alive(o) and get(get(o,'gameObject'),'activeInHierarchy')==true end
local function stageStatus(id)
  return B.enum(CS.Torappu.CharacterUtil.GetCharacterHandbookStageStatus(id))
end
local function enum(name) return B.enum(CS.Torappu.UI.CharacterHandbookStageStatus[name]) end
local function session()
  local T=CS.Torappu; B.privateAccess(T.Network.Networker)
  return get(get(T.Network.Networker,'instance'),'uid'),get(get(T.PlayerData,'instance'),'data')
end
local function page()
  local U=CS.Torappu.UI.UIPageController
  if get(U,'isTransiting')~=false then return end
  local p=get(U,'activePage')
  if not B.alive(p) or get(p,'isClosed')~=false then return end
  return p,get(U,'activePageName')
end
local function stable(p)
  local f=get(p,'IsStateTransiting') or get(p,'IsStateEngineTransiting')
  return type(f)=='function' and f(p)==false
end
local function home(p,name)
  return name=='home' and stable(p) and p:IsInitialState()==true and not DTNEXT_MAA_MALL.blocked()
end
local function dict(d,limit,fn)
  check(d,'悖论模拟数据尚未就绪')
  local iter=d:GetEnumerator()
  local ok,err=pcall(function()
    local n=0
    while iter:MoveNext() do
      n=n+1; check(n<=limit,'原生数据超出读取限制')
      local x=iter.Current; fn(x.Key,x.Value)
    end
  end)
  pcall(function() iter:Dispose() end)
  if not ok then error(err,0) end
end
local function rows(data)
  local T=CS.Torappu; local index={}
  dict(get(get(data,'troop'),'chars'),4096,function(_,c)
    local id=get(c,'charId');local inst=B.number(get(c,'instId'))
    if id and inst and inst>0 then index[id]=index[id]==nil and inst or false end
  end)
  local result,seen=B.array(),{}
  local want=enum('UNLOCKED'); check(want~=nil,'无法核实悖论解锁状态枚举')
  dict(get(N.staticData(T.HandbookInfoDB),'handbookStageData'),2048,function(id,stage)
    local sid,level=get(stage,'stageId'),get(stage,'levelId')
    if index[id] and id==get(stage,'charId') and type(sid)=='string' and sid:match('^mem_[%w_]+$')
      and type(level)=='string' and level~='' and not seen[sid] and stageStatus(id)==want then
      seen[sid]=true
      result[#result+1]={charId=id,instId=index[id],stageId=sid,level=level,name=get(stage,'name'),code=get(stage,'code')}
    end
  end)
  table.sort(result,function(a,b) return a.stageId<b.stageId end)
  return result
end
local function request(key,data)
  check(dtnext and type(dtnext.copilot_import)=='function','当前版本未加载作业站接口')
  local result,err=dtnext.copilot_import(key,B.json(data or {}))
  check(result,err or '作业站请求失败')
  return result
end
local function phase(j,name,seconds)
  j.phase=name;j.deadline=B.clock()+seconds
end
function P.pending(j) return j and j.status=='running' or false end
function P.start(preview)
  local uid,data=session()
  check(type(uid)=='string' and uid~='' and data,'请先登录游戏')
  local list=rows(data)
  if preview then return {status='preview',total=#list,pending=list} end
  local p,name=page()
  check(p and home(p,name),'请在稳定的大厅开始自动清理悖论模拟')
  check(not request('status').workerBusy,'有作业导入未完成，请稍后再试')
  local j={uid=uid,rows=list,total=#list,complete=0,skips=B.array(),index=0,status=#list>0 and 'running' or 'completed',
    nav=N.new(),origin=p,message=#list>0 and '准备查找已解锁未通关的悖论作业' or '没有已解锁但未通关的悖论模拟'}
  phase(j,'next',30)
  return j
end
local function stop(j,status,message)
  if j.jobId then pcall(request,'clear'); j.jobId=nil end
  if j.runner and j.runner.status=='running' then j.runner:stop(j.context,message) end
  j.status=status;j.message=message
end
function P.stop(j)
  if P.pending(j) then stop(j,'stopped','已停止；已提交的战斗不重发、不强退') end
end
local function skip(j,reason)
  j.skips[#j.skips+1]={stageId=j.row.stageId,reason=reason}
  j.message=j.row.stageId..'：'..reason
  j.row=nil;j.ids=nil;j.cursor=nil;j.jobId=nil;j.plan=nil
  phase(j,'next',30)
end
local function enter(j)
  local T=CS.Torappu;local U=T.UI;local H=U.HandBook;local row=j.row
  local charList=CS.System.Collections.Generic.List(CS.System.Int32)()
  charList:Add(row.instId)
  local target=H.HandBookUtil.DataParam()
  target.pageName=PAGE;target.charList=charList;target.charId=row.charId;target.isBattle=true;target.isStory=false
  local opt=U.UIPageOption()
  opt.savedInst=H.HandBookUtil.GenDataBundleToHandBook(target)
  check(opt.savedInst,'无法构建悖论模拟原生导航参数')
  U.UIPageController.OpenPage(PAGE,U.UIPageOpenType.SINGLE_INST,opt)
end
local function alias(s)
  return type(s)=='string' and s:lower():gsub(string.char(92),'/'):gsub('^.*/',''):gsub('^level_','') or nil
end
local function preparePlan(row,content)
  if type(content)=='table' and content.type=='ParadoxCopilot' then content.type='Copilot' end
  local plan,err=S.compile(content,DTNEXT_MAA_NATIVE.supported)
  if not plan then return nil,err end
  if plan.stage_name~=row.stageId and alias(plan.stage_name)~=alias(row.level) then return nil,'作业的悖论关卡不匹配' end
  if #plan.actions<1 or (plan.difficulty~=0 and plan.difficulty~=1 and plan.difficulty~=3) then return nil,'无动作或难度不匹配' end
  plan.stage_name=row.stageId; plan.difficulty=0
  return plan
end
local function detail(p,row)
  local property=get(p,'property')
  if not property then return end
  local vm=property:GetValueNotNull()
  local hand=get(vm,'handbookViewModel'); local d=get(hand,'data')
  if not d then return end
  check(get(d,'stageId')==row.stageId and get(d,'charId')==row.charId,'当前悖论预览关卡身份不符')
  check(get(hand,'isUnlock')==true,'悖论预览未解锁')
  local list=get(vm,'charList')
  local idx=B.number(get(vm,'selectIdx'))
  local count=B.number(get(list,'Count'))
  check(count and idx and idx>=0 and idx<count and B.number(list[idx])==row.instId,'悖论预览干员实例不符')
  return vm,hand
end
local function previewCard(data,row)
  if not data then return end
  local card,ambiguous
  N.eachOwned(data,function(player)
    return get(player,'charId')==row.charId or B.number(get(player,'instId'))==row.instId
  end,function(key,player,storedKey)
    if card or key~=row.instId or tonumber(storedKey)~=key or get(player,'charId')~=row.charId then
      ambiguous=true; return
    end
    card=N.ownedCard(key,player)
  end)
  if ambiguous or not card or get(card,'charId')~=row.charId then return end
  local tmpl=get(card,'tmplId')
  if tmpl==nil or tmpl=='' or tmpl==row.charId then return card end
end
local function chooseSkill(vm,row,plan,data)
  local T=CS.Torappu
  local chr=T.CharacterDB.instance.data
  local found,record=chr:TryGetValue(row.charId)
  if not found then return nil end
  local name=get(record,'name'); local group=get(vm,'skillGroupModel')
  if not group then return nil end
  local skills=get(group,'skills')
  local n=B.number(get(skills,'Length'))
  if not n or n%1~=0 or n<0 or n>3 then return nil end
  -- 同一群组内的别名是候选。两个独立请求不能同时占用主角。
  local request,candidates=nil,{}
  local function include(op,owner)
    if op.name~=name and op.name~=row.charId and op.name~=get(record,'appellation') then return true end
    if request and request~=owner then return false end
    request=owner
    candidates[#candidates+1]=op
    return true
  end
  for _,op in ipairs(plan.opers) do if not include(op,op) then return nil end end
  for _,g in ipairs(plan.groups) do
    for _,op in ipairs(g.opers) do if not include(op,g) then return nil end end
  end
  if not request then candidates[1]={} end
  local card,checked
  local function match(op)
    local want=op.skill or 0
    if want==0 and n==1 then want=1 end
    if want>n or (want==0 and (n>0 or (op.skill_usage or 0)>0)) then return false end
    local id
    if want>0 then
      local skill=skills[want-1]
      id=get(skill,'id')
      if type(id)~='string' or id=='' or get(skill,'isUnlocked')~=true then return false end
    end
    local req=op.requirements or {}
    local module=(req.module or -1)>=0 or (req.module_level or 0)>0
    if op.role or module or (req.skill_level or 0)>0 or (req.potential or 0)>0
      or (req.elite or 0)>0 or (req.level or 0)>0 then
      if not checked then
        local ok,value=pcall(previewCard,data,row)
        checked=true
        if ok then card=value end
      end
      if not card or (module and get(card,'equipId')==nil) then return false end
      local valid,_,actual=N.checkCard(card,op,card,math.max(0,want-1))
      if not valid or actual~=id then return false end
    end
    return true,id
  end
  local matched,selected
  for _,op in ipairs(candidates) do
    local ok,id=match(op)
    if ok then
      if matched and selected~=id then return nil end
      matched,selected=true,id
    end
  end
  return matched,selected
end
local function launch(vm,hand,skill)
  local H=CS.Torappu.UI.HandBook.HandBookUtil
  local group=vm.skillGroupModel
  local prior=group.selectedSkillId
  local input=H.BattleInputParam()
  input.handbookViewModel=hand;input.skillGroupModel=group;input.charList=vm.charList;input.selectIdx=vm.selectIdx
  if skill then group.selectedSkillId=skill end
  local ok,err=pcall(H.StartStageBattle,input)
  if not ok then group.selectedSkillId=prior; error(err,0) end
end
local function battle(j)
  local T=CS.Torappu;local io=T.Battle.BattleInOut.instance
  local i=get(io,'input');local st=get(i,'stageInfo');local id=get(i,'battleId')
  if get(io,'hasInput')~=true or get(st,'stageId')~=j.row.stageId then return end
  check(type(id)=='string' and id~='' and (not j.battleId or j.battleId==id),'悖论战斗身份变化')
  j.battleId=id
  return get(io,'output')
end
local function step(j)
  local T=CS.Torappu;local U=T.UI
  local uid,data=session(); check(uid==j.uid,'悖论模拟期间游戏账号已变化')
  check(B.clock()<j.deadline,'等待原生悖论界面或网络超时；不会重复操作')
  local p,name=page()
  if j.phase=='next' then
    if not p or not stable(p) then return end
    if name==PAGE and j.ownsPage then
      check(not DTNEXT_MAA_MALL.blocked(),'关闭弹窗后重试')
      U.UIPageController.ClosePage(); j.ownsPage=false; return
    end
    check(home(p,name),'已离开队列控制的原生页面')
    j.index=j.index+1;j.row=j.rows[j.index];j.battleId=nil;j.runner=nil;j.context=nil
    if not j.row then
      return stop(j,#j.skips>0 and 'partial' or 'completed','已完成 '..j.complete..' 关，跳过 '..#j.skips..' 关')
    end
    if stageStatus(j.row.charId)~=enum('UNLOCKED') then return skip(j,'已通关，或不再满足解锁条件') end
    local result=request('search',{stage=j.row.stageId})
    j.jobId=result.id; j.searchStage='list';j.cursor=0
    j.message='正在搜索 '..j.row.stageId; phase(j,'search',75)
  elseif j.phase=='search' or j.phase=='candidate' then
    check(p and ((j.ownsPage and name==PAGE and p==j.preview) or (not j.ownsPage and home(p,name))),
      '检索期间页面已变化，未开战')
    local result=request('status');check(result.id==j.jobId,'作业检索已被替换')
    if result.status=='loading' then return end
    if j.searchStage=='list' then
      if result.status~='ready' then request('clear');return skip(j,result.error or '检索失败') end
      j.ids=result.content and result.content.ids or {}
    elseif result.status=='ready' then
      local plan=preparePlan(j.row,result.content)
      if plan then
        if not j.ownsPage then
          request('clear');j.jobId=nil;j.plan=plan
          enter(j);phase(j,'prepare',20);return
        end
        if stable(p) and not DTNEXT_MAA_MALL.blocked() then
          local vm,hand=detail(p,j.row);local ok,skill=chooseSkill(vm,j.row,plan,data)
          if ok then
            request('clear');j.jobId=nil;j.plan=plan
            check(stageStatus(j.row.charId)==enum('UNLOCKED'),'开战前已不符合首通条件')
            phase(j,'await_battle',30);launch(vm,hand,skill);return
          end
        else return end
      end
    end
    j.cursor=j.cursor+1
    local id=j.ids and j.ids[j.cursor]
    if type(id)~='number' or j.cursor>12 then
      request('clear'); return skip(j,'没有适配当前关卡、动作、技能及练度的作业')
    end
    j.jobId=request('load',{kind='text',input=tostring(id)}).id
    j.searchStage='candidate';j.candidate=id
  elseif j.phase=='prepare' then
    if not p or name~=PAGE or not stable(p) or DTNEXT_MAA_MALL.blocked() then return end
    local vm,hand=detail(p,j.row)
    if not vm then return end
    j.ownsPage=true;j.preview=p
    local ok,skill=chooseSkill(vm,j.row,j.plan,data)
    if not ok then
      if type(j.ids[j.cursor+1])~='number' or j.cursor>=12 then return skip(j,'作业技能或练度要求无法满足或核实') end
      j.cursor=j.cursor+1
      j.jobId=request('load',{kind='text',input=tostring(j.ids[j.cursor])}).id
      j.searchStage='candidate';phase(j,'candidate',60);return
    end
    check(stageStatus(j.row.charId)==enum('UNLOCKED'),'开战前已不符合首通条件')
    phase(j,'await_battle',30);launch(vm,hand,skill)
  elseif j.phase=='await_battle' then
    local c=B.context()
    if c and get(c,'isPlaying')==true then
      battle(j);check(j.battleId,'观察到其他战斗，未执行作业')
      j.adapter=DTNEXT_MAA_NATIVE.new(j.row)
      j.runner=E.new(j.plan,j.adapter,{waitTimeoutSeconds=120})
      local ctx,err=j.adapter:snapshot();check(ctx,err or '无法读取悖论战斗')
      j.context=ctx;local started,why=j.runner:start(ctx)
      check(started,why or '悖论预设编队不适配作业')
      j.message='正在执行 '..j.row.stageId;phase(j,'in_battle',900)
    end
  elseif j.phase=='in_battle' then
    local c=B.context()
    if c and get(c,'isFinished')==false and get(c,'isPlaying')==true then return end
    if c and get(c,'isFinished')==true and j.runner.status=='running' then j.runner:stop(j.context,'战斗已结束，等待原生结算') end
    phase(j,'result',35)
  elseif j.phase=='result' then
    local out=battle(j)
    local nav=j.nav:snapshot()
    if nav and nav.screen=='failure_prompt' and nav.battleId==j.battleId and nav.stageId==j.row.stageId then
      local id=nav.failurePage:GetInstanceID();j.clicks=j.clicks or {}
      if not j.clicks[id] then j.clicks[id]=true; nav.failurePanel:OnPanelClicked() end
      return
    end
    local rank=B.enum(get(out,'battleRank'));local flags=T.PlayerBattleRank
    if get(out,'isServiceSucceed')~=true or not get(out,'finishResponse') then return end
    local won=rank==B.enum(flags.COMPLETE) or rank==B.enum(flags.PASS)
    local lost=rank==B.enum(flags.FAIL)
    if get(out,'isGiveUp')==true then error('悖论战斗已放弃；不开始下一关',0) end
    if not won and not lost then return end
    if won and stageStatus(j.row.charId)~=enum('PASS') then return end
    local state=j.nav:find('paradoxResult',U.BattleFinish.BattleFinishHandBookStageState,true,true)
    if not state or state:GetSupportStateEngine():GetFrontState()~=state then return end
    local class=U.BattleFinish.BattleFinishHandBookStageState;B.privateAccess(class)
    local view=get(state,'m_battleFinishView')
    if not visible(view) then return end
    B.privateAccess(U.BattleFinish.BattleFinishHandBookStageView)
    if get(view,'m_isAnim')~=false then return end
    j.won=won; phase(j,'return',30); view:EventOnPageClicked()
  elseif j.phase=='return' then
    if not p or (name~=PAGE and name~='home') then return end
    if name==PAGE and not detail(p,j.row) then return end
    check(not j.runner.cleanupPending,'悖论作业的原生控制状态未清理；不会开启下一场')
    if j.won then j.complete=j.complete+1 else j.skips[#j.skips+1]={stageId=j.row.stageId,reason='原生结算未获胜，未重打'} end
    j.clicks=nil;j.ownsPage=name==PAGE;phase(j,'next',30)
  end
end
function P.tick(j)
  if P.pending(j) then
    local ok,err=pcall(step,j)
    if not ok then stop(j,'error',tostring(err)) end
  end
end
function P.frame(j)
  if not P.pending(j) or j.phase~='in_battle' or j.runner.status~='running' then return end
  local now=B.clock();if now<(j.frameAt or 0) then return end;j.frameAt=now+.05
  local c=B.context()
  if not c or get(c,'isFinished')~=false or get(c,'isPlaying')~=true then return end
  local ctx,err=j.adapter:snapshot()
  if not ctx then stop(j,'error',err or '无法核实本场悖论战斗'); return end
  j.context=ctx;j.runner:tick(ctx)
  if j.runner.status=='error' then stop(j,'error',j.runner.message) end
end
function P.view(j)
  if not j then return {status='idle'} end
  return {status=j.status,total=j.total,completed=j.complete,index=j.index,skipped=j.skips,
    stageId=j.row and j.row.stageId,message=j.message,phase=j.phase}
end
DTNEXT_MAA_PARADOX=P
return P
