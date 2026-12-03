-- Load the official M01 scene and optionally run the first native self battle.

local U=CS.UnityEngine
assert(U.Application.isBatchMode and U.Application.productName=='DTWorker_')
assert(U.Application.persistentDataPath:gsub('\\','/'):match('/DTNextLab_/DTWorker_/?$'),'not an isolated worker')
assert(U.SystemInfo.graphicsDeviceType==U.Rendering.GraphicsDeviceType.Null)
local T=CS.Torappu
local N=T.Battle
local f=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
local rows={'stronghold-m01-bootstrap-v1'}
local modeName=workerStrongholdProbeMode or 'regulation'
assert(modeName=='regulation' or modeName=='training','unknown Stronghold probe mode')
assert(not workerStrongholdRunBattle or modeName=='training' or workerStrongholdPrepareStatus,
       'Regulation self battle requires recorded preparation and battle statuses')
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
if workerStrongholdRunBattle then workerPresentation.configure('minimal') end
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

-- Stock Unity has no client-specific SRP batcher API. The call sets only
-- render batching, which has no device in this isolated process.
local srp=T.Rendering.SceneSRPBatch
local srpField=assert(typeof(srp):GetField('__Hotfix0__WriteBatcher',f))
assert(srpField.IsStatic and srpField:GetValue(nil)==nil,'native SRP batcher hook already installed')
local skippedSrpWrites=0
xlua.hotfix(srp,'_WriteBatcher',function() skippedSrpWrites=skippedSrpWrites+1 end)
assert(srpField:GetValue(nil),'headless SRP batcher hook failed to install')

local activityId='act3autochess'
local trainingMode,regulationMode,enterRegulationBattle
if modeName=='training' or workerStrongholdAllStateSync then
 -- A pinned offline resource revision has no account season or live clock.
 -- Select the matching native activity definition before the battle resolves it.
 local util=T.UI.AutoChess.AutoChessUtil
 local ok,config=T.AutoChessActivityVersionProvider():TryGetVersionData(activityId,'V3_1')
 assert(ok and config,'V3_1 activity definition missing')
 if modeName=='training' then
  local training=assert(config.trainingData.trainingConstData,'V3_1 teaching constants missing')
  assert(training.trStageId=='act3autochess_m01' and training.trainingModeId=='mode_training_2',
         'V3_1 teaching stage or mode differs')
  trainingMode=training.trainingModeId
 end
 local versionField=assert(typeof(util):GetField('__Hotfix0__GetVersionedActData',f))
 assert(versionField.IsStatic and versionField:GetValue(nil)==nil,'native version lookup hook already installed')
 xlua.hotfix(util,'_GetVersionedActData',function(id)
  assert(id==activityId,'unexpected Stronghold activity lookup')
  return config
 end)
 assert(versionField:GetValue(nil),'native version lookup hook failed to install')
end

