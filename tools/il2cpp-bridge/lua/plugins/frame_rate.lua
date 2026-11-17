local B=DTNEXT_BATTLE
local M={name='frame-rate',enabled=false,options={targetFps=120,disableVSync=false}}
function M:configure(options) self.options=options; if self.enabled then self:update() end end
function M:enable()
  if self.enabled then return end
  self.originalFps=CS.UnityEngine.Application.targetFrameRate
  self.enabled=true; self.error=nil; self:update()
end
function M:update()
  if not self.enabled then return end
  local U=CS.UnityEngine
  if U.Application.targetFrameRate~=self.options.targetFps then U.Application.targetFrameRate=self.options.targetFps end
  self.appliedFps=self.options.targetFps
  if self.options.disableVSync then
    if self.originalVSync==nil then self.originalVSync=U.QualitySettings.vSyncCount end
    if U.QualitySettings.vSyncCount~=0 then U.QualitySettings.vSyncCount=0 end
  elseif self.originalVSync~=nil then
    if U.QualitySettings.vSyncCount==0 then U.QualitySettings.vSyncCount=self.originalVSync end
    self.originalVSync=nil
  end
end
function M:disable()
  if not self.enabled then return end
  local U=CS.UnityEngine
  if U.Application.targetFrameRate==self.appliedFps then U.Application.targetFrameRate=self.originalFps end
  if self.originalVSync~=nil and U.QualitySettings.vSyncCount==0 then U.QualitySettings.vSyncCount=self.originalVSync end
  self.enabled=false; self.originalVSync=nil; self.appliedFps=nil
end
return B.register(M)
