-- Present legitimate enemy attributes on the native moving health-bar anchor.
-- Never modify the native slider, needToShow, visibility or combat state.
local B=DTNEXT_BATTLE
local M={name='enemy-hp',enabled=false,patched=0,failed=0}
local controller,ui,offset=nil,nil,0
local owned,boss={},nil
local SCAN_LIMIT,CREATE_LIMIT,ACTIVE_LIMIT=96,16,128
local maxFont=10
local Slider,Text,Object,Resources,template,BossPanel
local function get(o,k) return B.get(o,k) end
local function emit(kind,text) pcall(dtnext.emit,'enemy-hp',kind,text) end
local alive=B.alive
local function active(value) return alive(value) and get(get(value,'gameObject'),'activeInHierarchy')==true end
local function finite(value)
  local n=B.number(value)
  if n and n==n and math.abs(n)<math.huge then return n end
end
local function ready()
  if Slider then return true end
  local ok=pcall(function()
    local U=CS.UnityEngine
    Slider=CS.Torappu.Battle.UI.UIHudEnemyHpSlider
    BossPanel=CS.Torappu.Battle.UI.UIEnemyGiantBossInfoPanel
    Text,Object,Resources=U.UI.Text,U.Object,U.Resources
    B.privateAccess(CS.Torappu.UI.UITextSlider)
    B.privateAccess(Slider)
    B.privateAccess(BossPanel)
  end)
  if not ok then Slider=nil end
  return ok and Slider~=nil
end
local function source()
  if active(template) and alive(get(template,'font')) then return template end
  template=nil
  local texts=Resources.FindObjectsOfTypeAll(typeof(Text))
  B.each(texts,512,function(t)
    local go=get(t,'gameObject')
    if not template and active(t) and alive(get(t,'font'))
      and get(go,'name')~='DTNextEnemyHp' then template=t end
  end)
  return template
end
local function findArray()
  -- The default FindObjectsOfType overload excludes full-HP inactive bars.
  -- Unity's includeInactive overload keeps this search restricted to the scene.
  local ok,rows=pcall(function() return Object.FindObjectsOfType(typeof(Slider),true) end)
  if ok and rows then return rows end
  return Resources.FindObjectsOfTypeAll(typeof(Slider))
end
local function detach(entry)
  if entry and alive(entry.go) then pcall(function() entry.go:SetActive(false); Object.Destroy(entry.go) end) end
end
local function clear()
  for _,entry in pairs(owned) do detach(entry) end
  detach(boss)
  owned,boss,template,offset={},nil,nil,0
end
local function sceneAnchor(slider)
  local bar=get(slider,'_slider')
  local anchor=(alive(bar) and get(bar,'transform')) or get(slider,'transform')
  if not alive(anchor) then return end
  local parent=get(anchor,'parent')
  -- At full HP only the inner graphic/slider may be off. Attach to the
  -- nearest visible native follower, not to the object the game toggles.
  for _=1,4 do
    if not alive(parent) then return end
    if active(parent) then
      local width=finite(get(get(anchor,'rect'),'width'))
      if width and width>=2 then return parent,anchor,width end
      return
    end
    parent=get(parent,'parent')
  end
end
local function hp(enemy)
  if not alive(enemy) or get(enemy,'isAlive')~=true then return end
  local current,maximum=finite(get(enemy,'hp')),finite(get(enemy,'maxHp'))
  if current and maximum and current>0 and maximum>=1 and maximum<1e12 then
    return string.format('%.0f/%.0f',math.min(current,maximum),maximum)
  end
