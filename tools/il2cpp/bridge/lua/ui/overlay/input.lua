function M:CancelPointer(down)
  M.drag=nil; M.pointerDown=down~=false
  if M.inline then M.inline:cancel(down) end
end
function M:SetVisible(value)
  if not value then self.inline:closeSettings(); return true end
  if self.visible then return true end
  return self.inline:requestSettings()
end
function M:Toggle() return M.inline:open('overlayToggle') end
function M:FitSettings(host)
  -- Clip in native canvas coordinates. A resized game window can shrink the
  -- pane, but cannot move its contents over the game's category selectors.
  local L=M.inline.layout
  local arr=L:arrange(host)
  if not arr then return false end
  local anchor=L:bounds(host,arr.root)
  local area=anchor and L:viewport(host,arr,anchor)
  if not area then return false end
  local a,b,c,d=area[1],area[2],area[3],area[4]
  local mgr=manager()
  local ui=mgr and mgr:Get('ui')
  local factor=math.max(.65,math.min(1,(tonumber(ui and ui.scalePercent) or 100)/100))
  local fit=math.min((c-a)/M.panelWidth,(d-b)/M.panelHeight)
  if fit*arr.pixelScale<.36 then return false end
  local k=math.max(fit*factor,math.min(.45/arr.pixelScale,fit))
  local w,h=M.panelWidth*k,M.panelHeight*k
  local x,y=a+(c-a-w)*.5,d-(d-b-h)*.5
  local geometry=string.format('%.3f:%.3f:%.3f:%.3f:%.3f:%.3f:%.6f:%.6f',
    x-anchor[1],y-anchor[4],anchor[3]-anchor[1],anchor[4]-anchor[2],host.rect.width,host.rect.height,k,arr.pixelScale)
  if M.embeddedBounds~=geometry or M.boundCamera~=arr.camera then
    if M.embeddedBounds then M:CancelPointer(M.pointerDown==true) end
    M.embeddedBounds=geometry;M.boundCamera=arr.camera
    L:position(M.root.transform,host,anchor,{x,y-h,x+w,y},k)
  end
  return true
end
function M:Pointer(sx,sy,down,cw,ch)
  local wasDown=M.pointerDown; M.pointerDown=down
  if not M.visible then
    local ok,err=pcall(function()
      if cw and ch and cw>0 and ch>0 then sx=sx*CS.UnityEngine.Screen.width/cw; sy=(ch-sy)*CS.UnityEngine.Screen.height/ch end
      M.inline:pointer(sx,sy,down)
    end)
    if not ok then M.inputError=tostring(err);M:CancelPointer(down) else M.inputError=nil end
    return
  end
  -- A hotkey and a click can arrive in the same queue drain. Never invoke
  -- an old page's action while the new controls have not been painted yet.
  if not M.inline:settingsLive() or M.paintedPage~=M.selected then M.drag=nil; return end
  local ok,err=pcall(function()
    if cw and ch and cw>0 and ch>0 then sx=sx*CS.UnityEngine.Screen.width/cw; sy=(ch-sy)*CS.UnityEngine.Screen.height/ch end
    local point=CS.UnityEngine.Vector2(sx,sy)
    local function hit(rect) return CS.UnityEngine.RectTransformUtility.RectangleContainsScreenPoint(rect,point,M.boundCamera) end
    local function hitControl(b)
      return (M.importOpen==true)==(b.modal==true) and (M.battleEdit~=nil)==(b.battleModal==true)
        and b.go.activeSelf and b.go.activeInHierarchy and hit(b.rect)
    end
    local drag=M.drag
    if down and not wasDown and not drag then
      local control
      for _,b in ipairs(M.controls) do
        if hitControl(b) then control=b; break end
      end
      if control and M.inline:inputReady() then M.drag={startX=sx,startY=sy,control=control} end
    elseif drag then
      local dx,dy=sx-drag.startX,sy-drag.startY
      if dx*dx+dy*dy>100 or not hitControl(drag.control) or not M.inline:inputReady() then
        M.drag=nil;return
      end
      if not down then
        M.drag=nil
        drag.control.callback()
      end
    end
  end)
  if not ok then M:CancelPointer(down); M.inputError=tostring(err)
  else M.inputError=nil end
