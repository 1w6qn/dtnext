local Context=assert(DTNEXT_CONTEXT)
-- Read the existing AutoChess scene only. No singleton creation, hooks or game requests.
local B=DTNEXT_BATTLE
local S={}
local function get(o,k) return B.get(o,k) end
local function fail(message) error(message,0) end
local function number(value,label,optional)
  local n=B.number(value)
  if n and n==n and math.abs(n)<math.huge then return n end
  if not optional then fail('无法读取'..label) end
end
local function text(value,fallback)
  if type(value)~='string' or value=='' then return fallback end
  value=value:gsub('[%c]',' ')
  local stop=160
  while #value>stop and value:byte(stop+1)>=128 and value:byte(stop+1)<192 do stop=stop-1 end
  return value:sub(1,stop)
end
local function staticExisting(class)
  -- Generic singleton getters are not always exported on the xLua class wrapper.
  local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),26)
  local kind=typeof(class)
  for _=1,8 do
    if not kind then break end
    local property=kind:GetProperty('instanceOrNull',flags)
    if property and property:GetGetMethod(true).IsStatic then return property:GetValue(nil,nil) end
    kind=kind.BaseType
  end
  fail('当前版本未提供只读 instanceOrNull 入口')
end
local function each(list,limit,fn)
  local count=number(get(list,'Count') or get(list,'Length') or get(list,'count'),'单位列表长度')
  if count%1~=0 or count<0 or count>limit then fail('单位列表超过安全上限') end
  for index=0,count-1 do
    local item=list[index]
    if item==nil then fail('单位列表有空洞，未生成不完整预测') end
    fn(item)
  end
end
local function optionalNumber(object,key) return number(get(object,key),key,true) end
local function attackType(unit)
  -- Read the concrete ability's protected property through reflection. Do not
  -- call the abstract base getter or install hotfixes/private-access wrappers.
  local ok,value=pcall(function()
    local ability=get(unit,'attack') or get(unit,'combat')
    if not ability then return nil end
    -- Heal/RangedHeal are not AbstractBasicAttack subclasses.
    if typeof(CS.Torappu.Battle.Abilities.Heal):IsAssignableFrom(ability:GetType()) then return 'heal' end
    local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
    local kind=ability:GetType()
    for _=1,12 do
      if not kind then break end
      local property=kind:GetProperty('damageType',flags)
      if property then return property:GetValue(ability,nil) end
      kind=kind.BaseType
    end
  end)
  if not ok or value==nil then return 'unknown' end
  if value=='heal' then return 'heal' end
  local enum=CS.Torappu.Battle.DamageType
  local code=B.enum(value)
  for _,pair in ipairs({{'PHYSICAL','physical'},{'MAGICAL','arts'},{'PURE','true'},{'HEAL','heal'},{'ELEMENT','element'},{'NONE','none'}}) do
    local native=B.enum(get(enum,pair[1]))
    if native~=nil and native==code then return pair[2] end
  end
  return 'unknown'
end
function S.context()
  local controller=B.context()
  if not controller or get(controller,'isAutoChessMode')~=true then return nil,'等待卫戍协议场景' end
  local center=staticExisting(CS.Torappu.Battle.DataCenter.AutoChessDataCenter)
  if not center then return nil,'等待卫戍协议数据中心' end
  local phase=staticExisting(CS.Torappu.Battle.AutoChess.AutoChessGameStatus)
  return {controller=controller,center=center,phase=phase}
end

function S.localSession()
  return Context.syncedService()~=nil
end

-- The Stronghold controller persists between rounds. Use the actual native
-- round and viewed seat, not controller identity or the generic battle timer.
function S.ownBattleRound(c)
  if get(c,'isAutoChessMode')~=true
    or get(c,'isFinished')~=false then return end
  local ok,view=pcall(function()
    if Context.localSession() then return S.context() end
  end)
  if not ok or not view or view.controller~=c then return end
  local center=view.center
  local own=optionalNumber(center,'selfPlayerIndex')
  local round=optionalNumber(center,'currentRound')
  if not own or own<0 or own%1~=0 or own~=optionalNumber(center,'playerViewIndex')
    or not round or round<1 or round%1~=0
    or get(center,'inObMode')~=false or get(center,'isMultiPlayerHelp')~=false
    or get(view.phase,'inSelfBattleState')~=true
    or get(get(center,'battleStatus'),'battleFinished')~=false then return end
  return round,own
end