end
local function layoutMetrics(width,value,large)
  -- RectTransform units already scale with the native CanvasScaler/DPI.
  -- Bound the overlay to the bar width (within the shared canvas), including
  -- on short bars or long six/seven-digit Stronghold values.
  local w=math.max(20,math.min(large and 112 or 68,width*1.12))
  local size=math.floor(math.min(maxFont,large and 13 or 11,w/(math.max(#value,4)*.60)))
  return w,math.max(5,size)
end
local function updateLabel(entry,parent,anchor,width,value,large)
  local label=entry.label
  local rect=label.rectTransform
  local U=CS.UnityEngine
  local w,sz=layoutMetrics(width,value,large)
  if label.fontSize~=sz then label.fontSize=sz end
  if rect.sizeDelta.x~=w or rect.sizeDelta.y~=sz+3 then rect.sizeDelta=U.Vector2(w,sz+3) end
  if rect.parent~=parent then rect:SetParent(parent,false) end
  local r=anchor.rect
  rect.position=anchor:TransformPoint(U.Vector3(r.center.x,r.yMax+1.5,0))
  if label.text~=value then label.text=value end
end
local function present(entry,parent,anchor,width,value,large)
  if not parent or not value then detach(entry); return end
  local go
  local ok,out=pcall(function()
    if not entry or not alive(entry.go) or not alive(entry.label) then
      local sample=source(); if not sample then return end
      local U=CS.UnityEngine
      go=U.GameObject('DTNextEnemyHp')
      go:SetActive(false)
      go.layer=parent.gameObject.layer
      go:AddComponent(typeof(U.RectTransform))
      local label=go:AddComponent(typeof(Text))
      label.font=sample.font
      label.raycastTarget=false
      label.color=U.Color(1,.88,.85,.96)
      label.alignment=U.TextAnchor.MiddleCenter
      label.resizeTextForBestFit=false
      label.supportRichText=false
      label.horizontalOverflow=U.HorizontalWrapMode.Overflow
      label.verticalOverflow=U.VerticalWrapMode.Truncate
      local rect=label.rectTransform
      rect:SetParent(parent,false)
      rect.anchorMin=U.Vector2(.5,.5); rect.anchorMax=U.Vector2(.5,.5); rect.pivot=U.Vector2(.5,0)
      rect.localScale=U.Vector3.one; rect.localRotation=U.Quaternion.identity
      entry={label=label,go=go}
      updateLabel(entry,parent,anchor,width,value,large)
      go:SetActive(true)
      M.patched=M.patched+1
    else
      updateLabel(entry,parent,anchor,width,value,large)
    end
    return entry
  end)
  if ok then return out end
  detach(entry or (go and {go=go}))
  M.failed=M.failed+1
  if M.failed<=3 then emit('error',tostring(out)) end
end
local function existingText(slider)
  local current=get(slider,'_text')
  local value=get(current,'text')
  return active(current) and type(value)=='string' and value~=''
end
local function ordinary(slider,expected)
  if not alive(slider) or existingText(slider) then return end
  local enemy=get(slider,'m_enemy')
  if not enemy or (expected and enemy~=expected) then return end
  local value=hp(enemy)
  if not value then return end
  return enemy,value
end
local function soloBoss(c)
  if get(c,'isAutoChessMode')~=true then return false end
  local read=DTNEXT_STRONGHOLD_SOURCE
  if not read or not DTNEXT_CONTEXT then return false end
  local ok,context=pcall(function()
    if not DTNEXT_CONTEXT.localSession() then return end
    return read.context()
  end)
  local center=ok and context and get(context,'center')
  local mode=get(center,'modeId')
  local n=type(mode)=='string' and tonumber(mode:match('^mode_single_(%d+)$'))
  local self=finite(get(center,'selfPlayerIndex'))
  return (mode=='mode_single_funny' or (n and n>=1 and n<=20 and mode=='mode_single_'..n))
    and get(center,'inBossRound')==true and get(center,'isMultiPlayerHelp')==false
    and get(center,'inObMode')==false and self and self>=0
    and self==finite(get(center,'playerViewIndex'))
    and get(get(center,'battleStatus'),'battleFinished')==false,center
end
local function bossSlider(c,view)
  local yes,center=soloBoss(c)
  if not yes then return end
  local panel=get(view,'m_enemyBossInfo') or get(view,'_enemyBossInfo')
  if not active(panel) or get(panel,'isAttached')~=true or get(panel,'m_hideHpSlider')==true then return end
  local slider=get(panel,'_hpSlider')
  local bar=get(slider,'_slider')
  if not active(bar) or existingText(slider) then return end
  -- Same-version GiantBossInfoPanel binds an Entity through the native
  -- ObjectPtr. A raw Slider range alone is not evidence of an HP maximum.
  local pointer=get(panel,'m_ownerEntityPtr')
  local enemy=get(pointer,'isValid')==true and get(pointer,'obj') or nil
  if alive(enemy) then
    if get(enemy,'isAlive')==false then return end
    local exact=hp(enemy)
    if exact then return slider,exact,enemy end
  end
  local ratio=finite(get(get(center,'battleStatus'),'bossHpRatio'))
  if not ratio or ratio<0 or ratio>1 then
    local current,maximum=finite(get(bar,'value')),finite(get(bar,'maxValue'))
    if not current or not maximum or maximum<=0 or current<0 or current>maximum then return end
    ratio=current/maximum
  end
  if ratio<=0 then return end
  return slider,string.format('%.1f%%',100*ratio),enemy
end
function M:refresh()
  if not self.enabled then return end
  local c,view=B.context()
  if c~=controller or view~=ui then clear(); controller,ui=c,view end
  if not c or not view or get(c,'isPlaying')~=true or get(c,'isFinished')~=false or not ready() then
    clear()
    return
  end
  local bossBar,bossValue,bossEnemy=bossSlider(c,view)
  if bossBar then
    local p,a,w=sceneAnchor(bossBar); boss=present(boss,p,a,w,bossValue,true)
  else detach(boss); boss=nil end

  local activeEnemies,count={},0
  if boss and bossEnemy then activeEnemies[bossEnemy]=true end
  for slider,entry in pairs(owned) do
    local enemy,value=ordinary(slider,entry.enemy)
    local p,a,w=sceneAnchor(slider)
    local result=present(entry,p,a,w,not activeEnemies[enemy] and value or nil,false)
    if result then result.enemy=enemy; activeEnemies[enemy]=true; count=count+1 end
    owned[slider]=result
  end
  return activeEnemies,count
end
function M:frame()
  local now=B.clock()
  if now<(self.nextRefresh or 0) then return end
  self.nextRefresh=now+.1
  self:refresh()
end
function M:update()
  local activeEnemies,count=self:refresh()
  if not activeEnemies or count>=ACTIVE_LIMIT then return end
  local ok,rows=pcall(findArray)
  local n=ok and rows and finite(get(rows,'Length')) or 0
  if n<1 then offset=0; return end
  local created=0
  for _=1,math.min(n,SCAN_LIMIT) do
    local slider=rows[offset%n]; offset=(offset+1)%n
    if slider and not owned[slider] then
      local enemy,value=ordinary(slider)
      if value and not activeEnemies[enemy] then
        local p,a,w=sceneAnchor(slider)
        local entry=present(nil,p,a,w,value,false)
        if entry then
          entry.enemy=enemy; owned[slider]=entry; activeEnemies[enemy]=true; created=created+1
        end
      end
    end
    if created>=CREATE_LIMIT or created+count>=ACTIVE_LIMIT then break end
  end
end
function M:enable() self.enabled=true end
function M:disable()
  self.enabled=false
  clear()
  controller,ui,self.nextRefresh=nil,nil,nil
end
function M:configure(config)
  maxFont=math.max(8,math.min(16,finite(config and config.fontSize) or 10))
end
function M:status() return {enabled=self.enabled,patched=self.patched,failed=self.failed} end
return M
