-- Read same-version local DB and ten original battle Lua modules, then verify
-- the native callback policy without changing DynamicConfig. No whole entry,
-- Feature module, SDK, GameFlow, BattleController, or replay execution.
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
assert(CS.Torappu.Config.DynamicConfig.instance:Load(),'dynamic config failed to load')
local enabled=CS.Torappu.Config.DynamicConfig.instance.enableBattleLua
assert(type(enabled)=='boolean','native battle Lua setting unavailable')
assert(CS.Torappu.DB.DBLoader.LoadTablesSync(true,false),'native synchronous DB loader failed')
local tables=dbOptions:GetType():GetField('tableAssets',flags):GetValue(dbOptions)
assert(tables~=nil and tables.Length>0,'configured DB list is empty')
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

-- A fresh worker environment must not contain UI/network model registrations.
assert(ModelMgr==nil and BattleMgr==nil,'unexpected prior model initialization')
local allowed={}
for _,name in ipairs({'GlobalConfig','Base/Utils/ClassAbout','Base/Model/ModelBase',
 'Base/Model/ModelMgr','Base/Battle/BattleMgr','Base/Battle/BattleActionBase',
 'Base/Battle/BattleAbilityBehaviourBase','Battle/BattleModule',
 'Battle/Actions/TestAction','Battle/AbilityBehaviours/TestAbilityBehaviour'}) do allowed[name]=true end
local converter=CS.Torappu.DB.ConverterFactory.Create(luaOptions.cryptType)
local loaded={}
local function officialLoader(name)
 assert(allowed[name],'unexpected battle Lua dependency: '..name)
 -- .M is required by the native loader even though the manifest key ends in
 -- .lua. Without .M, this build's Load does not yield the intended TextAsset.
 local asset=assert(CS.Torappu.Resource.ResourceManager.Load('GameData/[UC]Lua/'..name..'.lua.M'),
  'missing official Lua '..name)
 local stream=CS.System.IO.MemoryStream(asset.bytes,false)
 local ok,source=pcall(function()return converter:DeserializeBytes(stream)end)
 stream:Dispose()
 assert(ok,source)
 -- xLua marshals byte[] as a Lua binary string; Encoding.GetString is not
 -- needed and can select a stripped/incorrect convenience overload.
 assert(type(source)=='string' and #source>0,'invalid official Lua source: '..name)
 local fn,err=load(source,'@official:'..name,'t',_ENV)
 assert(fn,err)
 loaded[#loaded+1]=name
 return fn
end
-- Only native preload and the explicit signed-resource loader are needed.
package.searchers={package.searchers[1],officialLoader}
require 'GlobalConfig'
assert(type(GlobalConfig.CUR_FUNC_VER)=='string' and #GlobalConfig.CUR_FUNC_VER>0
 and GlobalConfig.CUR_FUNC_VER==CS.Torappu.VersionCompat.CUR_FUNC_VER,'official Lua version mismatch')
require 'Base/Utils/ClassAbout'
require 'Base/Model/ModelBase'
require 'Base/Model/ModelMgr'
require 'Base/Battle/BattleMgr'
assert(#ModelMgr.s_definedModel==1,'unexpected non-battle models')
ModelMgr.Init()
assert(#ModelMgr.s_models==1 and BattleMgr.me~=nil,'BattleMgr was not created')
require 'Battle/BattleModule'
assert(#loaded==10,'unexpected official module set')
assert(BattleMgr.me.m_actionNodeMap.test~=nil and BattleMgr.me.m_abClsMap.test~=nil,
 'original battle definitions missing')
local native=CS.Torappu.Lua.LuaBattleMgr.instance
local callback=native:GetType():GetField('m_luaCallback',flags)
local getter=native:GetType():GetMethod('get_isCallbackReady',flags)
local noArgs=CS.System.Array.CreateInstance(typeof(CS.System.Object),0)
local function nativeReady()
 -- This stripped build exposes the five-argument Invoke overload. Passing
 -- only (object,nil) can be misbound as a BindingFlags argument by xLua.
 return getter:Invoke(native,flags,nil,noArgs,nil)
end
assert(nativeReady()==enabled and (callback:GetValue(native)~=nil)==enabled,
 'native battle Lua binding disagrees with actual dynamic config')
local frame=U.Time.frameCount
repeat coroutine.yield('local-db-and-lua-policy-retained') until U.Time.frameCount>frame
assert(manager.inited and characters:ContainsKey(keys.Current),'DB state lost across frames')
assert(nativeReady()==enabled,'native Lua policy changed across frames')
ModelMgr.Dispose()
assert(callback:GetValue(native)==nil and nativeReady()==false,'native Lua callback was not detached')
return 'local-database-probe-v1','resourceManagerInited=true','dynamicConfigLoaded=true',
 'configuredTables='..tables.Length,'initializedTables='..ready,
 'bypassedTables='..table.concat(bypassed,','),'characterIds='..ids.Count,
 'luaFunctionalVersion='..GlobalConfig.CUR_FUNC_VER,'officialBattleModulesLoaded='..#loaded,
 'nativeBattleLuaEnabled='..tostring(enabled),'nativeBattleLuaCallbackReadyBeforeDispose='..tostring(enabled),
 'nativeCallbackDetached=true','wholeOfficialEntryExecuted=false','battleStatsProduced=false'
