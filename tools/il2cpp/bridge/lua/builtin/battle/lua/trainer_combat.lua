-- Per-character training changes. Never patch a shared enemy/ally getter.
local B=DTNEXT_BATTLE
local A={units={},counters={},ranges={},airOptions={},errors={},counts={},attributes={}}
local groups={'noSp','infiniteAmmo','globalRange','airTargeting','trueAoe'}
local attrGroups={'godMode','atkPercent','attackSpeedPercent'}
local attrNames={godMode='MAX_HP',atkPercent='ATK',attackSpeedPercent='BASE_ATTACK_TIME'}
local function get(o,k,fallback) return B.get(o,k,fallback) end
local function number(v) return B.number(v) end
local function each(list,limit,fn)
  local count=number(get(list,'Count',get(list,'Length',get(list,'count',0)))) or 0
  for i=0,math.min(count,limit)-1 do local item=get(list,i); if item then fn(item) end end
end
local function present(object,key)
  if get(object,key)==nil then error('当前客户端缺少 '..key..'，未应用该功能',0) end
end
local function set(T,group,object,key,value)
  present(object,key)
  local ok,err=T:set(group,object,key,value)
  if ok==false or (ok==nil and err) then error(err or ('无法修改 '..key),0) end
end
local function prepare()
  local battle=CS.Torappu.Battle
  for _,name in ipairs({'Entity','Unit','Character','Enemy','Ability','BasicSkill','CastSkillWithLimitTimes','UnitMode','TargetTrigger','Range','RangeSelector','AdvancedSelector'}) do B.privateAccess(battle[name]) end
  B.privateAccess(battle.Abilities.AbilityEventCounter)
end
local function live(unit) return get(unit,'isAlive',false)==true end
local function foe(unit) return live(unit) and get(unit,'side')==CS.Torappu.Battle.SideType.ENEMY end
local function restoreRanges(T)
  T:restore('globalRange')
  local remaining={}
  for selector,record in pairs(A.ranges) do
    -- If restoration failed, keep the component alive rather than leave a dangling reference.
    if get(selector,'m_range')==record.component then remaining[selector]=record
    else
      pcall(function() CS.UnityEngine.Object.Destroy(record.component) end)
    end
  end
  A.ranges=remaining
  if next(remaining) then error('原生射程引用尚未还原，将重试清理',0) end
end
local function restoreAir(T)
  T:restore('airTargeting')
  local remaining={}
  for selector,record in pairs(A.airOptions) do
    local ok=pcall(function()
      local options=get(selector,'m_targetOptions'); if not options then return end
      local changed=false
      if options.targetMotion==record.appliedMotion then options.targetMotion=record.beforeMotion; changed=true end
      if options.ignoreMotionMode==true then options.ignoreMotionMode=record.beforeIgnore; changed=true end
      if changed then selector.m_targetOptions=options end
    end)
    if not ok then remaining[selector]=record end
  end
  A.airOptions=remaining
  if next(remaining) then error('原生对空选项尚未还原，将重试清理',0) end
end
local restoreAttributes
function A:clear(T)
  for _,group in ipairs(groups) do
    if group~='globalRange' and group~='airTargeting' then T:restore(group) end
  end
  local attrOk,attrError=pcall(restoreAttributes,T,nil)
  local airOk,airError=pcall(restoreAir,T)
  local rangeOk,rangeError=pcall(restoreRanges,T)
  if not attrOk or not airOk or not rangeOk then error(tostring(attrError or airError or rangeError),0) end
  A.units={}; A.counters={}; A.errors={}; A.counts={}; A.controller=nil; A.devourCursor=0; A.autoTick=0
