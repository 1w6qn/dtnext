-- Single-player battle adapter. Every command uses the native player
-- operation queue; acceptance is followed by state confirmation, never retries.
local B=DTNEXT_BATTLE
local N={supported={Deploy=true,Skill=true,Retreat=true,SpeedUp=true,SkillUsage=true,
  Output=true,SkillDaemon=true,ResetStopwatch=true,BulletTime=true,MoveCamera=true,SetUnitLocation=true}}
local A={}; A.__index=A
local function get(o,k,d) return B.get(o,k,d) end
local function number(v) return B.number(v) or (B.enum and B.enum(v)) end
local function fail(message) error('MAA 原生适配：'..message,0) end
local function text(v) return type(v)=='string' and v~='' and v or nil end
local function integer(v,lo,hi)
  local n=number(v); return n and n%1==0 and n>=lo and n<=hi and n or nil
end
local function same(a,b)
  if a==b then return true end
  if not a or not b then return false end
  local ok,result=pcall(function() return a:Equals(b) end)
  return ok and result==true
end
local function list(value,limit,fn)
  local count=integer(get(value,'Count',get(value,'Length',get(value,'count'))),0,limit)
  if not count then fail('原生列表长度缺失或超过上限') end
  for index=0,count-1 do local item=value[index]; if item~=nil then fn(item,index) end end
end
local function dict(value,fn)
  if type(value)=='table' and get(value,'GetEnumerator')==nil then
    local count=0
    for key,item in pairs(value) do count=count+1; if count>20000 then fail('关卡表超过上限') end; fn(key,item) end
    return
  end
  if not value then fail('当前关卡表未就绪') end
  local iterator=value:GetEnumerator()
  local ok,err=pcall(function()
    local count=0
    while iterator:MoveNext() do
      count=count+1; if count>20000 then fail('关卡表超过上限') end
      local pair=iterator.Current; fn(pair.Key,pair.Value)
    end
  end)
  pcall(function() iterator:Dispose() end)
  if not ok then error(err,0) end
end
local function typeName(value)
  local ok,name=pcall(function() return value:GetType().FullName end)
  return ok and name or nil
end
local function coordinate(object)
  local p=get(object,'gridPosition')
  if not p then p=get(object,'rootTile') end
  return integer(get(p,'row'),0,255),integer(get(p,'col'),0,255)
end
local function prepare()
  local T=CS.Torappu.Battle
  for _,name in ipairs({'BattleController','Deck','BattleCharacterData','Character','Unit','BasicSkill','Map','Tile'}) do
    B.privateAccess(T[name])
  end
  B.privateAccess(T.Deck.Card)
end
local function vector(value,label)
  local x,y,z=number(get(value,'x')),number(get(value,'y')),number(get(value,'z'))
  if not x or not y or not z then fail('无法读取'..label) end
  return {x=x,y=y,z=z}
end
local function cameraOffset(camera)
  return vector(get(camera,'cameraOffset'),'原生镜头偏移')
end
local function near(a,b) return math.abs(a-b)<0.002 end
function N.new(paradox) return setmetatable({locks={},paradox=paradox},A) end
local function levelKey(value)
  return type(value)=='string' and value:gsub('\\','/'):gsub('^%s+',''):gsub('%s+$',''):lower() or nil
