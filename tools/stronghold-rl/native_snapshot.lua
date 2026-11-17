-- Read-only native snapshot, executed by the existing main-thread Lua queue.
-- The caller prepends a local REQUEST_ID. No hooks, UI actions, initialization,
-- battle operations, network calls or account/player records are requested.
local B=assert(DTNEXT_BATTLE,'native bridge battle helpers are unavailable')
assert(type(REQUEST_ID)=='string' and #REQUEST_ID<=96 and REQUEST_ID:match('^[%w_-]+$'),'invalid snapshot request id')
local counts,failures={},{}
local emitted=0
local MAX_PACKET_BYTES,MAX_PACKETS=3000,400

local function safe(label,fn)
  local ok,value=pcall(fn)
  if not ok then error(label..': '..tostring(value),0) end
  return value
end
local function get(value,key,optional)
  local result=safe('read '..key,function() return value[key] end)
  if result==nil and not optional then error('missing native field '..key,0) end
  return result
end
local function number(value,label,integer)
  local n=tonumber(value)
  if not n then n=tonumber(safe(label..' text',function() return tostring(value) end)) end
  if not n or n~=n or n==math.huge or n==-math.huge or (integer and n~=math.floor(n)) then
    error(label..' is not a finite '..(integer and 'integer' or 'number'),0)
  end
  return n
end
local function text(value,label,optional)
  if value==nil and optional then return nil end
  if type(value)~='string' or #value==0 or #value>1024 then error(label..' is not bounded text',0) end
  return value
end
local function enum(value,label)
  local raw=safe(label..' text',function() return tostring(value) end)
  local name=raw:match('^([A-Z][A-Z_0-9]*)%s*:') or raw:match('^([A-Z][A-Z_0-9]*)$')
  if not name then error(label..' enum name is unavailable',0) end
  local n=safe(label..' number',function() return B.enum(value) end)
  return {name=name,value=number(n,label,true)}
end
local function each(list,limit,fn)
  if list==nil then error('missing native collection',0) end
  local n=safe('collection count',function() return list.Count end)
  if n==nil then n=safe('collection length',function() return list.Length end) end
  n=number(n,'collection length',true)
  if n<0 or n>limit then error('native collection exceeds '..limit,0) end
  for i=0,n-1 do fn(safe('collection item '..i,function() return list[i] end),i) end
  return n
end
local function dictionary(value,limit,fn)
  if value==nil then error('missing native dictionary',0) end
  local it=safe('dictionary enumerator',function() return value:GetEnumerator() end)
  local ok,err=pcall(function()
    local n=0
    while safe('dictionary MoveNext',function() return it:MoveNext() end) do
      n=n+1
      if n>limit then error('native dictionary exceeds '..limit,0) end
      local pair=get(it,'Current')
      fn(get(pair,'Key'),get(pair,'Value'))
    end
  end)
  pcall(function() it:Dispose() end)
  if not ok then error(err,0) end
end
local function flags(value)
  return safe('binding flags',function()
    return CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),value)
  end)
end
local function findType(name)
  local result=safe('type '..name,function() return CS.System.Type.GetType(name..', Assembly-CSharp',false) end)
  if not result then error('native type unavailable: '..name,0) end
  return result
end
local function staticProperty(kind,name)
  for _=1,8 do
    if not kind then break end
    local property=safe('property '..name,function() return kind:GetProperty(name,flags(60)) end)
    if property then
      local getter=safe('getter '..name,function() return property:GetGetMethod(true) end)
      if getter and get(getter,'IsStatic')==true then
        return safe('get static '..name,function() return property:GetValue(nil,nil) end),true
      end
    end
    kind=get(kind,'BaseType',true)
  end
  return nil,false
end
local function packet(section,index,count,value)
  local encoded=B.json({schema='doctoratenext.native-packet.v1',requestId=REQUEST_ID,
    section=section,index=index,count=count,value=value})
  if #encoded>MAX_PACKET_BYTES then error('snapshot packet exceeds byte limit: '..section,0) end
  return encoded
