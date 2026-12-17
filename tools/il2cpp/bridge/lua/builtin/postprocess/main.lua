local B=DTNEXT_BATTLE
local M={name='postprocess',enabled=false,options={},owned={}}
local function restore(self)
  for bloom,entry in pairs(self.owned) do
    pcall(function()
      if entry.created then
        entry.settings:Remove(bloom); CS.UnityEngine.Object.Destroy(bloom)
      else
        for key,original in pairs(entry.original) do
          local p=bloom[key]
          if p.value==entry.applied[key] and p.overrideState then p.value=original.value; p.overrideState=original.override end
        end
      end
    end)
  end
  self.owned={}
end
function M:configure(options) self.options=options; if self.enabled then self:update() end end
function M:enable() self.enabled=true; self.error=nil end
function M:disable() self.enabled=false; restore(self) end
function M:update()
  if not self.enabled then return end
  local U=CS.UnityEngine
  local P=U.Rendering.PostProcessing
  local volume=B.find(P.PostProcessVolume); if not volume then return end
  local profile=volume.profile; if not profile then return end
  local settings=profile.settings; local bloom
  B.each(settings,64,function(s) if s:GetType()==typeof(P.HGMobileBloom) then bloom=s end end)
  local created=false
  if not bloom then bloom=U.ScriptableObject.CreateInstance(typeof(P.HGMobileBloom)); settings:Add(bloom); created=true end
  local entry=self.owned[bloom]
  if not entry then
    entry={created=created,settings=settings,original={},applied={}}; self.owned[bloom]=entry
    for _,key in ipairs({'intensity','threshold'}) do entry.original[key]={value=bloom[key].value,override=bloom[key].overrideState} end
  end
  for key,value in pairs({intensity=self.options.intensity,threshold=self.options.thresholdTenths/10}) do
    if bloom[key].value~=value or not bloom[key].overrideState then bloom[key]:Override(value) end
    entry.applied[key]=bloom[key].value
  end
end
return B.register(M)