end
local function selectors(unit,fn)
  local seen={}
  local function add(selector)
    if selector and not seen[selector] then seen[selector]=true; fn(selector) end
  end
  local function ability(value) add(get(value,'_selector')) end
  local function mode(value)
    ability(get(value,'_attack')); ability(get(value,'_combat'))
    add(get(get(value,'_attackTrigger'),'selector')); add(get(value,'_rangeToShow'))
  end
  ability(get(unit,'attack')); ability(get(unit,'combat'))
  add(get(get(unit,'attackTrigger'),'selector'))
  each(get(unit,'_modes'),64,mode)
  local skill=get(unit,'skill')
  ability(get(skill,'m_ability')); add(get(skill,'_rangeToShow')); add(get(get(skill,'_trigger'),'selector'))
end
local function globalRange(T,selector)
  if not get(selector,'m_range') then return false end
  local record=A.ranges[selector]
  if not record then
    local count=0; for _ in pairs(A.ranges) do count=count+1 end
    if count>=2048 then error('全局射程组件达到本场上限，未继续创建',0) end
    local object=get(selector,'gameObject'); if not object then error('原生选择器没有 GameObject，不能建立全局射程',0) end
    local component
    local ok,err=pcall(function()
      component=object:AddComponent(typeof(CS.Torappu.Battle.GlobalRange))
      if not component then error('GlobalRange 创建失败') end
      component:Reset(CS.Torappu.Battle.Range.Options(),nil)
      set(T,'globalRange',selector,'m_range',component)
    end)
    if not ok then
      if component then
        if get(selector,'m_range')==component then A.ranges[selector]={component=component}
        else pcall(function() CS.UnityEngine.Object.Destroy(component) end) end
      end
      error(err,0)
    end
    record={component=component}; A.ranges[selector]=record
  else set(T,'globalRange',selector,'m_range',record.component) end
  return true
end
local function air(T,selector)
  if get(selector,'_targetMotion')==nil or get(selector,'m_targetOptions')==nil then return false end
  set(T,'airTargeting',selector,'_targetMotion',CS.Torappu.MotionMask.ALL)
  if get(selector,'_ignoreMotionMode')~=nil then set(T,'airTargeting',selector,'_ignoreMotionMode',true) end
  -- TargetOptions is a value type. Change a copy and assign it back to its owner.
  local options=selector.m_targetOptions
  if not A.airOptions[selector] then
    local count=0; for _ in pairs(A.airOptions) do count=count+1 end
    if count>=2048 then error('对空选项达到本场上限，未继续修改',0) end
    A.airOptions[selector]={beforeMotion=options.targetMotion,beforeIgnore=options.ignoreMotionMode,appliedMotion=CS.Torappu.MotionMask.ALL}
  end
  options.targetMotion=CS.Torappu.MotionMask.ALL; options.ignoreMotionMode=true
  selector.m_targetOptions=options
  return true
end
local function aoe(T,selector)
  if get(selector,'_limitTargetNum')==nil or get(selector,'m_maxTargetNum')==nil or get(selector,'_postFilter')==nil then return false end
  set(T,'trueAoe',selector,'_limitTargetNum',false)
  set(T,'trueAoe',selector,'m_maxTargetNum',1024)
  set(T,'trueAoe',selector,'_postFilter',CS.Torappu.Battle.FilterUtil.FilterType.ALL)
  return true
end
local function counters(skill,unit,fn)
  local seen={}
  local function add(counter)
    if counter and not seen[counter] and get(counter,'_expendPerTrigger')~=nil then seen[counter]=true; fn(counter) end
  end
  add(get(skill,'currentProgressSource'))
  local function ability(value) each(get(value,'m_behaviours'),128,add) end
  ability(get(unit,'attack')); ability(get(unit,'combat')); ability(get(skill,'m_ability'))
  each(get(skill,'m_behaviours'),128,add)
end
local function run(key,fn)
  local ok,err=pcall(fn); if not ok then A.errors[key]=tostring(err) end
  return ok
end
local attrEnums={}
local function attributeType(name)
  local value=attrEnums[name]
  if value==nil then
    local ok,result=pcall(function() return CS.Torappu.AttributeType[name] end)
    if not ok or result==nil then error('当前客户端缺少属性枚举 '..name,0) end
    attrEnums[name]=result; value=result
  end
  return value
