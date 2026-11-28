-- Read-only, deterministic basic-attack approximation. This is neither the
-- official native battle model nor a calibrated probability of winning.
local M={}
local MODEL='basic-attrition-v1'
local MAX_UNITS,MAX_EVENTS=64,4096
local MAX_STAT,MAX_COORDINATE=1e12,1e6
local MIN_INTERVAL,MAX_INTERVAL=0.001,3600
local EPSILON=1e-9
local DISCLAIMER='这不是胜率，不能代表实际卫戍协议胜负。'
local DAMAGE_TYPES={physical=true,arts=true,['true']=true,heal=true,unknown=true}

local function finite(value)
  return type(value)=='number' and value==value and value~=math.huge and value~=-math.huge
end
local function inRange(value,minimum,maximum)
  return finite(value) and value>=minimum and value<=maximum
end
local function plainTable(value)
  return type(value)=='table' and getmetatable(value)==nil
end
local function unitArray(value)
  if type(value)~='table' then return false end
  local meta=getmetatable(value)
  if meta==nil then return true end
  -- The bridge uses this inert tag when serializing empty JSON arrays.
  return plainTable(meta) and rawget(meta,'__jsonArray')==true
    and next(meta)=='__jsonArray' and next(meta,'__jsonArray')==nil
end
local function reject(reason)
  error(reason,0)
end
local function stableId(value)
  if type(value)=='string' and #value>0 and #value<=256 and value:find('%S') then return value end
  if inRange(value,-9007199254740991,9007199254740991) and value==math.floor(value) then
    return string.format('%.0f',value==0 and 0 or value)
  end
  reject('单位 ID 必须是非空字符串（最多 256 字节）或安全整数')
end
local function normalize(snapshot,options)
  if not plainTable(snapshot) or not unitArray(snapshot.units) then reject('缺少可读取的单位数组') end
  if options~=nil and not plainTable(options) then reject('预测选项必须是普通表') end
  local horizon=options and options.horizonSeconds
  if horizon==nil then horizon=120 end
  if not inRange(horizon,30,300) or horizon~=math.floor(horizon) then
    reject('horizonSeconds 必须是 30–300 的整数秒')
  end
  -- Iterate keys only to validate the array shape. No iteration order affects
  -- normalization, arithmetic, target choice, or the resulting scenarios.
  local count,validShape=0,true
  for key in next,snapshot.units do
    count=count+1
    if count>MAX_UNITS then reject('单位数量超过 64，拒绝截断快照') end
    if not inRange(key,1,MAX_UNITS) or key~=math.floor(key) then validShape=false end
  end
  if not validShape then reject('单位列表必须是连续数组') end
  if count==0 then reject('单位数组为空') end
  local units,seen={},{}
  local sides={ally={count=0,alive=0},enemy={count=0,alive=0}}
  local unknown=false
  for index=1,count do
    local unit=rawget(snapshot.units,index)
    if not plainTable(unit) then reject('单位列表不连续或单位不可读取') end
    local id=stableId(unit.id)
    if seen[id] then reject('单位 ID 重复（字符串与数字 ID 按同一文本识别）') end
    seen[id]=true
    if type(unit.name)~='string' or #unit.name==0 or #unit.name>256 or not unit.name:find('%S') then
      reject('单位名称缺失或超过 256 字节')
    end
    if unit.side~='ally' and unit.side~='enemy' then reject('单位 side 必须是 ally 或 enemy') end
    if not inRange(unit.maxHp,0,MAX_STAT) or unit.maxHp==0
      or not inRange(unit.hp,0,unit.maxHp) then reject('生命值必须满足 0 ≤ hp ≤ maxHp ≤ 1e12 且 maxHp > 0') end
    if not inRange(unit.atk,0,MAX_STAT) or not inRange(unit.def,0,MAX_STAT) then
      reject('攻击力与防御力必须是 0–1e12 的有限数值')
    end
    if not inRange(unit.resistance,0,100) then reject('法术抗性必须是 0–100 的百分比') end
    if not inRange(unit.interval,MIN_INTERVAL,MAX_INTERVAL) then
      reject('攻击间隔必须是 0.001–3600 的有限秒数')
    end
    if type(unit.damageType)~='string' or not DAMAGE_TYPES[unit.damageType] then
      reject('伤害类型缺失或无效，须为 physical / arts / true / heal / unknown')
    end
    if (unit.x==nil)~=(unit.y==nil) then reject('单位坐标 x / y 必须同时提供或同时缺省') end
    if unit.x~=nil and (not inRange(unit.x,-MAX_COORDINATE,MAX_COORDINATE)
      or not inRange(unit.y,-MAX_COORDINATE,MAX_COORDINATE)) then
      reject('单位坐标必须是绝对值不超过 1e6 的有限数值')
    end
    units[#units+1]={id=id,name=unit.name,side=unit.side,hp=unit.hp,maxHp=unit.maxHp,
      atk=unit.atk,def=unit.def,resistance=unit.resistance,interval=unit.interval,
      damageType=unit.damageType,x=unit.x,y=unit.y}
    local side=sides[unit.side]
    side.count=side.count+1
    if unit.hp>0 then side.alive=side.alive+1 end
    if unit.damageType=='unknown' then unknown=true end
  end
  if sides.ally.count==0 or sides.enemy.count==0 then reject('缺少我方或敌方单位') end
  if sides.ally.alive==0 or sides.enemy.alive==0 then reject('我方或敌方已全部阵亡，不能作交战预测') end
  table.sort(units,function(a,b) return a.id<b.id end)
  return units,horizon,unknown
