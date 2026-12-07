-- Session-only thumbnails. Never capture the desktop or write to disk.
local B=DTNEXT_BATTLE
local P={}
local LIMIT_WIDTH,LIMIT_HEIGHT,MAX_PIXELS=480,270,16777216
function P.destroy(texture)
  if not texture then return end
  pcall(function() texture:Release() end)
  pcall(function() CS.UnityEngine.Object.Destroy(texture) end)
end
function P.valid(texture)
  if not texture then return false end
  local ok,valid=pcall(function() return texture:IsCreated() end)
  return ok and valid==true
end
local function restore(request)
  if not request.hidden then return end
  request.hidden=false
  pcall(function()
    if B.alive(request.canvas) and request.canvas.enabled==false then request.canvas.enabled=true end
  end)
end
local function take()
  local U=CS.UnityEngine
  local width,height=B.number(U.Screen.width),B.number(U.Screen.height)
  assert(width and height and width>=16 and height>=16 and width*height<=MAX_PIXELS,'unsupported screen size')
  local r=math.min(1,LIMIT_WIDTH/width,LIMIT_HEIGHT/height)
  local w,h=math.max(1,math.floor(width*r)),math.max(1,math.floor(height*r))
  local previous=U.RenderTexture.active
  local full,small
  local ok,err=pcall(function()
    local format=U.RenderTextureFormat.ARGB32
    full=assert(U.RenderTexture.GetTemporary(width,height,0,format))
    small=U.RenderTexture(w,h,0,format)
    small.filterMode=U.FilterMode.Bilinear
    assert(small:Create(),'thumbnail allocation failed')
    U.ScreenCapture.CaptureScreenshotIntoRenderTexture(full)
    U.Graphics.Blit(full,small)
  end)
  pcall(function() U.RenderTexture.active=previous end)
  if full then pcall(U.RenderTexture.ReleaseTemporary,full) end
  if not ok then P.destroy(small); error(err,0) end
  return small,w,h
end
function P.cancel(request,reason)
  if not request or request.done then return end
  request.done=true
  restore(request)
  if request.handle and B.alive(request.ui) then
    pcall(function() request.ui:StopCoroutine(request.handle) end)
  end
  request.point.previewStatus=reason or 'unavailable'
end
function P.start(request)
  local point=request.point
  point.previewStatus='pending'
  local function finish()
    local ok,texture,w,h=pcall(function()
      assert(request.stillValid(),'the recorded frame is no longer paused')
      if request.hidden then
        assert(B.alive(request.canvas) and request.canvas.enabled==false,'overlay changed during capture')
      end
      return take()
    end)
    restore(request)
    request.done=true
    if ok then
      point.texture,point.previewWidth,point.previewHeight=texture,w,h
      point.previewStatus='ready'
    else
      point.previewStatus='unavailable'
    end
  end
  -- xLua implements IEnumerator through Current / MoveNext. Wait one complete
  -- frame with our overlay hidden before reading Unity's composed game view.
  local step=0
  local iterator={MoveNext=function(self)
    if request.done then return false end
    step=step+1
    if step==1 then self.Current=nil; return true end
    if step==2 then
      local ok,wait=pcall(function() return CS.UnityEngine.WaitForEndOfFrame() end)
      if not ok or not wait then
        request.done=true; point.previewStatus='unavailable'; return false
      end
      local ready=pcall(function()
        assert(request.stillValid(),'frame changed before capture')
        if B.alive(request.canvas) and request.canvas.enabled==true then
          request.hidden=true; request.canvas.enabled=false
        end
      end)
      if not ready then
        restore(request); request.done=true; point.previewStatus='unavailable'; return false
      end
      self.Current=wait; return true
    end
    self.Current=nil
    finish()
    return false
  end,Reset=function(self) step=0; self.Current=nil end}
  local ok=pcall(function()
    request.handle=assert(request.ui:StartCoroutine(iterator))
  end)
  if not ok then P.cancel(request) end
end
DTNEXT_BATTLE_FRAME_PREVIEW=P
return P