end
local function rawAttribute(unit,name)
  local attributes=get(unit,'attributes')
  if not attributes then error('当前单位缺少原生属性表',0) end
  local value=B.number(attributes:GetRawValue(attributeType(name)))
  if value==nil then error('无法读取原生属性 '..name,0) end
  return attributes,value
end
local function writeAttribute(T,attributes,name,value)
  attributes:OverwriteRawData(attributeType(name),T:fp(value),true)
end
local function attributeRecord(unit,key)
  local row=A.attributes[unit]
  if not row then row={}; A.attributes[unit]=row end
  local record=row[key]
  if not record then record={}; row[key]=record end
  return record
end
local function applyAttribute(T,unit,key,desired)
  local name=attrNames[key]
  local attributes,current=rawAttribute(unit,name)
  local record=attributeRecord(unit,key)
  if record.before==nil then record.before=current end
  local target=desired(record.before)
  if target==nil then return false end
  record.applied=target
  if math.abs(current-target)>1e-6 then
    writeAttribute(T,attributes,name,target)
    local _,check=rawAttribute(unit,name)
    if math.abs(check-target)>0.05 then error('原生属性未接受修改：'..name,0) end
  end
  return true
end
local function applyGodMode(T,unit)
  local attributes,current=rawAttribute(unit,'MAX_HP')
  local record=attributeRecord(unit,'godMode')
  if record.before==nil then record.before=current; record.hp=B.number(get(unit,'hp')) or 0 end
  local target=math.max(record.before,1)*1000
  record.applied=target
  if math.abs(current-target)>1e-6 then
    writeAttribute(T,attributes,'MAX_HP',target)
    local _,check=rawAttribute(unit,'MAX_HP')
    if math.abs(check-target)>0.05 then error('原生属性未接受修改：MAX_HP',0) end
  end
  unit:SetHpDirectly(unit.maxHp)
end
local function restoreAttribute(T,unit,key)
  local row=A.attributes[unit]
  local record=row and row[key]
  if not record then return end
  local name=attrNames[key]
  if B.alive(unit) then
    local attributes,current=rawAttribute(unit,name)
    if record.before~=nil and record.applied~=nil and math.abs(current-record.applied)<=0.05 then
      writeAttribute(T,attributes,name,record.before)
      local _,check=rawAttribute(unit,name)
      if math.abs(check-record.before)>0.05 then error('原生属性尚未还原：'..name,0) end
    end
    if key=='godMode' and record.hp~=nil then
      local maxHp=B.number(get(unit,'maxHp')) or record.hp
      unit:SetHpDirectly(T:fp(math.max(0,math.min(record.hp,maxHp))))
    end
  end
  row[key]=nil
  if not next(row) then A.attributes[unit]=nil end
