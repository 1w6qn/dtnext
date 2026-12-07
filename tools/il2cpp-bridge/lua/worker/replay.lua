-- Executed only by simulate-replay.py in its explicitly staged owned worker.
-- Python supplies the bounded worker* bindings. No account/session data enters.
-- Real LevelUtils/DB/team, original scene and AVG prefab, original Journal,
-- deterministic ManualFrameTick, natural completion, official stats settings.
local U=CS.UnityEngine
assert(U.Application.isBatchMode,'not batch mode')
assert(U.Application.productName=='DTWorker_','product isolation failed')
assert(U.Application.persistentDataPath:gsub('\\','/'):match('/DTNextLab_/DTWorker_/?$'),'persistent isolation failed')
assert(U.SystemInfo.graphicsDeviceType==U.Rendering.GraphicsDeviceType.Null,'graphics active')
local dbOptions,luaOptions
for _,row in ipairs({{'resource','Torappu.Resource.ResourceOptions'},
 {'db','Torappu.DB.DBOptions'},{'lua','Torappu.Lua.LuaOptions'}}) do
 local option=assert(U.Resources.Load('dtnext-worker/'..row[1]..'-options'),'missing '..row[1]..' options')
 assert(option:GetType().FullName==row[2],'wrong option type')
 if row[1]=='db' then dbOptions=option end
 if row[1]=='lua' then luaOptions=option end
end
CS.Torappu.Resource.ResourceManagerEntry.SetImplementation()
CS.Torappu.Resource.ResourceManager.InitIfNot()
local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
local manager=typeof(CS.Torappu.Resource.ResourceManager):GetField('s_instance',flags):GetValue(nil)
assert(manager~=nil and manager.inited,'resource manager did not initialize')
local manifest=manager:GetType():GetField('<resManifest>k__BackingField',flags):GetValue(manager)
assert(manifest~=nil,'resource manifest is null')
local persistentRoot=CS.Torappu.RuntimePaths.PersistentRootPath():gsub('\\','/')
assert(persistentRoot==U.Application.dataPath:gsub('\\','/')..'/PersistentData','native persistent root escaped owned worker data: '..persistentRoot)
CS.Torappu.Resource.HotUpdateMgr.Init(false)
assert(CS.Torappu.Config.DynamicConfig.instance:Load(),'dynamic config failed to load')
workerPresentation.configure(workerPresentationProfile)
local enabled=CS.Torappu.Config.DynamicConfig.instance.enableBattleLua
assert(type(enabled)=='boolean','native battle Lua setting unavailable')
local tableField=assert(dbOptions:GetType():GetField('tableAssets',flags),'DB tableAssets field missing')
local originalTables=tableField:GetValue(dbOptions)
assert(originalTables~=nil and originalTables.Length>0 and originalTables.Length<=128,'configured DB list invalid')
local configuredDbCount=originalTables.Length
local requestedOmissions,seenDbTypes,retainedDbTypes,omittedDbTypes,retainedDbTables={},{},{},{},{}
for _,name in ipairs(workerOmitDbTypes) do
 assert(not requestedOmissions[name],'duplicate requested DB omission: '..name)
 requestedOmissions[name]=true
