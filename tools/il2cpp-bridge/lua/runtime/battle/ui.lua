-- Battle-owned UGUI only: borrow visual assets, never clone native behaviours.
local B=DTNEXT_BATTLE
local E={}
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
  local manager=DTNEXT_MANAGER
  if manager and type(manager.HotkeyLabel)=='function' then
    local ok,value=pcall(manager.HotkeyLabel,manager,key)
    if ok and type(value)=='string' and value~='' then return value end
  end
  return fallback
end
local controlKeys={normal={'正常','battleNormal','C'},single={'单帧','battleSingle','1'},double={'双帧','battleDouble','2'},
  hold={'按住模式','battleHold','F'},release={'松开模式','battleRelease','R'},step={'推进','battleStep','X'},
  speed3={'3×','battleSpeed3','3'},speed16={'16×','battleSpeed16','4'}}
local function controlCaption(id)
  local value=controlKeys[id]
  return value and (value[1]..'  '..hotkey(value[2],value[3]))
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
local function theme()
  local U=CS.UnityEngine
  return {white=U.Color(1,1,1,1),muted=U.Color(.7,.7,.7,1),panel=U.Color(.188,.188,.188,.96),
    line=U.Color(1,1,1,.25),clear=U.Color(1,1,1,0),black=U.Color(0,0,0,.85)}