end
restoreAttributes=function(T,onlyKey)
  local failures={}
  for unit,row in pairs(A.attributes) do
    for key in pairs(row) do
      if onlyKey==nil or key==onlyKey then
        local ok,err=pcall(restoreAttribute,T,unit,key)
        if not ok then failures[#failures+1]=tostring(err) end
      end
    end
    if not next(row) then A.attributes[unit]=nil end
  end
  if #failures>0 then error(table.concat(failures,'; '),0) end
end
local function devour(T,c)
  local list=get(get(c,'unitManager'),'enemies')
  local count=number(get(list,'count',get(list,'Count',0))) or 0
  local batch,seen={},{}
  if count>0 then
    -- Rotating scan prevents one invulnerable entity from starving all later enemies.
    local start,scanned=A.devourCursor,0
    for offset=0,math.min(count,256)-1 do
      local index=(start+offset)%count; local enemy=get(list,index); scanned=offset+1
      if enemy and foe(enemy) then batch[#batch+1]=enemy; seen[enemy]=true; if #batch>=32 then break end end
    end
    A.devourCursor=(start+scanned)%count
  else
    B.enemies(c,512,function(enemy) if #batch<32 and not seen[enemy] and foe(enemy) then seen[enemy]=true; batch[#batch+1]=enemy end end)
  end
  local zero=T:fp(0)
  local killed=0
  for _,enemy in ipairs(batch) do
    if foe(enemy) then
      -- Run native HP-zero/reborn/death logic, never the REACH_EXIT/leak path.
      if type(get(enemy,'SetHpInternal'))~='function' then error('当前敌人没有原生生命归零接口，未执行清除',0) end
      enemy:SetHpInternal(zero,true,true,false)
      if not live(enemy) or (number(get(enemy,'hp')) or 1)<=0 then killed=killed+1 end
    end
  end
  A.counts.devour=killed; A.counts.devourAttempted=#batch
end
function A:sync(T,c,options)
  if A.controller and A.controller~=c then A:clear(T) end
  A.controller=c; A.devourCursor=A.devourCursor or 0
  if not c or get(c,'isFinished',false) then A:clear(T); return end
  prepare()
  for selector,record in pairs(A.ranges) do
    if not get(selector,'gameObject') then pcall(function() CS.UnityEngine.Object.Destroy(record.component) end); A.ranges[selector]=nil end
  end
  for selector in pairs(A.airOptions) do if not get(selector,'gameObject') then A.airOptions[selector]=nil end end
  for _,key in ipairs(groups) do
    if not options[key] then
      if key=='globalRange' then A.errors[key]=nil; run(key,function() restoreRanges(T) end)
      elseif key=='airTargeting' then A.errors[key]=nil; run(key,function() restoreAir(T) end)
      else T:restore(key); A.errors[key]=nil end
    end
  end
  A.units={}; A.counters={}; A.counts.noSp=0; A.counts.infiniteAmmo=0
  A.counts.globalRange=0; A.counts.airTargeting=0; A.counts.trueAoe=0
  A.counts.godMode=0; A.counts.atkPercent=0; A.counts.attackSpeedPercent=0; A.counts.autoSkill=0
  local seen={}
  T:allies(c,function(unit)
    if #A.units<512 and not seen[unit] and live(unit) then seen[unit]=true; A.units[#A.units+1]=unit end
  end)
  for _,key in ipairs(groups) do if options[key] then A.errors[key]=nil end end
  for _,key in ipairs(attrGroups) do
    local active=options[key] and (key=='godMode' or (options[key] or 100)>100)
    if active then A.errors[key]=nil
    else
      A.errors[key]=nil
      local ok,err=pcall(restoreAttributes,T,key)
      if not ok then A.errors[key]=tostring(err) end
    end
  end
  local liveSet={}
  for _,unit in ipairs(A.units) do liveSet[unit]=true end
  for unit in pairs(A.attributes) do
    if not B.alive(unit) or not liveSet[unit] then A.attributes[unit]=nil end
  end
  for _,unit in ipairs(A.units) do
    if options.godMode then run('godMode',function()
      applyGodMode(T,unit); A.counts.godMode=A.counts.godMode+1
    end) end
    if (options.atkPercent or 100)>100 then run('atkPercent',function()
      if applyAttribute(T,unit,'atkPercent',function(before) return before*options.atkPercent/100 end) then
        A.counts.atkPercent=A.counts.atkPercent+1
      end
    end) end
    if (options.attackSpeedPercent or 100)>100 then run('attackSpeedPercent',function()
      if not applyAttribute(T,unit,'attackSpeedPercent',function(before) return before>0 and before*100/options.attackSpeedPercent or nil end) then
        error('当前单位攻击间隔不可用',0)
      end
      A.counts.attackSpeedPercent=A.counts.attackSpeedPercent+1
    end) end
  end
  for _,unit in ipairs(A.units) do
    local skill=get(unit,'skill')
    if options.noSp and skill then run('noSp',function()
      set(T,'noSp',skill,'m_costMinSp',0)
      set(T,'noSp',skill,'m_castWithNoSp',true)
      set(T,'noSp',skill,'_canCastWithNoSp',true)
      A.counts.noSp=A.counts.noSp+1
    end) end
    if options.infiniteAmmo then run('infiniteAmmo',function()
      counters(skill,unit,function(counter)
        set(T,'infiniteAmmo',counter,'_expendPerTrigger',0)
        A.counters[#A.counters+1]=counter; A.counts.infiniteAmmo=A.counts.infiniteAmmo+1
      end)
    end) end
    if options.globalRange or options.airTargeting or options.trueAoe then selectors(unit,function(selector)
      for _,entry in ipairs({{'globalRange',globalRange},{'airTargeting',air},{'trueAoe',aoe}}) do
        local key,apply=entry[1],entry[2]
        if options[key] then run(key,function() if apply(T,selector) then A.counts[key]=A.counts[key]+1 end end) end
      end
    end) end
  end
  for _,key in ipairs({'globalRange','airTargeting','trueAoe'}) do
    if options[key] and #A.units>0 and A.counts[key]==0 and not A.errors[key] then
      A.errors[key]='当前已部署干员未提供可修改的原生选择器，该功能尚未应用'
    end
  end
  if options.devourEnemies then run('devourEnemies',function() devour(T,c) end)
  else A.errors.devourEnemies=nil; A.counts.devour=0; A.counts.devourAttempted=0 end
  return A.errors
end
function A:frame(T,c,options)
  if c~=A.controller or get(c,'isFinished',false) then return end
  if options.autoSkill then
    A.autoTick=(A.autoTick or 0)+1
    if A.autoTick%6==0 then
      local _,battleUi=B.context()
      if get(c,'isPlaying')==true and not (battleUi and get(battleUi,'isPaused')==true) then
        A.errors.autoSkill=nil
        for _,unit in ipairs(A.units) do
          if live(unit) and get(unit,'hasSkill')==true then
            if type(get(unit,'TriggerAutoSkill'))~='function' then
              A.errors.autoSkill='当前客户端缺少 TriggerAutoSkill'
            else
              local ok,triggered=pcall(function() return unit:TriggerAutoSkill() end)
              if not ok then A.errors.autoSkill=tostring(triggered)
              elseif triggered==true then A.counts.autoSkill=(A.counts.autoSkill or 0)+1 end
            end
          end
        end
      end
    end
  else
    A.errors.autoSkill=nil; A.counts.autoSkill=0; A.autoTick=0
  end
  if options.noSp then
    for _,unit in ipairs(A.units) do if live(unit) and get(unit,'skill') then
      local max=number(get(unit,'maxSp')) or 0
      if max>0 and (number(get(unit,'sp')) or 0)<max then
        run('noSp',function() unit:SetSpInternal(T:fp(max),true) end)
      end
    end end
  end
  if options.infiniteAmmo then
    for _,counter in ipairs(A.counters) do
      local remaining,max=number(get(counter,'remainingCount')),number(get(counter,'maxCount'))
      if remaining and max and max>0 and remaining<max then
        run('infiniteAmmo',function() counter:RecoverEventCount(max-remaining,true) end)
      end
    end
  end
end
function A:action(T,c,id)
  if id~='healAll' and id~='retreatAll' then return nil,'未知战斗操作' end
  if not c or get(c,'isFinished',false) then return nil,'当前没有进行中的战斗' end
  prepare()
  local units={}; T:allies(c,function(unit) if #units<512 and live(unit) then units[#units+1]=unit end end)
  local count=0
  for _,unit in ipairs(units) do if live(unit) then
    if id=='healAll' then unit:SetHpDirectly(unit.maxHp); count=count+1
    elseif get(unit,'manuallyWithdrawable',get(unit,'withdrawable',false)) then c:PlayerOp_Withdraw(unit); count=count+1 end
  end end
  return count
end
local old=DTNEXT_TRAINER.adapters.combat
if old and old.clear then old:clear(DTNEXT_TRAINER) end
DTNEXT_TRAINER.adapters.combat=A
return A
