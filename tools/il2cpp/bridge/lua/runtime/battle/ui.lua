-- Battle-owned UGUI only: borrow visual assets, never clone native behaviours.
local B=DTNEXT_BATTLE
local E={inlineHud=true}
local function same(a,b)
  if a==b then return true end
  local x=B.get(a,'x'); if x==nil or x~=B.get(b,'x') then return false end
  for _,k in ipairs({'y','z','w'}) do if B.get(a,k)~=B.get(b,k) then return false end end
  return true
end
local function setText(t,value)
  value=tostring(value or ''); if t.text~=value then t.text=value end
end
local function hotkey(key,fallback)
  if DTNEXT_PLATFORM=='android' then return '' end
  local manager=DTNEXT_MANAGER
  if manager and type(manager.HotkeyLabel)=='function' then
    local ok,value=pcall(manager.HotkeyLabel,manager,key,true)
    if ok and type(value)=='string' and value~='' then return value end
  end
  return fallback
end
local function active(go,value) if go and go.activeSelf~=value then go:SetActive(value) end end
local function child(parent,name)
  if not B.alive(parent) then return nil end
  local value=parent:Find(name); return B.alive(value) and value or nil
end
local function component(transform,kind)
  if not B.alive(transform) then return nil end
  local value=transform:GetComponent(typeof(kind)); return B.alive(value) and value or nil
end
local function node(parent,name,x,y,w,h,ax,ay,px,py)
  local U=CS.UnityEngine; local go=U.GameObject(name); go.layer=parent.gameObject.layer
  local r
  local ok,err=pcall(function()
    r=go:AddComponent(typeof(U.RectTransform)); go:AddComponent(typeof(U.UI.LayoutElement)).ignoreLayout=true; r:SetParent(parent,false)
    r.anchorMin=U.Vector2(ax or 0,ay or 1); r.anchorMax=r.anchorMin
    r.pivot=U.Vector2(px or 0,py or 1); r.anchoredPosition=U.Vector2(x,y); r.sizeDelta=U.Vector2(w,h)
    r.localScale=U.Vector3.one; r.localRotation=U.Quaternion.identity
  end)
  if not ok then go:SetActive(false); U.Object.Destroy(go); error(err,0) end
  return go,r
end
local function image(parent,name,x,y,w,h,source,color,ax,ay,px,py)
  local go,r=node(parent,name,x,y,w,h,ax,ay,px,py)
  local value=go:AddComponent(typeof(CS.UnityEngine.UI.Image))
  if B.alive(source) then value.sprite=source.sprite; value.type=source.type; value.material=source.material; value.color=source.color end
  if color then value.color=color end
  value.raycastTarget=false
  return value,r
end
local function label(self,parent,name,x,y,w,h,size,numeric,align)
  local U=CS.UnityEngine; local go,r=node(parent,name,x,y,w,h)
  local t=go:AddComponent(typeof(U.UI.Text)); t.font=numeric and self.numberFont or self.font
  t.fontSize=size; t.color=U.Color(1,1,1,1); t.alignment=align or U.TextAnchor.MiddleLeft
  t.resizeTextForBestFit=false; t.supportRichText=false; t.raycastTarget=false
  t.horizontalOverflow=U.HorizontalWrapMode.Wrap; t.verticalOverflow=U.VerticalWrapMode.Truncate
  t.text=''; return t,r
end
function E.clock(seconds,precise)
  seconds=tonumber(seconds); if not seconds then return precise and '--:--.---' or '--:--' end
  local millis=math.floor(math.max(0,seconds)*1000+.00001)
  local whole=math.floor(millis/1000); local minutes=math.floor(whole/60); local rest=whole%60
  local value=string.format('%02d:%02d',minutes,rest)
  if precise then value=value..string.format('.%03d',millis%1000) end
  return value