-- Resolve ordinary/boss rounds using the native mode's actual turn table.
-- Round numbers and enemy types alone cannot distinguish a boss round.
local function ordinaryTurns(center)
  local dictionary=get(get(center,'gameData'),'turnInfoDataDict')
  local mode=get(center,'modeId')
  if not dictionary or type(mode)~='string' or mode=='' then return nil end
  local modes=dictionary:GetEnumerator()
  local function find()
    while modes:MoveNext() do
      local row=modes.Current
      if row.Key==mode then return row.Value end
    end
  end
  local ok,turns=pcall(find)
  pcall(function() modes:Dispose() end)
  if not ok or not turns then return nil end
  local result={}
  local entries=turns:GetEnumerator()
  local readable=pcall(function()
    while entries:MoveNext() do
      local pair=entries.Current
      local key=B.number(pair.Key)
      local boss=get(pair.Value,'isBossTurn')
      if key and key>=1 and key<=64 and type(boss)=='boolean' then result[key]=not boss end
    end
  end)
  pcall(function() entries:Dispose() end)
  if readable and next(result) then return result end
end

function S.enemyWaves(context)
  if not S.localSession() then return {available=false,reason='出怪预览仅在本地服务会话开放'} end
  local center=context.center
  local round=optionalNumber(center,'currentRound')
  if not round or round<1 or round%1~=0 then return {available=false,reason='等待卫戍回合初始化'} end
  local own=optionalNumber(center,'selfPlayerIndex')
  local viewed=optionalNumber(center,'playerViewIndex')
  if get(center,'inObMode') or not own or own<1 or viewed~=own then
    return {available=false,reason='仅预览本地玩家的普通回合'}
  end
  local ordinary=ordinaryTurns(center)
  if not ordinary then return {available=false,reason='等待原生回合类型数据'} end
  local manager=staticExisting(CS.Torappu.Battle.AutoChess.AutoChessGameManager)
  local levels=get(manager,'levelEnemyManager')
  local plan=get(levels,'allRoundEnemyData')
  if get(manager,'dataCenter')~=center or not plan then
    return {available=false,reason='等待本局敌波清单'}
  end

  local rounds,seen=B.array(),{}
  local handbook=get(get(CS.Torappu.EnemyHandBookDB,'data'),'enemyData')
  local names={}
  local function enemyName(key)
    if names[key]==nil then
      local ok,found,info=pcall(function()
        if not handbook then return false end
        return handbook:TryGetValue(key)
      end)
      names[key]=ok and found and text(get(info,'name')) or false
    end
    return names[key] or nil
  end
  local iterator=plan:GetEnumerator()
  local ok,err=pcall(function()
    local roundCount,actionCount=0,0
    while iterator:MoveNext() do
      roundCount=roundCount+1
      local pair=iterator.Current
      local index=number(get(pair,'Key'),'敌波回合')
      if roundCount>64 or index%1~=0 or index<1 or seen[index] then fail('敌波回合清单无效') end
      seen[index]=true
      if index>=round and ordinary[index]==true then
        local wave={round=index,relation=index==round and 'current' or 'upcoming',total=0,actions=B.array()}
        each(get(pair,'Value'),1024,function(row)
          local enemyKey=get(row,'enemyKey')
          local count=number(get(row,'count'),'敌人数')
          local enemyType=number(get(row,'enemyType'),'敌人类型')
          local actionIndex=number(get(row,'actionIndex'),'出怪动作编号')
          actionCount=actionCount+1
          if type(enemyKey)~='string' or enemyKey=='' or #enemyKey>128 or enemyKey:find('[%c]')
            or count%1~=0 or count<1 or wave.total+count>1024 or actionCount>1024
            or enemyType%1~=0 or enemyType<0 or actionIndex%1~=0 or actionIndex<0
            or optionalNumber(row,'round')~=index then fail('敌波条目缺失或超出范围') end
          wave.total=wave.total+count
          wave.actions[#wave.actions+1]={enemyKey=enemyKey,count=count,enemyType=enemyType,
            actionIndex=actionIndex,name=enemyName(enemyKey)}
        end)
        if #wave.actions>0 then rounds[#rounds+1]=wave end
      end
    end
  end)
  pcall(function() iterator:Dispose() end)
  if not ok then error(err,0) end
  if #rounds==0 then return {available=false,reason='当前及后续普通回合暂无已生成的敌波'} end
  table.sort(rounds,function(a,b) return a.round<b.round end)
  return {available=true,source='client-round-enemy-plan',scope='ordinary-rounds',currentRound=round,playerViewIndex=viewed,rounds=rounds}
end

