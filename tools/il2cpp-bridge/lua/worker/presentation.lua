-- Owned offline worker only. Keep skeleton timing, event callbacks and bones.
-- This profile reduces presentation work; it does not replace unit animators.
local M={}
local Unity=CS.UnityEngine
local active='full'
local audioField,audioDelegate
local audioRequests=0
local function audioPreloadsDisabled(config)
 return not config.preloadAudioFromBuff and not config.preloadAudioFromEffect
  and not config.preloadAudioFromEnvManager and not config.enablePreloadSpineAudioEvent
end
function M.configure(profile)
 assert(profile=='full' or profile=='minimal','unknown presentation profile')
 active=profile
 assert(Unity.Application.isBatchMode and Unity.Application.productName=='DTWorker_','not owned worker')
 assert(Unity.SystemInfo.graphicsDeviceType==Unity.Rendering.GraphicsDeviceType.Null,'graphics active')
 local config=CS.Torappu.Config.DynamicConfig.instance
 local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
 -- Native BGM, SFX, voice and explicit preloads all resolve through this audio-only API.
 -- Its EMPTY value skips the clip request while leaving the game's event dispatch intact.
 if not audioDelegate then
  local manager=CS.Torappu.Audio.Engine.AudioAssetManager
  audioField=assert(typeof(manager):GetField('__Hotfix0_LoadAsset',flags),'native audio load delegate missing')
  assert(audioField.IsStatic and audioField:GetValue(nil)==nil,'native audio load delegate already in use')
  local empty=CS.Torappu.Audio.Engine.AudioAsset.EMPTY
  assert(empty.isEmpty,'native empty audio asset unavailable')
  xlua.hotfix(manager,'LoadAsset',function()
   audioRequests=audioRequests+1
   return empty
  end)
  audioDelegate=assert(audioField:GetValue(nil),'native audio load delegate was not installed')
 end
 local field=assert(config:GetType():GetField('m_config',flags),'native config field missing')
 local value=assert(field:GetValue(config),'native config value missing')
 for _,key in ipairs({'preloadAudioFromBuff','preloadAudioFromEffect','preloadAudioFromEnvManager','enablePreloadSpineAudioEvent'}) do
  local member=assert(value:GetType():GetField(key,flags),'native audio preload field missing: '..key)
  assert(member.FieldType.FullName=='System.Boolean','native preload field is not Boolean')
  member:SetValue(value,false)
 end
 field:SetValue(config,value)
 assert(audioPreloadsDisabled(config),'native audio preloads still enabled')
 if active=='full' then return end
 CS.Spine.SkeletonBinary.useLazyLoad=true
 assert(CS.Spine.SkeletonBinary.useLazyLoad,'native lazy animation flag not applied')
end
function M.beginBattle()
 assert(audioDelegate and CS.System.Object.ReferenceEquals(audioDelegate,audioField:GetValue(nil)),
  'native audio load delegate changed before battle')
 audioRequests=0
end
function M.apply()
 if active=='full' then return end
 local objects=Unity.Resources.FindObjectsOfTypeAll(typeof(CS.Spine.Unity.SkeletonAnimation))
 for i=0,objects.Length-1 do
  local skeleton=objects[i]
  skeleton.UpdateMode=CS.Spine.Unity.UpdateMode.EverythingExceptMesh
  skeleton.updateWhenInvisible=CS.Spine.Unity.UpdateMode.EverythingExceptMesh
 end
end
function M.report()
 assert(CS.System.Object.ReferenceEquals(audioDelegate,audioField:GetValue(nil)),'native audio load delegate changed')
 assert(audioPreloadsDisabled(CS.Torappu.Config.DynamicConfig.instance),'native preload configuration changed')
 local clips=Unity.Resources.FindObjectsOfTypeAll(typeof(Unity.AudioClip))
 local loaded,examples=0,{}
 local quote=CS.Newtonsoft.Json.JsonConvert.SerializeObject
 for i=0,clips.Length-1 do
  assert(clips[i].loadState~=nil,'native audio load state unavailable')
  if clips[i].loadState==Unity.AudioDataLoadState.Loaded then loaded=loaded+1 end
  if i<8 then examples[#examples+1]=quote(clips[i].name:sub(1,128)..':'..tostring(clips[i].loadState)) end
 end
 local report='{"name":'..quote(active)..',"audioAssetLoadingDisabled":true,"audioAssetRequestsSkipped":'..audioRequests
  ..',"audioPreloadDisabled":true,"audioClipObjects":'..clips.Length..',"loadedAudioClipObjects":'..loaded
  ..',"audioClipExamples":['..table.concat(examples,',')..']'
 if active=='full' then return report..'}' end
 M.apply()
 assert(CS.Spine.SkeletonBinary.useLazyLoad,'native lazy animation flag changed')
 local objects=Unity.Resources.FindObjectsOfTypeAll(typeof(CS.Spine.Unity.SkeletonAnimation))
 for i=0,objects.Length-1 do
  assert(objects[i].UpdateMode==CS.Spine.Unity.UpdateMode.EverythingExceptMesh,'native mesh updates still enabled')
 end
 return report..',"lazyAnimation":true,"meshUpdatesDisabled":true,"animationEventsRetained":true,"skeletonObjects":'
  ..objects.Length..',"skeletonsWithoutMesh":'..objects.Length..'}'
end
return M
