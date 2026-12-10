-- Records only the explicitly selected running native battle, never the desktop.
local B=DTNEXT_BATTLE
local V={panel=B.panel('VideoRecording',24,-100,275,28)}
local function scope()
  local service=(DTNEXT_PLUGINS or {})['local-service']
  if not service or not service.enabled or not service.ready or not service.synced or not service.localLicense
    or service.phase~='synced' or type(service.endpoint)~='string' or not service.endpoint:match('^http://127%.0%.0%.1:%d+$')
    or B.get(B.get(service.owner,'networkConfig'),'gameServerUrl')~=service.endpoint then return end
  local ns=CS.Torappu.Battle
  B.privateAccess(ns.BattleInOut)
  local host=B.get(ns.BattleInOut,'instance')
  local ui=B.get(ns.UI.UIController,'instance')
  local c=B.get(ui,'controller')
  local input=B.get(host,'input')
  local battle=B.get(input,'battleId')
  if not B.alive(c) or not B.alive(ui) or B.get(host,'hasInput')~=true or B.get(input,'isMultipleBattle')~=false
    or B.get(c,'isMultiActivePlayers')~=false or B.get(c,'haveGameLoaded')~=true or B.get(c,'isFinished')~=false
    or (B.get(c,'isPlaying')~=true and B.get(c,'isPaused')~=true)
    or type(battle)~='string' or battle=='' then return end
  return c,ui,battle,service.owner
end
local function drop(resource,release)
  if not resource then return end
  if release then pcall(function() resource:Release() end) end
  pcall(function() CS.UnityEngine.Object.Destroy(resource) end)
end
local function free(s)
  drop(s.target,true); drop(s.cpu,false)
  s.target,s.cpu=nil,nil
end
function V:stop(message,inside)
  local s=self.session
  if not s then return end
  self.session=nil
  self.note=message
  if not inside and s.handle and B.alive(s.ui) then pcall(function() s.ui:StopCoroutine(s.handle) end) end
  free(s)
  dtnext.battle_video('close',s.id)
  B.destroy(self.panel)
  if DTNEXT_MANAGER then DTNEXT_MANAGER:RefreshFrames() end
end
local function resources(s,U)
  if s.cpu and s.target and s.target:IsCreated() then return end
  free(s)
  s.target=U.RenderTexture(s.width,s.height,0,U.RenderTextureFormat.ARGB32)
  assert(s.target:Create(),'无法创建视频渲染纹理')
  s.cpu=U.Texture2D(s.width,s.height,U.TextureFormat.RGB24,false,false)
end
local function capture(s)
  local U=CS.UnityEngine
  assert(U.Screen.width==s.screenW and U.Screen.height==s.screenH,'分辨率已改变，已结束本段录制')
  resources(s,U)
  local before=U.RenderTexture.active
  local full
  local ok,value=pcall(function()
    full=assert(U.RenderTexture.GetTemporary(s.screenW,s.screenH,0,U.RenderTextureFormat.ARGB32))
    U.ScreenCapture.CaptureScreenshotIntoRenderTexture(full)
    U.Graphics.Blit(full,s.target)
    U.RenderTexture.active=s.target
    s.cpu:ReadPixels(U.Rect(0,0,s.width,s.height),0,0,false)
    return U.ImageConversion.EncodeToJPG(s.cpu,75)
  end)
  pcall(function() U.RenderTexture.active=before end)
  if full then pcall(U.RenderTexture.ReleaseTemporary,full) end
  assert(ok,value)
  if type(value)=='string' then return 'frame',value end
  assert(value and value.Length and value.Length<=512*1024,'客户端没有返回可用的 JPEG 字节')
  return 'frame64',CS.System.Convert.ToBase64String(value)
end
local function same(s)
  local c,ui,battle,owner=scope()
  return s.c==c and s.ui==ui and s.battle==battle and s.owner==owner
end
function V:start()
  assert(dtnext.battle_video,'请更新客户端桥')
  assert(not self.session,'正在录制')
  local c,ui,battle,owner=scope()
  assert(c,'请先进入本机私服的单人战斗或原生回放')
  local U=CS.UnityEngine
  local w,h=U.Screen.width,U.Screen.height
  assert(w>=16 and h>=16 and w*h<=16777216,'当前游戏画面尺寸不支持')
  local ratio=math.min(1,960/w,540/h)
  local width,height=math.floor(w*ratio*.5)*2,math.floor(h*ratio*.5)*2
  local open,msg=dtnext.battle_video('open',width,height)
  assert(open,msg)
  local s={c=c,ui=ui,battle=battle,owner=owner,screenW=w,screenH=h,width=width,height=height,
    fps=open.fps,id=open.id,limit=open.maxSlots,preflight=open.preflight,start=B.clock(),next=0,lastSlot=-1,nextHud=0}
  self.session=s; self.note=nil
  local wait
  local iter={MoveNext=function(this)
    if self.session~=s then return false end
    if this.Current==nil then this.Current=wait; return true end
    this.Current=nil
    local ok,err=pcall(function()
      assert(same(s),'已离开本场战斗')
      local now=B.clock()
      local slot=math.floor((now-s.start)*s.fps)
      assert(slot<s.limit,'已达到最长录制时间')
      if (DTNEXT_OVERLAY and DTNEXT_OVERLAY.visible) or now<s.next or slot<=s.lastSlot then return end
      if s.preflight then
        local ready,reason=dtnext.battle_video('ready',s.id)
        assert(ready~=nil,reason)
        if not ready then s.lastSlot=slot; return end
      end
      local command,bytes=capture(s)
      local accepted,reason=dtnext.battle_video(command,s.id,slot,bytes)
      assert(accepted~=nil,reason)
      s.lastSlot=slot
      local cost=B.clock()-now
      s.next=now+(cost>.012 and math.min(.24,cost*5) or 0)
    end)
    if not ok then self:stop(tostring(err),true); return false end
    return true
  end,Reset=function(this) this.Current=nil end}
  local ok,err=pcall(function()
    wait=assert(U.WaitForEndOfFrame(),'帧末录制接口不可用')
    s.handle=assert(ui:StartCoroutine(iter),'无法启动战斗录制')
  end)
  if not ok then self:stop(tostring(err)); error(err,0) end
  if DTNEXT_MANAGER then DTNEXT_MANAGER:RefreshFrames() end
end
function V:frame()
  local s=self.session
  if not s or B.clock()<s.nextHud then return end
  s.nextHud=B.clock()+.35
  local state=dtnext.battle_video('status')
  local ok,valid=pcall(same,s)
  if not state or not state.active or not ok or not valid then self:stop('本段录制已结束'); return end
  local seconds=math.max(0,math.floor(B.clock()-s.start))
  local text=string.format('● 录制  %02d:%02d',math.floor(seconds/60),seconds%60)
  pcall(B.show,self.panel,text)
end
function V:status()
  if not dtnext.battle_video then return {error='请更新客户端桥'} end
  local state=dtnext.battle_video('status') or {}
  state.recording=self.session~=nil
  state.canStart=not state.active and scope()~=nil and (DTNEXT_PLUGINS.battle or {}).enabled==true
  state.note=self.note
  return state
end
DTNEXT_BATTLE_VIDEO=V
return V