if workerStrongholdAllStateSync then
 assert(modeName=='regulation','Regulation snapshot used outside Regulation mode')
 local server=T.UI.AutoChess.Server
 local function readMessage(kind,encoded)
  local bytes=CS.System.Convert.FromBase64String(encoded)
  local reader=T.DataStream.ByteArray(#bytes)
  assert(reader:WriteBytes(bytes,0,#bytes)==#bytes,'could not load native packet body')
  reader.position=0
  local value=kind()
  value:Read(reader)
  assert(reader.position==#bytes,'native parser left unread packet bytes')
  return value
 end
 local state=readMessage(server.AutoChessBattleAllStateSyncData,workerStrongholdAllStateSync)
 assert(state.modeId=='mode_single_funny' and state.stageId=='act3autochess_m01'
        and state.staticPlayers.Count==1,'snapshot is not a single-player Regulation M01 scene')
 local sceneStatus=readMessage(server.AutoChessBattleSceneStatus,workerStrongholdSceneStatus)
 state.sceneDetail=sceneStatus
 if workerStrongholdRunBattle then
  local phase=T.AutoChessGameStateType
  local preparation=readMessage(server.AutoChessBattleSceneStatus,workerStrongholdPrepareStatus)
  assert(preparation.round==1 and preparation.state==phase.PREPARE
         and sceneStatus.round==1 and sceneStatus.state==phase.BATTLE,
         'expected native first-round PREPARE and BATTLE scene statuses')
  state.sceneDetail=preparation
 end
 regulationMode=state.modeId

 local serviceType=typeof(server.AutoChessService)
 local base=serviceType.BaseType
 local setup=base:GetMethod('_Setup',f)
 while not setup and base.BaseType do
  base=base.BaseType
  setup=base:GetMethod('_Setup',f)
 end
 assert(setup,'native AutoChess service setup missing')
 local service=assert(setup:Invoke(nil,f,nil,nil,nil),'native AutoChess service missing')
 local param=server.AutoChessServiceParam()
 param.activityId=activityId
 param.setting=server.AutoChessService.Setting.Default
 assert(serviceType:GetField('<param>k__BackingField',f)):SetValue(service,param)
 local checkMode=assert(serviceType:GetMethod('_CheckMode',f)):MakeGenericMethod(typeof(server.AutoChessServiceMode))
 local serviceMode=assert(checkMode:Invoke(service,f,nil,nil,nil),'native AutoChess service mode missing')
 local battleInfo=assert(serviceMode.battleInfo,'native scene holder missing')
 battleInfo:Fill(state,workerStrongholdSceneId)
 assert(battleInfo.battleSceneData and battleInfo.sceneId==workerStrongholdSceneId,'native snapshot was not retained')
 enterRegulationBattle=function()
  battleInfo.battleSceneData:FillWithSceneStatus(sceneStatus)
 end
 rows[#rows+1]='regulationSnapshotConsumed=true'

 -- This independent HTTP request populates friend names and notes in the UI.
 local bridge=N.AutoChess.AutoChessDataBridgeMultiPlayer
 local friendSlot=assert(typeof(bridge):GetField('__Hotfix0__RequestFriendSimpleDatas',f))
 assert(friendSlot.IsStatic and friendSlot:GetValue(nil)==nil,'native friend UI hook already installed')
 xlua.hotfix(bridge,'_RequestFriendSimpleDatas',function() end)
 assert(friendSlot:GetValue(nil),'native friend UI hook failed to install')
end

local function runSelfBattle(controller,manager)
 local bridgeField=assert(manager:GetType():GetField('dataBridge',f),'native data bridge field missing')
 local bridge=assert(bridgeField:GetValue(manager),'native data bridge missing')
 assert(bridge:GetType().Name==(trainingMode and 'AutoChessDataBridgeLocalPlayer' or 'AutoChessDataBridgeMultiPlayer'),
        'native selected the wrong data bridge')
 local clock=N.BattleController
 assert(clock.isDeterministic and controller.gameMode.allowManualTick,'native AutoChess manual clock unavailable')
 local phase=T.AutoChessGameStateType
 local center=manager.dataCenter
 local gameStatus=manager.gameStatus
 local prepareRequested=false
 local firstBattleFrame,lastBattleFrame,enemyCount=nil,nil,0
 local updateRegulation
 if not trainingMode then
  assert(enterRegulationBattle,'native Regulation start data missing')
  updateRegulation=assert(bridge:GetType():GetMethod('_UpdateData',f),'native Regulation data update missing')
  -- The worker calls StartGame itself. The normal intro animation must not call it again.
  local panelType=typeof(N.UI.UIBattleStartPanel)
  local performField=assert(panelType:GetField('_perform',f),'native battle intro animation missing')
  local panels=U.Resources.FindObjectsOfTypeAll(panelType)
  local count=0
  for i=0,panels.Length-1 do
   if panels[i].gameObject.scene:IsValid() then
    local perform=assert(performField:GetValue(panels[i]),'native battle intro animation unavailable')
    perform.enabled=false
    count=count+1
   end
  end
  assert(count==1,'expected one native battle intro panel')
 end
 controller:StartGame()
 if updateRegulation then updateRegulation:Invoke(bridge,f,nil,nil,nil) end
 for tick=1,14000 do
  assert(controller.isPlaying and not controller.isFinished,'native AutoChess left playing before its first self battle ended')
  controller:ManualFrameTick(nil,false)
  local state=gameStatus.currentState
  if trainingMode and tick==60 and state==phase.LOADING and manager.serverState==phase.NONE then
   bridge:ReqLoadReady()
  elseif not prepareRequested and center.currentRound==1 and state==phase.PREPARE then
   if trainingMode then
    bridge:ReqPrepareReady(true)
    prepareRequested=true
   elseif gameStatus.inMainSubState then
    enterRegulationBattle()
    updateRegulation:Invoke(bridge,f,nil,nil,nil)
    prepareRequested=true
   end
  elseif center.currentRound==1 and state==phase.BATTLE then
   local status=center.battleStatus
   local frame=clock.fixedFrameCnt
   if not firstBattleFrame or frame<lastBattleFrame then firstBattleFrame=frame end
   lastBattleFrame=frame
   enemyCount=math.max(enemyCount,status.enemyCntInTotal)
   if enemyCount>0 and status.battleFinished and (not trainingMode or manager.serverState==phase.HELP_BATTLE) then
    local frames=frame-firstBattleFrame
    assert(frames>0 and enemyCount>0,'native AutoChess finished without an observed battle')
    return string.format('{"round":1,"nativeFrames":%d,"enemies":%d,"escaped":%d,"lostHp":%d}',
                         frames,enemyCount,status.enemyEscapedDisplay,status.lostHpDisplay)
   end
  end
  if tick%60==0 then coroutine.yield('manual-autochess-frames-'..tick) end
 end
 error('native AutoChess self battle did not finish within the tick budget')
end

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
 local act=N.BattleActivityMeta()
 act.activityId=activityId
 if trainingMode or regulationMode then
  act.meta=T.DataBundle()
  if trainingMode then act.meta:SetBool('is_training',true) end
  act.meta:SetString('mode_id',trainingMode or regulationMode)
 end
 input.actMeta=act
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
local sceneReady=false
local controller,battleManager
step('native-controller',function()
 local all=U.Resources.FindObjectsOfTypeAll(typeof(N.BattleController))
 local v
 for i=0,all.Length-1 do
  local x=all[i]
  if x.gameObject.scene.name==scene then assert(not v,'multiple M01 controllers');v=x end
 end
 assert(v,'official scene has no battle controller')
 local deadline=U.Time.realtimeSinceStartup+4
 while not v.haveGameLoaded and U.Time.realtimeSinceStartup<deadline do
  coroutine.yield('observe-official-m01')
 end
 local dataCenter=N.DataCenter.AutoChessDataCenter.instanceOrNull
 local manager=N.AutoChess.AutoChessGameManager.instanceOrNull
 sceneReady=v.gameObject.activeInHierarchy and v.isAutoChessMode and v.haveGameLoaded
  and not v.isPlaying and dataCenter~=nil and manager~=nil
  and manager.isTrainingMode==(trainingMode~=nil)
 if sceneReady then controller=v;battleManager=manager end
 return v.gameObject.name..':active='..tostring(v.gameObject.activeInHierarchy)..':autoChess='..tostring(v.isAutoChessMode)..':playing='..tostring(v.isPlaying)..':loaded='..tostring(v.haveGameLoaded)..':state='..tostring(v.state)
end)
step('hosted-data-center',function()
 local C=N.DataCenter.AutoChessDataCenter.instanceOrNull
 return C and C:GetType().FullName or 'nil'
end)
rows[#rows+1]='sceneReady='..tostring(sceneReady)
rows[#rows+1]='headlessSrpSkipped='..skippedSrpWrites
local nativeMode=trainingMode or regulationMode
if nativeMode then rows[#rows+1]='nativeMode='..nativeMode end
if workerStrongholdRunBattle then
 assert(sceneReady,'native AutoChess scene did not load')
 rows[#rows+1]='selfBattle='..runSelfBattle(controller,battleManager)
end
rows[#rows+1]='battleStatsProduced=false'
return table.unpack(rows)