end
function A:stage(levelId,controller)
  local io=get(CS.Torappu.Battle.BattleInOut,'instance')
  if io and get(io,'hasInput')==true then
    local input=get(io,'input')
    local stage=get(input,'stageInfo')
    local level=get(controller,'levelData',get(controller,'m_levelData'))
    local inputLevel=get(input,'levelData')
    local linked=false
    if level~=nil and inputLevel~=nil then
      local ok,reference=pcall(CS.System.Object.ReferenceEquals,level,inputLevel)
      linked=ok and reference==true and levelKey(get(stage,'levelId'))==levelKey(levelId)
    end
    if linked then
      if get(input,'isAutoBattle')==true then fail('不支持游戏自动战斗输入') end
      local aliases,seen={levelId},{[levelId]=true}
      for _,key in ipairs({'stageId','code','name','levelId'}) do
        local value=text(get(stage,key))
        if value and not seen[value] then aliases[#aliases+1]=value; seen[value]=true end
      end
      local native=number(get(input,'difficulty'))
      if native==nil then native=number(get(stage,'difficulty')) end
      return {aliases=aliases,difficulty=native==1 and 1 or (native==2 and 2 or nil),
        ambiguous=false,battleId=get(input,'battleId')}
    end
  end
  if self.stageLevel==levelId and self.stageInfo then return self.stageInfo end
  local class=CS.Torappu.StageDB
  local data=get(class,'data')
  if not data then
    local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
    local kind=typeof(class)
    for _=1,8 do
      if not kind then break end
      local property=kind:GetProperty('data',flags)
      if property and property:GetGetMethod(true).IsStatic then data=property:GetValue(nil,nil); break end
      kind=kind.BaseType
    end
  end
  local stages=get(data,'stages')
  local matches,all={},{ }
  dict(stages,function(key,record)
    local id=text(get(record,'levelId'))
    if id then
      local row={levelId=id,stageId=text(get(record,'stageId')) or key,
        code=text(get(record,'code')),name=text(get(record,'name')),difficulty=number(get(record,'difficulty'))}
      all[#all+1]=row
      if id==levelId then matches[#matches+1]=row end
    end
  end)
  local aliases={levelId}; local added={[levelId]=true}
  if #matches>0 then
    for _,key in ipairs({'stageId','code','name'}) do
      local value=matches[1][key]
      local shared=value~=nil
      for i=2,#matches do if matches[i][key]~=value then shared=false end end
      if shared then
        for _,row in ipairs(all) do
          if row[key]==value and row.levelId~=levelId then shared=false; break end
        end
      end
      if shared and not added[value] then aliases[#aliases+1]=value; added[value]=true end
    end
  end
  -- Table lookup proves geometry/aliases, not the actual input difficulty.
  local info={aliases=aliases,difficulty=nil,ambiguous=#matches>1}
  self.stageLevel,self.stageInfo=levelId,info
  return info
end
local function modeSafe(c,paradox)
  if get(c,'isAutoReplayOn')~=false then fail('不支持自动回放，或无法核实回放状态') end
  if get(c,'isMultiActivePlayers')~=false then fail('仅支持已核实的单人战斗') end
  local mode=get(c,'gameMode')
  -- Inspect the existing instance. Importing GameModeFactory recursively
  -- initializes unrelated nested AutoChess classes on this client.
  local name,kind=typeName(mode),number(get(mode,'gameModeType'))
  if get(mode,'isOnline')~=false then fail('仅支持离线单人战斗') end
  if not paradox and name=='Torappu.Battle.GameMode.GameModeFactory+RoguelikeGameMode' and kind==1 then
    local service=DTNEXT_CONTEXT.plugin('local-service')
    if not service or not service.enabled or not service.synced or service.remote then fail('集成战略仅支持本机测试服') end
    local io=get(CS.Torappu.Battle.BattleInOut,'instance')
    local input=get(io,'input')
    local stage=get(input,'stageInfo')
    local id,level=text(get(stage,'stageId')),levelKey(get(stage,'levelId'))
    if get(mode,'isInCommonGameStage')~=true or get(io,'hasInput')~=true or get(input,'isAutoBattle')~=false
      or not id or not level or level~=levelKey(get(c,'levelId')) or not text(get(input,'battleId')) then
      fail('集成战略战斗与当前原生关卡不匹配')
    end
    return {aliases={id,get(stage,'levelId')},ambiguous=false,battleId=get(input,'battleId'),roguelike=true}
  end
  if name~='Torappu.Battle.GameMode.GameModeFactory+DefaultGameMode' or kind~=0 then fail('当前不是已适配的单人战斗模式') end
  if paradox then
    local io=get(CS.Torappu.Battle.BattleInOut,'instance')
    local input=get(io,'input');local stage=get(input,'stageInfo')
    if get(io,'hasInput')~=true or get(input,'isAutoBattle')~=false
      or get(stage,'stageId')~=paradox.stageId or levelKey(get(c,'levelId'))~=levelKey(paradox.level)
      or levelKey(get(stage,'levelId'))~=levelKey(paradox.level)
      or not text(get(input,'battleId')) then fail('悖论战斗与已核实的原生关卡不匹配') end
    return {aliases={paradox.stageId,paradox.level},ambiguous=false,battleId=get(input,'battleId')}
  end
  if get(mode,'isInCommonGameStage')~=true then fail('当前不是已适配的普通单人战斗模式') end
end
function A:_snapshot()
  local c,ui=B.context()
  if not c or not ui then return nil,'等待普通战斗场景' end
  if c~=self.lastController then self.stageLevel,self.stageInfo,self.lastController=nil,nil,c end
  prepare(); local modeInfo=modeSafe(c,self.paradox)
  local side=get(c,'playerSide')
  if side==nil then fail('无法读取本玩家阵营') end
  local playing,finished,paused=get(c,'isPlaying'),get(c,'isFinished'),get(ui,'isPaused')
  if type(playing)~='boolean' or type(finished)~='boolean' or type(paused)~='boolean' then fail('无法核实战斗／暂停状态') end
  local map=get(c,'map')
  local width,height=integer(get(map,'width'),1,256),integer(get(map,'height'),1,256)
  if not width or not height then fail('无法读取地图尺寸') end
  local levelId=text(get(c,'levelId'))
  if not levelId then fail('无法读取当前关卡 levelId') end
  local info=modeInfo or self:stage(levelId,c)
  local time,frame=B.time(c)
  local now=B.clock()
  if self.clockController~=c then self.activeClock=0
  elseif not paused and self.lastPaused==false and self.lastClock and now>=self.lastClock then
    self.activeClock=self.activeClock+now-self.lastClock
  end
  self.clockController,self.lastPaused,self.lastClock=c,paused,now
  local ctx={token=c,controller=c,ui=ui,map=map,levelId=levelId,clock=now,activeClock=self.activeClock,time=time,frame=frame,
    playing=playing,finished=finished,paused=paused,width=width,height=height,side=side,
    stageAliases=info.aliases,difficulty=info.difficulty,stageAmbiguous=info.ambiguous,battleId=info.battleId,
    roguelike=info.roguelike,cards={},units={}}
  if finished then return ctx end
  if not playing then return nil,'战斗尚未开始' end
  ctx.cost=number(c:GetCost(side)); ctx.kills=integer(get(get(c,'scheduler'),'killedEnemiesCnt'),0,2147483647)
  local deck=c:GetDeck(side)
  ctx.cooling=0; local cardKeys={}
  list(get(deck,'cards'),512,function(card)
    local data=get(card,'data')
    local key=integer(get(card,'uniqueId'),0,4294967295)
    local name=text(get(data,'nameCn')) or text(get(data,'nameEn')) or text(get(data,'id'))
    if key and name then
      if cardKeys[key] then fail('原生编队卡牌 uniqueId 重复，未开始作业') end
      cardKeys[key]=true
      local row={card=card,key=key,data=data,name=name,id=text(get(data,'id')),nameEn=text(get(data,'nameEn')),
        profession=get(data,'profession'),skillIndex=integer(get(data,'mainSkillIndex'),0,2),
        ready=get(card,'readyToSpawn'),state=integer(get(card,'state'),0,4)}
      if row.state==nil then fail('无法核实原生卡牌冷却状态') end
      ctx.cards[#ctx.cards+1]=row
      if row.state==3 then ctx.cooling=ctx.cooling+1 end
    elseif data then fail('存在无法识别的编队卡牌，未开始作业') end
  end)
  local manager=get(c,'unitManager')
  local ally=get(CS.Torappu.Battle.SideType,'ALLY')
  if ally==nil then fail('无法核实友方阵营枚举') end
  list(get(manager,'characters'),2048,function(unit)
    if get(unit,'isAlive')==true and same(get(unit,'playerSide'),side) and same(get(unit,'side'),ally) then
      local data=get(unit,'data'); local key=integer(get(data,'uniqueId'),0,4294967295)
      local row,col=coordinate(unit)
      if data and key and row and col then
        ctx.units[#ctx.units+1]={unit=unit,key=key,data=data,row=row,col=col,
          name=text(get(data,'nameCn')) or text(get(data,'id')),id=text(get(data,'id'))}
      end
    end
  end)
  return ctx
end
function A:snapshot()
  local ok,result,reason=pcall(self._snapshot,self)
  if ok then return result,reason end
  return nil,tostring(result)
end
local function nameMatches(card,name)
  return card.name==name or card.nameEn==name or card.id==name
end
local function requirements(card,oper)
  if oper.role then
    local expected=get(CS.Torappu.ProfessionCategory,oper.role)
    if expected==nil or not same(card.profession,expected) then return false,'职业不匹配或无法核实' end
  end
  if oper.skill and oper.skill>0 and card.skillIndex~=oper.skill-1 then return false,'携带技能不匹配' end
  local r=oper.requirements or {}
  for _,field in ipairs({{'elite','evolvePhase'},{'level','level'}}) do
    local needed=r[field[1]] or 0
    if needed>0 then
      local actual=number(get(card.data,field[2]))
      if actual==nil or actual<needed then return false,'无法满足／核实'..field[1]..'要求' end
    end
  end
  return DTNEXT_MAA_NAVIGATION.checkTraining(r,card.data,get(card.data,'mainSkill'),nil,true)
end
local function normalSpeed(controller)
  local speeds=CS.Torappu.Battle.SpeedLevel
  local current=get(controller,'speedLevel')
  local scale=number(get(controller,'timeScale'))
  local expected=same(current,speeds.STANDARD) and 1 or (same(current,speeds.FAST) and 2 or nil)
  if expected==nil or scale~=expected then fail('速度不是原生一倍／二倍；请先关闭自定义倍速或子弹时间') end
  return current,scale
end
function A:_tile(location,ctx)
  local x,y=location and location[1],location and location[2]
  if not integer(x,0,ctx.width-1) or not integer(y,0,ctx.height-1) then fail('作业坐标超出当前地图') end
  local row,col=ctx.height-1-y,x
  local tile=ctx.map:GetTile(row,col)
  if not tile then fail('目标地图格不存在') end
  local tr,tc=integer(get(tile,'row'),0,255),integer(get(tile,'col'),0,255)
  if tr==nil or tc==nil then
    local p=get(tile,'gridPosition'); tr,tc=number(get(p,'row')),number(get(p,'col'))
  end
  if tr~=row or tc~=col then fail('原生地图格坐标与已核实口径不一致') end
  return tile,row,col
end
function A:_bind(plan,ctx)
  if not ctx or not ctx.playing or ctx.finished then fail('请先进入要执行的普通战斗') end
  modeSafe(ctx.controller)
  local stageMatch=false
  for _,alias in ipairs(ctx.stageAliases or {}) do if alias==plan.stage_name then stageMatch=true end end
  if not stageMatch then fail('关卡不匹配或关卡别名有歧义；当前 levelId='..tostring(ctx.levelId)) end
  local difficulty=plan.difficulty or 0
  if difficulty==1 or difficulty==2 then
    if ctx.difficulty~=difficulty then fail('无法确认作业要求的普通／突袭难度，未开始') end
  end
  local names,requests,used={},{},{}
  local function candidates(oper)
    local found,why={},'当前编队没有该干员'
    for _,card in ipairs(ctx.cards) do
      if nameMatches(card,oper.name) then
        local good,reason=requirements(card,oper)
        if good then found[#found+1]={card=card,oper=oper} else why=reason end
      end
    end
    if #found>1 then fail('同名干员卡牌不唯一：'..oper.name) end
    return found,why
  end
  for _,oper in ipairs(plan.opers or {}) do
    local choices,reason=candidates(oper)
    if #choices==0 then fail(oper.name..'：'..reason) end
    requests[#requests+1]={name=oper.name,choices=choices}
  end
  for _,group in ipairs(plan.groups or {}) do
    local choices,why={},{}
    for _,oper in ipairs(group.opers) do
      local values,reason=candidates(oper)
      if #values==0 then why[#why+1]=oper.name..' '..reason end
      for _,value in ipairs(values) do choices[#choices+1]=value end
    end
    if #choices==0 then fail('群组 '..group.name..' 无可用候选：'..table.concat(why,'；')) end
    table.sort(choices,function(a,b)
      local ae,be=number(get(a.card.data,'evolvePhase')) or -1,number(get(b.card.data,'evolvePhase')) or -1
      if ae~=be then return ae>be end
      local al,bl=number(get(a.card.data,'level')) or -1,number(get(b.card.data,'level')) or -1
      if al~=bl then return al>bl end
      return a.card.key<b.card.key
    end)
    requests[#requests+1]={name=group.name,choices=choices}
  end
  -- Bipartite augmenting paths avoid the greedy group-selection trap.
  local owners,chosen={},{}
  local function match(index,seen)
    for _,choice in ipairs(requests[index].choices) do
      local key=choice.card.key
      if not seen[key] then
        seen[key]=true
        if not owners[key] or match(owners[key],seen) then
          owners[key]=index; chosen[index]=choice; return true
        end
      end
    end
    return false
  end
  for i=1,#requests do if not match(i,{}) then fail('干员／候选组无法一一绑定，请检查重复占用') end end
  local bindings={names=names,operators={},requirements={},token=ctx.token}
  for i,request in ipairs(requests) do
    local selection=chosen[i]
    names[request.name]={key=selection.card.key,name=selection.card.name,config=selection.oper}
    used[selection.card.key]=true
    bindings.operators[#bindings.operators+1]={name=request.name,skill_usage=selection.oper.skill_usage or 0,
      skill_times=selection.oper.skill_times or 1}
    bindings.requirements[#bindings.requirements+1]=request.name..' → '..selection.card.name..
      (selection.oper.skill>0 and ('，技能 '..selection.oper.skill) or '')
  end
  local locationNames={}
  for _,action in ipairs(plan.actions) do
    if action.type=='SetUnitLocation' then locationNames[action.name]=true end
  end
  for _,name in ipairs(plan.referenced_names or {}) do
    if not names[name] then
      local choices=candidates({name=name,skill=0})
      if #choices==1 then names[name]={key=choices[1].card.key,name=choices[1].card.name,config={skill=0}}
      elseif not locationNames[name] then fail('未声明名称不在当前唯一编队卡组：'..name..'；动态召唤物须先 SetUnitLocation 明确绑定') end
    end
  end
  local boundLocations,needsCamera={},false
  for i,action in ipairs(plan.actions) do
    if action.type=='SpeedUp' then normalSpeed(ctx.controller) end
    if action.type=='BulletTime' then
      if get(CS.Torappu.Battle.UI.UIStateEnum,'PLAYING')==nil or get(CS.Torappu.Battle.UI.UIStateEnum,'CHARACTER_MENU')==nil
        or get(CS.Torappu.Battle.UI.UIStateEnum,'SHOW_CARD')==nil then fail('原生单位／卡牌选择状态未适配') end
    end
    if action.type=='MoveCamera' then
      needsCamera=true
      if not self.camera or not B.alive(self.camera) or self.token~=ctx.token then
        self.camera=B.find and B.find(CS.Torappu.Battle.CameraController)
      end
      if not self.camera then fail('当前没有可核实的原生战斗镜头') end
    end
    if action.location then self:_tile(action.location,ctx) end
    if action.name and not names[action.name] then
      if action.type=='SetUnitLocation' then boundLocations[action.name]=true
      elseif not boundLocations[action.name] then fail('步骤 '..i..'：名称使用前须先 SetUnitLocation 明确绑定：'..action.name) end
    end
    if action.type=='Deploy' and action.direction=='None' then fail('步骤 '..i..'：客户端无 NONE 朝向，请指定明确朝向') end
    if action.role and action.name and names[action.name] then
      local expected=get(CS.Torappu.ProfessionCategory,action.role)
      for _,card in ipairs(ctx.cards) do if card.key==names[action.name].key and (expected==nil or not same(card.profession,expected)) then fail('步骤 '..i..'：目标职业不匹配') end end
    end
  end
  if needsCamera then
    self.cameraBase=cameraOffset(self.camera); self.cameraShift={x=0,y=0}
  else self.camera,self.cameraBase,self.cameraShift=nil,nil,nil end
  self.token=ctx.token; self.locks={}
  return bindings
end
function A:bind(plan,ctx)
  local ok,result=pcall(self._bind,self,plan,ctx)
  if ok then return result end
  return nil,tostring(result)
end
local function findCard(action,bindings,ctx)
  local binding=action.name and bindings.names[action.name]
  if not binding then return nil end
  local found
  for _,card in ipairs(ctx.cards) do if card.key==binding.key then
    if found then fail('卡牌身份重复，未执行') end; found=card
  end end
  return found
end
function A:_unit(action,bindings,ctx)
  local binding=action.name and bindings.names[action.name]
  if action.name and not binding then fail('目标名称没有已校验的编队绑定') end
  -- The runner uses this internal-only field to retain auto-skill identity
  -- across aliases and tile changes. Public schema input never accepts it.
  local key=binding and binding.key
  if action.key~=nil then
    if action.type~='Skill' or type(action.key)~='number' or not integer(action.key,0,4294967295) then
      fail('内部目标身份无效')
    end
    if key~=nil and action.key~=key then fail('目标名称与内部身份不一致') end
    key=action.key
  end
  if key==nil and not action.location then fail('缺少目标名称或坐标') end
  local row,col
  if action.location then local tile; tile,row,col=self:_tile(action.location,ctx) end
  local found
  for _,entry in ipairs(ctx.units) do
    if (key==nil or entry.key==key) and (not action.location or (entry.row==row and entry.col==col)) then
      if found then fail('目标干员不唯一，请使用准确位置') end
      found=entry
    end
  end
  return found
end
function A:ready(action,bindings,ctx)
  local ok,result,message=pcall(function()
    if action.type~='Deploy' then return true end
    local card=findCard(action,bindings,ctx)
    if not card then return false,'等待当前编队卡牌' end
    if type(card.ready)~='boolean' then return nil,'无法核实原生可部署状态' end
    if ctx.roguelike and card.ready then
      local tile=self:_tile(action.location,ctx)
      if not card.card:CheckBuildable(tile,true,true,false) then return false,'集成战略目标格当前不可部署' end
    end
    return card.ready,card.ready and nil or '等待费用／再部署冷却／部署条件'
  end)
  if not ok then return nil,tostring(result) end
  return result,message
end
local function release(self,ticket)
  if ticket.lock and self.locks[ticket.lock]==ticket then self.locks[ticket.lock]=nil end
end
local function pending(self,ticket,ctx,confirmed)
  if confirmed then release(self,ticket); return 'done' end
  if (ctx.activeClock or ctx.clock)-(ticket.activeSentAt or ticket.sentAt)>=3 then release(self,ticket); return 'error','原生操作已接受但三秒内未确认；未重复下发' end
  return 'pending','等待原生玩家操作生效'
end
local function bulletTarget(record)
  if record.unit then return get(get(record.ui,'characterMenuState'),'character') end
  return get(get(record.ui,'cardList'),'activeCard')
end
function A:_releaseBullet()
  local record=self.bullet
  if not record then return true end
  if not B.alive(record.ui) or not B.alive(record.controller) then self.bullet=nil; return true end
  local state=get(record.ui,'currentState')
  if not same(state,record.state) then self.bullet=nil; return true end
  local target=bulletTarget(record)
  local expected=record.unit or record.uiCard
  if not same(target,expected) then
    if record.confirmed then self.bullet=nil; return true end
    fail('子弹时间选择尚未确认，保留清理记录')
  end
  if record.unit then record.ui:OnCharacterMenuHide()
  else get(record.ui,'cardList'):UnSelectActiveCard() end
  if same(get(record.ui,'currentState'),record.state) and same(bulletTarget(record),expected) then
    fail('原生选择状态尚未退出，保留子弹时间清理记录')
  end
  self.bullet=nil
  return true
end
function A:releaseBullet()
  local ok,result=pcall(self._releaseBullet,self)
  if ok then return result end
  return nil,tostring(result)
end
function A:_bullet(action,bindings,ctx,ticket)
  local states=CS.Torappu.Battle.UI.UIStateEnum
  if ticket.bulletSent then
    local record=self.bullet
    if not record then return 'error','子弹时间的选择记录已丢失' end
    local expected=record.unit or record.uiCard
    local confirmed=same(get(ctx.ui,'currentState'),record.state) and same(bulletTarget(record),expected)
      and get(ctx.controller,'inSlowMotion')==true
    if confirmed then record.confirmed=true; return 'done' end
    if ctx.clock-ticket.bulletSent>=3 then return 'error','原生单位／卡牌选择未确认；未重复选择' end
    return 'pending','等待原生子弹时间选中状态'
  end
  if self.bullet then
    local released,err=self:releaseBullet()
    if not released then return 'error',err end
  end
  if not same(get(ctx.ui,'currentState'),states.PLAYING) then return 'wait','等待游戏回到正常战斗交互状态' end
  if get(ctx.controller,'inSlowMotion')~=false then return 'wait','已有其他原生慢速状态，等待结束' end
  if get(ctx.controller,'isDisableSlowMotion')~=false then return 'error','当前战斗不允许或无法核实原生子弹时间' end
  normalSpeed(ctx.controller)
  B.privateAccess(CS.Torappu.Battle.UI.UICharacterMenuState)
  B.privateAccess(CS.Torappu.Battle.UI.UICardList)
  B.privateAccess(CS.Torappu.Battle.UI.UICard)
  local entry=self:_unit(action,bindings,ctx)
  local record={controller=ctx.controller,ui=ctx.ui}
  if entry then record.unit=entry.unit; record.state=states.CHARACTER_MENU
  else
    local card=findCard(action,bindings,ctx)
    if not card then return 'wait','等待子弹时间目标单位或卡牌' end
    local cardList=get(ctx.ui,'cardList')
    list(get(cardList,'m_uiCards'),512,function(uiCard)
      if integer(get(get(uiCard,'card'),'uniqueId'),0,4294967295)==card.key then
        if record.uiCard then fail('子弹时间目标 UI 卡牌不唯一') end
        record.uiCard=uiCard
      end
    end)
    if not record.uiCard then return 'wait','等待目标原生 UI 卡牌' end
    if get(record.uiCard,'isOn')~=false then return 'wait','目标卡牌已有其他选择状态' end
    record.state=states.SHOW_CARD
  end
  self.bullet=record; ticket.bulletSent=ctx.clock
  if record.unit then ctx.ui:OnCharacterMenuShow(record.unit)
  else record.uiCard.isOn=true end
  return self:_bullet(action,bindings,ctx,ticket)
end
function A:_moveCamera(action,ticket)
  if not self.camera or not B.alive(self.camera) or not self.cameraBase then fail('原生转场镜头已消失') end
  local current=cameraOffset(self.camera)
  local tweening=get(self.camera,'isTweening')
  if type(tweening)~='boolean' then fail('无法核实原生镜头转场状态') end
  ticket.cameraX=ticket.cameraX or self.cameraShift.x+action.distance[1]
  ticket.cameraY=ticket.cameraY or self.cameraShift.y+action.distance[2]
  if tweening or not near(current.x,self.cameraBase.x+ticket.cameraX)
    or not near(current.y,self.cameraBase.y+ticket.cameraY) or not near(current.z,self.cameraBase.z) then
    return 'wait','等待原生镜头转场到作业累计偏移；不会重复移动镜头'
  end
  self.cameraShift={x=ticket.cameraX,y=ticket.cameraY}
  ticket.cameraDone=true
  return 'done'
end
function A:_perform(action,bindings,ctx,ticket)
  if not ctx or ctx.token~=bindings.token or ctx.token~=self.token then fail('战斗会话已改变') end
  modeSafe(ctx.controller)
  if ctx.finished then return 'error','战斗已结束' end
  if ctx.paused then return 'wait','等待游戏解除暂停' end
  local kind=action.type
  if kind~='BulletTime' and self.bullet then
    local released,err=self:releaseBullet()
    if not released then return 'error',err end
  end
  if kind=='BulletTime' then return self:_bullet(action,bindings,ctx,ticket) end
  if kind=='MoveCamera' then return self:_moveCamera(action,ticket) end
  if kind=='SetUnitLocation' then
    local entry=self:_unit({type='SetUnitLocation',location=action.location},bindings,ctx)
    if not entry then return 'wait','等待待绑定地块出现唯一单位' end
    local previous=bindings.names[action.name]
    if previous and previous.key~=entry.key then return 'error','设置位置与名称原身份冲突，未重新绑定' end
    bindings.names[action.name]={key=entry.key,name=entry.name,config=previous and previous.config or {skill=0}}
    return 'done'
  end
  if kind=='SpeedUp' then
    local c=ctx.controller; local speed=CS.Torappu.Battle.SpeedLevel
    local current,scale=normalSpeed(c)
    local target=same(current,speed.STANDARD) and speed.FAST or speed.STANDARD
    if not self.speed then self.speed={controller=c,level=current,timeScale=scale} end
    -- Record both the old values and expected write before invoking a setter
    -- that may partially apply and throw through a game hotfix.
    local record=self.speed
    record.beforeLevel,record.beforeScale=current,scale
    record.applied,record.appliedScale=target,same(target,speed.FAST) and 2 or 1
    record.intent=true
    c.speedLevel=target
    if not same(get(c,'speedLevel'),target) or number(get(c,'timeScale'))~=record.appliedScale then fail('原生速度未接受修改，将保留清理记录') end
    record.intent=false
    return 'done'
  end
  if kind=='Deploy' then
    local tile,row,col=self:_tile(action.location,ctx)
    local card=findCard(action,bindings,ctx)
    if not card then fail('绑定的部署卡牌已消失') end
    if ticket.sentAt then
      local found=false
      for _,entry in ipairs(ctx.units) do
        if entry.key==card.key then
          if entry.row==row and entry.col==col then found=true
          else fail('目标干员出现在其他格子，未继续执行') end
        end
      end
      return pending(self,ticket,ctx,found)
    end
    local available,reason=self:ready(action,bindings,ctx)
    if available==nil then fail(reason) end
    if not available then return 'wait',reason end
    local lock='card:'..tostring(card.key)
    if self.locks[lock] and self.locks[lock]~=ticket then return 'wait','该卡牌已有待确认操作' end
    local directions=CS.Torappu.SharedConsts.Direction
    local direction=get(directions,string.upper(action.direction or ''))
    if direction==nil then fail('原生朝向不受支持') end
    if ctx.controller:PlayerOp_Spawn(card.key,direction,tile)~=true then return 'error','原生部署队列拒绝该操作' end
    ticket.sentAt,ticket.activeSentAt,ticket.lock=ctx.clock,ctx.activeClock,lock; self.locks[lock]=ticket
    return 'pending','等待部署确认'
  end
  if kind~='Skill' and kind~='Retreat' then return 'error','未适配的原生动作：'..tostring(kind) end
  if ticket.sentAt then
    local entry=self:_unit(action,bindings,ctx)
    if kind=='Retreat' then return pending(self,ticket,ctx,not entry or not same(entry.unit,ticket.unit)) end
    if not entry or not same(entry.unit,ticket.unit) then return 'error','技能确认前目标已离场' end
    local skill=get(entry.unit,'skill')
    local count=number(get(skill,'triggerCnt')); local affecting=get(skill,'isAffecting'); local enough=get(skill,'spEnough')
    local confirmed=(ticket.beforeTrigger~=nil and count~=nil and count~=ticket.beforeTrigger)
      or (type(ticket.beforeAffecting)=='boolean' and type(affecting)=='boolean' and affecting~=ticket.beforeAffecting)
      or (ticket.beforeEnough==true and enough==false)
    return pending(self,ticket,ctx,confirmed)
  end
  local entry=self:_unit(action,bindings,ctx)
  if not entry then return 'wait','等待目标干员在场' end
  local lock=entry.unit
  if self.locks[lock] and self.locks[lock]~=ticket then return 'wait','目标干员已有待确认操作' end
  if kind=='Skill' then
    local skill=get(entry.unit,'skill')
    if not skill then return 'wait','目标没有可手动释放的技能' end
    if ticket.auto then
      -- 离场时先核对技能归属，避免在原生就绪查询中访问空引用。
      if not same(get(skill,'owner'),entry.unit) then return 'wait','等待技能绑定' end
      -- 弹药技能再次触发会提前结束。
      if get(skill,'isAffecting')==true then return 'wait','等待当前技能结束' end
      if get(skill,'spEnough')~=true then return 'wait','等待技能就绪' end
    end
    local ready=skill:IsOpTriggerable(ctx.side)
    if type(ready)~='boolean' then fail('无法核实技能原生就绪状态') end
    if not ready then return 'wait','等待技能就绪' end
    ticket.beforeTrigger=number(get(skill,'triggerCnt'))
    ticket.beforeAffecting=get(skill,'isAffecting'); ticket.beforeEnough=get(skill,'spEnough')
    if ticket.beforeTrigger==nil and type(ticket.beforeAffecting)~='boolean' and type(ticket.beforeEnough)~='boolean' then fail('无法观察技能执行确认状态') end
    if ctx.controller:PlayerOp_TrigSkill(entry.unit,nil)~=true then return 'error','原生技能队列拒绝该操作' end
  elseif ctx.controller:PlayerOp_Withdraw(entry.unit)~=true then return 'error','原生撤退队列拒绝该操作' end
  ticket.sentAt,ticket.activeSentAt,ticket.unit,ticket.lock=ctx.clock,ctx.activeClock,entry.unit,lock; self.locks[lock]=ticket
  return 'pending',kind=='Skill' and '等待技能确认' or '等待撤退确认'
end
function A:perform(action,bindings,ctx,ticket)
  local ok,result,message=pcall(self._perform,self,action,bindings,ctx,ticket)
  if ok then if result=='error' then release(self,ticket) end; return result,message end
  release(self,ticket)
  return 'error',tostring(result)
end
function A:finish()
  local bulletOk,bulletError=self:releaseBullet()
  if not bulletOk then fail(bulletError) end
  local record=self.speed
  self.locks={}; self.token=nil
  self.camera,self.cameraBase,self.cameraShift=nil,nil,nil
  if record and B.alive(record.controller) then
    local c=record.controller
    local level,scale=get(c,'speedLevel'),number(get(c,'timeScale'))
    if record.intent or record.restoring then
      local knownLevel=same(level,record.level) or same(level,record.beforeLevel) or same(level,record.applied)
      local knownScale=scale==record.timeScale or scale==record.beforeScale or scale==record.appliedScale
      if not knownLevel or not knownScale then fail('部分速度修改后的所有权不明确，未覆盖当前值；保留清理记录') end
    elseif not same(level,record.applied) or scale~=record.appliedScale then
      self.speed=nil; return true -- Another control took ownership.
    end
    record.restoring=true
    if not same(level,record.level) then c.speedLevel=record.level end
    local currentScale=number(get(c,'timeScale'))
    if currentScale~=record.timeScale then
      if currentScale~=record.beforeScale and currentScale~=record.appliedScale then fail('速度还原期间出现外部修改，保留清理记录') end
      c.timeScale=record.timeScale
    end
    if not same(get(c,'speedLevel'),record.level) or number(get(c,'timeScale'))~=record.timeScale then fail('原生速度尚未恢复，将保留记录重试') end
  end
  self.speed=nil
  return true
end
DTNEXT_MAA_NATIVE=N
return N
