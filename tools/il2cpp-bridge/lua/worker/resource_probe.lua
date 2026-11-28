-- Local resource readiness only. No DB, official Lua entry, SDK or GameFlow.
-- Run with run-probe.py --script after staging with --local-resources.
local U=CS.UnityEngine
assert(U.Application.isBatchMode,'not batch mode')
assert(U.Application.productName=='DTWorker_','product isolation failed')
local path=U.Application.persistentDataPath:gsub('\\','/')
assert(path:match('/DTNextLab_/DTWorker_/?$'),'persistent path isolation failed')
assert(U.SystemInfo.graphicsDeviceType==U.Rendering.GraphicsDeviceType.Null,'graphics active')
local options={
 {'resource','Torappu.Resource.ResourceOptions'},
 {'db','Torappu.DB.DBOptions'},
 {'lua','Torappu.Lua.LuaOptions'},
}
for _,entry in ipairs(options) do
 local value=U.Resources.Load('dtnext-worker/'..entry[1]..'-options')
 assert(value~=nil and value:GetType().FullName==entry[2],'missing or mistyped local '..entry[1]..' options')
end
CS.Torappu.Resource.ResourceManagerEntry.SetImplementation()
CS.Torappu.Resource.ResourceManager.InitIfNot()
local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
local function field(object,name)
 local f=assert(object:GetType():GetField(name,flags),'missing field '..name)
 return f:GetValue(object)
end
local manager=typeof(CS.Torappu.Resource.ResourceManager):GetField('s_instance',flags):GetValue(nil)
assert(manager~=nil and manager:GetType().FullName=='Torappu.Resource.AB.ABResourceManager','wrong resource implementation')
-- InitIfNot catches internal errors; a normal return is insufficient.
assert(manager.inited,'ABResourceManager did not initialize')
-- Interface wrappers do not expose resManifest; read the actual backing field.
local manifest=assert(field(manager,'<resManifest>k__BackingField'),'manifest is null')
local bundles=assert(field(manifest,'bundles'),'bundle list is null')
local assets=assert(field(manifest,'assetToBundleList'),'asset list is null')
local map=assert(field(manager,'m_assetNameToBundleInfoMap'),'asset map is null')
assert(bundles.Count>0 and assets.Count>0,'manifest is empty')
assert(map.Count==assets.Count,'asset map does not cover the manifest')
assert(field(manager,'isStreamingManifest')==true,'manifest was not loaded from staged streaming assets')
local firstFrame=U.Time.frameCount
repeat coroutine.yield('resource-manifest-retained') until U.Time.frameCount>firstFrame
assert(manager.inited and field(manager,'<resManifest>k__BackingField')~=nil,'resource state lost across frames')
return 'local-resource-probe-v1','resourceManagerInited=true','manifestLoaded=true',
 'bundleCount='..bundles.Count,'assetCount='..assets.Count,'assetMapCount='..map.Count,
 'dbInitialized=false','officialLuaInitialized=false','battleStatsProduced=false'
