-- Owned offline worker only. Keep skeleton timing, event callbacks and bones.
-- This profile reduces presentation work; it does not replace unit animators.
local M={}
local Unity=CS.UnityEngine
local active='full'
function M.configure(profile)
 assert(profile=='full' or profile=='minimal','unknown presentation profile')
 active=profile
 if active=='full' then return end
 assert(Unity.Application.isBatchMode and Unity.Application.productName=='DTWorker_','not owned worker')
 assert(Unity.SystemInfo.graphicsDeviceType==Unity.Rendering.GraphicsDeviceType.Null,'graphics active')
 local config=CS.Torappu.Config.DynamicConfig.instance
 local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
 local field=assert(config:GetType():GetField('m_config',flags),'native config field missing')
 local value=assert(field:GetValue(config),'native config value missing')
 for _,key in ipairs({'preloadAudioFromBuff','preloadAudioFromEffect','preloadAudioFromEnvManager','enablePreloadSpineAudioEvent'}) do
  local member=assert(value:GetType():GetField(key,flags),'native audio preload field missing: '..key)
  assert(member.FieldType.FullName=='System.Boolean','native preload field is not Boolean')
  member:SetValue(value,false)
 end
 field:SetValue(config,value)
 assert(not config.preloadAudioFromBuff and not config.preloadAudioFromEffect
  and not config.preloadAudioFromEnvManager and not config.enablePreloadSpineAudioEvent,'native audio preloads still enabled')
 CS.Spine.SkeletonBinary.useLazyLoad=true
 assert(CS.Spine.SkeletonBinary.useLazyLoad,'native lazy animation flag not applied')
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
 if active=='full' then return '{"name":"full"}' end
 M.apply()
 local config=CS.Torappu.Config.DynamicConfig.instance
 assert(not config.preloadAudioFromBuff and not config.preloadAudioFromEffect
  and not config.preloadAudioFromEnvManager and not config.enablePreloadSpineAudioEvent,'native preload configuration changed')
 assert(CS.Spine.SkeletonBinary.useLazyLoad,'native lazy animation flag changed')
 local objects=Unity.Resources.FindObjectsOfTypeAll(typeof(CS.Spine.Unity.SkeletonAnimation))
 local clips=Unity.Resources.FindObjectsOfTypeAll(typeof(Unity.AudioClip))
 local loaded,examples=0,{}
 local quote=CS.Newtonsoft.Json.JsonConvert.SerializeObject
 for i=0,clips.Length-1 do
  assert(clips[i].loadState~=nil,'native audio load state unavailable')
  if clips[i].loadState==Unity.AudioDataLoadState.Loaded then loaded=loaded+1 end
  if i<8 then examples[#examples+1]=quote(clips[i].name:sub(1,128)..':'..tostring(clips[i].loadState)) end
 end
 for i=0,objects.Length-1 do
  assert(objects[i].UpdateMode==CS.Spine.Unity.UpdateMode.EverythingExceptMesh,'native mesh updates still enabled')
 end
 return '{"name":"minimal","audioPreloadDisabled":true,"lazyAnimation":true,"meshUpdatesDisabled":true,"animationEventsRetained":true,"skeletonObjects":'
  ..objects.Length..',"skeletonsWithoutMesh":'..objects.Length..',"audioClipObjects":'..clips.Length
  ..',"loadedAudioClipObjects":'..loaded..',"audioClipExamples":['..table.concat(examples,',')..']}'
end
return M