end
local function totals(units)
  local result={ally={hp=0,maxHp=0,count=0,aliveCount=0,rawDps=0,rawHps=0},
    enemy={hp=0,maxHp=0,count=0,aliveCount=0,rawDps=0,rawHps=0}}
  for index=1,#units do
    local unit=units[index]
    local side=result[unit.side]
    side.hp=side.hp+unit.hp
    side.maxHp=side.maxHp+unit.maxHp
    side.count=side.count+1
    if unit.hp>0 then
      side.aliveCount=side.aliveCount+1
      if unit.damageType=='heal' then side.rawHps=side.rawHps+unit.atk/unit.interval
      else side.rawDps=side.rawDps+unit.atk/unit.interval end
    end
  end
  return result
end
local function targetOrders(units)
  local result={}
  for sourceIndex=1,#units do
    local source=units[sourceIndex]
    local healing=source.damageType=='heal'
    local order={byId={},unpositioned={}}
    local distances={}
    for index=1,#units do
      local target=units[index]
      if healing and target.side==source.side or not healing and target.side~=source.side then
        order.byId[#order.byId+1]=index
        if source.x~=nil then
          if target.x==nil then order.unpositioned[#order.unpositioned+1]=index
          else
            local dx,dy=source.x-target.x,source.y-target.y
            distances[#distances+1]={index=index,distance=dx*dx+dy*dy}
          end
        end
      end
    end
    if source.x~=nil then
      table.sort(distances,function(a,b)
        if a.distance~=b.distance then return a.distance<b.distance end
        return a.index<b.index
      end)
      order.byDistance={}
      for index=1,#distances do order.byDistance[index]=distances[index].index end
    end
    result[sourceIndex]=order
  end
  return result
end
local function chooseTarget(units,order,healing)
  local candidates=order.byDistance or order.byId
  if order.byDistance then
    for index=1,#order.unpositioned do
      local target=units[order.unpositioned[index]]
      if target.hp>0 and (not healing or target.hp<target.maxHp) then candidates=order.byId; break end
    end
  end
  for index=1,#candidates do
    local target=units[candidates[index]]
    if target.hp>0 and (not healing or target.hp<target.maxHp) then return candidates[index] end
  end
end
local function damage(source,target,unknownType)
  local kind=source.damageType
  if kind=='true' then return source.atk end
  local physical=math.max(source.atk-target.def,source.atk*0.05)
  local arts=math.max(source.atk*(1-target.resistance/100),source.atk*0.05)
  if kind=='physical' or kind=='unknown' and unknownType=='physical' then return physical end
  if kind=='arts' or kind=='unknown' and unknownType=='arts' then return arts end
  if unknownType=='min' then return math.min(physical,arts) end
  return math.max(physical,arts)
end
local function outcome(units)
  local ally,enemy=false,false
  for index=1,#units do
    local unit=units[index]
    if unit.hp>0 then
      if unit.side=='ally' then ally=true else enemy=true end
    end
  end
  if not ally and not enemy then return 'mutual' end
  if not ally then return 'enemy' end
  if not enemy then return 'ally' end
end
local function simulate(original,horizon,config,orders)
  local units={}
  for index=1,#original do
    local unit=original[index]
    units[index]={id=unit.id,side=unit.side,hp=unit.hp,maxHp=unit.maxHp,atk=unit.atk,
      def=unit.def,resistance=unit.resistance,interval=unit.interval,damageType=unit.damageType,
      x=unit.x,y=unit.y,turn=0}
  end
  local result={id=config.id,name=config.name,unknownDamageType=config.unknownDamageType,
    unknownAlly=config.unknownAlly,unknownEnemy=config.unknownEnemy,
    allyOutputMultiplier=config.allyOutputMultiplier,enemyOutputMultiplier=config.enemyOutputMultiplier,
    events=0,truncated=false,elapsedSeconds=0}
  while true do
    local winner=outcome(units)
    if winner then result.winner=winner; break end
    local nextTime=nil
    for index=1,#units do
      local unit=units[index]
      if unit.hp>0 and unit.atk>0 then
        local ready=unit.turn*unit.interval
        if nextTime==nil or ready<nextTime then nextTime=ready end
      end
    end
    if nextTime==nil or nextTime>horizon+EPSILON then
      result.winner='timeout'; result.elapsedSeconds=horizon; break
    end
    local due={}
    for index=1,#units do
      local unit=units[index]
      if unit.hp>0 and unit.atk>0 and unit.turn*unit.interval<=nextTime+EPSILON then due[#due+1]=index end
    end
    -- Never partially settle a simultaneous batch just to fit the budget.
    if result.events+#due>MAX_EVENTS then
      result.winner='uncertain'; result.truncated=true
      result.reason='每场景 4096 次单位行动预算不足，未结算下一同时刻事件，也不判断胜者'
      break
    end
    local changes={}
    for index=1,#units do changes[index]=0 end
    for index=1,#due do
      local source=units[due[index]]
      local healing=source.damageType=='heal'
      local targetIndex=chooseTarget(units,orders[due[index]],healing)
      if targetIndex then
        local multiplier=source.side=='ally' and config.allyOutputMultiplier or config.enemyOutputMultiplier
        if healing then changes[targetIndex]=changes[targetIndex]+source.atk*multiplier
        else
          local unknownType=source.side=='ally' and config.unknownAlly or config.unknownEnemy
          changes[targetIndex]=changes[targetIndex]-damage(source,units[targetIndex],unknownType)*multiplier
        end
      end
      source.turn=source.turn+1
    end
    for index=1,#units do
      local unit=units[index]
      unit.hp=math.max(0,math.min(unit.maxHp,unit.hp+changes[index]))
    end
    result.events=result.events+#due
    result.elapsedSeconds=math.min(nextTime,horizon)
  end
  result.totals=totals(units)
  return result
end
local function scenarios(unknown)
  local result={}
  local function add(id,name,kind,allyType,enemyType,allyOutput,enemyOutput)
    result[#result+1]={id=id,name=name,unknownDamageType=kind,unknownAlly=allyType,unknownEnemy=enemyType,
      allyOutputMultiplier=allyOutput,enemyOutputMultiplier=enemyOutput}
  end
  if unknown then
    add('physical','未知伤害全按物理','physical','physical','physical',1,1)
    add('arts','未知伤害全按法术','arts','arts','arts',1,1)
  else add('baseline','当前伤害类型基线','none','physical','physical',1,1) end
  add('unfavorable','我方输出 0.8 / 敌方 1.2（未知类型取不利包络）','envelope','min','max',0.8,1.2)
  add('favorable','我方输出 1.2 / 敌方 0.8（未知类型取有利包络）','envelope','max','min',1.2,0.8)
  return result
end
local function assumptions(unknown)
  local result={
    '非官方原生模型，也未按真实战斗校准胜率；仅观察当前单位快照的简化消耗战方向。'..DISCLAIMER,
    '各单位初始普攻就绪，之后按固定间隔行动；同一时刻（1e-9 秒容差）先按结算前生命值选目标，再同时结算。',
    '每次行动在来源及全部候选目标都有坐标时选欧氏距离最近者，否则按稳定 ID；距离相同也按稳定 ID。',
    '物理伤害为 max(攻击力－防御力, 攻击力×5%)，法术伤害为 max(攻击力×(1－法抗/100), 攻击力×5%)；真实伤害不减免。',
    '治疗按攻击力恢复同阵营受伤存活单位（包括自身），选择规则同上；与伤害同时叠加，不复活已阵亡单位。',
    '同刻多个攻击可能集中溢出伤害，不在批次内重新选敌；输出敏感性倍率作用于减伤后的伤害及治疗量。',
    '不模拟位移、攻击范围、阻挡、技能、SP、召唤、装备或羁绊未来触发、漏怪和未出怪。',
    '每场景最多处理 4096 次存活且攻击力大于零的单位行动（包括无可治疗目标的行动）；预算不足时整批停算，不推断胜者。',
    'totals 的 count / maxHp 包含快照中已阵亡单位，aliveCount 单列存活数；rawDps 为存活非治疗单位的未减伤攻击力/间隔之和，rawHps 单列治疗。',
    '仅在全部场景结果相同时给出该简化结果；输出倍率场景不是概率、统计置信区间或已校准胜率。'
  }
  if unknown then result[#result+1]='未知伤害分别运行全物理与全法术基线；不利/有利敏感性场景逐击取物理/法术伤害较低或较高值，构造类型包络。' end
  return result
end
function M.predict(snapshot,options)
  local ok,result=pcall(function()
    local units,horizon,unknown=normalize(snapshot,options)
    local result={available=true,model=MODEL,confidence='low',winner='uncertain',horizonSeconds=horizon,
      scenarios={},totals=totals(units),assumptions=assumptions(unknown),truncated=false}
    local configurations=scenarios(unknown)
    -- No movement is modeled, so candidate orders are shared by every event
    -- and scenario instead of rebuilding them on each attack.
    local orders=targetOrders(units)
    local agreed=nil
    for index=1,#configurations do
      local scenario=simulate(units,horizon,configurations[index],orders)
      result.scenarios[index]=scenario
      if index==1 then agreed=scenario.winner
      elseif agreed~=scenario.winner then agreed='uncertain' end
      if scenario.truncated then result.truncated=true end
    end
    result.winner=agreed
    local directions={ally='各场景均为我方清除当前敌方',enemy='各场景均为敌方清除当前我方',
      mutual='各场景均为双方同时全部阵亡',timeout='各场景在 '..horizon..' 秒内均未分出胜负',
      uncertain='场景结果不一致，无法判断交战方向'}
    if result.truncated then
      result.winner='uncertain'
      result.reason='至少一个场景达到事件预算，无法判断交战方向'
      result.summary='简化交战预测：事件预算不足，无法判断。'..DISCLAIMER
    else result.summary='简化交战预测：'..directions[result.winner]..'。'..DISCLAIMER end
    return result
  end)
  if ok then return result end
  return {available=false,model=MODEL,confidence='low',winner='uncertain',reason=tostring(result),
    summary='简化交战预测不可用：'..tostring(result)..'。'..DISCLAIMER,scenarios={},assumptions=assumptions(false)}
end
DTNEXT_STRONGHOLD_PREDICTOR=M
return M