end
for i=0,originalTables.Length-1 do
 local t=assert(originalTables[i],'null configured DB table')
 local name=t:GetType().Name
 assert(not seenDbTypes[name],'duplicate configured DB type: '..name)
 seenDbTypes[name]=true
 if requestedOmissions[name] then
  omittedDbTypes[#omittedDbTypes+1]=name
 else
  retainedDbTypes[#retainedDbTypes+1]=name
  retainedDbTables[#retainedDbTables+1]=t
 end
end
for _,name in ipairs(workerOmitDbTypes) do
 assert(seenDbTypes[name],'requested DB omission missing from native configuration: '..name)
end
assert(#retainedDbTables>0,'DB profile removed every table')
if #workerOmitDbTypes>0 then
 assert(workerDbProfile~='full','full DB profile cannot omit tables')
 local selected=CS.System.Array.CreateInstance(originalTables:GetType():GetElementType(),#retainedDbTables)
 for i=1,#retainedDbTables do selected:SetValue(retainedDbTables[i],i-1) end
 tableField:SetValue(dbOptions,selected)
end
local dbLoad=workerLoadDb(tableField:GetValue(dbOptions),flags)
local tables=tableField:GetValue(dbOptions)
assert(tables~=nil and tables.Length>0,'configured DB list is empty')
assert(tables.Length==#retainedDbTypes,'DB loader changed selected table count')
local ready,bypassed=0,{}
for i=0,tables.Length-1 do
 local t=assert(tables[i],'null DB table')
 if t.inited then ready=ready+1 else
  -- requireConfig is a struct, not a boolean. The native configuration can
  -- explicitly bypass a table (currently FMOD); never silently allow others.
  assert(t.requireConfig.bypass==true,'DB is not ready: '..t:GetType().FullName)
  bypassed[#bypassed+1]=t:GetType().FullName
 end
end
local characters=CS.Torappu.CharacterDB.instance
local ids=characters.allCharacterIds
assert(ids~=nil and ids.Count>0,'CharacterDB has no IDs')
local keys=ids:GetEnumerator()
assert(keys:MoveNext() and characters:ContainsKey(keys.Current),'CharacterDB cannot query its own key')


if workerSceneKey then
 -- Match the game's base-assembly registration before the deferred battle UI uses it.
 local accessor=CS.Torappu.LazySingleton(CS.Torappu.CommonGameDataAccessor)
 if accessor.instance==nil then accessor.SetInstance(CS.Torappu.DB.GameDataAccessor()) end
 local styles=assert(accessor.instance.richTextStyles,'common game data has no rich text styles')
 assert(styles:ContainsKey('eb.key'),'native enemy description style missing')
 local formatted=CS.Torappu.SharedFormatUtil.SharedFormatRichTextFromData('<@eb.key>probe</>')
 assert(type(formatted)=='string' and formatted:find('probe',1,true)
  and not formatted:find('<@',1,true) and formatted~='probe','native rich text style was not applied')
end

-- Per-battle state starts here. The warm replay runner shares only the preceding resource/DB setup.
workerPresentation.beginBattle()
local advancedJson=workerAdvancedJson
local getter=typeof(CS.Torappu.AIRL.AIRLBattleLoader):GetMethod('get_plainTextConverter',flags)
local converter=getter:Invoke(nil,flags,nil,nil,nil)
local methods=typeof(CS.Torappu.DB.IConverter):GetMethods(flags)
local deserialize
for i=0,methods.Length-1 do
 local m=methods[i]
 if m.Name=='Deserialize' and m.IsGenericMethodDefinition and m:GetParameters().Length==1
  and m:GetParameters()[0].ParameterType.FullName=='Torappu.DB.ConverterInput' then deserialize=m end
end
assert(deserialize,'native IConverter.Deserialize missing')
local function decode(source,type)
 local method=deserialize:MakeGenericMethod(type)
 local args=CS.System.Array.CreateInstance(typeof(CS.System.Object),1)
 local input=CS.Torappu.DB.ConverterInput();input.text=source;args:SetValue(input,0)
 return method:Invoke(converter,flags,nil,args,nil)
end
local journalJson=workerJournalJson
local journalType=typeof(CS.Torappu.Battle.BattleLogger):GetNestedType('Journal',flags)
assert(journalType,'native Journal type missing')
local journal=CS.Newtonsoft.Json.JsonConvert.DeserializeObject(journalJson,journalType)
assert(journal and journal.squad and (workerPredefinedSquad or journal.squad.Count>0),'native Journal squad missing')
local slots=decode(advancedJson,typeof(CS.Torappu.AdvancedCharacterInst):MakeArrayType())
local level=CS.Torappu.Battle.LevelUtils.LoadLevel(workerLevelId)
assert(level and level.levelId==workerLevelId,'official level load failed')
local selectedOptionalRuneCount,appliedOptionalRuneCount=0,0
local selectedRuneInput=CS.Torappu.RuneTable.PackedRuneInput()
selectedRuneInput.runes=CS.System.Collections.Generic.List(CS.Torappu.RuneTable.PackedRuneData)()
local selectedCharms=CS.System.Collections.Generic.List(CS.System.String)()
local activityRuneSource
local function getMapped(map,key)
 if map and map:ContainsKey(key) then return map:get_Item(key) end
end
local tower,crisis
local modeContextJson=workerTowerJson or workerCrisisJson
local recalScore
if workerRecalRuneJson then
 assert(not modeContextJson and not workerRoguelikeJson,'multiple native mode contexts')
 local data=assert(CS.Torappu.CrisisV2DB.instance.instData.recalRuneData,'native RecalRune data missing')
 local stage
 local seasons=data.seasons:GetEnumerator()
 while seasons:MoveNext() do
  local entry=getMapped(seasons.Current.Value.stages,workerStageId)
  if entry then
   assert(not stage,'ambiguous native RecalRune stage')
   stage=entry
  end
 end
 assert(stage and stage.stageId==workerStageId and stage.levelId:lower()==workerLevelId:lower(),
  'native RecalRune stage identity differs')
 recalScore=0
 local ids,groups={},{}
 for i=0,journal.runeList.Count-1 do
  local id=journal.runeList[i]
  local rune=assert(getMapped(stage.runes,id),'unknown native RecalRune selection: '..id)
  local group=rune.exclusiveGroupId
  assert(not ids[id],'duplicate native RecalRune selection: '..id)
  ids[id]=true
  if group and group~='' then
   assert(not groups[group],'multiple native RecalRune selections in group: '..group)
   groups[group]=true
  end
  local packed=rune.packedRune
  assert(packed and packed.id==id and packed.runes and packed.runes.Count>0,
   'native RecalRune selection has no matching battle rules: '..id)
  selectedRuneInput.runes:Add(packed)
  recalScore=recalScore+rune.score
 end
 local runes=stage.runes:GetEnumerator()
 while runes:MoveNext() do
  local rune=runes.Current.Value
  local group=rune.exclusiveGroupId
  if rune.essential then
   if group and group~='' then
    assert(groups[group],'mandatory native RecalRune group missing: '..group)
   else
    assert(ids[rune.runeId],'mandatory native RecalRune selection missing: '..rune.runeId)
   end
  end
 end
 selectedOptionalRuneCount=journal.runeList.Count
 appliedOptionalRuneCount=selectedOptionalRuneCount
elseif modeContextJson then
 assert(not (workerTowerJson and workerCrisisJson) and not workerRoguelikeJson,'multiple native mode contexts')
 local json=CS.Newtonsoft.Json
 local context=assert(json.Linq.JObject.Parse(modeContextJson),'native mode input missing')
 local settings=json.JsonSerializerSettings()
 settings.MissingMemberHandling=json.MissingMemberHandling.Error
 settings.TypeNameHandling=json.TypeNameHandling.None
 local function field(name,kind)
  local value=assert(context:GetValue(name),'native mode input missing '..name)
  return assert(json.JsonConvert.DeserializeObject(value:ToString(json.Formatting.None),kind,settings),
   'native mode input did not deserialize: '..name)
 end
 if workerTowerJson then
  tower=field('legionInput',typeof(CS.Torappu.Battle.Legion.LegionInput))
  assert(tower.professionSkillPart and tower.trapInfos,'native Legion deck configuration is incomplete')
 else
  local stage=assert(context:GetValue('stage'),'native Crisis stage input missing')
  local stageId=assert(stage:GetValue('stageId')):ToString()
  local levelId=assert(stage:GetValue('levelId')):ToString()
  local mapId=stage:GetValue('mapId')
  assert(levelId:lower()==workerLevelId:lower() and (stageId==workerStageId or (mapId and mapId:ToString()==workerStageId)),
   'native Crisis stage identity differs')
  crisis=true
 end
 local packed=field('packedRunes',typeof(CS.Torappu.RuneTable.PackedRuneData):MakeArrayType())
 assert(packed.Length==(journal.runeList and journal.runeList.Count or 0),'native mode rune count differs from Journal')
 for i=0,packed.Length-1 do
  local rune=packed[i]
  assert(rune and rune.id==journal.runeList[i] and rune.runes and rune.runes.Count>0,
   'native mode rune differs from Journal at index '..i)
  selectedRuneInput.runes:Add(rune)
 end
 selectedOptionalRuneCount=packed.Length
 appliedOptionalRuneCount=packed.Length
end
local function isActivity(activity)
 return workerStageId:sub(1,#activity+1)==activity..'_'
  and workerLevelId:lower():sub(1,#activity+12)=='activities/'..activity..'/'
end
local function findActivityRune(key)
 if not workerSceneKey then return nil end
 local tables=CS.Torappu.ActivityDB.instance.instData
 if key:match('^tree_branch_') and isActivity('act17side') then
  local activity=getMapped(tables.activity.typeAct17sideData,'act17side')
  if activity and activity.battleNodeDataMap then
   local nodes=activity.battleNodeDataMap:GetEnumerator()
   while nodes:MoveNext() do
    if nodes.Current.Value.stageId==workerStageId then
     local branch=getMapped(activity.techTreeBranchDataMap,key)
     if branch then return branch.runeData,'act17side.techTreeBranchDataMap' end
     break
    end
   end
  end
 elseif key:match('^durcar_') and isActivity('act20side') then
  local car=tables.carData
  return getMapped(car and car.runeDataDict,key),'act20side.carData.runeDataDict'
 elseif key:match('^act25side_tech') and isActivity('act25side') then
  local activity=getMapped(tables.activity.typeAct25SideData,'act25side')
  local entry=getMapped(activity and activity.battlePerformanceData,key)
  if entry then return entry.runeData,'act25side.battlePerformanceData' end
 elseif key:match('^rune_act55side_') and isActivity('act55side') then
  return getMapped(tables.trapRuneDataDict,key),'act55side.trapRuneDataDict'
 end
end
if not modeContextJson and not workerRecalRuneJson and journal.runeList and journal.runeList.Count>0 then
 local selected=CS.System.Collections.Generic.List(typeof(CS.Torappu.LegacyInLevelRuneData))()
 if level.runes then for i=0,level.runes.Length-1 do selected:Add(level.runes[i]) end end
 for i=0,journal.runeList.Count-1 do
  local key=journal.runeList[i]
  local packed,source=findActivityRune(key)
  local charm=not packed and CS.Torappu.CharmDB.instance:GetCharmDataById(key)
  if packed then
   assert(packed.id==key,'activity rune ID differs from recorded selection: '..key)
   selectedRuneInput.runes:Add(packed)
   activityRuneSource=source
   appliedOptionalRuneCount=appliedOptionalRuneCount+1
  elseif charm then
   assert(charm.runeData~=nil,'native charm definition has no rune data')
   selectedRuneInput.runes:Add(charm.runeData)
   selectedCharms:Add(key)
   appliedOptionalRuneCount=appliedOptionalRuneCount+1
  else
   assert(level.optionalRunes and level.optionalRunes:ContainsKey(key),'selected rune has no verified native charm, activity or level definition: '..key)
   local values=level.optionalRunes:get_Item(key)
   assert(values~=nil and values.Count>0,'selected native optional rune has no definitions')
   for j=0,values.Count-1 do selected:Add(values[j]);appliedOptionalRuneCount=appliedOptionalRuneCount+1 end
  end
  selectedOptionalRuneCount=selectedOptionalRuneCount+1
 end
 level.runes=selected:ToArray()
end
assert(slots.Length==journal.squad.Count and level~=nil,'snapshot/journal count differs')
for i=0,slots.Length-1 do
 local slot=slots:GetValue(i)
 local inst=slot.inst
 local original=journal.squad[i]
 local query=CS.Torappu.CharQuery.FromSkinId(original.skinId)
 assert(not query:IsEmpty() and not query.isToken,'SkinDB cannot resolve original operator skin')
 local recordedTemplate=original.tmplId or ''
 local nativeTemplate=query.tmplId or ''
 local identityContext=' slot='..i..' skin='..original.skinId
 assert(recordedTemplate==nativeTemplate or (workerSceneKey and recordedTemplate==''),
  'native template identity differs:'..identityContext..' expected='..recordedTemplate..' actual='..nativeTemplate)
 -- Legacy journals can omit tmplId even though the exact skin resolves to a template.
 slot.tmplId=query.tmplId
 local data=assert(CS.Torappu.CharacterUtil.GetCharDataOrNull(query),'mapped native character missing:'..identityContext)
 assert(original.skillIndex>=-1,'snapshot skill index invalid:'..identityContext)
 if original.skillIndex>=0 then
  assert(data.skills~=nil,'native template skills unavailable:'..identityContext)
  local index=original.skillIndex
  local skill=original.skillId
  if index>=data.skills.Length or data.skills[index].skillId~=skill then
   assert(workerSceneKey and skill and skill~='','snapshot skill differs from native DB:'..identityContext)
   -- SkillId is the stable identity. Recover a moved slot only with a unique native match.
   local recovered=nil
   for k=0,data.skills.Length-1 do
    if data.skills[k].skillId==skill then
     assert(recovered==nil,'snapshot skill ID ambiguous in native template:'..identityContext..' skill='..skill)
     recovered=k
    end
   end
   assert(recovered~=nil,'snapshot skill absent from native template:'..identityContext..' skill='..skill)
   index=recovered
  end
  slot.skillIndex=index
 else assert(original.skillId==nil or original.skillId=='','skill-less snapshot has a skill ID:'..identityContext) end
 inst.characterKey=query.charId
 inst.playerInstId=original.charInstId
 slot.inst=inst
 slots:SetValue(slot,i)
 assert(slots[i].inst.playerInstId==journal.squad[i].charInstId,'player instance ID was not restored')
 assert(slots[i].inst.level>0 and (slots[i].skillIndex==-1 or slots[i].mainSkillLvl>0),'snapshot fields were dropped')
end
local side=CS.System.Enum.ToObject(typeof(CS.Torappu.PlayerSide),0)
local difficultyType=typeof(CS.Torappu.LevelData):GetNestedType('Difficulty',flags)
local difficulty=CS.System.Enum.ToObject(difficultyType,1)
local nativeStage,rogue,rogueMode,towerTraining
if workerRoguelikeJson then
 local rogueType=typeof(CS.Torappu.Battle.Roguelike.RoguelikeInput)
 local settings=CS.Newtonsoft.Json.JsonSerializerSettings()
 settings.MissingMemberHandling=CS.Newtonsoft.Json.MissingMemberHandling.Error
 settings.TypeNameHandling=CS.Newtonsoft.Json.TypeNameHandling.None
 rogue=assert(CS.Newtonsoft.Json.JsonConvert.DeserializeObject(workerRoguelikeJson,rogueType,settings),'native RoguelikeInput unavailable')
 assert(rogue.meta.topicId==workerRoguelikeTopic and rogue.hp==workerRoguelikeHp
  and rogue.maxHp==workerRoguelikeMaxHp and rogue.shield==workerRoguelikeShield
  and rogue.meta.seed==workerRoguelikeSeed,'native roguelike input fields lost')
 assert(rogue.outerBuffs and rogue.outerBuffs.Count==workerRoguelikeOuterCount
  and rogue.relicBuffs and rogue.relicBuffs.Count==workerRoguelikeRelicCount
  and rogue.extraBuffs and rogue.extraBuffs.Count==workerRoguelikeExtraCount,'native roguelike buffs lost')
 local detail=assert(getMapped(CS.Torappu.RoguelikeTopicDB.instance.instData.details,rogue.meta.topicId),
  'native roguelike topic missing')
 nativeStage=assert(getMapped(detail.stages,workerStageId),'native roguelike stage missing')
 assert(nativeStage.levelId:lower()==workerLevelId:lower(),'resolved roguelike level differs from native stage mapping')
 local rogueModeType=typeof(CS.Torappu.Battle.GameModeMeta):GetNestedType('GameModeType',flags)
 rogueMode=CS.System.Enum.Parse(rogueModeType,'ROGUELIKE')
elseif tower then
 local catalog=CS.Torappu.ClimbTowerDB.instance.instData
 local layer=assert(getMapped(catalog.levels,workerStageId),'recorded stage is absent from native ClimbTowerDB')
 assert(layer.id==workerStageId and layer.levelId:lower()==workerLevelId:lower(),
  'native ClimbTowerDB level differs from recorded level')
 local course=assert(getMapped(catalog.towers,layer.towerId),'native ClimbTowerDB tower is missing')
 towerTraining=course.towerType:ToString()=='TRAINING'
elseif not crisis and not workerRecalRuneJson then
 nativeStage=assert(getMapped(CS.Torappu.StageDB.instance.instData.stages,workerStageId),
  'recorded stage is absent from native StageDB')
 assert(nativeStage and nativeStage.levelId:lower()==workerLevelId:lower(),'native StageDB level differs from recorded level')
end
if nativeStage then difficulty=nativeStage.difficulty end
local team=CS.Torappu.Battle.BattleDataConverter.ConvertToBattlePlayerData(slots,level,difficulty,nil,false,side,true,false)
assert(team~=nil and team.characters~=nil,'native team conversion returned null')
local byJournalId, hiddenLevelCards = {}, {}
if workerPredefinedSquad then
 assert(towerTraining or (not rogue and nativeStage and nativeStage.stageId==workerStageId and nativeStage.isPredefined),
  'native stage has no fixed squad')
 assert(towerTraining or (not nativeStage.isHardPredefined and not nativeStage.isSkillSelectablePredefined),
  'unsupported fixed squad variant')
 assert(slots.Length==0 and journal.logs.Count==0,'unexpected player squad or command on fixed stage')
 local cards=level.predefines and level.predefines.characterCards
 assert(team.characters.Length==(cards and cards.Length or 0),'native fixed squad card count differs')
 for i=0,team.characters.Length-1 do
  assert(team.characters[i].id==cards[i].inst.characterKey and team.characters[i].level==cards[i].inst.level,
   'fixed squad differs from native LevelData')
 end
else
 -- The native converter may add hidden LevelData cards to a normal player team.
 -- A journal controls only its own recorded instance IDs, never these added cards.
 local expected={}
 for i=0,slots.Length-1 do
  local id=2147483648+journal.squad[i].charInstId
  assert(not expected[id],'duplicate journal character instance')
  expected[id]=true
 end
 local cards=level.predefines and level.predefines.characterCards
 if tostring(difficulty)=='FOUR_STAR' or tostring(difficulty)=='SIX_STAR' then
  -- Until hard-predefine selection is proven, preserve the strict team boundary.
  cards=nil
 end
 local used={}
 for i=0,team.characters.Length-1 do
  local unit=team.characters[i]
  if expected[unit.uniqueId] then
   assert(not byJournalId[unit.uniqueId],'duplicate native journal character')
   byJournalId[unit.uniqueId]=unit
  else
   local entry
   for k=0,(cards and cards.Length or 0)-1 do
    local card=cards[k]
    if not used[k] and card.hidden and card.inst.characterKey==unit.id
      and card.inst.level==unit.level and card.inst.phase==unit.evolvePhase
      and card.inst.potentialRank==unit.potentialRank then
     used[k]=true
     entry=card
     break
    end
   end
   assert(entry,'native team has an unmapped non-journal character: '..unit.id)
   hiddenLevelCards[#hiddenLevelCards+1]=unit.id
  end
 end
end
for i=0,slots.Length-1 do
 local id=2147483648+journal.squad[i].charInstId
 local unit=assert(byJournalId[id],'native team lost a journal character: '..slots[i].inst.characterKey)
 assert(unit.level==slots[i].inst.level,'native level differs from snapshot')
 assert(unit.evolvePhase==slots[i].inst.phase,'native phase differs from snapshot')
 assert(unit.potentialRank==slots[i].inst.potentialRank,'native potential differs from snapshot')
 assert(unit.favorBattlePhase==slots[i].inst.favorBattlePhase,'native favor differs from snapshot')
 assert(unit.id==slots[i].inst.characterKey,'native character identity differs')
 assert((unit.tmplId or '')==(slots[i].tmplId or ''),'native effective template differs: '..journal.squad[i].skinId)
 assert(unit.uniqueId==2147483648+journal.squad[i].charInstId,'native replay instance ID mapping differs')
 if slots[i].skillIndex>=0 then
  assert(unit.mainSkill~=nil and unit.mainSkill.isValid and unit.mainSkill.level==slots[i].mainSkillLvl,'native effective skill level differs')
  assert(unit.mainSkill.skillId==journal.squad[i].skillId,'native effective skill ID differs: '..journal.squad[i].skinId)
 else assert(unit.mainSkill==nil or not unit.mainSkill.isValid,'skill-less snapshot acquired a valid skill') end
end

local playerList=CS.System.Collections.Generic.List(CS.Torappu.Battle.BattlePlayerData)()
playerList:Add(team)
assert(playerList.Count==1)
local battleInOut=CS.Torappu.Battle.BattleInOut.instance
local input=battleInOut.input
local mode=CS.Torappu.Battle.GameModeMeta.DEFAULT
local modeName,modeClass,gameTag
mode.isDeterministic=true
mode.allowManualTick=true
input.battleId='owned-offline-worker'
input.levelData=level
input.playerDataList=playerList
input.isAutoBattle=true
input.autoBattleJournal=journal
input.difficulty=difficulty
if rogue then
 modeName,modeClass='ROGUELIKE','RoguelikeGameMode'
 input.roguelikeMeta=rogue.meta
 mode.modeType=rogueMode
 mode.extraData=rogue
elseif tower then
 modeName,modeClass,gameTag='LEGION','LegionGameMode','climbtower'
 local modeType=typeof(CS.Torappu.Battle.GameModeMeta):GetNestedType('GameModeType',flags)
 mode.modeType=CS.System.Enum.Parse(modeType,modeName)
 mode.extraData=tower
elseif workerRecalRuneJson then
 modeName,modeClass,gameTag='RECAL_RUNE','DefaultGameMode','crisis'
 local stageType=typeof(CS.Torappu.Battle.BattleStageMeta):GetNestedType('BusinessType',flags)
 local stageMeta=CS.Torappu.Battle.BattleStageMeta.DEFAULT
 stageMeta.type=CS.System.Enum.Parse(stageType,modeName)
 input.stageMeta=stageMeta
elseif crisis then
 modeName,modeClass,gameTag='CRISIS','DefaultGameMode','crisis'
else
 input.diffGroup=nativeStage.diffGroup
end
if gameTag then input.gameTagMeta=battleInOut:PrepareGameTag(gameTag) end
if selectedRuneInput.runes.Count>0 then
 input.runeInput=selectedRuneInput
end
if selectedCharms.Count>0 then
 local charmMeta=CS.Torappu.Battle.BattleCharmMeta()
 charmMeta.charmList=selectedCharms
 input.charmMeta=charmMeta
end
input.gameModeMeta=mode
battleInOut:SetInParams(input)
assert(battleInOut.hasInput,'owned battle input inactive')
local gradingOptions=assert(U.Resources.Load('dtnext-worker/grading-options'),'native GradingOptions missing')
assert(gradingOptions:GetType().FullName=='Torappu.Grading.GradingOptions')
local audioOptions=assert(U.Resources.Load('dtnext-worker/audio-options'))
assert(audioOptions:GetType().FullName=='Torappu.Audio.AudioOptions')
local avgPrefab=assert(U.Resources.Load('dtnext-worker/avg-controller'),'original AVG prefab alias missing')
assert(avgPrefab:GetType().FullName=='UnityEngine.GameObject' and avgPrefab.name=='AVGController','wrong original AVG prefab')
local scheduledStory=false
-- Story actions are scheduled by LevelData independently of how the squad was built.
-- Initialize the original host for ordinary player teams too, without skipping events.
for wi=0,level.waves.Length-1 do
 local fragments=level.waves[wi].fragments
 for fi=0,(fragments and fragments.Length or 0)-1 do
  local actions=fragments[fi].actions
  for ai=0,(actions and actions.Length or 0)-1 do
   if actions[ai].actionType:ToString()=='STORY' then scheduledStory=true end
  end
 end
end
-- Native battle managers can start AVG outside LevelData's scheduled STORY actions.
-- Own the parent as well as the prefab instance so batch teardown releases the singleton.
local avgHost=U.GameObject('AVG')
avgHost:SetActive(false)
do
 local avgType=typeof(CS.Torappu.AVG.AVG)
 local component=assert(avgHost:AddComponent(avgType))
 assert(avgType:GetField('_prefab',flags),'native AVG prefab field missing'):SetValue(component,avgPrefab)
end
local storyVideoReady=false
do
 local video=CS.Torappu.Video.VideoManager
 local plugins=U.Application.dataPath..'/Plugins/x86_64/'
 storyVideoReady=CS.System.IO.File.Exists(plugins..'cri_ware_unity.dll')
  and CS.System.IO.File.Exists(plugins..'cri_mana_vpx.dll')
 if storyVideoReady and video.instance==nil then
  U.GameObject('VideoManager'):AddComponent(typeof(video))
  assert(video.instance,'native story video service did not initialize'):OnInitSDK(true)
 end
end
avgHost:SetActive(true)
assert(avgHost.transform.childCount==1,'native AVG host did not instantiate its controller')
local avgObject=avgHost.transform:GetChild(0).gameObject
local avg=assert(avgObject:GetComponent(typeof(CS.Torappu.AVG.AVGController)),'instantiated AVGController missing')
assert(not avgObject.activeSelf,'official AVG OnInit did not hide its own root')
local nativeSceneId=CS.Torappu.Battle.LevelUtils.GetSceneName(level):lower()
local canonicalSceneKey='scenes/'..nativeSceneId..'/'..nativeSceneId:match('([^/]+)$')
local sceneKey=workerSceneKey or canonicalSceneKey
assert(sceneKey==canonicalSceneKey,'selected scene differs from official LevelUtils mapping')
local expectedSceneName=sceneKey:match('([^/]+)$')
local operation=assert(CS.Torappu.Resource.ResourceManager.LoadSceneAsync(sceneKey,U.SceneManagement.LoadSceneMode.Additive),'scene load operation missing')
local deadline=U.Time.realtimeSinceStartup+45
while not operation.isDone do
 assert(U.Time.realtimeSinceStartup<deadline,'native scene loading timed out: '..sceneKey)
 coroutine.yield('load-real-battle-scene')
end
local controllers=U.Resources.FindObjectsOfTypeAll(typeof(CS.Torappu.Battle.BattleController))
assert(controllers.Length==1,'expected one real BattleController, got '..controllers.Length)
local controller=controllers[0]
local rows={'battle-scene-object-probe-v1','scene='..controller.gameObject.scene.name,
 'controllerGameObject='..controller.gameObject.name,'isPlaying='..tostring(controller.isPlaying),
 'controllerState='..tostring(controller.state),'graphicsDevice='..tostring(U.SystemInfo.graphicsDeviceType)}
assert(controller.gameObject.scene.name==expectedSceneName,table.concat(rows,'\n'))
assert(controller.gameObject.activeInHierarchy and not controller.isPlaying,table.concat(rows,'\n'))
for _,row in ipairs({{'_map','Torappu.Battle.Map'},{'_factory','Torappu.Battle.BattleFactory'},{'_scheduler','Torappu.Battle.Scheduler'}}) do
 local field=assert(controller:GetType():GetField(row[1],flags))
 local value=assert(field:GetValue(controller),'missing real '..row[1])
 assert(value:GetType().FullName==row[2],'wrong type '..row[1])
 assert(value.gameObject.scene.name==controller.gameObject.scene.name,'cross-scene '..row[1])
 rows[#rows+1]=row[1]..'='..value.gameObject.name
end
local uiLoader
local uiLoaderType=typeof(CS.Torappu.Battle.UI.UILoader)
for _,type in ipairs({typeof(CS.Torappu.Battle.BattleLauncher),uiLoaderType}) do
 local objects=U.Resources.FindObjectsOfTypeAll(type)
 local found=0
 for i=0,objects.Length-1 do
  local object=objects[i]
  if object.gameObject.scene.name==expectedSceneName then
   found=found+1
   rows[#rows+1]=object:GetType().FullName..'.active='..tostring(object.gameObject.activeInHierarchy)
   assert(not object.gameObject.activeInHierarchy,'automatic launcher/UI unexpectedly active')
   if type==uiLoaderType then uiLoader=object end
  end
 end
 assert(found==1,'expected one disabled startup object')
end

local cached=typeof(CS.Torappu.Battle.BattleController):GetField('s_cachedModeMeta',flags):GetValue(nil)
assert(cached.isDeterministic and cached.allowManualTick,'initializer overwrote owned manual mode')
assert(CS.Torappu.Battle.BattleController.isDeterministic,'global deterministic mode not set')
if rogue then
 assert(cached.modeType:ToString()=='ROGUELIKE' and cached.extraData:GetType()==rogue:GetType(),
  'native roguelike game mode was not retained')
end
if gameTag then
 assert(battleInOut.input.gameTagMeta.gameTag==gameTag,'native battle tag was not retained')
 assert(cached.modeType:ToString()==(tower and 'LEGION' or 'DEFAULT'),'native game mode was not retained')
 if workerRecalRuneJson then
  assert(battleInOut.input.stageMeta.type:ToString()==modeName,'native RecalRune stage mode was not retained')
 end
 if tower then
  assert(cached.extraData and cached.extraData:GetType()==tower:GetType(),'native Legion input was not retained')
 end
end
local ds1ShellGrass=0
if workerStageId=='act56side_01' then
 -- The DS-1 shell grass registers a vendor camera depth pass absent in the Null player.
 assert(workerPresentationProfile=='minimal' and U.SystemInfo.graphicsDeviceType==U.Rendering.GraphicsDeviceType.Null)
 local effects=U.Resources.FindObjectsOfTypeAll(typeof(CS.Torappu.Rendering.SceneShellGrass))
 for i=0,effects.Length-1 do
  local effect=effects[i]
  if effect.gameObject.scene.name==expectedSceneName and effect.enabled then
   effect.enabled=false
   assert(not effect.enabled,'DS-1 shell grass still enabled')
   ds1ShellGrass=ds1ShellGrass+1
  end
 end
 assert(ds1ShellGrass==1,'expected one DS-1 shell grass effect')
 rows[#rows+1]='disabledShellGrass='..ds1ShellGrass
end
if tower then
 -- DynamicGlobalBuff.OnInit needs the Legion UI plugin during game load.
 uiLoader.gameObject:SetActive(true)
 local ui=assert(CS.Torappu.Battle.UI.UIController.instance,'native Legion UI did not initialize')
 assert(ui.plugin and ui.plugin:GetType().Name=='LegionUIPlugin','native Legion UI plugin is missing')
end
controller:LoadAutoReplayGame(playerList,level,level.mapData,journal,difficulty)
if modeClass then
 assert(controller.gameMode:GetType().Name==modeClass,'native battle mode did not initialize: '..modeName)
 rows[#rows+1]='nativeGameMode='..modeName
end
if workerSceneKey then
 -- FlyToPredefinedLocation calls the UI singleton even with Null graphics.
 if not tower then uiLoader.gameObject:SetActive(true) end
 local ui,voice,toast,enemy,autoPanel
 local uiStart=U.Time.realtimeSinceStartup
 local frames=0
 repeat
  coroutine.yield('init-native-replay-ui')
  frames=frames+1
  assert(not controller.isPlaying,'native UI started battle automatically')
  ui=CS.Torappu.Battle.UI.UIController.instance
  if ui~=nil then
   local uiType=ui:GetType()
   voice=assert(uiType:GetField('m_voicePlayer',flags),'native battle voice field missing'):GetValue(ui)
   toast=assert(uiType:GetField('_toastController',flags),'native toast controller field missing'):GetValue(ui)
   autoPanel=assert(uiType:GetMethod('get_autoBattlePanel',flags),'native auto battle panel getter missing'):Invoke(ui,flags,nil,nil,nil)
   if toast~=nil then
    enemy=assert(toast:GetType():GetField('_enemyPanel',flags),'native enemy toast field missing'):GetValue(toast)
   end
  end
  assert(U.Time.realtimeSinceStartup-uiStart<10,'native battle UI did not become ready')
 until frames>=15 and ui~=nil and voice~=nil and toast~=nil and enemy~=nil and autoPanel~=nil
 if not tower then
  -- These listeners joined after LoadAutoReplayGame sent the init events.
  ui:OnGameReset(controller)
  ui:OnGameInit(level.options)
  voice:OnGameReset(controller)
  voice:OnGameInit(level.options)
  voice:OnGameReady()
 end
 local controllerField=assert(enemy:GetType().BaseType:GetField('<controller>k__BackingField',flags))
 if controllerField:GetValue(enemy)==nil then toast:OnInit() end
 assert(controllerField:GetValue(enemy)==toast,'native enemy toast panel initialization failed')
 -- The offline worker exports the native result directly and cannot service the
 -- auto-deploy confirmation dialog. Finish the presentation panel only.
 -- Verify the engine's actual card position after the late UI listeners have
 -- been initialized. Never substitute a synthetic vector for a missing anchor.
 local card=controller:GetPredefinedLocationPosition(CS.Torappu.Battle.PredefinedLocation.CARD)
 local function finite(n)return type(n)=='number' and n==n and math.abs(n)<math.huge end
 assert(card~=nil and finite(card.x) and finite(card.y) and finite(card.z),
  'native predefined card position unavailable')
 assert(not controller.isPlaying,'native battle started during UI readiness')
 rows[#rows+1]='nativePredefinedCardPositionVerified=true'
 autoPanel:OnAutoReplayFinished()
 local panelState=assert(autoPanel:GetType():GetField('m_state',flags))
 assert(panelState:GetValue(autoPanel):ToString()=='FINISHED','native auto battle presentation did not finish')
 rows[#rows+1]='nativeBattleUIInitializedAfterReplayLoad=true'
end
local nativeRuneCount=0
local nativeRunes=controller.runeManager.runes:GetEnumerator()
while nativeRunes:MoveNext() do nativeRuneCount=nativeRuneCount+1 end
assert(selectedOptionalRuneCount==0 or nativeRuneCount>0,'selected optional runes were not activated natively')
assert(controller.gameMode.allowManualTick,'loaded mode does not permit manual tick')
rows[1]='native-replay-load-v1'
rows[#rows+1]='nativeAVGControllerInstantiated=true'
rows[#rows+1]='nativeStoryHost=true'
rows[#rows+1]='nativeScheduledStory='..tostring(scheduledStory)
rows[#rows+1]='nativeAVGRootHidden=true'
rows[#rows+1]='levelId='..level.levelId
rows[#rows+1]='mapWidth='..level.mapData.width
rows[#rows+1]='mapHeight='..level.mapData.height
rows[#rows+1]='nativePlayers='..playerList.Count
rows[#rows+1]='nativeCharacters='..team.characters.Length
rows[#rows+1]='loadAutoReplayReturned=true'
rows[#rows+1]='stateAfterLoad='..tostring(controller.state)
rows[#rows+1]='isPlayingAfterLoad='..tostring(controller.isPlaying)
local host=typeof(CS.Torappu.Battle.BattleController):GetField('m_externalPluginHost',flags):GetValue(controller)
assert(host:GetType():GetField('m_checker',flags):GetValue(host),'native tutorial checker not initialized')
assert(math.abs(U.Time.fixedDeltaTime-0.03333330154418945)<0.000000001,'official fixed step changed')
rows[#rows+1]='nativeTutorialCheckerInitialized=true'
local battleClock=CS.Torappu.Battle.BattleController
local countBefore=battleClock.fixedFrameCnt
local playBefore=battleClock.fixedPlayTime:AsFloat()
local importantAtStart=workerRng.capture(CS.Torappu.Battle.BattleController.randomImp)
local trivialAtStart=workerRng.capture(CS.Torappu.Battle.BattleController.randomTrivial)
local story={completed=0,skips=0,advances=0,seconds=0}
local function yieldBattleFrame(label)
 local before=battleClock.fixedFrameCnt
 local enabled=controller.enabled
 -- Legion still schedules FixedUpdate while its native mode permits ManualFrameTick.
 if tower then controller.enabled=false end
 coroutine.yield(label)
 if tower then controller.enabled=enabled end
 assert(battleClock.fixedFrameCnt==before,'automatic battle tick overlapped manual driver')
end
local function settleNativeStory()
 -- Some tutorial overlays allow combat to proceed; the native combat operations
 -- must satisfy their signals rather than this presentation driver faking them.
 if not avg.isRunning and not (scheduledStory and controller.isPaused and not controller.isFinished) then return end
 if avg.isRunning and avg.isRunningTutorial and not controller.isPaused then return end
 local began=U.Time.realtimeSinceStartup
 local activeId,lastProgress,nextInput
 while true do
  local running=avg.isRunning
  local paused=controller.isPaused and not controller.isFinished
  if activeId and (not running or avg.storyId~=activeId) then
   story.completed=story.completed+1
   activeId=nil
  end
  if not running and not paused then break end
  if running and avg.isRunningTutorial and not paused then break end
  local now=U.Time.realtimeSinceStartup
  assert(now-began<20 and story.seconds+now-began<60,
   'native story blocked: '..tostring(activeId or avg.storyId or '<waiting for AVG>'))
  if running then
   local id=avg.storyId or ''
   assert(not avg.isVideoOnly or storyVideoReady,'native story video requires the staged CRI plugins: '..id)
   if activeId~=id then
    activeId,lastProgress,nextInput=id,nil,now+0.10
   elseif now>=nextInput and not avg.isRunningTutorial then
    if avg.isSkippable and lastProgress~=avg.storyProgress then
     lastProgress=avg.storyProgress
     -- This is the same native entry used by the skip confirmation callback.
     local skip=assert(avg:GetType():GetMethod('SkipStory',flags),'native AVG skip entry unavailable')
     skip:Invoke(avg,flags,nil,nil,nil)
     story.skips=story.skips+1
    elseif not avg.isVideoOnly then
     -- Ordinary press advances dialogue but cannot satisfy a tutorial signal
     -- or select an arbitrary branch.
     avg:OnClickPress()
     story.advances=story.advances+1
    end
    nextInput=now+0.13
   end
  end
  yieldBattleFrame('native-story-presentation')
 end
 story.seconds=story.seconds+U.Time.realtimeSinceStartup-began
end
workerPresentation.apply()
controller:StartGame()
settleNativeStory()
assert(controller.isPlaying and not controller.isFinished,'native StartGame did not enter playing')
local function sameBase(first,last)
 if first.base.inext~=last.base.inext or first.base.inextp~=last.base.inextp then return false end
 for i=1,56 do if first.base.seed[i]~=last.base.seed[i] then return false end end
 return true
end
local function rngJson(state,checkpointBase)
 local quote=CS.Newtonsoft.Json.JsonConvert.SerializeObject
 local function part(value)
  local seeds={}
  for i=1,#value.seed do seeds[i]=string.format('%.0f',value.seed[i]) end
  return '{"inext":'..string.format('%.0f',value.inext)..',"inextp":'..string.format('%.0f',value.inextp)..',"seed":['..table.concat(seeds,',')..']}'
 end
 if checkpointBase and state.legacy then
  assert(sameBase(checkpointBase,state),'inherited random stream advanced before checkpoint')
  return '{"kind":'..quote(state.kind)..',"legacy":'..part(state.legacy)..'}'
 end
 return '{"kind":'..quote(state.kind)..',"base":'..part(state.base)..(state.legacy and ',"legacy":'..part(state.legacy) or '')..'}'
end
local tickAgent=workerTickFactory and workerTickFactory(controller,level,flags,workerTickLimits)
local ticks=0
local checkpointJson=''
local replayBefore=controller.replayController
local checkpointTick=workerObserveTick or workerPredictTick
local checkpointPending,checkpointRetry
local previousConsumed,rewindPrevious,rewindConsumed=0,nil,nil
if checkpointTick or workerRewindOperation then
 assert(countBefore==0 and math.abs(playBefore)<0.000001,'native battle did not start at tick zero')
 assert(replayBefore and controller.isAutoReplayOn,'native checkpoint requires active client replay')
 local replayType=replayBefore:GetType()
 checkpointPending=assert(replayType:GetField('m_pendingLogs',flags):GetValue(replayBefore))
 checkpointRetry=assert(replayType:GetField('m_readyLogs',flags):GetValue(replayBefore))
end
local function observeCheckpoint()
 assert(not controller.isFinished,'prediction checkpoint must precede natural finish')
 assert(checkpointRetry.Count==0,'native checkpoint has unresolved retry operations')
 if workerPredictTick then
  assert(checkpointPending.Count==0,'prediction prefix still has pending operations at checkpoint')
 end
 local sch=controller.scheduler
 local remaining=controller:GetLifePoint(controller.playerSide)
 local kills=sch.killedEnemiesCnt
 local leaks=sch.validMissedEnemiesCnt
 local dp=controller:GetCost(controller.playerSide)
 assert(type(remaining)=='number' and type(kills)=='number' and type(leaks)=='number' and type(dp)=='number',
  'native checkpoint counters unavailable')
 checkpointJson=',"checkpoint":{"tick":'..ticks..',"remainingLifePoint":'..remaining..',"killedEnemies":'..kills
  ..',"missedEnemies":'..leaks..',"deploymentPoints":'..dp
  ..',"operationsThroughTick":'..(journal.logs.Count-checkpointPending.Count)
  ..',"rngStates":{"important":'..rngJson(workerRng.capture(CS.Torappu.Battle.BattleController.randomImp),importantAtStart)
  ..',"trivial":'..rngJson(workerRng.capture(CS.Torappu.Battle.BattleController.randomTrivial),trivialAtStart)..'}}'
end
if checkpointTick==0 then observeCheckpoint() end
local isObservation=workerObserveTick~=nil or workerRewindOperation~=nil
local firstUnsyncedTick,firstBelowSavedHpTick,replaySavedHp
if workerNativeAutoDeploy then
 assert(controller.isAutoReplayOn,'native auto-deploy did not start')
 replaySavedHp=assert(controller.replayController,'native auto-deploy controller missing').savedRemainingLifePoint
 assert(type(replaySavedHp)=='number' and replaySavedHp>=0,'native saved life point unavailable')
end
while not (isObservation and checkpointJson~='') do
 if not controller.isPlaying then
  assert(controller.isFinished,'native battle left playing without finish')
  break
 end
 if ticks>=workerMaxTicks then
  local elapsed=battleClock.fixedPlayTime:AsFloat()-playBefore
  error(string.format('native battle exceeded explicit tick budget\nreplay-tick-budget-v1 ticks=%d elapsed=%.6f',ticks,elapsed))
 end
 if tickAgent then tickAgent.step(ticks) end
 controller:ManualFrameTick(nil,false)
 ticks=ticks+1
 if tickAgent then tickAgent.receipt(ticks) end
 assert(battleClock.fixedFrameCnt==countBefore+ticks,'native manual frame count differs')
 settleNativeStory()
 if workerNativeAutoDeploy then
  if not firstUnsyncedTick and controller:IsAutoBattleUnsync() then firstUnsyncedTick=ticks end
  if not firstBelowSavedHpTick and controller:GetLifePoint(controller.playerSide)<replaySavedHp then firstBelowSavedHpTick=ticks end
 end
 if checkpointTick and ticks<=checkpointTick then
  assert(not controller:IsAutoBattleUnsync(),'native replay prefix desynchronized before checkpoint')
  if ticks==checkpointTick then observeCheckpoint() end
 end
 if workerRewindOperation then
  assert(not controller:IsAutoBattleUnsync(),'native replay desynchronized before requested operation')
  local consumed=journal.logs.Count-checkpointPending.Count
  if consumed>=workerRewindOperation then
   observeCheckpoint()
   rewindPrevious,rewindConsumed=previousConsumed,consumed
  end
  previousConsumed=consumed
 end
 if isObservation and checkpointJson~='' then break end
 if ticks%workerBatchTicks==0 then
  workerPresentation.apply()
  yieldBattleFrame('native-battle-frame-'..ticks)
  settleNativeStory()
 end
end
if isObservation then
 assert(checkpointJson~='','native battle finished before checkpoint')
 local rewindJson=''
 if workerRewindOperation then
  rewindJson=',"operationBoundary":{"requested":'..workerRewindOperation..',"from":'..(rewindPrevious+1)
   ..',"through":'..rewindConsumed..'}'
 end
 local observed='{"schemaVersion":1,"source":"native-il2cpp","stageId":'
  ..CS.Newtonsoft.Json.JsonConvert.SerializeObject(workerStageId)..',"levelId":'
  ..CS.Newtonsoft.Json.JsonConvert.SerializeObject(workerLevelId)..checkpointJson..rewindJson..'}'
 local out=assert(io.open(workerResultPath..'.partial','wb'))
 assert(out:write(observed));assert(out:close())
 assert(os.rename(workerResultPath..'.partial',workerResultPath))
 assert(U.SystemInfo.graphicsDeviceType==U.Rendering.GraphicsDeviceType.Null,'graphics became active')
 assert((CS.Torappu.PlayerData.instance.accessToken or '')=='','owned worker unexpectedly has an access token')
 return 'native-replay-checkpoint-v1\ntick='..ticks..(modeName and '\nnativeGameMode='..modeName or '')
end
assert(ticks>3,'native battle finished without real simulation')
assert(not checkpointTick or checkpointJson~='','native battle finished before checkpoint')
local playAfter=battleClock.fixedPlayTime:AsFloat()
assert(math.abs(playAfter-playBefore-ticks*U.Time.fixedDeltaTime)<0.001,'native fixed time differs from tick count')
local replay=assert(controller.replayController,'native replay controller disappeared')
local pending=replay:GetType():GetField('m_pendingLogs',flags):GetValue(replay)
local retry=replay:GetType():GetField('m_readyLogs',flags):GetValue(replay)
assert(pending~=nil and retry~=nil,'native journal queues unavailable')
local pendingDue=0
if workerNativeAutoDeploy or pending.Count~=0 or retry.Count~=0 then
 local it=pending:GetEnumerator()
 while it:MoveNext() do
  if it.Current.timestamp<=playAfter+U.Time.fixedDeltaTime/2 then pendingDue=pendingDue+1 end
 end
end
if not workerNativeAutoDeploy and (pending.Count~=0 or retry.Count~=0) then
 -- Strict replay requires that the original journal was fully reproduced.
 local message={string.format('native replay finished with unconsumed or failed commands: pending=%d, retry=%d',pending.Count,retry.Count)}
 message[#message+1]=string.format('replay-queue-v1 ticks=%d finish=%.6f pending=%d due=%d retry=%d',
  ticks,playAfter,pending.Count,pendingDue,retry.Count)
 local function describe(label,queue)
  local entries=queue:GetEnumerator()
  if not entries:MoveNext() then return end
  local entry=entries.Current
  message[#message+1]=string.format('%s[1] t=%.6f op=%s uid=%s char=%s pos=(%d,%d)',label,
   entry.timestamp,tostring(entry.op),tostring(entry.signiture.uniqueId),(entry.signiture.charId or ''):sub(1,128),
   entry.pos.row,entry.pos.col)
 end
 describe('pending',pending)
 describe('retry',retry)
 error(table.concat(message,'\n'),0)
end
-- capture only reads the existing wrapper/seed arrays. No preview, advance,
-- reseed, constructor, or RNG mutation is called by the worker.
local importantState=workerRng.capture(CS.Torappu.Battle.BattleController.randomImp)
local trivialState=workerRng.capture(CS.Torappu.Battle.BattleController.randomTrivial)
local importantBaseUnchanged=sameBase(importantAtStart,importantState)
local trivialBaseUnchanged=sameBase(trivialAtStart,trivialState)
assert(importantBaseUnchanged and trivialBaseUnchanged,'unexpected use of inherited System.Random state')
local access=CS.Torappu.PlayerData.instance.accessToken
assert(access==nil or access=='','owned worker unexpectedly has an access token')
local stats=controller.logger:AchieveStats(controller)
assert(stats~=nil,'native AchieveStats returned nil')
local settings=typeof(CS.Torappu.PlayerDataRequestHandler):GetField('SERIALIZE_SETTINGS',flags):GetValue(nil)
assert(settings,'native protocol serializer settings missing')
local json=CS.Newtonsoft.Json.JsonConvert.SerializeObject(stats,CS.Newtonsoft.Json.Formatting.None,settings)
assert(type(json)=='string' and #json>100 and #json<2*1024*1024,'native stats output size invalid')
local finalJournal=controller.logger:AchieveJournal(controller)
local outcome=finalJournal.metadata
local outcomeJson=CS.Newtonsoft.Json.JsonConvert.SerializeObject(outcome,CS.Newtonsoft.Json.Formatting.None,settings)
local function number(value)return CS.Newtonsoft.Json.JsonConvert.SerializeObject(value)end
local quote=CS.Newtonsoft.Json.JsonConvert.SerializeObject
local function dbNamesJson(names)
 local values={}
 for i=1,#names do values[i]=quote(names[i]) end
 return '['..table.concat(values,',')..']'
end
local dbProfileJson='{"name":'..quote(workerDbProfile)..',"configuredCount":'..configuredDbCount..',"retainedCount":'..#retainedDbTypes..',"omittedCount":'..#omittedDbTypes..',"retainedTypes":'..dbNamesJson(retainedDbTypes)..',"omittedTypes":'..dbNamesJson(omittedDbTypes)..',"loader":'..quote(dbLoad.loader)..',"parallelFlatBuffers":'..dbLoad.flatBuffers..',"loadSeconds":'..number(dbLoad.seconds)..'}'
local rngStates='{"important":'..rngJson(importantState)..',"trivial":'..rngJson(trivialState)..'}'
local rngAtStart='{"important":'..rngJson(importantAtStart)..',"trivial":'..rngJson(trivialAtStart)..'}'
local presentationJson=workerPresentation.report()
presentationJson=presentationJson:sub(1,-2)..',"selectedOptionalRuneCount":'..selectedOptionalRuneCount..',"appliedOptionalRuneCount":'..appliedOptionalRuneCount..',"nativeRuneCount":'..nativeRuneCount
if recalScore then presentationJson=presentationJson..',"recalRuneScore":'..recalScore end
presentationJson=presentationJson..'}'
local squadSourceJson=''
if workerPredefinedSquad then
 local function nativeIds(entries)
  local ids={}
  for i=0,(entries and entries.Length or 0)-1 do
   ids[#ids+1]=entries[i].inst.characterKey
  end
  return dbNamesJson(ids)
 end
 local preset=level.predefines
 squadSourceJson=',"predefinedSquad":{"stageId":'..quote(workerStageId)..',"levelId":'..quote(level.levelId)
  ..',"playerSlots":'..slots.Length..',"operatorCards":'..nativeIds(preset and preset.characterCards)
  ..',"preplacedOperators":'..nativeIds(preset and preset.characterInsts)..'}'
elseif #hiddenLevelCards>0 then
 squadSourceJson=',"hiddenLevelCards":'..dbNamesJson(hiddenLevelCards)
end
local autoDeployJson=''
if workerNativeAutoDeploy then
 autoDeployJson=',"nativeAutoDeploy":{"savedRemainingLifePoint":'..replaySavedHp
  ..',"firstUnsyncedTick":'..(firstUnsyncedTick or 'null')..',"firstBelowSavedHpTick":'..(firstBelowSavedHpTick or 'null')
  ..',"pendingDueLogs":'..pendingDue..'}'
end
local storyJson='{"completed":'..story.completed..',"nativeSkips":'..story.skips..',"nativePresses":'..story.advances..'}'
local resultJson='{"schemaVersion":1,"source":"native-il2cpp","completed":true,"stageId":'..quote(workerStageId)..',"levelId":'..quote(workerLevelId)..',"completeTime":'..number(outcome.standardPlayTime)..',"battleRank":'..number(controller.battleRank)..',"completeProgress":'..number(controller.completeProgress)..',"maxLifePoint":'..controller.maxLifePoint..',"stats":'..json..',"outcome":'..outcomeJson..',"rngStates":'..rngStates..',"rngStatesAtStart":'..rngAtStart..',"diagnostics":{"nativeTicks":'..ticks..',"pendingLogs":'..pending.Count..',"retryLogs":'..retry.Count..',"nullGraphics":true,"manualOnly":true,"emptySession":true,"fixedDeltaTime":'..number(U.Time.fixedDeltaTime)..',"importantBaseUnchanged":'..tostring(importantBaseUnchanged)..',"trivialBaseUnchanged":'..tostring(trivialBaseUnchanged)..',"dbProfile":'..dbProfileJson..',"presentationProfile":'..presentationJson..',"story":'..storyJson..squadSourceJson..'}'..autoDeployJson..checkpointJson..'}'
if workerCaptureJournal then
 local logs=CS.Newtonsoft.Json.JsonConvert.SerializeObject(finalJournal.logs,CS.Newtonsoft.Json.Formatting.None,settings)
 resultJson=resultJson:sub(1,-2)..',"recordedLogs":'..logs..(tickAgent and ',"tickPolicy":'..tickAgent.report() or '')..'}'
end
local out=assert(io.open(workerResultPath..'.partial','wb'))
assert(out:write(resultJson));assert(out:close())
assert(os.rename(workerResultPath..'.partial',workerResultPath))
assert(U.SystemInfo.graphicsDeviceType==U.Rendering.GraphicsDeviceType.Null,'graphics became active')
rows[1]='native-replay-stats-v1'
rows[#rows+1]='nativeManualTicks='..ticks
rows[#rows+1]='fixedPlayTime='..playAfter
rows[#rows+1]='nativeState='..tostring(controller.state)
rows[#rows+1]='nativeGameResult='..tostring(controller.gameResult)
rows[#rows+1]='activityRuneSource='..(activityRuneSource or '')
rows[#rows+1]='pendingLogs='..pending.Count
rows[#rows+1]='retryLogs='..retry.Count
rows[#rows+1]='nativeStatsBytes='..#json
rows[#rows+1]='battleStatsProduced=true'
if workerReplayBatch then
 return table.concat(rows,'\n'),controller.gameObject.scene.name,avgHost
end
return table.concat(rows,'\n')
