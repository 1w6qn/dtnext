-- Diagnostic only: load the official M01 scene and observe its controller.
-- Does not start or tick a battle or produce a settlement.

local U=CS.UnityEngine
assert(U.Application.isBatchMode and U.Application.productName=='DTWorker_')
assert(U.Application.persistentDataPath:gsub('\\','/'):match('/DTNextLab_/DTWorker_/?$'),'not an isolated worker')
assert(U.SystemInfo.graphicsDeviceType==U.Rendering.GraphicsDeviceType.Null)
local T=CS.Torappu
local N=T.Battle
local f=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
local rows={'stronghold-m01-bootstrap-v1'}
local function step(name,fn)
 local ok,value=pcall(fn)
 rows[#rows+1]=name..'='..tostring(value):sub(1,800)
 return ok,value
end
for _,name in ipairs({'resource','db','lua'}) do
 local option=assert(U.Resources.Load('dtnext-worker/'..name..'-options'),'owned option missing: '..name)
end
T.Resource.ResourceManagerEntry.SetImplementation()
T.Resource.ResourceManager.InitIfNot()
local mgr=typeof(T.Resource.ResourceManager):GetField('s_instance',f):GetValue(nil)
assert(mgr and mgr.inited,'resource manager not initialized')
step('hotUpdate',function()T.Resource.HotUpdateMgr.Init(false);return true end)
step('dynamic',function()return T.Config.DynamicConfig.instance:Load()end)
local db=assert(U.Resources.Load('dtnext-worker/db-options'))
step('db',function()return T.DB.DBLoader.LoadTablesSync(true,false)end)
local arr=db:GetType():GetField('tableAssets',f):GetValue(db)
local failed={}
local good=0
for i=0,arr.Length-1 do
 local entry=arr[i]
 if entry.inited or entry.requireConfig.bypass then good=good+1 else failed[#failed+1]=entry:GetType().Name end
end
rows[#rows+1]='DBGood='..good..'/'..arr.Length
rows[#rows+1]='DBNotReady='..table.concat(failed,',')
local level
step('map',function() level=assert(N.LevelUtils.LoadLevel('Activities/ACT3AUTOCHESS/level_act3autochess_m01'))
 return level.levelId..':'..N.LevelUtils.GetSceneName(level) end)
step('wave',function()local v=assert(N.LevelUtils.LoadLevel('Activities/ACT3AUTOCHESS/level_act3autochess_01'))
 return v.levelId..':'..v.waves.Length..':'..v.routes.Length end)

assert(good==arr.Length,'native DBs incomplete: '..table.concat(failed,','))
local z=CS.ZString.zstring
local zt=typeof(z)
local sizes={}
for _,name in ipairs({'INITIAL_CACHE_CAPACITY','INITIAL_STACK_CAPACITY','INITIAL_BLOCK_CAPACITY','INITIAL_INTERN_CAPACITY','INITIAL_OPEN_CAPACITY','INITIAL_SHALLOW_CAPACITY'}) do
 sizes[#sizes+1]=tonumber(assert(zt:GetField(name,f),'missing official formatter constant '..name):GetRawConstantValue())
end
assert(#sizes==6)
if zt:GetField('g_isInited',f):GetValue(nil)~=true then z.Initialize(table.unpack(sizes)) end
assert(T.HGString.Format('test:{0}','native')=='test:native','official formatter did not initialize')
rows[#rows+1]='formatter=initialized'
local scene
step('official-scene',function()
 assert(level and level.mapData,'no original map')
 local levelId=N.LevelUtils.GetSceneName(level):lower()
 local key='scenes/'..levelId..'/'..levelId:match('([^/]+)$')
 local mode=N.GameModeMeta.DEFAULT
 local kind=typeof(N.GameModeMeta):GetNestedType('GameModeType',f)
 mode.modeType=CS.System.Enum.Parse(kind,'AUTOCHESS')
 mode.isDeterministic=true;mode.allowManualTick=true
 local input=N.BattleInOut.instance.input

 local holder=N.AutoChessMultiSceneHolder(level.levelId,false)
 local st=U.Time.realtimeSinceStartup
 local enumerator=typeof(CS.System.Collections.IEnumerator)
 local asyncType=typeof(U.AsyncOperation)
 local move=assert(enumerator:GetMethod('MoveNext'))
 local current=assert(enumerator:GetMethod('get_Current'))
 local function pump(e,depth)
  assert(depth<12,'nested native scene coroutine exceeds limit')
  while move:Invoke(e,f,nil,nil,nil)==true do
   assert(U.Time.realtimeSinceStartup-st<25,'subscene time budget exceeded')
   local y=current:Invoke(e,f,nil,nil,nil)
   if y~=nil and enumerator:IsAssignableFrom(y:GetType()) then pump(y,depth+1)
   elseif y~=nil and asyncType:IsAssignableFrom(y:GetType()) then
    while not y.isDone do
     assert(U.Time.realtimeSinceStartup-st<25,'asset operation time budget exceeded')
     coroutine.yield('await-native-subscene')
    end
   elseif y==nil then coroutine.yield('native-subscene')
   else error('unsupported native scene wait object '..y:GetType().FullName) end
  end
 end
 pump(assert(holder:DoSubSceneLoad()),0)
 local new=holder:ProcessMainLevelData(level)
 if new~=nil and type(new)~='boolean' then level=new end
 input.multiSceneHolder=holder
 input.levelData=level
 input.battleId='owned-stronghold-m01'
 input.gameModeMeta=mode
 local act=N.BattleActivityMeta();act.activityId='act3autochess';input.actMeta=act
 local side=CS.System.Enum.ToObject(typeof(T.PlayerSide),0)
 local slots=CS.System.Array.CreateInstance(typeof(T.AdvancedCharacterInst),0)
 local difficulty=CS.System.Enum.ToObject(typeof(T.LevelData):GetNestedType('Difficulty',f),1)
 local player=assert(N.BattleDataConverter.ConvertToBattlePlayerData(slots,level,difficulty,nil,false,side,true,false))
 local players=CS.System.Collections.Generic.List(N.BattlePlayerData)()
 players:Add(player)
 input.playerDataList=players;input.difficulty=difficulty
 N.BattleInOut.instance:SetInParams(input)
 assert(N.BattleInOut.instance.hasInput,'owned input not accepted')
 assert(U.Resources.Load('dtnext-worker/grading-options'))
 assert(U.Resources.Load('dtnext-worker/audio-options'))
 local avg=assert(U.Resources.Load('dtnext-worker/avg-controller'))
 U.Object.Instantiate(avg)
 local op=assert(T.Resource.ResourceManager.LoadSceneAsync(key,U.SceneManagement.LoadSceneMode.Additive))
 local start=U.Time.realtimeSinceStartup
 while not op.isDone do
  assert(U.Time.realtimeSinceStartup-start<12,'M01 scene launch timeout')
  coroutine.yield('load-official-m01')
 end
 scene=key:match('([^/]+)$')
 return scene
end)
step('native-controller',function()
 local all=U.Resources.FindObjectsOfTypeAll(typeof(N.BattleController))
 local v
 for i=0,all.Length-1 do
  local x=all[i]
  if x.gameObject.scene.name==scene then assert(not v,'multiple M01 controllers');v=x end
 end
 assert(v,'official scene has no battle controller')
 coroutine.yield('observe-official-m01')
 return v.gameObject.name..':active='..tostring(v.gameObject.activeInHierarchy)..':autoChess='..tostring(v.isAutoChessMode)..':playing='..tostring(v.isPlaying)..':loaded='..tostring(v.haveGameLoaded)..':state='..tostring(v.state)
end)
step('hosted-data-center',function()
 local C=N.DataCenter.AutoChessDataCenter.instanceOrNull
 return C and C:GetType().FullName or 'nil'
end)
rows[#rows+1]='battleStatsProduced=false'
return table.unpack(rows)
