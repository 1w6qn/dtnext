-- Layout and input for scene-owned HUD annotations. No new Canvas, drag handles,
-- screen-wide hit surface, or speculative fallback when a native anchor is absent.
local L={}
L.__index=L
local B=DTNEXT_BATTLE
local get=B.get
local function live(v)
  return B.alive(v) and get(get(v,'gameObject'),'activeInHierarchy')==true
end
local function transform(v)
  local t=get(v,'transform',v)
  local r=live(t) and get(t,'rect')
  if r and r.width>0 and r.height>0 then return t end
end
local function overlap(a,b)
  return a[1]<b[3] and a[3]>b[1] and a[2]<b[4] and a[4]>b[2]
end
local function dims(v)
  return v[3]-v[1],v[4]-v[2]
end
local function valid(a)
  if not a then return false end
  for i=1,4 do if type(a[i])~='number' or math.abs(a[i])>=math.huge or a[i]~=a[i] then return false end end
  return a[3]>a[1] and a[4]>a[2]
end
function L.place(anchor,safe,used,w,h,where)
  if not anchor or not safe or not valid(anchor) or not valid(safe) or w<=0 or h<=0 then return end
  if w>safe[3]-safe[1] or h>safe[4]-safe[2] then return end
  local cx=(anchor[1]+anchor[3])*.5
  local cy=(anchor[2]+anchor[4])*.5
  if not overlap(anchor,safe) then return end
  local gap=1
  for _,side in ipairs(where or {'below','above'}) do
    local x,y=cx-w*.5,cy-h*.5
    if side=='below' then y=anchor[2]-gap-h
    elseif side=='above' then y=anchor[4]+gap
    elseif side=='left' then x=anchor[1]-gap-w
    elseif side=='right' then x=anchor[3]+gap
    elseif side=='left-below' then x,y=anchor[1],anchor[2]-gap-h
    elseif side=='right-below' then x,y=anchor[3]-w,anchor[2]-gap-h
    else error('invalid HUD slot '..side,0) end
    -- Slide along the seam, never detach a label to an unrelated corner of
    -- the display. Adjacent home buttons often have different heights.
    local horizontal=side~='left' and side~='right'
    local choices=horizontal and {x,anchor[3]-w,anchor[1],cx-w*.5} or {y,anchor[4]-h,anchor[2]}
    -- 中心和两端都被占用时，仍可能在两个相邻控件之间放下标注。
    for _,b in ipairs(used) do
      if horizontal and y<b[4] and y+h>b[2] then
        choices[#choices+1]=b[3];choices[#choices+1]=b[1]-w
      elseif not horizontal and x<b[3] and x+w>b[1] then
        choices[#choices+1]=b[4];choices[#choices+1]=b[2]-h
      end
    end
    for _,pos in ipairs(choices) do
      if horizontal then x=math.max(safe[1],math.min(safe[3]-w,pos))
      else y=math.max(safe[2],math.min(safe[4]-h,pos)) end
      local a={x,y,x+w,y+h}
      local seam=horizontal and math.min(a[3],anchor[3])-math.max(a[1],anchor[1])
        or math.min(a[4],anchor[4])-math.max(a[2],anchor[2])
      if seam>0 and a[1]>=safe[1] and a[2]>=safe[2] and a[3]<=safe[3] and a[4]<=safe[4] then
        local occupied=false
        for _,b in ipairs(used) do if overlap(a,b) then occupied=true;break end end
        if not occupied then return a,side end
      end
    end
  end
end
-- Reserve the bottom deployment lane even when the native bar is animating
-- or a skin does not expose a usable RectTransform. Never move a game widget.
function L.battleSafe(safe,origin)
  if not valid(safe) or not valid(origin) then return end
  local bottom=math.max(safe[2],origin[2]+(origin[4]-origin[2])*.2)
  if bottom<safe[4] then return {safe[1],bottom,safe[3],safe[4]} end
end
local function remove(slot,U)
  if not slot then return end
  if B.alive(slot.preview) then pcall(function() slot.preview.texture=nil end) end
  if B.alive(slot.go) then
    pcall(function() slot.go:SetActive(false) end)
    U.Object.Destroy(slot.go)
  end
end
local stageColors={normal='muted',live='mint',warn='yellow',record='red',focus='blue'}
function L.new(M,U)
  return setmetatable({M=M,U=U,slots={},down=true,live=live,transform=transform},L)
end
function L:cancel(down) self.down=down~=false;self.press=nil end
function L:release(id)
  local slot=self.slots[id]
  if slot then
    if self.press and self.press.slot==slot then self.press=nil end
    remove(slot,CS.UnityEngine);self.slots[id]=nil
  end
end
function L:destroy()
  self:cancel(self.down)
  local failure
  for id in pairs(self.slots) do
    local ok,err=pcall(self.release,self,id)
    if not ok then failure=failure or err end
  end
  self.arrangements={}; self.seen={}
  if failure then error(failure,0) end
end
function L:bounds(t,root)
  if not transform(t) then return end
  local e=CS.UnityEngine
  if not self.corners then self.corners=CS.System.Array.CreateInstance(typeof(e.Vector3),4) end
  t:GetWorldCorners(self.corners)
  local x,y,r,u=math.huge,math.huge,-math.huge,-math.huge
  for i=0,3 do
    local p=root:InverseTransformPoint(self.corners[i])
    -- A rotated or mirrored host needs a different baseline. Do not paint a
    -- stretched, inverted label during a transition or on a skewed theme.
    if (i==1 and (math.abs(p.x-x)>.25 or p.y<=y))
        or (i==2 and (math.abs(p.y-u)>.25 or p.x<=x)) then return end
    x=math.min(x,p.x); y=math.min(y,p.y); r=math.max(r,p.x); u=math.max(u,p.y)
  end
  local a={x,y,r,u}
  if valid(a) then return a end
end
function L:screenBounds(t,camera)
  local e=CS.UnityEngine
  if not self.corners then self.corners=CS.System.Array.CreateInstance(typeof(e.Vector3),4) end
  t:GetWorldCorners(self.corners)
  local x,y,r,u=math.huge,math.huge,-math.huge,-math.huge
  for i=0,3 do
    local p=e.RectTransformUtility.WorldToScreenPoint(camera,self.corners[i])
    x=math.min(x,p.x); y=math.min(y,p.y); r=math.max(r,p.x); u=math.max(u,p.y)
  end
  local a={x,y,r,u}
  if valid(a) then return a end
end
function L:visibility(t,interactive)
  if not live(t) then return false end
  local groupType=typeof(CS.UnityEngine.CanvasGroup)
  for _=1,32 do
    if not B.alive(t) then return true end
    local group=t:GetComponent(groupType)
    if B.alive(group) then
      if get(group,'alpha',1)<.1 or interactive and (get(group,'interactable')==false
          or get(group,'blocksRaycasts')==false) then return false end
      if get(group,'ignoreParentGroups')==true then return true end
    end
    t=get(t,'parent')
  end
  return false
end
local function intersect(a,b)
  if not a or not b then return end
  local c={math.max(a[1],b[1]),math.max(a[2],b[2]),math.min(a[3],b[3]),math.min(a[4],b[4])}
  if valid(c) then return c end
end
function L:clip(t,arr)
  local clips=arr.clips
  if clips[t]~=nil then return clips[t] or nil end
  local safe=arr.safe
  local parent=get(t,'parent')
  if parent and t~=arr.root then safe=self:clip(parent,arr) end
  if safe then
    local mask=t:GetComponent(typeof(CS.UnityEngine.UI.RectMask2D))
    if not B.alive(mask) then mask=t:GetComponent(typeof(CS.UnityEngine.UI.Mask)) end
    if B.alive(mask) and get(mask,'enabled')~=false then
      safe=intersect(safe,self:bounds(t,arr.root))
    end
  end
  clips[t]=safe or false
  return safe
end
function L:viewport(t,arr,bounds)
  return intersect(self:clip(t,arr),bounds)
end
function L:begin()
  self.arrangements={}; self.seen={}
end
function L:finish()
  for id,slot in pairs(self.slots) do
    if not self.seen[id] then self:release(id) end
  end
end
local function reserve(self,arr,avoid)
  for _,t in ipairs(avoid or {}) do
    if not arr.reserved[t] then
      arr.reserved[t]=true
      local b=self:visibility(t) and self:bounds(t,arr.root)
      if b then arr.used[#arr.used+1]=b end
    end
  end
  return arr
end
function L:arrange(anchor,avoid)
  local e=CS.UnityEngine
  if not self:visibility(anchor) then return end
  local canvas=anchor:GetComponentInParent(typeof(e.Canvas))
  if not B.alive(canvas) or get(canvas,'enabled')==false then return end
  canvas=get(canvas,'rootCanvas',canvas)
  local root=transform(canvas)
  if not root then return end
  local arr=self.arrangements[root]
  if arr then return reserve(self,arr,avoid) end
  local bounds=self:bounds(root,root)
  local camera=get(canvas,'worldCamera')
  if get(canvas,'renderMode')==e.RenderMode.ScreenSpaceOverlay then camera=nil
  elseif not B.alive(camera) or get(camera,'enabled')==false then return end
  local pixels=self:screenBounds(root,camera)
  if not bounds or not pixels then return end
  local s=e.Screen
  local zone=get(s,'safeArea')
  local left,bottom=math.max(0,get(zone,'x',0)),math.max(0,get(zone,'y',0))
  local right,top=math.min(s.width,left+get(zone,'width',s.width)),math.min(s.height,bottom+get(zone,'height',s.height))
  if right<=left or top<=bottom then return end
  local bw,bh=dims(bounds)
  local pw,ph=dims(pixels)
  local sx,sy=bw/pw,bh/ph
  local safe={math.max(bounds[1],bounds[1]+(left-pixels[1])*sx)+4,
    math.max(bounds[2],bounds[2]+(bottom-pixels[2])*sy)+4,
    math.min(bounds[3],bounds[3]-(pixels[3]-right)*sx)-4,
    math.min(bounds[4],bounds[4]-(pixels[4]-top)*sy)-4}
  if not valid(safe) then return end
  arr={root=root,camera=camera,origin=bounds,safe=safe,clips={},used={},reserved={},pixelScale=ph/bh,unit=math.min(bw/1920,bh/1080)}
  self.arrangements[root]=arr
  return reserve(self,arr,avoid)
end
-- Only the solver uses canvas coordinates. The actual child belongs to the
-- exact native RectTransform; visibility, transforms and lifetime follow it.
function L:position(r,anchor,b,rect,scale)
  local rw,rh=dims(rect);local bw,bh=dims(b)
  local sx,sy=anchor.rect.width/bw,anchor.rect.height/bh
  local k=scale or 1
  self.U.place(r,0,1,(rect[1]-b[1])*sx,(rect[4]-b[4])*sy,rw/k,rh/k)
  local e=CS.UnityEngine
  r.localScale=e.Vector3(sx*k,sy*k,1)
  r.localRotation=e.Quaternion.identity
end
local positions={
  ['left-below']={'left-below','left','below'},['right-below']={'right-below','right','below'},
  left={'left','left-below','below'},right={'right','right-below','below'}}
function L.statsSlots(position) return positions[position] or positions['left-below'] end
function L.typography(model)
  local font=math.max(14,math.min(24,tonumber(model.fontSize) or 18))
  local leading=model.density=='compact' and 2 or (model.density=='relaxed' and 8 or 4)
  return font,font+leading
end
function L:build(id,arr,rect,model)
  local e=CS.UnityEngine; local U=self.U; local M=self.M
  local w,h=dims(rect); local s=arr.unit
  local go,r=U.make_go('DTNext-HUD-'..id,nil)
  local slot={go=go,rect=r,rows={},buttons={},anchor=model.anchor,camera=arr.camera,layout=arr.root}
  self.slots[id]=slot
  go:AddComponent(typeof(e.UI.LayoutElement)).ignoreLayout=true
  r:SetParent(model.anchor,false);go.layer=model.anchor.gameObject.layer
  local function image(name,x,y,width,height,tint)
    return U.make_image(name,r,0,1,x,-y,width,height,U.tint(tint))
  end
  local function text(name,x,y,width,height,size,color,align)
    local t=U.make_text(name,r,0,1,x,-y,width,height,math.max(9,math.floor(size*s+.5)),U.tint(color),align,M.font)
    t.supportRichText=false; t.resizeTextForBestFit=true
    t.resizeTextMinSize=math.max(8,math.floor(10*s+.5));t.resizeTextMaxSize=t.fontSize
    t.lineSpacing=1; t.verticalOverflow=e.VerticalWrapMode.Truncate
    local shadow=t.gameObject:AddComponent(typeof(e.UI.Shadow))
    shadow.effectColor=e.Color(0,0,0,.94);shadow.effectDistance=e.Vector2(1,-1)

    return t
  end
  local H=e.TextAnchor; local rows=model.rows or {}
  local font,leading=L.typography(model)
  local alignment=model.align=='center' and H.MiddleCenter or model.align=='right' and H.MiddleRight or H.MiddleLeft
  local line=leading*s; local strip=#model.buttons>0 and (M.touchEnabled and 50 or 34)*s or 0
  local thumb=model.preview and h-#rows*line-strip-2*s or 0
  -- No enclosing card. One accent continues the edge of the native control.
  slot.signal=image('Signal',0,0,math.min(w,40*s),2*s,stageColors[model.state] or 'mint')
  for i=1,#rows do
    slot.rows[i]=text('Value'..i,2*s,(i-1)*line+2*s,w-4*s,line,i==1 and font or font-2,
      i==1 and 'white' or 'text',alignment)
  end
  if model.preview then
    local raw,rt=U.make_go('FramePreview',r)
    U.place(rt,.5,1,0,-(#rows*line+thumb*.5),1,1,.5,.5)
    slot.preview=raw:AddComponent(typeof(e.UI.RawImage)); slot.preview.raycastTarget=false
    raw:SetActive(false)
    slot.previewSpace={w=w-16*s,h=thumb-6*s}
  end
  for i=1,#model.buttons do
    local bw=(w-6*s)/#model.buttons
    local x=3*s+(i-1)*bw
    local bg,rt=image('Action'..i,x,h-strip,bw-3*s,strip-2*s,'control')
    local t=text('ActionCaption'..i,x+3*s,h-strip,bw-9*s,strip-2*s,M.touchEnabled and 19 or 16,'text',H.MiddleCenter)
    -- Consume native click bubbling (the host may itself be a Button). Only
    -- our validated press/release pair runs callbacks, never a second onClick.
    local stop=bg.gameObject:AddComponent(typeof(e.UI.Button))
    stop.targetGraphic=nil;stop.interactable=false
    slot.buttons[i]={image=bg,rect=rt,label=t,stop=stop}

  end
  return slot
end
function L:dock(id,model,avoid)
  local U=self.U; local e=CS.UnityEngine
  local arr=self:arrange(model.anchor,avoid)
  if not arr then return end
  local a=self:bounds(model.anchor,arr.root)
  if not a then return end
  local s=arr.unit
  if s<.25 then return end
  if arr.pixelScale*s<.42 then return end
  local w=(model.w or 282)*s
  local font,leading=L.typography(model)
  local h=(#model.rows*leading+(#model.buttons>0 and (self.M.touchEnabled and 50 or 34) or 0)+(model.preview and 108 or 0)+2)*s
  local safe=self:clip(model.anchor,arr)
  if model.battle then safe=L.battleSafe(safe,arr.origin) end
  local rect=L.place(a,safe,arr.used,w,h,model.where)
  if not rect then return end
  arr.used[#arr.used+1]=rect
  local geometry=string.format('%.3f:%.3f:%d:%d:%d:%s',w,h,#model.rows,#model.buttons,font,model.align or 'left')
  local slot=self.slots[id]
  local exists=slot and B.alive(slot.go) and get(slot.go,'activeSelf')~=false and B.alive(slot.signal)
  if exists then
    for _,row in ipairs(slot.rows) do if not B.alive(row) then exists=false;break end end
    for _,b in ipairs(slot.buttons) do if not (B.alive(b.image) and B.alive(b.label) and B.alive(b.stop)) then exists=false;break end end
    if slot.preview and not B.alive(slot.preview) then exists=false end
  end
  if not exists or slot.geometry~=geometry
      or slot.anchor~=model.anchor or slot.layout~=arr.root or (slot.preview~=nil)~=(model.preview~=nil)
      or slot.font~=self.M.font then
    self:release(id)
    slot=self:build(id,arr,rect,model)
    if not slot then return end
    slot.geometry=geometry; slot.font=self.M.font
  end
  local position=string.format('%.2f|%.2f|%.3f|%.3f',rect[1]-a[1],rect[4]-a[4],
    a[3]-a[1],a[4]-a[2])
  if position~=slot.position then
    self:position(slot.rect,model.anchor,a,rect)
    slot.position=position
    if self.press and self.press.slot==slot then self.press=nil end
  end
  self.seen[id]=true
  for i,value in ipairs(model.rows) do U.text(slot.rows[i],value) end
  if slot.state~=model.state then
    slot.signal.color=U.tint(stageColors[model.state] or 'mint');slot.state=model.state
  end
  for i,action in ipairs(model.buttons) do
    local b=slot.buttons[i]; U.text(b.label,action[1])
    local on=type(action[2])=='function'
    if b.enabled~=on then
      b.image.raycastTarget=on;b.image.color=on and e.Color(.08,.13,.16,.82) or e.Color(.08,.10,.12,.45)

      b.label.color=U.tint(on and 'text' or 'dim');b.enabled=on
    end
    if self.press and self.press.b==b and (not on or b.name~=action[1]) then self.press=nil end
    b.name=action[1]; b.action=action[2]
  end
  if slot.preview then
    local preview=model.preview
    local size=slot.previewSpace
    if slot.preview.texture~=preview.texture then
      slot.preview.texture=preview.texture
      if preview.texture and preview.width and preview.height and preview.width>0 and preview.height>0 then
        local scale=math.min(size.w/preview.width,size.h/preview.height)
        slot.preview.rectTransform.sizeDelta=e.Vector2(preview.width*scale,preview.height*scale)
      end
      U.active(slot.preview.gameObject,preview.texture~=nil)
    end
  end
  slot.camera=arr.camera
  slot.valid=model.valid;slot.version=model.version or ''
  return slot
end
function L:hit(x,y)
  local e=CS.UnityEngine
  local point=e.Vector2(x,y)
  for _,slot in pairs(self.slots) do
    if #slot.buttons>0 and B.alive(slot.go) and live(slot.go.transform) then
      for _,b in ipairs(slot.buttons) do
        if b.enabled and live(b.rect) and e.RectTransformUtility.RectangleContainsScreenPoint(b.rect,point,slot.camera)
            and self:visibility(slot.anchor,true) and (not slot.valid or slot.valid()) then
          return b,slot
        end
      end
    end
  end
end
function L:pointer(x,y,down)
  local b,slot=self:hit(x,y)
  if down and not self.down then
    self.press=b and {b=b,slot=slot,version=slot.version,x=x,y=y}
  end
  local press=self.press
  if press and ((x-press.x)^2+(y-press.y)^2>100 or b~=press.b or slot~=press.slot or slot.version~=press.version) then
    press=nil;self.press=nil
  end
  local release=not down and self.down
  self.down=down
  if release then
    self.press=nil
    if press and b and b==press.b then b.action();return true end
  end
  return b~=nil
end
DTNEXT_UI_HUD_LAYOUT=L
return L