end
-- Touch coordinates already use Unity's bottom-left screen origin. Do not apply
-- the Win32 client-area/DPI conversion used by native desktop Pointer calls.
local function finite(value,fallback)
  value=tonumber(value)
  if not value or value~=value or value==math.huge or value==-math.huge then return fallback end
  return value
end
function M:CancelTouch(wait)
  M.touchFinger=nil; M.touchWait=wait==true; M.touchWidth=nil; M.touchHeight=nil
  M:CancelPointer(false)
end
local function touch_phase(t,name,number)
  local kinds=CS.UnityEngine.TouchPhase
  return t.phase==(kinds and kinds[name] or number)
end
function M:PollTouch()
  if not TOUCH then return end
  local ok,errorText=pcall(function()
    local U=CS.UnityEngine
    if U.Application and U.Application.isFocused==false then M:CancelTouch(true); return end
    local count=math.max(0,math.min(32,finite(U.Input.touchCount,0)))
    if count==0 then M:CancelTouch(false); return end
    if count~=1 then M:CancelTouch(true);return end
    if M.touchWait then return end
    local touch=U.Input.GetTouch(0)
    if M.touchFinger~=nil then
      if M.touchFinger~=touch.fingerId or touch_phase(touch,'Began',0)
        or M.touchWidth~=U.Screen.width or M.touchHeight~=U.Screen.height then
        M:CancelTouch(true); return
      end
    elseif not touch_phase(touch,'Began',0) then return end
    local point=touch.position; local sx,sy=point.x,point.y
    if touch_phase(touch,'Canceled',4) then M:CancelTouch(true); return end
    local ended=touch_phase(touch,'Ended',3)
    if M.touchFinger==nil then
      if ended then return end
      M.touchFinger=touch.fingerId
      M.touchWidth,M.touchHeight=U.Screen.width,U.Screen.height
      M:Pointer(sx,sy,true)
    else M:Pointer(sx,sy,not ended) end
    -- 单指正常抬起后，下一帧可能直接收到新的 Began，中间没有空帧。
    if ended then M:CancelTouch(false) end
  end)
  if not ok then M:CancelTouch(true); M.inputError=tostring(errorText) end
end
function M:Pulse()
  M.tick=M.tick+1; local stamp=clock()
  local ok,err=pcall(function()
    if stamp>=M.nextProbe then
      M.nextProbe=stamp+.5
      if M.visible and not built() then M:SetVisible(false) end
      M:Prepare()
    end
    if M.visible and not M.inline:settingsLive() then M:SetVisible(false) end
    if TOUCH then M:PollTouch()
    elseif WINDOW and WINDOW.update(M.windowSession,stamp) then M.dirty=true; M.nextRefresh=0 end
    M:SampleRun()
    local passed,reason=pcall(M.inline.update,M.inline,stamp)
    if not passed then
      pcall(M.inline.destroy,M.inline)
      M.inline.next=stamp+1;M.inline.error=tostring(reason)
    end
    if not M.visible then return end
    M:PaintSweep(stamp)
    M:PollHotkey()
    local mgr=manager(); if mgr and M.revision~=mgr.revision then M.dirty=true end
    if stamp>=M.nextRefresh and (M.dirty or stamp>=M.nextStatus) then
      M:Refresh(); M.nextStatus=stamp+1; M.nextRefresh=stamp+((mgr and mgr.config.ui.refreshIntervalMs or 250)/1000)
    end
  end)
  if not ok then
    M.error=tostring(err)
    -- 数据刷新出错时保留已建好的面板；只有控件本身不可用才整页重建。
    if not built() then M:SetVisible(false) end
  end
end
local ok,err=pcall(M.Prepare,M)
if not ok then M.error=tostring(err) end
if preparing then
  if not ok then error(M.error,0) end
  return M
end
if old then
  if not ok then error(M.error,0) end
  local disposed,reason=pcall(old.Destroy,old)
  if not disposed then
    M:Destroy()
    error(reason,0)
  end
end
DTNEXT_OVERLAY=M
return 'overlay v'..M.VERSION..(ok and ' ready' or (' error='..tostring(err)))