end
local function node(parent,name,x,y,w,h,ax,ay,px,py)
  local U=CS.UnityEngine; local go=U.GameObject(name); go.layer=parent.gameObject.layer
  local r
  local ok,err=pcall(function()
    r=go:AddComponent(typeof(U.RectTransform)); r:SetParent(parent,false)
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
  t.fontSize=size; t.color=self.theme.white; t.alignment=align or U.TextAnchor.MiddleLeft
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
function E.new(kind) return setmetatable({kind=kind,edits={},buttons={},nextPaint=0,open=false},{__index=E}) end
function E:edit(object,key,value)
  self.edits[#self.edits+1]={object=object,key=key,before=object[key],applied=value}
  object[key]=value
end
function E:destroy()
  for i=#self.edits,1,-1 do local e=self.edits[i]
    pcall(function() if B.alive(e.object) and same(e.object[e.key],e.applied) then e.object[e.key]=e.before end end)
  end
  if self.root then pcall(function() self.root:SetActive(false); CS.UnityEngine.Object.Destroy(self.root) end) end
  self.root,self.timeText,self.owner,self.layoutKey,self.drawer,self.inspectHint=nil,nil,nil,nil,nil,nil
  self.edits={}; self.buttons={}; self.open=false; self.pending=nil; self.previousLeft=false; self.nextPaint=0
  self.fillWidth,self.timeY,self.drawerHeight=nil,nil,nil
  if self.kind=='time' then B.pointerBlocked=false end
end
function E:sources(ui)
  local U=CS.UnityEngine; local top=B.get(ui,'_topBar'); local status=B.get(top,'m_currentBasicStatus')
  local native=B.get(status,'monsterInfoText') or B.get(status,'killCntText')
  self.numberFont=B.get(native,'font'); self.font=DTNEXT_OVERLAY and DTNEXT_OVERLAY.font
  if not B.alive(self.font) then self.font=self.numberFont end
  if not B.alive(self.numberFont) then self.numberFont=self.font end
  if not B.alive(self.font) then return false end
  self.theme=theme(); self.owner=ui
  B.privateAccess(CS.Torappu.Battle.UI.UIBattleSystemMenuPanel)
  local menu=B.get(ui,'_systemMenuPanel'); local style=B.get(menu,'m_currentStyle')
  self.buttonSource=component(child(B.get(style,'transform'),'group_buttons/btn_cancel'),U.UI.Image)
  self.enemyIcon=component(child(B.get(B.get(top,'_twoPartStatus'),'container') and top._twoPartStatus.container.transform,'icon_monster'),U.UI.Image)
  local toast=B.get(ui,'_toastController'); B.privateAccess(CS.Torappu.Battle.UI.UIToastController)
  self.enemyBackground=component(child(B.get(B.get(toast,'_enemyPanel'),'transform'),'image_background'),U.UI.Image)
  return true
end
function E:buildTime(ui,key,status,template)
  local U=CS.UnityEngine; self.layoutKey=key
  local top=ui._topBar; local native=status and status.container
  self.embedded=native~=nil and status==B.get(top,'_twoPartStatus') and template and B.alive(template.container)
  local parent=self.embedded and native.transform or B.get(ui,'_groupTopBar')
  if not B.alive(parent) then return false end
  local width,height=240,36
  if self.embedded then
    local target=template.container.transform
    local backdrop=component(parent,U.UI.Image); local source=component(target,U.UI.Image)
    if not backdrop or not source then self.embedded=false; parent=B.get(ui,'_groupTopBar') else
      width,height=target.rect.width,target.rect.height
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
    end
  end
  self.root=node(parent,'DTNext-EmbeddedBattle',0,self.embedded and 0 or -84,width,height,.5,self.embedded and .5 or 1,.5,self.embedded and .5 or 1)
  local fill
  fill,self.clockRect=image(self.root.transform,'ClockHitArea',0,0,self.embedded and 272 or 240,height,nil,self.theme.clear,.5,.5,.5,.5)
  fill.raycastTarget=true
  self.clockTarget={id='toggle',rect=self.clockRect,enabled=true}
  local clockSource=template and component(child(template.container.transform,'icon_time'),U.UI.Image)
  if clockSource then image(self.root.transform,'ClockIcon',self.embedded and -64 or -82,0,self.embedded and 71 or 28,self.embedded and height or 28,clockSource,nil,.5,.5,.5,.5) end
  local t,r=label(self,self.root.transform,'ElapsedTime',0,0,140,height,self.embedded and 35 or 24,true,U.TextAnchor.MiddleCenter)
  r.anchorMin=U.Vector2(.5,.5); r.anchorMax=r.anchorMin; r.pivot=U.Vector2(.5,.5)
  r.anchoredPosition=U.Vector2(self.embedded and 41.2 or 15,0); self.timeText=t; self.timeRect=r
  self.modeText=label(self,self.root.transform,'ControlMode',-100,-height+20,200,20,14,false,U.TextAnchor.MiddleCenter)
  self.modeText.resizeTextForBestFit=true; self.modeText.resizeTextMinSize=10; self.modeText.resizeTextMaxSize=14
  local mr=self.modeText.rectTransform; mr.anchorMin=U.Vector2(.5,1); mr.anchorMax=mr.anchorMin
  self:buildDrawer()
  return true
end
function E:button(id,x,y,w,h,text)
  local U=CS.UnityEngine; local bg,r=image(self.drawer.transform,'Control-'..id,x,-y,w,h,self.buttonSource,self.buttonSource and nil or U.Color(.3,.3,.3,1))
  bg.raycastTarget=true
  local t=label(self,bg.gameObject.transform,'Label',8,0,w-16,h,18,false,U.TextAnchor.MiddleCenter); setText(t,text)
  if controlKeys[id] then t.resizeTextForBestFit=true; t.resizeTextMinSize=10; t.resizeTextMaxSize=18 end
  local mark=image(bg.gameObject.transform,'Selected',0,0,w,2,nil,self.theme.white)
  local button={id=id,go=bg.gameObject,rect=r,label=t,mark=mark.gameObject,enabled=true}
  self.buttons[#self.buttons+1]=button; return button
end
function E:buildDrawer()
  self.drawer,self.drawerRect=node(self.root.transform,'BattleControls',0,-10,510,266,.5,0,.5,1)
  local background=image(self.drawer.transform,'Background',0,0,510,266,nil,self.theme.panel); background.raycastTarget=true
  image(self.drawer.transform,'TopRule',0,0,510,1,nil,self.theme.line)
  local title=label(self,self.drawer.transform,'Title',16,-7,300,30,22); setText(title,'战术辅助')
  self.detail=label(self,self.drawer.transform,'ClockDetails',16,-39,478,24,14); self.detail.color=self.theme.muted
  self:button('video',245,8,89,28,'作战视频')
  self:button('settings',342,8,84,28,'设置')
  self:button('close',434,8,60,28,'收起')
  for i,id in ipairs({'normal','single','double','hold','release','step'}) do
    self:button(id,16+((i-1)%3)*162,72+math.floor((i-1)/3)*46,154,38,controlCaption(id))
  end
  self.hpButton=self:button('hp',16,164,154,38,'血量')
  self.inspectButton=self:button('inspect',178,164,154,38,'选敌')
  self:button('timeline',340,164,154,38,'帧存档')
  self.speedButtons={self:button('speed-reset',16,210,154,38,'还原倍速'),self:button('speed3',178,210,154,38,controlCaption('speed3')),self:button('speed16',340,210,154,38,controlCaption('speed16'))}
  active(self.drawer,false)
end
local modeNames={normal='',single='单帧模式',double='双帧模式'}
function E:paint(model)
  local U=CS.UnityEngine; local options=model.options or {}
  setText(self.timeText,E.clock(model.time))
  local mode=modeNames[model.mode] or ''
  if model.mode=='hold' then mode='按住 '..hotkey('battleStep','X')..' 运行'
  elseif model.mode=='release' then mode='松开 '..hotkey('battleStep','X')..' 运行' end
  active(self.modeText.gameObject,mode~=''); setText(self.modeText,mode)
  local y=mode~='' and 8 or 0
  if self.timeY~=y then self.timeRect.anchoredPosition=U.Vector2(self.embedded and 41.2 or 15,y); self.timeText.fontSize=mode~='' and 28 or (self.embedded and 35 or 24); self.timeY=y end
  active(self.drawer,self.open)
  if not self.open then return end
  setText(self.detail,'作战时间 '..E.clock(model.time,true)..'   ·   逻辑帧 '..tostring(model.tick or '—'))
  local extra=options.allow3x or options.allow16x; local height=extra and 266 or 220
  if self.drawerHeight~=height then
    self.drawerRect.sizeDelta=U.Vector2(510,height); self.drawerHeight=height
    local bg=child(self.drawer.transform,'Background'); bg.sizeDelta=U.Vector2(510,height)
  end
  for _,button in ipairs(self.speedButtons) do active(button.go,extra==true) end
  for _,button in ipairs(self.buttons) do
    local caption=controlCaption(button.id); if caption then setText(button.label,caption) end
    button.enabled=not ((button.id=='speed3' and not options.allow3x) or (button.id=='speed16' and not options.allow16x))
    button.label.color=button.enabled and self.theme.white or self.theme.muted
    active(button.mark,button.id==model.mode or (button.id=='hp' and options.hpEnabled==true) or (button.id=='inspect' and options.inspectorEnabled==true))
  end
  setText(self.hpButton.label,options.hpEnabled and '血量  开' or '血量  关')
  setText(self.inspectButton.label,options.inspectorEnabled and '选敌  开' or '选敌  关')
end
function E:pointer(input,actions)
  B.pointerBlocked=false
  if not input.focused then self.pending=nil; self.previousLeft=false; self.open=false; self.nextPaint=0; return end
  if not input.width or not input.height or input.width<=0 or input.height<=0 then return end
  local U=CS.UnityEngine; local x=input.x*U.Screen.width/input.width; local y=(input.height-input.y)*U.Screen.height/input.height
  local p=U.Vector2(x,y); local camera=B.get(B.get(self.owner,'_rootCanvas'),'worldCamera')
  local function hit(r) return r and U.RectTransformUtility.RectangleContainsScreenPoint(r,p,camera) end
  local target
  if self.open then for _,button in ipairs(self.buttons) do if button.go.activeSelf and hit(button.rect) then target=button; break end end end
  if not target and hit(self.clockRect) then target=self.clockTarget end
  B.pointerBlocked=target~=nil or (self.open and hit(self.drawerRect)) or self.pending~=nil
  local down=input.left==true
  if down and not self.previousLeft then
    self.startX,self.startY=x,y
    self.pending=target and target.enabled and target.id or nil
    if self.open and not B.pointerBlocked then self.open=false; self.nextPaint=0 end
  elseif self.pending and self.startX and ((x-self.startX)^2+(y-self.startY)^2)>100 then self.pending=nil end
  if not down and self.previousLeft then
    local action=self.pending; self.pending=nil
    if action and target and target.enabled and target.id==action then
      if action=='toggle' then self.open=not self.open
      elseif action=='close' then self.open=false
      else actions(action); if action=='settings' or action=='timeline' or action=='video' then self.open=false end end
      self.nextPaint=0
    end
  end
  self.previousLeft=down
end
function E:updateTime(ui,model,input,actions)
  local top=B.get(ui,'_topBar'); local status=B.get(top,'m_currentBasicStatus'); local native=B.get(status,'container')
  local key=native or B.get(ui,'_groupTopBar')
  if not ui or not model.options.showTime or (DTNEXT_OVERLAY and DTNEXT_OVERLAY.visible) then
    if self.root or #self.edits>0 then self:destroy() end
    self.open=false; self.pending=nil; self.previousLeft=input.left==true; B.pointerBlocked=false; return
  end
  if (self.owner and self.owner~=ui) or (self.root and (self.layoutKey~=key or not B.alive(self.root))) then self:destroy() end
  if not self.root then
    if not self:sources(ui) then return end
    local ok,err=pcall(self.buildTime,self,ui,key,status,B.get(top,'_threePartStatusWithTime'))
    if not ok then self:destroy(); error(err,0) end
    if not self.root then return end
    self.previousLeft=input.left==true; self.pending=nil
  end
  local menu=B.get(ui,'_systemMenuPanel')
  if B.get(B.get(menu,'gameObject'),'activeInHierarchy',false) or not self.root.transform.parent.gameObject.activeInHierarchy then
    active(self.root,false); self.open=false; self.pending=nil; self.previousLeft=input.left==true; B.pointerBlocked=false; return
  end
  active(self.root,true)
  self:pointer(input,actions)
  if B.clock()>=self.nextPaint then self.nextPaint=B.clock()+.1; self:paint(model) end
end
local function stat(n)
  n=tonumber(n); if not n then return '—' end
  return n==math.floor(n) and string.format('%.0f',n) or string.format('%.2f',n):gsub('0+$',''):gsub('[.]$','')
end
function E:buildCard(ui)
  local U=CS.UnityEngine; local parent=B.get(ui,'_groupStatic')
  if not B.alive(parent) then return false end
  self.root=node(parent,'DTNext-EnemyCard',24,-230,430,260)
  image(self.root.transform,'Body',0,-110,430,150,nil,self.theme.panel)
  image(self.root.transform,'EnemyHeader',0,0,430,113,self.enemyBackground,self.enemyBackground and nil or self.theme.panel)
  if self.enemyIcon then image(self.root.transform,'EnemyIcon',18,-9,52,44,self.enemyIcon) end
  self.nameText=label(self,self.root.transform,'EnemyName',82,-7,330,35,26)
  self.hpText=label(self,self.root.transform,'EnemyHp',82,-46,330,32,24,true)
  image(self.root.transform,'HpTrack',82,-86,330,4,nil,self.theme.line)
  local fill; fill,self.hpFill=image(self.root.transform,'HpFill',82,-86,330,4,nil,self.theme.white)
  self.cells={}
  for i,name in ipairs({'攻击','防御','法抗','移速','重量','阻挡'}) do
    local x=18+((i-1)%3)*138; local y=118+math.floor((i-1)/3)*49
    local title=label(self,self.root.transform,'StatName'..i,x,-y,124,20,14); title.color=self.theme.muted; setText(title,name)
    self.cells[i]=label(self,self.root.transform,'StatValue'..i,x,-y-19,124,29,23,true)
  end
  self.inspectHint=label(self,self.root.transform,'InspectHint',18,-231,394,22,13); self.inspectHint.color=self.theme.muted
  self.inspectHint.resizeTextForBestFit=true; self.inspectHint.resizeTextMinSize=10; self.inspectHint.resizeTextMaxSize=13
  return true
end
function E:updateCard(ui,model)
  if (self.owner and self.owner~=ui) or (self.root and not B.alive(self.root)) then self:destroy() end
  local info=B.get(ui,'_characterInfo'); local menu=B.get(ui,'_systemMenuPanel')
  local blocked=(DTNEXT_OVERLAY and DTNEXT_OVERLAY.visible) or B.get(info,'isOpen',false)
    or B.get(B.get(menu,'gameObject'),'activeInHierarchy',false)
  if not ui or not model or blocked then if self.root then active(self.root,false) end; return end
  if not self.root then
    if not self:sources(ui) then return end
    local ok,err=pcall(self.buildCard,self,ui)
    if not ok then self:destroy(); error(err,0) end
    if not self.root then return end
  end
  B.placeEnemyCard(self.root,model.position)
  active(self.root,true); setText(self.nameText,model.name); setText(self.hpText,stat(model.hp)..' / '..stat(model.maxHp))
  local key=hotkey('enemyInspect','Z'); setText(self.inspectHint,key..' 查看中  ·  松开 '..key..' 收起')
  local ratio=model.maxHp and model.maxHp>0 and math.max(0,math.min(1,(model.hp or 0)/model.maxHp)) or 0
  local width=330*ratio
  if self.fillWidth~=width then self.hpFill.sizeDelta=CS.UnityEngine.Vector2(width,4); self.fillWidth=width end
  for i,value in ipairs({model.atk or '—',model.def or '—',model.res or '—',model.move or '—',model.weight or '—',model.block or '—'}) do setText(self.cells[i],stat(value)) end
end
DTNEXT_BATTLE_UI=E
return E