end
function E.new() return setmetatable({edits={},nextPaint=0},{__index=E}) end
function E:edit(object,key,value)
  self.edits[#self.edits+1]={object=object,key=key,before=object[key],applied=value}
  object[key]=value
end
function E:destroy()
  for i=#self.edits,1,-1 do local e=self.edits[i]
    pcall(function() if B.alive(e.object) and same(e.object[e.key],e.applied) then e.object[e.key]=e.before end end)
  end
  if self.root then pcall(function() self.root:SetActive(false); CS.UnityEngine.Object.Destroy(self.root) end) end
  self.root,self.timeText,self.owner,self.layoutKey,self.modeText,self.timeRect=nil,nil,nil,nil,nil,nil
  self.edits={};self.timeY=nil;self.nextPaint=0
end
function E:sources(ui)
  local U=CS.UnityEngine; local top=B.get(ui,'_topBar'); local status=B.get(top,'m_currentBasicStatus')
  local native=B.get(status,'monsterInfoText') or B.get(status,'killCntText')
  self.numberFont=B.get(native,'font'); self.font=DTNEXT_OVERLAY and DTNEXT_OVERLAY.font
  if not B.alive(self.font) then self.font=self.numberFont end
  if not B.alive(self.numberFont) then self.numberFont=self.font end
  if not B.alive(self.font) then return false end
  self.owner=ui
  return true
end
function E:buildTime(ui,key,status,template)
  local U=CS.UnityEngine; self.layoutKey=key
  local top=ui._topBar
  if not (status and status.container==B.get(B.get(top,'_twoPartStatus'),'container') and B.alive(status.container)
      and template and B.alive(template.container)) then return false end
  local parent,target=status.container.transform,template.container.transform
  local backdrop,source=component(parent,U.UI.Image),component(target,U.UI.Image)
  if not backdrop or not source or not B.alive(source.sprite) then return false end
  local width,height=target.rect.width,target.rect.height
  if width<=0 or height<=0 then return false end
  self:edit(parent,'sizeDelta',U.Vector2(width,parent.sizeDelta.y))
  self:edit(backdrop,'sprite',source.sprite)
  for _,name in ipairs({'icon_monster','text_monster_info','icon_life_point','text_life_point','life_lost_group'}) do
    local current,example=child(parent,name),child(target,name)
    if current and example then self:edit(current,'anchoredPosition',example.anchoredPosition) end
  end
  local hint,example=child(parent,'hint_practice'),child(target,'hint_practice')
  if hint and example then
    self:edit(hint,'sizeDelta',example.sizeDelta); self:edit(hint,'anchoredPosition',example.anchoredPosition)
    local currentImage,exampleImage=component(hint,U.UI.Image),component(example,U.UI.Image)
    if currentImage and exampleImage then self:edit(currentImage,'sprite',exampleImage.sprite) end
  end
  self.root=node(parent,'DTNext-EmbeddedBattle',0,0,width,height,.5,.5,.5,.5)
  local clockSource=component(child(target,'icon_time'),U.UI.Image)
  if clockSource then image(self.root.transform,'ClockIcon',-64,0,71,height,clockSource,nil,.5,.5,.5,.5) end
  local t,r=label(self,self.root.transform,'ElapsedTime',0,0,140,height,35,true,U.TextAnchor.MiddleCenter)
  r.anchorMin=U.Vector2(.5,.5); r.anchorMax=r.anchorMin; r.pivot=U.Vector2(.5,.5)
  r.anchoredPosition=U.Vector2(41.2,0); self.timeText=t; self.timeRect=r
  self.modeText=label(self,self.root.transform,'ControlMode',-100,-height+20,200,20,14,false,U.TextAnchor.MiddleCenter)
  self.modeText.resizeTextForBestFit=true; self.modeText.resizeTextMinSize=10; self.modeText.resizeTextMaxSize=14
  local mr=self.modeText.rectTransform; mr.anchorMin=U.Vector2(.5,1); mr.anchorMax=mr.anchorMin
  return true
end
local modeNames={normal='',single='单帧模式',double='双帧模式'}
function E:paint(model)
  local U=CS.UnityEngine
  setText(self.timeText,E.clock(model.time))
  local mode=modeNames[model.mode] or ''
  if model.mode=='hold' then mode='按住 '..hotkey('battleStep','X')..' 运行'
  elseif model.mode=='release' then mode='松开 '..hotkey('battleStep','X')..' 运行' end
  active(self.modeText.gameObject,mode~=''); setText(self.modeText,mode)
  local y=mode~='' and 8 or 0
  if self.timeY~=y then
    self.timeRect.anchoredPosition=U.Vector2(41.2,y)
    self.timeText.fontSize=mode~='' and 28 or 35;self.timeY=y
  end
end
function E:updateTime(ui,model)
  local hud=DTNEXT_OVERLAY and DTNEXT_OVERLAY.inline
  local top=B.get(ui,'_topBar')
  local status=B.get(top,'m_currentBasicStatus')
  local native=B.get(status,'container')
  if not hud or not hud.enabled or DTNEXT_OVERLAY.visible or not model.options.showTime or not B.alive(native)
      or native~=B.get(B.get(top,'_twoPartStatus'),'container') then
    if self.root or #self.edits>0 then self:destroy() end
    return
  end
  if self.owner~=ui or self.layoutKey~=native or not B.alive(self.timeText) then
    self:destroy()
    if B.clock()<(self.retryAt or 0) then return end
    self.retryAt=B.clock()+.5
    if not self:sources(ui) then return end
    local ok,built=pcall(self.buildTime,self,ui,native,status,B.get(top,'_threePartStatusWithTime'))
    if not ok or not built then self:destroy();return end
  end
  local menu=B.get(ui,'_systemMenuPanel')
  local blocked=B.get(B.get(menu,'gameObject'),'activeInHierarchy',false)
    or B.get(B.get(ui,'_characterInfo'),'isOpen',false)
  active(self.root,not blocked)
  if not blocked and B.clock()>=self.nextPaint then self.nextPaint=B.clock()+.1; self:paint(model) end
end
DTNEXT_BATTLE_UI=E
return E