end
local function section(name,fn)
  counts[name]=0
  local ok,values=pcall(fn)
  if ok then
    ok,values=pcall(function()
      local prepared={}
      if #values+emitted>=MAX_PACKETS then error('snapshot packet budget exceeded',0) end
      for i,value in ipairs(values) do prepared[i]=packet(name,i-1,#values,value) end
      return prepared
    end)
  end
  if not ok then
    failures[name]=tostring(values):gsub('[^ -~]','?'):sub(1,240)
    return
  end
  counts[name]=#values
  for _,encoded in ipairs(values) do
    safe('emit '..name,function() dtnext.emit('stronghold-native','snapshot',encoded) end)
    emitted=emitted+1
  end
end
local function singleton(value) return {value} end

section('client',function()
  local app=safe('Application',function() return CS.UnityEngine.Application end)
  local out={version=text(get(app,'version'),'client version'),unity=text(get(app,'unityVersion'),'Unity version'),
    product=text(get(app,'productName'),'product'),dataPath=text(get(app,'dataPath'),'data path'),isBatchMode=get(app,'isBatchMode')}
  if type(out.isBatchMode)~='boolean' then error('batch mode is not a boolean',0) end
  local ok,pid=pcall(function()
    local process=CS.System.Diagnostics.Process.GetCurrentProcess()
    local result=get(process,'Id')
    pcall(function() process:Dispose() end)
    return number(result,'process id',true)
  end)
  if ok then out.processId=pid end
  return singleton(out)
end)
section('scene',function()
  local scene=safe('active scene',function() return CS.UnityEngine.SceneManagement.SceneManager.GetActiveScene() end)
  local loaded=get(scene,'isLoaded')
  if type(loaded)~='boolean' then error('scene loaded state is not a boolean',0) end
  local out={name=text(get(scene,'name'),'scene name'),isLoaded=loaded}
  local ok,index=pcall(function() return scene.buildIndex end)
  out.buildIndexAvailable=ok and index~=nil
  if out.buildIndexAvailable then out.buildIndex=number(index,'scene build index',true) end
  return singleton(out)
end)

local triggerType
local function triggerClass()
  if not triggerType then triggerType=findType('Torappu.Battle.AutoChess.AutoChessBattleTrigger') end
  return triggerType
end
section('nativeDefaults',function()
  local kind=triggerClass()
  local field=safe('DEFAULT_TRIGGERS field',function() return kind:GetField('DEFAULT_TRIGGERS',flags(56)) end)
  if not field then error('native DEFAULT_TRIGGERS field unavailable',0) end
  local list=safe('DEFAULT_TRIGGERS value',function() return field:GetValue(nil) end)
  local values=B.array({})
  each(list,32,function(value,i) values[#values+1]=enum(value,'default trigger '..i) end)
  return singleton(values)
end)
section('constants',function()
  local kind,out=triggerClass(),{}
  for _,name in ipairs({'BLOCK_SKILL_TICK','AUTO_TRIGGER_INTERVAL'}) do
    local field=safe(name..' field',function() return kind:GetField(name,flags(56)) end)
    if not field then error('native constant unavailable: '..name,0) end
    local value=safe(name..' raw constant',function() return field:GetRawConstantValue() end)
    out[name]=number(value,name,name=='BLOCK_SKILL_TICK')
  end
  return singleton(out)
end)
section('hotfixSlots',function()
  local kind,out=triggerClass(),{}
  for _,name in ipairs({'__Hotfix0__GetTriggerType','__Hotfix0__DoDefaultCheck','__Hotfix0__TryTriggerSkill',
    '__Hotfix1__TryTriggerSkill','__Hotfix0__ValidateTargetSkill','__Hotfix0__IsInCombatOrAttack',
    '__Hotfix0__HasTargetInAttackRange','__Hotfix0__HasTargetInCustomRange','__Hotfix0__HasTargetInSkillRange',
    '__Hotfix0__HasEnemyInGlobal','__Hotfix0__TryTriggerAvailableSkills'}) do
    local field=safe(name..' field',function() return kind:GetField(name,flags(56)) end)
    out[name]={fieldFound=field~=nil}
    if field then
      out[name].isSet=safe(name..' presence',function() return field:GetValue(nil) end)~=nil
    end
  end
  return singleton(out)
end)

local shared
local function sharedData()
  if shared then return shared end
  local kind=safe('ActivityDB',function() return CS.Torappu.ActivityDB end)
  local ok,data=pcall(function() return kind.data end)
  if not ok or data==nil then
    local found
    data,found=staticProperty(safe('ActivityDB type',function() return typeof(kind) end),'data')
    if not found then error('native ActivityDB.data getter unavailable',0) end
  end
  if data==nil then error('native ActivityDB data is not loaded',0) end
  shared=get(data,'autoChessData')
  return shared
end
section('skillTriggerDataList',function()
  local values={}
  each(get(sharedData(),'skillTriggerDataList'),256,function(row,i)
    local types=B.array({})
    each(get(row,'skillTriggerTypes'),32,function(value) types[#types+1]=enum(value,'source trigger').name end)
    local skillIndex=number(get(row,'skillIndex'),'skill index',true)
    if skillIndex< -1 or skillIndex>32 then error('skill index is outside bounds',0) end
    values[#values+1]={profession=enum(get(row,'profession'),'profession').name,
      subProfessionId=text(get(row,'subProfessionId',true),'subprofession',true),
      charId=text(get(row,'charId',true),'character id',true),skillIndex=skillIndex,skillTriggerTypes=types}
  end)
  return values
end)
section('skillRangeDict',function()
  local values={}
  dictionary(get(sharedData(),'skillRangeDict'),256,function(key,value)
    values[#values+1]={key=text(key,'skill id'),rangeId=text(value,'range id')}
  end)
  table.sort(values,function(a,b) return a.key<b.key end)
  return values
end)
section('versions',function()
  local values={}
  dictionary(get(sharedData(),'versionInfoDict'),32,function(key,value)
    values[#values+1]={versionId=text(key,'version id'),activityId=text(get(value,'activityId'),'activity id'),
      seasonName=text(get(value,'seasonName',true),'season name',true),
      startTime=number(get(value,'startTime'),'version start',true),endTime=number(get(value,'endTime'),'version end',true)}
  end)
  table.sort(values,function(a,b) return a.versionId<b.versionId end)
  return values
end)
section('activeAutoChess',function()
  -- This is a battle-context probe, not a session-presence query: an AutoChess
  -- preparation/session can exist while no BattleController is present. In that
  -- case do not touch a singleton getter that may require a native battle.
  local function unavailable(status,reason)
    return singleton({available=false,availabilityScope='battle-only',sessionPresenceVerified=false,
      readStatus=status,reason=reason})
  end
  if type(B.context)~='function' then return unavailable('error','battle context reader unavailable') end
  local contextOk,controller=pcall(B.context)
  if not contextOk then
    return unavailable('error',tostring(controller):gsub('[^ -~]','?'):sub(1,240))
  end
  if controller==nil then return unavailable('no-battle-context','no-active-battle-context') end
  local ok,result=pcall(function()
    local center,found=staticProperty(findType('Torappu.Battle.DataCenter.AutoChessDataCenter'),'instanceOrNull')
    if not found then error('instanceOrNull getter unavailable; instance creation is forbidden',0) end
    if center==nil then
      return {available=false,availabilityScope='battle-only',sessionPresenceVerified=false,
        readStatus='not-available',reason='existing-data-center-not-available'}
    end
    local out={available=true,availabilityScope='battle-only',sessionPresenceVerified=false,readStatus='ready'}
    for _,name in ipairs({'actId','modeId','currentRound'}) do
      local value=get(center,name,true)
      if value~=nil then
        if name=='currentRound' then out[name]=number(value,name,true)
        else
          if type(value)~='string' or #value>256 then error('invalid active '..name,0) end
          out[name]=value
        end
      end
    end
    out.gameDataAvailable=get(center,'gameData',true)~=nil
    return out
  end)
  if not ok then return unavailable('error',tostring(result):gsub('[^ -~]','?'):sub(1,240)) end
  return singleton(result)
end)

local complete=packet('complete',0,1,{sections=counts,failures=failures,readOnly=true,packetCount=emitted})
safe('emit completion',function() dtnext.emit('stronghold-native','snapshot',complete) end)
return 'native-snapshot-completed:'..REQUEST_ID