function S.capture(context)
  local c,center=context.controller,context.center
  local result={available=true,schema='dtnext-stronghold-snapshot/v1',readOnly=true,
    capturedAt=B.clock(),activityId=text(get(center,'actId')),modeId=text(get(center,'modeId')),
    round=optionalNumber(center,'currentRound'),units=B.array(),warnings=B.array(),
    spectating=get(center,'inObMode'),
    helping=get(center,'isMultiPlayerHelp'),selfBattle=get(context.phase,'inSelfBattleState'),
    bossRound=get(center,'inBossRound'),playing=get(c,'isPlaying'),finished=get(c,'isFinished')}
  result.time,result.frame=B.time(c)
  local player=get(center,'selfPlayerData')
  if player then
    result.economy={hp=optionalNumber(player,'hp'),coins=optionalNumber(player,'shopCoin'),
      shopLevel=optionalNumber(player,'shopLevel'),deploymentLimit=optionalNumber(player,'maxDeploymentCnt')}
  end
  local status=get(center,'battleStatus')
  result.roundStatus={total=optionalNumber(status,'enemyCntInTotal'),remaining=optionalNumber(status,'curEnemyCnt'),
    escaped=optionalNumber(status,'enemyEscapedDisplay'),lostHp=optionalNumber(status,'lostHpDisplay'),
    finished=get(status,'battleFinished')}
  if result.playing~=true or result.finished~=false or result.roundStatus.finished~=false then
    result.forecastBlocked='仅在进行中的交战阶段估算，准备与结算阶段只显示信息'
  elseif result.helping~=false or result.spectating~=false or result.bossRound~=false
    or result.selfBattle~=true then
    result.forecastBlocked='协战、观战、首领回合或模式状态不明，当前模型不作结果判断'
  end
  local ownIndex=optionalNumber(center,'selfPlayerIndex')
  local viewIndex=optionalNumber(center,'playerViewIndex')
  result.playerViewIndex=viewIndex
  if ownIndex==nil or viewIndex~=ownIndex then result.forecastBlocked='当前不是自己的棋盘视角' end
  if result.forecastBlocked then return result end
  local side=get(c,'playerSide')
  local ally=B.enum(get(CS.Torappu.Battle.SideType,'ALLY'))
  local enemy=B.enum(get(CS.Torappu.Battle.SideType,'ENEMY'))
  if side==nil or ally==nil or enemy==nil or ally==enemy then fail('无法核实棋盘与阵营枚举') end
  local units=get(get(c,'unitManager'),'allUnits')
  local seen,foreign,unknownSide,unknownAttack={},0,0,0
  each(units,2048,function(unit)
    if get(unit,'isAlive')~=true then return end
    if get(unit,'playerSide')~=side then foreign=foreign+1; return end
    local power=B.enum(get(unit,'side'))
    if power~=ally and power~=enemy then unknownSide=unknownSide+1; return end
    if #result.units>=64 then fail('当前存活单位超过 64，未截断阵容预测') end
    local uid=number(get(unit,'instanceUid'),'单位标识')
    if uid%1~=0 or uid<0 or seen[uid] then fail('单位标识无效或重复') end
    seen[uid]=true
    local data=get(unit,'data')
    local speed=number(get(unit,'attackSpeed'),'攻击速度')
    local base=number(get(unit,'baseAttackTime'),'基础攻击间隔')
    if speed<=0 or base<=0 then fail('当前单位攻击间隔不可用于模型') end
    local point=get(unit,'footMapPosition')
    local x,y=optionalNumber(point,'x'),optionalNumber(point,'y')
    if not x or not y then x,y=nil,nil end
    local damage=attackType(unit)
    if damage=='element' then result.forecastBlocked='存在元素伤害单位，当前模型不支持' end
    if damage=='unknown' then unknownAttack=unknownAttack+1 end
    result.units[#result.units+1]={id=tostring(uid),name=text(get(data,'nameCn')) or text(get(data,'name'))
        or text(get(data,'charId')) or text(get(data,'id')) or ('单位 '..tostring(uid)),
      side=power==ally and 'ally' or 'enemy',hp=number(get(unit,'hp'),'生命值'),
      maxHp=number(get(unit,'maxHp'),'最大生命值'),atk=damage=='none' and 0 or number(get(unit,'atk'),'攻击力'),
      def=number(get(unit,'def'),'防御力'),resistance=number(get(unit,'magicResistance'),'法术抗性'),
      interval=base*100/speed,damageType=(damage=='none' or damage=='element') and 'unknown' or damage,x=x,y=y}
  end)
  table.sort(result.units,function(a,b) return a.id<b.id end)
  if foreign>0 then result.forecastBlocked='存在其他棋盘存活单位，无法核实当前交战的完整归属' end
  if unknownSide>0 then result.forecastBlocked='存在中立或复合阵营单位，当前模型不支持' end
  result.unknownAttackCount=unknownAttack
  if unknownAttack>0 then result.warnings[#result.warnings+1]='部分伤害类型尚未核实，分别按未知攻击全物理／全法术估算；其中可能含治疗单位' end
  result.warnings[#result.warnings+1]='只覆盖当前已生成单位；未生成波次、技能、羁绊触发、位移、射程、阻挡与漏怪均未模拟'
  return result
end
DTNEXT_STRONGHOLD_SOURCE=S
return S
