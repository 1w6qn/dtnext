-- Presentation only: borrow the live battle camera without disabling its controller.
local B=DTNEXT_BATTLE
local M={name='battle-camera',enabled=false,needsInput=true,options={},panel=B.panel('FreeCamera',16,-108,540,24)}
local function clamp(n,a,b) return math.max(a,math.min(b,n)) end
local function axis(input,positive,negative)
  return (input[positive] and 1 or 0)-(input[negative] and 1 or 0)
end
local function same(a,b)
  if type(a)=='number' then return a==b end
  return a.x==b.x and a.y==b.y and a.z==b.z and a.w==b.w
end
local function sameVector(a,b) return a.x==b.x and a.y==b.y and a.z==b.z end
local function field(owner,key,equal)
  return {owner=owner,key=key,base=owner[key],equal=equal or same}
end
local function observe(f)
  local actual=f.owner[f.key]
  if f.applied==nil or not f.equal(actual,f.applied) then
    f.base=actual; f.applied=nil
  end
  return actual
end
local function apply(f,value,actual)
  if f.equal(value,actual) then return end
  f.owner[f.key]=value
  f.applied=f.owner[f.key] -- Unity may normalize or round the value.
end
function M:restore()
  local s=self.session; self.session=nil
  if s then
    for _,f in ipairs(s.fields) do
      if f.applied~=nil and B.alive(f.owner) then
        local ok,err=pcall(function()
          if f.equal(f.owner[f.key],f.applied) then f.owner[f.key]=f.base end
        end)
        if not ok then self.error=tostring(err) end
      end
    end
  end
  B.destroy(self.panel)
end
function M:configure(options) self.options=options end
function M:enable()
  self.enabled=true; self.error=nil
  self.armed=false; self.toggle=false; self.reset=false; self.nextProbe=0
end
function M:disable()
  self:restore(); self.enabled=false; self.rig=nil
end
function M:target()
  local c,ui=B.context()
  if not c or not ui or B.get(c,'isFinished',false) or not B.get(c,'isPlaying',false) then return end
  local now=B.clock()
  if now>=self.nextProbe then
    self.nextProbe=now+.5
    if not B.alive(self.rig) then self.rig=B.find(CS.Torappu.Battle.CameraController) end
  end
  local rig=self.rig
  if not B.alive(rig) or rig.isMoving then return end
  local cam=rig.camera
  if not B.alive(cam) or not cam.isActiveAndEnabled then return end
  return c,rig,cam,B.enum(rig.currentLayer)
end
function M:start(c,rig,cam,layer)
  local transform=cam.transform
  local s={controller=c,rig=rig,cam=cam,parent=transform.parent,layer=layer,orthographic=cam.orthographic,
    dx=0,dy=0,dz=0,yaw=0,pitch=0,roll=0,zoom=0,t=B.clock()}
  s.pos=field(transform,'localPosition',sameVector)
  s.rot=field(transform,'localRotation')
  s.lens=field(cam,s.orthographic and 'orthographicSize' or 'fieldOfView')
  if s.lens.base<=0 then return end
  s.fields={s.pos,s.rot,s.lens}
  self.session=s; self.error=nil
end
function M:step(s,input)
  local U=CS.UnityEngine
  local t=B.clock()
  local dt=clamp(t-s.t,0,.05); s.t=t
  local pos,rot,lens=observe(s.pos),observe(s.rot),observe(s.lens)
  local control=input.movement and input or {}
  local boost=control.fast and 3 or 1
  local speed=dt*boost*(self.options.cameraSpeedPercent or 100)/100
  s.pitch=(s.pitch+axis(control,'pitchDown','pitchUp')*65*speed+180)%360-180
  s.yaw=(s.yaw+axis(control,'yawRight','yawLeft')*65*speed+180)%360-180
  s.roll=(s.roll+axis(control,'rollRight','rollLeft')*65*speed+180)%360-180
  local q=s.rot.base
  if s.pitch~=0 or s.yaw~=0 or s.roll~=0 then q=q*U.Quaternion.Euler(s.pitch,s.yaw,s.roll) end
  local x,y,z=axis(control,'right','left'),axis(control,'up','down'),axis(control,'forward','back')
  if x~=0 or y~=0 or z~=0 then
    local delta=q*U.Vector3(x,y,z)
    local d=10*speed/math.sqrt(x*x+y*y+z*z)
    s.dx=clamp(s.dx+delta.x*d,-150,150)
    s.dy=clamp(s.dy+delta.y*d,-150,150)
    s.dz=clamp(s.dz+delta.z*d,-150,150)
  end
  s.zoom=clamp(s.zoom+axis(control,'zoomIn','zoomOut')*1.5*speed,-2,2)
  local p=s.pos.base
  if s.dx~=0 or s.dy~=0 or s.dz~=0 then p=U.Vector3(p.x+s.dx,p.y+s.dy,p.z+s.dz) end
  local f=s.lens.base
  if s.zoom~=0 then
    local factor=math.exp(-s.zoom)
    if s.orthographic then f=clamp(f*factor,.05,1000)
    else f=clamp(math.deg(2*math.atan(math.tan(math.rad(f)*.5)*factor)),1,150) end
  end
  apply(s.pos,p,pos); apply(s.rot,q,rot); apply(s.lens,f,lens)
end
function M:run(input)
  local c,rig,cam,layer=self:target()
  local usable=c and input.focused and input.camera and not (DTNEXT_OVERLAY and DTNEXT_OVERLAY.visible)
    and not (DTNEXT_PLAYER_OVERLAY and DTNEXT_PLAYER_OVERLAY.visible)
  local keys=input.camera or {}
  local s=self.session
  if s and (not c or s.controller~=c or s.rig~=rig or s.cam~=cam or s.layer~=layer
    or s.parent~=cam.transform.parent or s.orthographic~=cam.orthographic) then
    self:restore(); s=nil; self.armed=false
  end
  if not usable then
    self.armed=false
    if s then self:step(s,{}) end
    pcall(B.show,self.panel,nil)
    return
  end
  -- After entering battle, losing focus, or dismissing the menu, require release.
  if self.armed then
    if keys.toggle and not self.toggle then
      if s then self:restore() else self:start(c,rig,cam,layer) end
    elseif keys.reset and not self.reset and s then
      self:restore(); self:start(c,rig,cam,layer)
    end
  elseif not keys.toggle and not keys.reset then self.armed=true end
  self.toggle,self.reset=keys.toggle,keys.reset
  if self.session then self:step(self.session,keys) end
  pcall(B.show,self.panel,self.session and '自由相机 · F10 退出 / Home 复位' or nil)
end
function M:frame(input)
  local ok,err=pcall(self.run,self,input)
  if not ok then
    self:restore(); self.error=tostring(err); self.armed=false
  end
end
return B.register(M)
