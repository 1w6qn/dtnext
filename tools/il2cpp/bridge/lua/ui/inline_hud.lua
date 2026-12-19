local Context=assert(DTNEXT_CONTEXT)
-- The UI driver runs these bounded, contextual widgets on the Unity main thread.
-- Scene data is read-only. Full management pages borrow one native settings pane on demand.
local B=DTNEXT_BATTLE
local get=B.get
local H={}
H.__index=H
local combat={quickBattle=true,quickStats=true,quickBuffs=true,quickTimeline=true,quickVideo=true}
local routes={quickMaa='home',quickDaily='home',quickJournal='journal',quickStronghold='stronghold'}
local plugin=Context.plugin
local function method(o,k,...)
  local f=get(o,k)
  if type(f)=='function' then
    local ok,value=pcall(f,o,...)
    if ok then return value end
  end
end
local function num(n) return tonumber(n) or 0 end
local function metric(n)
  n=tonumber(n)
  if not n or n~=n or math.abs(n)>=math.huge then return '—' end
  if n>=1e6 then return string.format('%.2fM',n/1e6) end
  if n>=1e4 then return string.format('%.1fk',n/1000) end
  return string.format(n>=100 and '%.0f' or '%.1f',n)
end
local function value(n) return n==nil and '—' or tostring(n) end
local function clean(text,limit)
  text=tostring(text or ''):gsub('[%c]',' ')
  if #text<=limit then return text end
  while limit>0 and text:byte(limit+1)>=128 and text:byte(limit+1)<192 do limit=limit-1 end
  return text:sub(1,limit)..'…'
end
local function add(array,...)
  for i=1,select('#',...) do local v=select(i,...); if v then array[#array+1]=v end end
  return array
end
local function typeAt(path)
  local o=CS.Torappu
  for k in path:gmatch('[^.]+') do o=get(o,k) end
  return o
end
local function stateLive(o,requireResume)
  return B.alive(o) and get(get(o,'gameObject'),'activeInHierarchy')==true
    and (not requireResume or get(o,'isResumed')==true)
end
local function playing(c,ui)
  return B.alive(c) and get(c,'isFinished')==false and (get(c,'isPlaying')==true or get(c,'isPaused')==true or get(ui,'isPaused')==true)
end
local function blockingBattle(ui)
  local menu=get(ui,'_systemMenuPanel')
  return stateLive(menu) or get(get(ui,'_characterInfo'),'isOpen')==true
end
function H.new(M,U,C)
  return setmetatable({M=M,C=C,layout=DTNEXT_UI_HUD_LAYOUT.new(M,U),enabled=true,
    wanted={},native={},next=0,statsSkill=false,view={}},H)
end
function H:find(path,resumed,force)
  local stamp=B.clock()
  local old=self.native[path]
  if old and stateLive(old.value,resumed) then return old.value end
  if not force and old and stamp<old.next then return end
  local entry={next=stamp+1};self.native[path]=entry
  local kind=typeAt(path)
  if not kind then return end
  local ok,result=pcall(function()
    if resumed then B.privateAccess(CS.Torappu.UI.State) end
    B.privateAccess(kind)
    local all=CS.UnityEngine.Object.FindObjectsOfType(typeof(kind))
    local n=tonumber(get(all,'Length'))
    if not n or n>32 then return end
    local found
    for i=0,n-1 do
      if stateLive(all[i],resumed) then if found then return end;found=all[i] end
    end
    return found
  end)
  if ok then entry.value=result;return result end
end
local function homeReady()
  local p=get(CS.Torappu.UI,'UIPageController')
  local name=get(p,'activePageName')
  return get(p,'isTransiting')~=true and (not name or name=='home')
end
function H:findHome(force)
  if homeReady() then return self:find('UI.Home.HomeMainState',true,force) end
end
function H:findSettings() return self:find('UI.Setting.SettingState',true) end
function H:selectContext()
  local c,ui=B.context()
  if c then
    if stateLive(ui) then
      local auto=get(c,'isAutoChessMode')==true
      if auto then
        local countdown=self:find('UI.AutoChess.Battle.AutoChessBattleUICountdownPanel')
        local hud=self:find('UI.AutoChess.Battle.AutoChessBattleUIHUDInfoPanel')
        return {kind='stronghold',id=c,c=c,ui=ui,round=get(countdown,'_viewContainer'),info=get(hud,'_playerInfoView')}
      end
      if playing(c,ui) then return {kind='battle',id=c,c=c,ui=ui} end
    end
    -- A transitioning battle must not fall through to a stale menu instance.
    return
  end
  -- Reuse the already-active recruitment advice source. Do not scan unrelated
  -- scenes or open the settings screen over a player's live cost preview.
  local source=DTNEXT_RECRUIT_SOURCE
  if DTNEXT_TASKS and source and stateLive(source.owner,true) then
    local slot=method(source,'context')
    if slot and slot.owner==source.owner and slot.anchor and not slot.unsupportedReason then
      return {kind='recruit',id=slot.owner,slot=slot}
    end
    return
  end
  local home=self:findHome()
  if home then return {kind='home',id=home,home=home} end
  local journal=self.M.runCurrent and not self.M.runStale and self:find('UI.Roguelike.RoguelikeStatusBar')
  if journal and self.M.runCurrent and not self.M.runStale and self.layout:visibility(journal.transform) then
    return {kind='journal',id=journal,map=journal}
  end
end
function H:valid(ctx)
  return ctx and self.scope==ctx.id and not self.M.visible and self:validScene(ctx)
end
function H:validScene(ctx)
  if ctx.c then
    local c,ui=B.context()
    return ctx.c==c and ctx.ui==ui and stateLive(ui) and not blockingBattle(ui)
      and ((ctx.kind=='stronghold')==(get(c,'isAutoChessMode')==true))
      and get(c,'isFinished')~=true and (ctx.kind=='stronghold' or playing(c,ui))
  end
  if B.context() or get(get(CS.Torappu.UI,'UIPageController'),'isTransiting')==true then return false end
  if ctx.kind=='home' then return homeReady() and stateLive(ctx.home,true) end
  if ctx.kind=='recruit' then
    return DTNEXT_RECRUIT_SOURCE and DTNEXT_RECRUIT_SOURCE.owner==ctx.id and stateLive(ctx.id,true)
      and self.layout:visibility(ctx.slot.anchor,true)
  end
  return stateLive(ctx.map) and self.M.runCurrent~=nil and not self.M.runStale
end
-- Stronger than the local shortcut gate. Report only a positively identified,
-- interactable native home button from a fresh HUD pass, never a scene-name guess.
function H:verifiedInput()
  local m=self.M
  if self.kind~='home' or not self.scope or not self.enabled or self.error or m.inputError
    or self.settingsOpen or self.waitSettings or self.lease or m.visible or m.capture or m.importOpen
    or m.battleEdit or m.drag or self.layout.press or B.context() then return false end
  local age=B.clock()-(self.lastLayout or -math.huge)
  if not (age>=0 and age<=.55) then return false end
  local e=CS.UnityEngine
  local event=e.EventSystems.EventSystem.current
  if get(e.Application,'isFocused')~=true or get(event,'isActiveAndEnabled')~=true
    or get(get(event,'currentInputModule'),'isActiveAndEnabled')~=true
    or get(event,'alreadySelecting')~=false then return false end
  local controller=CS.Torappu.UI.UIPageController
  local page=get(controller,'activePage')
  if get(controller,'activePageName')~='home' or get(controller,'isTransiting')~=false
    or not B.alive(page) or page:IsInitialState()~=true or page:IsStateTransiting()~=false
    or not stateLive(self.scope,true) or get(self.scope,'page')~=page
    or get(get(get(self.scope,'gameObject'),'scene'),'isLoaded')~=true then return false end
  local args=page:GetArguments()
  if args and get(args,'isPreview')~=false then return false end
  if DTNEXT_MAA_MALL.blocked()~=false then return false end
  local slot=self.layout.slots['hud-entry']
  if not slot or not self.view['hud-entry'] or not self.layout:visibility(slot.anchor,true) then return false end
  local track=get(get(self.scope,'_settingTrackPoint'),'transform')
  local button=track:GetComponentInParent(typeof(e.UI.Button))
  return stateLive(button) and get(button,'transform')==slot.anchor
    and get(button,'isActiveAndEnabled')==true and get(button,'interactable')==true
    and button:IsInteractable()==true
end
function H:status()
  local ok,ready=pcall(self.verifiedInput,self)
  return {inputReady=ok and ready==true,enabled=self.enabled,context=self.kind,active=self.view,error=self.error or self.M.inputError,
    settingsPending=self.waitSettings~=nil or (self.settingsOpen~=nil and not self.M.visible)}
end
function H:flash(message)
  self.feedback=clean(message,140); self.feedbackUntil=B.clock()+3
end
function H:inputReady()
  if get(CS.UnityEngine.Application,'isFocused')==false then return false end
  if get(get(CS.Torappu.UI,'UIPageController'),'isTransiting')==true then return false end
  if self.lease and not self.layout:visibility(self.lease.host,true) then return false end
  local blocked=get(DTNEXT_MAA_MALL,'blocked')
  if blocked then
    local ok,showing=pcall(blocked)
    if ok and showing then return false end
  end
  return true
end
function H:action(run)
  return function()
    if not self:inputReady() then return end
    local ok,reason=pcall(run)
    if not ok then self:flash(reason) elseif type(reason)=='string' then self:flash(reason) end
    self.next=0
  end
end
function H:dock(ctx,id,anchor,rows,buttons,opt)
  local t=self.layout.transform(anchor)
  if not t then return end
  opt=opt or {}
  local targets={}
  for i,row in ipairs(rows) do targets[i]=clean(row,i==1 and 160 or 190) end
  local b={}
  for i,action in ipairs(buttons or {}) do
    local callback=action[2]
    b[i]={action[1],type(callback)=='function' and self:action(callback) or nil}
  end
  local mounted=self.layout:dock(id,{anchor=t,rows=targets,buttons=b,state=opt.state,
    w=opt.w,where=opt.where,preview=opt.preview,version=opt.version,battle=ctx.c~=nil,
    fontSize=opt.fontSize,density=opt.density,align=opt.align,
    valid=opt.valid or function() return self:valid(ctx) end},self.avoid)
  if mounted then self.view[id]=true end
  return mounted
end
function H:key(id)
  local mgr=self.C.manager()
  if self.M.touchEnabled or not mgr or not mgr.HotkeyLabel then return '' end
  return '  '..mgr:HotkeyLabel(id,true)
end
function H:enableChild(flag)
  local mgr=assert(self.C.manager(),'插件未就绪')
  local cfg=mgr:Get('battle')
  if not cfg.enabled then assert(mgr:SetEnabled('battle',true)) end
  if flag then assert(mgr:SetOption('battle',flag,true)) end
end
function H:toggle(key)
  self.wanted[key]=not self.wanted[key]
  if self.wanted[key] and combat[key] and key~='quickStats' and key~='quickBuffs' then
    -- Use the same native control lane, not overlapping subwindows.
    for _,id in ipairs({'quickBattle','quickTimeline','quickVideo'}) do if id~=key then self.wanted[id]=false end end
  end
  self.deleteFrame=nil;self.feedback=nil;self.feedbackUntil=nil
  self.layout:cancel(self.layout.down);self.next=0
end
function H:open(key)
  if key=='overlayToggle' then
    if self.settingsOpen or self.waitSettings or self.M.visible then self:closeSettings();return true end
    self.enabled=not self.enabled;self.layout:destroy();self.view={};self.next=0;return true
  end
  if not self:inputReady() then return false end
  if key=='quickBindings' then
    if self.M.touchEnabled then return false end
    if self.settingsOpen or self.waitSettings then self:closeSettings();return true end
    return self:requestSettings('hotkeys')
  end
  if self.settingsOpen or self.waitSettings then return false end
  local ctx=self:selectContext()
  if not ctx or (combat[key] and ctx.kind~='battle' and ctx.kind~='stronghold')
    or (combat[key] and not playing(ctx.c,ctx.ui))
    or (not combat[key] and routes[key]~=ctx.kind) or not self:validScene(ctx) then return false end
  self.enabled=true
  if self.scope~=ctx.id or self.kind~=ctx.kind then self:changeScope(ctx) end
  self:toggle(key)
  return true
end
-- Visually mute just the two native OpenServer badge graphics. Keeping their
-- active state untouched lets the native binding continue to track eligibility.
local function isDescendant(child,parent)
  if not child or not parent then return false end
  local t=get(child,'parent')
  for _=1,16 do
    if not t then return false end
    if t==parent then return true end
    t=get(t,'parent')
  end
  return false
end
function H:restoreQuietOpenServer()
  for _,group in pairs(self._quietOpenServerGroups or {}) do
    if B.alive(group) then
      pcall(function() group.alpha=1; CS.UnityEngine.Object.Destroy(group) end)
    end
  end
  self._quietOpenServerGroups=nil
end
function H:quietOpenServer(home)
  if not B.alive(home) or not Context.managedMaxedDisplay or Context.managedMaxedDisplay()~=true then
    self:restoreQuietOpenServer()
    return
  end
  local normal=get(get(home,'_openServerEntry'),'transform')
  local compact=get(get(home,'_openServerEntryLittle'),'transform')
  if not normal or not compact then self:restoreQuietOpenServer(); return end
  if not self.quietOpenServerAccess then
    local ok=pcall(function() B.privateAccess(CS.Torappu.UI.UIHomeThemeTrackPoint) end)
    if not ok then self:restoreQuietOpenServer(); return end
    self.quietOpenServerAccess=true
  end
  self._quietOpenServerGroups=self._quietOpenServerGroups or {}
  local seen={}
  for _,key in ipairs({'_OpenServerTrackPoint','_openServerLittleTrackPoint'}) do
    local badge=get(home,key)
    local injected=get(badge,'m_useInjectTrackPoint')
    local go=get(badge,injected==true and 'm_injectTrackPoint' or 'm_trackPoint')
    local t=get(go,'transform')
    local container=get(badge,'_pointContainer')
    if B.alive(go) and t~=normal and t~=compact and isDescendant(t,container)
      and not isDescendant(normal,t) and not isDescendant(compact,t) then
      seen[go]=true
      if not B.alive(self._quietOpenServerGroups[go]) then
        local ok,group=pcall(function()
          local kind=typeof(CS.UnityEngine.CanvasGroup)
          if B.alive(go:GetComponent(kind)) then return end
          local visual=go:AddComponent(kind)
          visual.alpha=0
          return visual
        end)
        if ok and B.alive(group) then self._quietOpenServerGroups[go]=group end
      end
    end
  end
  for go,group in pairs(self._quietOpenServerGroups) do
    if not seen[go] then
      if B.alive(group) then pcall(function() group.alpha=1; CS.UnityEngine.Object.Destroy(group) end) end
      self._quietOpenServerGroups[go]=nil
    end
  end
end
local function restoreMissionGroup(group)
  if B.alive(group) then
    pcall(function()
      group.alpha=1;group.interactable=true;group.blocksRaycasts=true
      CS.UnityEngine.Object.Destroy(group)
    end)
  end
end
function H:restoreMissionView()
  for _,group in pairs(self.quietMissionGroups or {}) do restoreMissionGroup(group) end
  self.quietMissionGroups=nil
end
local function nativeList(list)
  local count=B.number(get(list,'Count'))
  if not count or count<0 or count>16 then return {} end
  local out={}
  for i=0,count-1 do out[#out+1]=list[i] end
  return out
end
function H:quietMissionView(state)
  local function valid()
    return stateLive(state,true) and not self.M.visible and not B.context()
      and get(get(CS.Torappu.UI,'UIPageController'),'isTransiting')~=true
      and Context.managedMaxedDisplay and Context.managedMaxedDisplay()==true
  end
  if not valid() then self:restoreMissionView(); return end
  local ok,bookSettings=pcall(function()
    local types=CS.Torappu.UI.Mission
    if not self.quietMissionAccess then
      B.privateAccess(types.MissionBookSimpleView);B.privateAccess(types.MissionBookTagTab)
      B.privateAccess(types.MainMissionSimpleView);B.privateAccess(types.MissionSinglePage)
      self.quietMissionAccess=true
    end
    local book=get(state,'_bookView')
    if not stateLive(book) or book:GetType()~=typeof(types.MissionBookSimpleView) then return end
    local targets={}
    local enums=CS.Torappu.Mission.MissionPageType
    local daily,weekly=B.enum(get(enums,'DAILYMISSION')),B.enum(get(enums,'WEEKLYMISSION'))
    for _,tab in ipairs(nativeList(get(book,'m_tagList'))) do
      local kind=B.enum(get(tab,'pageType'))
      if kind~=nil and (kind==daily or kind==weekly) then
        local badge,hotspot=get(tab,'_trackPoint'),get(tab,'_hotspot')
        local t=get(badge,'transform')
        if B.alive(badge) and hotspot and t~=hotspot and not isDescendant(hotspot,t)
          and isDescendant(t,get(tab,'transform')) then targets[badge]=false end
      end
    end
    local subPanel
    for _,page in ipairs(nativeList(get(book,'m_pageList'))) do
      if stateLive(page) and get(page,'isDisplay')==true and page:GetType()==typeof(types.MainMissionSimpleView) then
        if subPanel then return end
        local right=get(page,'_rightPanel')
        local rightGo=get(right,'gameObject')
        local left=get(get(page,'_mainMissionTask'),'transform')
        if B.alive(rightGo) and left and left~=right and not isDescendant(left,right)
          and isDescendant(right,get(page,'transform')) then subPanel=rightGo end
      end
    end
    if subPanel then targets[subPanel]=true end
    return {targets=targets,anchor=get(book,'_tagContainer'),sub=subPanel~=nil}
  end)
  if not ok or not bookSettings or not next(bookSettings.targets) then self:restoreMissionView(); return end
  local label=self.showFullMission and '恢复清爽任务' or (bookSettings.sub and '显示完整支线' or '恢复日周提醒')
  local mounted=self:dock({id=state},'quiet-mission',bookSettings.anchor,{},{{label,function()
    if not valid() then self:restoreMissionView(); return end
    self.showFullMission=not self.showFullMission
    self:restoreMissionView()
  end}},{w=174,where={'below','above','right','left'},valid=valid})
  if not mounted or self.showFullMission then self:restoreMissionView(); return end
  self.quietMissionGroups=self.quietMissionGroups or {}
  for go,group in pairs(self.quietMissionGroups) do
    if bookSettings.targets[go]==nil or not B.alive(group) then
      restoreMissionGroup(group);self.quietMissionGroups[go]=nil
    end
  end
  for go,blockUI in pairs(bookSettings.targets) do
    if not B.alive(self.quietMissionGroups[go]) then
      local attached,group=pcall(function()
        local kind=typeof(CS.UnityEngine.CanvasGroup)
        if B.alive(go:GetComponent(kind)) then return end
        local visual=go:AddComponent(kind)
        visual.alpha=0
        if blockUI then visual.interactable=false;visual.blocksRaycasts=false end
        return visual
      end)
      if attached and B.alive(group) then self.quietMissionGroups[go]=group end
    end
  end
end
function H:changeScope(ctx)
  self:restoreQuietOpenServer()
  self:restoreMissionView()
  self.headDpsSliders=nil;self.headDpsScene=nil;self.nextHeadDpsScan=nil
  self.layout:destroy()
  self.lastRound=nil;self.scope=ctx and ctx.id
  self.kind=ctx and ctx.kind
  self.wanted={};self.frameSession=nil;self.framePoint=nil;self.statsSkill=false;self.controlDeck=nil
  self.buffOffset=0;self.buffFilter=1;self.statOffset=0;self.statOrder='damage';self.deleteFrame=nil;self.waveGroup=nil;self.feedback=nil;self.feedbackUntil=nil;self.alertAt=nil;self.alert=nil;self.enemyBar=nil;self.enemyUid=nil
end
local function battleAnchors(self,ctx)
  local top=get(ctx.ui,'_topBar')
  local status=get(top,'m_currentBasicStatus')
  local x=self.layout.transform
  local bar=x(get(status,'container'))
  local speed=x(get(top,'_speedSwitcher')) or x(get(top,'speedSwitcher'))
  local pause=x(get(top,'_pauseUIButton')) or x(get(top,'pauseUIButton'))
  local costs=x(get(ctx.ui,'_costPanel'))
  add(self.avoid,bar,speed,pause,costs,x(get(ctx.ui,'_enemyBossInfo')),x(get(ctx.ui,'m_enemyBossInfo')),
    x(get(status,'goBossCountDownNormal')),x(get(status,'goBossCountDownRed')),x(get(status,'practiceHint')))
  return bar,speed,pause
end
function H:clearEnemy()
  self.enemyBar=nil;self.enemyUid=nil;self.nextEnemyScan=nil;self.view.inspect=nil
  self.layout:release('inspect')
end
function H:healthAnchor(enemy,uid)
  local slider=self.enemyBar
  if self.enemyUid==uid and stateLive(slider) and get(slider,'m_enemy')==enemy then
    return self.layout.transform(slider)
  end
  local now=B.clock()
  if self.enemyUid==uid and now<(self.nextEnemyScan or 0) then return end
  self.enemyUid=uid;self.enemyBar=nil;self.nextEnemyScan=now+.5
  local ok,result=pcall(function()
    local kind=CS.Torappu.Battle.UI.UIHudEnemyHpSlider
    B.privateAccess(kind)
    local all=CS.UnityEngine.Object.FindObjectsOfType(typeof(kind))
    local found
    if all.Length>2048 then return end
    for i=0,all.Length-1 do
      local item=all[i]
      if stateLive(item) and get(item,'m_enemy')==enemy then
        if found then return end
        found=item
      end
    end
    return found
  end)
  if ok and result then self.enemyBar=result;return self.layout.transform(result) end
end
function H:inspect(ctx,bar)
  local p=plugin('enemy-inspector')
  local d=get(p,'info')
  local target=get(p,'enemy')
  if not d or not p.enabled or p.controller~=ctx.c or not target or get(target,'instanceUid')~=p.uid
    or get(target,'isAlive')~=true then return end
  local hp=self:healthAnchor(target,p.uid)
  local rows={clean(d.name,38)..'   '..metric(d.hp)..' / '..metric(d.maxHp),
    '攻击 '..metric(d.atk)..'   防御 '..metric(d.def)..'   法抗 '..value(d.res),
    '移速 '..value(d.move)..'   重量 '..value(d.weight)..'   阻挡 '..value(d.block)}
  local left=d.position=='left-top' or d.position=='left-middle'
  local side=left and 'left' or 'right'
  local pos=d.position=='left-middle' or d.position=='right-middle' or get(plugin('enemy-hp'),'enabled')
  if hp then
    B.privateAccess(typeAt('UI.UITextSlider'))
    add(self.avoid,self.layout.transform(get(self.enemyBar,'_text')))
  end
  if hp and self:dock(ctx,'inspect',hp,rows,nil,{w=284,state='warn',
    where=pos and {side,'above','below'} or {'above',side,'below'}}) then return end
  -- Some enemies intentionally have no visible HP bar. In that case their
  -- identity belongs in the native enemy counter rather than a detached card.
  self:dock(ctx,'inspect',bar,rows,nil,{w=302,state='warn',where={left and 'left-below' or 'right-below',side,'below'}})
end
function H:clock(ctx,bar)
  local p=plugin('battle-tools')
  if not get(p,'enabled') or p.controller~=ctx.c or not get(p.options,'showTime') then return end
  if B.alive(get(get(p,'panel'),'root')) then return end
  local current=get(get(ctx.ui,'_topBar'),'m_currentBasicStatus')
  if stateLive(get(current,'remainingTimeText')) then return end
  local t=p.hud and p.hud.time
  if t and bar then
    self:dock(ctx,'clock',bar,{DTNEXT_BATTLE_UI.clock(t)},nil,{w=78,where={'right','left','below'}})
  end
end
function H:operatorDps(ctx,meter)
  if not get(meter,'headEnabled') or not method(meter,'headScope',ctx.c) then return end
  local at=B.time(ctx.c)
  if type(at)~='number' then return end
  local now=B.clock()
  if self.headDpsScene~=ctx.id or now>=(self.nextHeadDpsScan or 0) then
    self.headDpsScene=ctx.id;self.nextHeadDpsScan=now+.5;self.headDpsSliders={}
    local ok,bars=pcall(function()
      local kind=CS.Torappu.Battle.UI.UIHudCharHpSlider
      B.privateAccess(kind)
      local all=CS.UnityEngine.Object.FindObjectsOfType(typeof(kind))
      if all.Length>512 then return {} end
      local rows={}
      for i=0,all.Length-1 do rows[#rows+1]=all[i] end
      return rows
    end)
    if ok then self.headDpsSliders=bars end
  end
  local seen,duplicates={},{}
  for _,slider in ipairs(self.headDpsSliders or {}) do
    if stateLive(slider) and get(slider,'needToShow')==true then
      local unit=get(slider,'m_char')
      local id=B.number(get(unit,'instanceUid'))
      if id and id>0 and get(unit,'isAlive')==true then
        if seen[id] then duplicates[id]=true else seen[id]={slider=slider,unit=unit} end
      end
    end
  end
  local ids={}
  for id in pairs(seen) do if not duplicates[id] then ids[#ids+1]=id end end
  table.sort(ids)
  local shown=0
  for _,id in ipairs(ids) do
    local row=seen[id]
    local dps=method(meter,'headDps',ctx.c,row.unit,at)
    if dps and self:dock(ctx,'operator-dps-'..id,row.slider,{'DPS '..metric(dps)},nil,
      {w=92,where={'above'},state='live',density='compact',fontSize=12}) then
      shown=shown+1
      if shown>=12 then break end
    end
  end
end
function H:stats(ctx,bar)
  local meter=plugin('battle-stats')
  local wanted=self.wanted.quickStats
  if not wanted and not get(meter,'enabled') then return end
  local bound=self:key('quickStats')
  local s=meter and get(meter,'battle')
  local same=s and get(s,'controller')==ctx.c and get(meter,'enabled')==true
  local d
  if same then
    if wanted then d=method(meter,'view',self.statOrder or 'damage',self.statsSkill and 0 or self.statOffset,3)
    else
      -- Avoid sorting and allocating the entire operator roster on every tick.
      d={status='running',damage=s.damage,healing=s.heal,partial=s.partial or num(s.omitted)>0
        or num(s.callbackDrops)>0 or num(s.decodeErrors)>0 or num(s.missingTiming)>0}
    end
  end
  local rows,state={},'normal'
  local actions={}
  if d and d.status=='running' then
    local total=metric(d.damage); local heal=metric(d.healing)
    rows[1]='总伤 '..total..'  /  总治疗 '..heal..(d.partial and '  ·  部分' or '')
    state=d.partial and 'warn' or 'live'
    if wanted then
      local page=d
      if self.statsSkill then
        local skill=method(meter,'skillView',self.statOffset,3) or {}
        page=skill
        if skill.partial and not d.partial then rows[1]=rows[1]..'  ·  部分';state='warn' end
        for _,r in ipairs(skill.rows or {}) do
          rows[#rows+1]=clean(r.name,24)..' · '..clean(r.skillName,24)..'  '..metric(r.damage)..'  杀 '..value(r.kills)
              ..'  DPS '..metric(r.avgDps)..'  HPS '..metric(r.avgHps)
        end
        if #rows==1 then rows[2]='等待原生技能记录' end
      else
        for _,r in ipairs(d.rows or {}) do
          rows[#rows+1]=clean(r.name,26)..'   DPS '..metric(r.avgDps)..'   HPS '..metric(r.avgHps)
              ..'   峰值 '..metric(r.peakDps)..'/'..metric(r.peakHps)
        end
        if #rows==1 then rows[2]='等待原生伤害／治疗事件' end
      end
      actions[1]={self.statsSkill and '整场' or '技能',function()
        self.statsSkill=not self.statsSkill;self.statOffset=0
      end}
      if not self.statsSkill then
        actions[#actions+1]={self.statOrder=='damage' and '按治疗' or '按伤害',function()
          self.statOrder=self.statOrder=='damage' and 'healing' or 'damage'; self.statOffset=0
        end}
      end
      if page.nextOffset or self.statOffset>0 then
        actions[#actions+1]={page.nextOffset and '下一组' or '首组',function() self.statOffset=page.nextOffset or 0 end}
      end
    end
  else
    rows[1]=get(meter,'error') and '输出统计不可用' or (get(meter,'enabled') and '等待本场统计' or '输出统计未启用')
    if wanted and not get(meter,'enabled') and meter then
      actions[1]={'启用',function() self:enableChild('statsEnabled') end}
    end
  end
  if wanted and same and method(meter,'headScope',ctx.c) then
    actions[#actions+1]={meter.headEnabled and '关闭头顶DPS' or '开启头顶DPS',function()
      meter.headEnabled=not meter.headEnabled
      if not meter.headEnabled then
        s.headMeters={};s.headCount=0
      end
      self.nextHeadDpsScan=0;self.next=0
    end}
  end
  if wanted or self.M.touchEnabled then
    actions[#actions+1]={wanted and '收起' or '统计',function() self:toggle('quickStats') end}
  else rows[1]=rows[1]..bound end
  local mgr=self.C.manager()
  local style=mgr and mgr:Get('battle-stats') or {}
  self:dock(ctx,'combat-stats',bar,rows,actions,{w=wanted and 406 or 290,
    where=DTNEXT_UI_HUD_LAYOUT.statsSlots(style.position),state=state,
    align=style.align,density=style.density,fontSize=style.fontSize})
end
function H:buffs(ctx,bar)
  local p=plugin('battle-buffs')
  local data=get(p,'enabled') and get(p,'controller')==ctx.c and get(p,'data') or nil
  local wanted=self.wanted.quickBuffs
  if not wanted and not (data and num(get(p,'untilTime',0))>B.clock()) then return end
  local rows,actions={},{}
  if data then
    local n=data.counts or {}
    rows[1]=string.format('%s  词条 %d  ·  编队 %d  ·  在场 %d',data.late and '增益（较晚采样）' or '入场增益',
      num(n.global),num(n.card),num(n.unit))
    if #(data.issues or {})>0 then rows[1]=rows[1]..' · 部分' end
    local effects=data.rows or {}
    if wanted then
      local groups={'all','global','card','unit'}
      local names={'全部','词条','编队','在场'}
      local filter=self.buffFilter or 1
      if filter>1 then
        local keep={}
        for _,row in ipairs(effects) do if row.group==groups[filter] then keep[#keep+1]=row end end
        effects=keep
      end
      local count=#effects
      if count==0 then rows[2]='此组暂无已读取的效果' end
      actions[1]={names[filter],function() self.buffFilter=filter%4+1;self.buffOffset=0 end}
      local offset=math.min(self.buffOffset or 0,math.max(0,math.floor((count-1)/3)*3))
      for i=offset+1,math.min(count,offset+3) do
        local row=effects[i]
        rows[#rows+1]=clean(row.target and (row.target..'  /  ') or '',23)..clean(row.key or '无标识',65)
          ..(row.stacks and (' ×'..row.stacks) or '')..(row.remaining and string.format(' %.1fs',row.remaining) or '')
      end
      if count>3 then actions[2]={'下一组',function() self.buffOffset=(offset+3)% (math.ceil(count/3)*3) end} end
    elseif data.preview then rows[2]=data.preview end
  else
    rows[1]=get(p,'error') and '入场增益不可用' or (get(p,'enabled') and '等待下次入场采样' or '入场增益未启用')
    if wanted and p and not get(p,'enabled') then actions[1]={'启用',function() self:enableChild('buffsEnabled') end} end
  end
  if not wanted then rows[1]=rows[1]..self:key('quickBuffs') end
  if wanted or self.M.touchEnabled then
    actions[#actions+1]={wanted and '收起' or '增益',function() self:toggle('quickBuffs') end}
  end
  self:dock(ctx,'combat-buffs',bar,rows,actions,{w=wanted and 370 or 318,where={'right-below','right','above'},state=data and 'live' or 'normal'})
end
local function controlScope(ctx)
  if ctx.kind~='battle' or not B.controlScope then return false,false,'当前模式只读，无法逐帧、调速或保存' end
  return B.controlScope(ctx.c)
end
function H:controls(ctx,speed,pause)
  local actions={}
  local key=self.wanted.quickBattle
  local target=speed or pause
  local solo,practice,why=controlScope(ctx)
  if DTNEXT_TASKS and plugin('maa') and plugin('maa').enabled and self.C.manager() then
    local ok,job=pcall(plugin('maa').clientOwner,plugin('maa'))
    if ok and job then
      self:dock(ctx,'task-control',target,{},{{'接管',function()
        local _,message=DTNEXT_TASKS.takeover();return message
      end}},{w=100,where={'above','left','right','below'},state='warn'})
    end
  end
  if key and not solo then
    self:dock(ctx,'battle',target,{why},{{'收起',function() self:toggle('quickBattle') end}},
      {w=356,where={'right-below','below','left'},state='warn'})
    return
  end
  if key then
    local tool=plugin('battle-tools')
    local enabled=get(tool,'enabled')==true and get(tool,'controller')==ctx.c and playing(ctx.c,ctx.ui)
    if enabled then
      local view=practice and (self.controlDeck or 1) or 3
      local lists={{{'常规','normal'},{'单帧','single'},{'双帧','double'},{'推进','step'}},
        {{'按住','hold'},{'松开','release'},{'血量','hp'},{'选敌','inspect'}},
        {{'还原','speed-reset'},{'3×','speed3','allow3x'},{'16×','speed16','allow16x'}}}
      for _,a in ipairs(lists[view]) do
        actions[#actions+1]={a[1],(not a[3] or get(tool.options,a[3])==true) and function()
          if get(tool,'controller')==ctx.c and get(tool,'enabled')==true then
            local ok,reason=tool:action(a[2]);if ok==false then return reason end
          end
        end or nil}
      end
      if practice then actions[#actions+1]={'更多',function() self.controlDeck=view%#lists+1 end} end
    elseif tool and not tool.enabled then
      actions[1]={'启用',function() self:enableChild(self.C.manager().battleEnableKeys['battle-tools']) end}
    end
    actions[#actions+1]={'收起',function() self:toggle('quickBattle') end}
    local rows={'战斗辅助  /  '..(enabled and ({normal='常规',single='单帧',double='双帧',hold='按住运行',release='松开运行'})[tool.mode] or '未启用'),
      get(tool,'hud') and tool.hud.time and ('作战时间 '..DTNEXT_BATTLE_UI.clock(tool.hud.time,true)..'   逻辑帧 '..value(tool.hud.tick))
        or '战斗中可调速或按帧推进'}
    if not practice then rows[2]=why end
    self:dock(ctx,'battle',target,rows,actions,{w=340,where={'right-below','below','left'},state='focus',version=tostring(self.controlDeck)})
  elseif self.M.touchEnabled and not (self.wanted.quickTimeline or self.wanted.quickVideo) then
    local entry={
      {'统计',function() self:toggle('quickStats') end},
      {'增益',function() self:toggle('quickBuffs') end},
    }
    if solo then
      table.insert(entry,1,{'辅助',function() self:toggle('quickBattle') end})
      if practice then entry[#entry+1]={'存档',function() self:toggle('quickTimeline') end} end
      entry[#entry+1]={'录制',function() self:toggle('quickVideo') end}
    end
    self:dock(ctx,'battle-entry',target,{},entry,{w=solo and 340 or 168,where={'right-below','below','left'}})
  end
end
function H:timeline(ctx,pause)
  if not self.wanted.quickTimeline then return end
  local _,practice,reason=controlScope(ctx)
  if not practice then
    self:dock(ctx,'combat-timeline',pause,{reason},{{'收起',function() self:toggle('quickTimeline') end}},
      {w=362,where={'right-below','below','left'},state='warn'})
    return
  end
  local p=plugin('battle-timeline')
  local d=get(p,'enabled') and method(p,'view') or {}
  local points=d.points or {}
  if d.sessionId~=self.frameSession then self.frameSession=d.sessionId;self.framePoint=nil;self.deleteFrame=nil end
  local selected,index
  for i,point in ipairs(points) do if point.id==self.framePoint then selected,index=point,i end end
  if not selected and #points>0 then index=#points; selected=points[index]; self.framePoint=selected.id end
  if #points==0 then self.framePoint=nil end
  local rows={string.format('帧存档  /  %s 帧    %d / %d',value(d.tick),#points,d.limit or 24)}
  if selected then rows[#rows+1]=string.format('%d/%d  ·  第 %d 帧  ·  分支 %s',index,#points,selected.tick,value(selected.branchId)) end
  local name=self.feedbackUntil and self.feedbackUntil>B.clock() and self.feedback or d.message
  if not name then name=not get(p,'enabled') and '仅本机单人演习。请先启用帧存档。'
    or (d.capturing and '正在获取画面') or (d.canPause and '先暂停，再保存或读取') end
  if name and name~='' then rows[#rows+1]=name end
  local active=get(p,'enabled') and not d.busy and not d.capturing
  local function perform(kind,id)
    local _,allowed,why=controlScope(ctx)
    assert(allowed,why)
    local fresh=assert(method(p,'view'),'帧存档状态已变化')
    assert(get(p,'enabled') and d.sessionId==fresh.sessionId and not fresh.busy and not fresh.capturing,'帧存档状态已变化')
    if id then
      local matched=false
      for _,point in ipairs(fresh.points or {}) do
        if point.id==id and point.tick==selected.tick then matched=true;break end
      end
      assert(matched and self.framePoint==id,'帧存档已变化')
    end
    assert((kind=='pause' and fresh.canPause) or (kind=='save' and fresh.canSave)
      or (id and fresh.canAct),'当前不可执行')
    local ok,reason=p:action(kind,id); assert(ok,reason)
    if kind=='save' or kind=='delete' then self.framePoint=nil end
    self.deleteFrame=nil
    return reason
  end
  local buttons={}
  if not get(p,'enabled') and p then buttons[#buttons+1]={'启用',function() self:enableChild('timelineEnabled') end} end
  if get(p,'enabled') then
    buttons[#buttons+1]={d.canPause and '暂停' or '保存',active and (d.canPause or d.canSave)
      and function() return perform(d.canPause and 'pause' or 'save') end or nil}
    buttons[#buttons+1]={'切换帧',#points>=2 and active and function()
      self.framePoint=points[index%#points+1].id;self.deleteFrame=nil;self.feedbackUntil=nil
    end or nil}
    if selected and active and d.canAct then
      buttons[#buttons+1]={'读取',function() return perform('jump',selected.id) end}
      buttons[#buttons+1]={'分支',function() return perform('fork',selected.id) end}
      local armed=self.deleteFrame==selected.id and self.deleteSession==d.sessionId and B.clock()<self.deleteUntil
      buttons[#buttons+1]={armed and '确认删' or '删除',function()
        if armed and B.clock()<self.deleteUntil then return perform('delete',selected.id) end
        self.deleteFrame=selected.id;self.deleteSession=d.sessionId;self.deleteUntil=B.clock()+3
        return '再次点「确认删」删除第 '..selected.tick..' 帧'
      end}
    end
  end
  buttons[#buttons+1]={'收起',function() self:toggle('quickTimeline') end}
  local preview
  if selected and p and d.canAct and not d.busy then
    local ok,texture,width,height=pcall(p.thumbnail,p,selected.id)
    if ok and texture then preview={texture=texture,width=width,height=height} end
  end
  local opt={w=340,where={'right-below','below','left'},state=d.busy and 'warn' or 'focus',preview=preview,
    version=table.concat({value(d.sessionId),value(self.framePoint),tostring(d.canPause)},':')}
  if not self:dock(ctx,'combat-timeline',pause,rows,buttons,opt) and preview then
    opt.preview=nil;self:dock(ctx,'combat-timeline',pause,rows,buttons,opt)
  end
end
function H:video(ctx,speed)
  local p=DTNEXT_BATTLE_VIDEO
  if not self.wanted.quickVideo and not get(p,'session') then return end
  local solo,_,why=controlScope(ctx)
  if not solo and not get(p,'session') then
    self:dock(ctx,'combat-video',speed,{why},{{'收起',function() self:toggle('quickVideo') end}},
      {w=356,where={'right-below','below','left'},state='warn'})
    return
  end
  local d=method(p,'status') or {}
  local rows={}
  local buttons={}
  if d.recording then
    local seconds=math.max(0,math.floor(B.clock()-num(get(get(p,'session'),'start',B.clock()))))
    rows[1]=string.format('●  录制   %02d:%02d',math.floor(seconds/60),seconds%60)
  else rows[1]=d.active and '正在保存作战视频' or (d.path and '作战视频已导出' or '作战视频') end
  if self.wanted.quickVideo then
    rows[2]=(self.feedbackUntil and self.feedbackUntil>B.clock() and self.feedback) or d.error
      or (d.recording and '离开本场时自动保存' or (d.canStart and '仅录制此战 · 不录制声音'
      or (d.path and 'AVI · 可复制保存路径' or '进入本机单人战斗后可录制')))
    buttons[1]={d.recording and '停止并保存' or '录制', (d.recording or d.canStart) and function()
      local s=assert(method(p,'status'),'录制状态不可用')
      if d.recording and s.recording then p:stop('已停止录制')
      elseif not d.recording and s.canStart then p:start(); self.wanted.quickVideo=false
      else error('录制状态已变化',0) end
    end or nil}
    local cfg=self.C.manager():Get('battle')
    if cfg and not cfg.enabled and not d.active then
      buttons[1]={'启用战斗插件',function() self:enableChild() end}
    end
    if d.path then buttons[#buttons+1]={'复制路径',function()
      local s=method(p,'status')
      if s and s.path and s.path==d.path then CS.UnityEngine.GUIUtility.systemCopyBuffer=s.path;return '路径已复制' end
    end} end
    buttons[#buttons+1]={'收起',function() self:toggle('quickVideo') end}
  end
  self:dock(ctx,'combat-video',speed,rows,buttons,{w=self.wanted.quickVideo and 336 or 128,
    where=self.wanted.quickVideo and {'right-below','below','left'} or {'left','below','right','above'},
    state=d.recording and 'record' or 'focus',version=tostring(d.recording)})
end
function H:battle(ctx)
  local bar,speed,pause=battleAnchors(self,ctx)
  self:inspect(ctx,bar);self:clock(ctx,bar)
  self:operatorDps(ctx,plugin('battle-stats'))
  self:timeline(ctx,pause or speed);self:controls(ctx,speed,pause);self:video(ctx,speed or pause)
  local camera=plugin('battle-camera')
  if get(camera,'enabled') and camera.showStatus and get(camera.session,'controller')==ctx.c then
    self:dock(ctx,'battle-camera',pause or speed,{self.M.touchEnabled and '自由相机' or '自由相机  ·  F10 退出  /  Home 复位'},nil,
      {w=self.M.touchEnabled and 102 or 254,where={'below','left-below','right-below','left','right'},state='focus'})
  end
  if self.wanted.quickBuffs and not self.wanted.quickStats then
    self:buffs(ctx,bar);self:stats(ctx,bar)
  else self:stats(ctx,bar);self:buffs(ctx,bar) end
end
local function maaLine(p,key,title)
  local s=method(p,key)
  if not s then return title..'  未启动',false end
  local status=s.status or s.phase
  local names={idle='待命',running='进行中',paused='已暂停',stopping='正在停止',stopped='已停止',queued='等待',
    done='完成',finished='完成',completed='完成',failed='失败',error='异常'}
  local progress=(s.total and s.completed) and ('  '..s.completed..'/'..s.total) or ''
  return title..'  '..(names[status] or (status and clean(status,16) or '待命'))..progress
    ..(type(s.message)=='string' and s.message~='' and (' · '..clean(s.message,46)) or ''),
    status=='running' or status=='queued' or status=='paused' or status=='stopping'
end
-- The cost grid is a native layout: never move its children or cover a
-- selectable control. A missing safe seam leaves the original UI untouched.
function H:recruit(ctx)
  local T=DTNEXT_TASKS
  if not T then return end
  local slot=ctx.slot
  local ok,controls=pcall(function()
    return slot.root:GetComponentsInChildren(typeof(CS.UnityEngine.UI.Selectable),false)
  end)
  local n=ok and get(controls,'Length')
  if not n or n<1 or n>128 then return end
  for i=0,n-1 do
    local t=self.layout.transform(controls[i])
    if not t then return end
    self.avoid[#self.avoid+1]=t
  end
  local _,_,busy,row=T.summary()
  local stamp=B.clock()
  local feedback=self.feedback and stamp<(self.feedbackUntil or 0) and self.feedback
  local rows,actions,version={},{},"preview"
  if row then
    local ticket=row.ticket
    version=tostring(ticket)..':'..row.status
    local tags=T.recruitView(ticket,slot)
    rows[1]=string.format('#%d · %s · %s',ticket,row.source,busy and '排队中' or '公招预演')
    if tags and row.kind=='handoff' then
      rows[2]='建议：'..tags
      rows[3]='请先手动选好标签，再预演核对费用'
      actions[1]={'重新预演',function()
        if not self:valid(ctx) then return end
        local closed,why=T.confirm(ticket)
        if not closed then return why end
        local fresh,message=T.propose('recruit')
        if not fresh then return message end
        if fresh.status=='failed' then return fresh.note end
      end}
    elseif tags then
      rows[2]=tags
      rows[3]='9 小时 · 1 张许可及原生界面所示费用'
      if not busy then
        actions[1]={'确认消耗',function()
          if not tags or row.kind~='consume' or get(CS.UnityEngine.Application,'isFocused')~=true
            or get(get(CS.Torappu.UI,'UIPageController'),'isTransiting')~=false
            or not self:valid(ctx) or not DTNEXT_MAA_MALL or DTNEXT_MAA_MALL.blocked()~=false then
            return '请先关闭其他界面，未提交'
          end
          local _,message=T.confirm(ticket,slot)
          return message
        end}
      end
    else rows[2]='槽位或时长已变化，取消后重新预演' end
    actions[#actions+1]={'取消',function()local _,message=T.review(ticket,false);return message end}
  elseif not feedback then
    if slot.durationSeconds~=32400 then rows[1]='预演前请设置 9 小时并核对费用'
    else
      actions[1]={'公招预演',function()
        if not self:valid(ctx) then return end
        local created,why=T.propose('recruit')
        if not created then return why end
        if created.status=='failed' then return created.note end
      end}
    end
  end
  if feedback then rows[#rows+1]=feedback end
  self:dock(ctx,'task-recruit',slot.anchor,rows,actions,{w=row and 394 or feedback and 382 or #rows>0 and 310 or 143,
    version=version,where={'right-below','above','left','right'},state=row and 'warn' or 'normal'})
end
function H:home(ctx)
  local rect=self.layout.transform
  local function entry(field)
    local view=get(ctx.home,field)
    local t=get(view,'transform')
    if B.alive(t) then
      local ok,button=pcall(function() return t:GetComponentInParent(typeof(CS.UnityEngine.UI.Button)) end)
      if ok and rect(button) then return rect(button) end
    end
    return rect(view)
  end
  local building=rect(get(ctx.home,'_buildingEntry')) or rect(get(ctx.home,'_buildingTrackPoint'))
  local mission=rect(get(ctx.home,'_missionEntry')) or rect(get(ctx.home,'_missionTrackPoint'))
  local setting=entry('_settingTrackPoint') or rect(get(ctx.home,'_versionLabel'))
  local recruitSlot=entry('_recruitTrackPoint')
  local checkIn=entry('_checkInTrackPoint')
  local energy=rect(get(ctx.home,'_apFloat')) or entry('_apItemTrackPoint')
  self.avoid=add({},building,mission,setting,rect(get(ctx.home,'_shopEntry')),rect(get(ctx.home,'_friendEntry')),
    recruitSlot,checkIn,energy,rect(get(ctx.home,'_nickname')),rect(get(ctx.home,'_handbookEntry')),
    entry('_mailTrackPoint'),entry('_characterRepoTrackPoint'))
  if self.enabled or self.M.touchEnabled then
    local controls={{'工具箱',function() self:requestSettings() end}}
    if self.M.touchEnabled then
      controls[2]={self.enabled and '隐藏' or '显示',function() self:open('overlayToggle') end}
    end
    self:dock(ctx,'hud-entry',setting,{},controls,{w=self.M.touchEnabled and 178 or 102,where={'below','right','above','left'}})
  end
  if not self.enabled then return end
  local maa=plugin('maa')
  local count,ticket,busy
  if DTNEXT_TASKS then
    count,ticket,busy=DTNEXT_TASKS.summary()
    if count>0 then
      self:dock(ctx,'task-review',setting,{},{{'待核对 '..count,function()
        if self:requestSettings('task-queue') then self.M.openTaskTicket=ticket end
      end}},{w=130,where={'left','right','above','below'},state='warn',version=tostring(ticket)})
    end
  end
  local infra,infraLive=maaLine(maa,'infrastStatus','基建')
  local fight,fightLive=maaLine(maa,'fightView','作战')
  local recruit,recruitLive=maaLine(maa,'recruitStatus','公招')
  local wanted=self.wanted.quickMaa
  if wanted or infraLive or fightLive or recruitLive or busy then
    local rows={get(maa,'enabled') and 'MAA · 作业进度' or 'MAA 集成未启用'}
    if get(maa,'enabled') then
      if wanted or infraLive then rows[#rows+1]=infra end
      if wanted or fightLive then rows[#rows+1]=fight end
      if wanted or recruitLive then rows[#rows+1]=recruit end
    end
    local buttons={}
    if wanted or self.M.touchEnabled then buttons[1]={wanted and '收起' or '作业进度',function() self:toggle('quickMaa') end} end
    if wanted then
      buttons[#buttons+1]={'管理',function() self:requestSettings('maa') end}
      if DTNEXT_TASKS then buttons[#buttons+1]={'任务队列',function() self:requestSettings('task-queue') end} end
    end
    if busy and not (infraLive or fightLive or recruitLive) then rows[#rows+1]='占用：'..busy end
    if DTNEXT_TASKS and (infraLive or fightLive or recruitLive or busy) then
      buttons[#buttons+1]={'接管',function()local _,msg=DTNEXT_TASKS.takeover();return msg end}
    end
    local where=self.wanted.quickDaily and {'left','below','above'} or {'below','above','left'}
    self:dock(ctx,'maa',building,rows,buttons,{w=wanted and 330 or 276,where=where,state='live'})
  elseif self.M.touchEnabled then
    self:dock(ctx,'maa',building,{'基建辅助'},{{'作业进度',function() self:toggle('quickMaa') end}},{w=164,where={'below','above','left'}})
  end
  local now=B.clock()
  if not self.alertAt or now>=self.alertAt then
    self.alertAt=now+1;self.alert=self.C.automation('alert_state',{})
  end
  local d=self.alert or {}
  local r=d.recruit or {}
  local text={}
  local daily=self.wanted.quickDaily
  local function remind(id,anchor,label,w)
    if daily or not self:dock(ctx,id,anchor,{label},nil,{w=w,where={'right','below','left','above'},state='warn'}) then
      text[#text+1]=label
    end
  end
  if d.canCheckIn then remind('sign-in',checkIn,'可签到',62) end
  if d.apFull then remind('ap',energy,'理智已满',80) end
  if num(r.ready)>0 then remind('recruit',recruitSlot,'公招可收 '..r.ready,112) end
  if daily or #text>0 or self.M.touchEnabled then
    local rows={}
    if daily or #text>0 then
      rows[1]='今日  /  '..(#text>0 and table.concat(text,' · ') or d.available and '暂无提醒' or '等待游戏数据')
    end
    if daily then rows[2]=string.format('理智 %s/%s  ·  公招进行中 %d',value(d.ap),value(d.maxAp),num(r.busy)) end
    local buttons={}
    if daily or self.M.touchEnabled then buttons[1]={daily and '收起' or '速览',function() self:toggle('quickDaily') end} end
    if daily then buttons[#buttons+1]={'速办',function() self:requestSettings('home') end} end
    self:dock(ctx,'home',mission,rows,buttons,{w=daily and 336 or (#text>0 and 278 or 138),where={'below','above','left'},state=#text>0 and 'warn' or 'normal'})
  end
end
-- The round plan is only evidence for the same sampled round, not a forecast.
local function strongholdBrief(d,s,wantedRound)
  if d.stale then return '数据已过期',nil,nil end
  local phase='阶段待确认'
  local status=s.roundStatus or {}
  if s.spectating==true then phase='观战'
  elseif s.helping==true then phase='协战'
  elseif s.finished==true then phase='对局已结束'
  elseif s.selfBattle==true and s.playing==true and status.finished==false then phase='交战'
  elseif s.selfBattle==false then phase='非交战 · 整备/休整' end
  local waves=d.waves or {}
  if not waves.available or type(s.round)~='number' or waves.currentRound~=s.round
    or waves.playerViewIndex~=s.playerViewIndex then return phase,nil,nil end
  local current,nextWave
  for _,wave in ipairs(waves.rounds or {}) do
    if wave.round==s.round then current=wave
    elseif wave.round==s.round+1 then nextWave=wave end
  end
  if wantedRound==s.round+1 and nextWave then return phase,nextWave,current end
  return phase,current or nextWave,current and nextWave or nil
end
function H:stronghold(ctx)
  local rect=self.layout.transform
  local round,info=rect(ctx.round),rect(ctx.info)
  add(self.avoid,round,info)
  local p=plugin('stronghold-helper')
  local expanded=self.wanted.quickStronghold
  if (round or info) and (expanded or get(p,'enabled') or self.M.touchEnabled) then
    local d=get(p,'enabled') and method(p,'view') or {}
    local s=d.snapshot
    local rows,buttons={},{}
    if not get(p,'enabled') then
      rows[1]='卫戍辅助未启用'
      if expanded and p then
        buttons[1]={'启用',function() assert(self.C.manager():SetEnabled('stronghold-helper',true)) end}
      end
    elseif not d.available or not s then rows[1]='卫戍协议  /  '..clean(d.reason or '等待回合数据',70)
    else
      local e=s.economy or {}
      if self.lastStrongholdScene~=ctx.id or self.lastRound~=s.round then
        self.waveRound=nil; self.lastRound=s.round; self.lastStrongholdScene=ctx.id
      end
      local phase,wave,otherWave=strongholdBrief(d,s,self.waveRound)
      if d.stale then
        rows[1]='卫戍协议  /  '..phase
      else
        rows[1]=string.format('R%s · %s  |  金币 %s  生命 %s',value(s.round),phase,value(e.coins),value(e.hp))
      end
      if expanded then
        if not d.stale and (e.shopLevel~=nil or e.deploymentLimit~=nil) then
          rows[#rows+1]=string.format('商店 Lv.%s  |  部署上限 %s',value(e.shopLevel),value(e.deploymentLimit))
        end
        local waves=d.waves or {}
        if wave then
          local timing=wave.round==s.round and '本回合' or '下一回合'
          rows[#rows+1]=string.format('%s R%d · 敌方编成 %s',timing,wave.round,value(wave.total))
          for i=1,math.min(2,#(wave.actions or {})) do
            local row=wave.actions[i]
            rows[#rows+1]=clean(row.name or row.enemyKey,46)..'  ×'..value(row.count)
          end
          if otherWave then
            buttons[1]={otherWave.round==s.round and '本回合' or '下一回合',function()
              self.waveRound=otherWave.round; self.next=0
            end}
          end
        elseif not d.stale then
          rows[#rows+1]=waves.reason or '暂无已核实的本回合/下一回合编成'
        end
        if info and round then
          local t=method(p,'teammates',false)
          local names={}
          if t and t.round==s.round then
            for _,player in ipairs(t.players or {}) do
              names[#names+1]=string.format('%s 号  %s · %s',value(player.seat),value(player.state),value(player.connection))
            end
          end
          if #names>0 then self:dock(ctx,'team',info,names,nil,{w=232,where={'below','left','above'}}) end
        end
      end
    end
    if expanded or self.M.touchEnabled then
      buttons[#buttons+1]={expanded and '收起' or '卫戍信息',function() self:toggle('quickStronghold') end}
    end
    local opts={w=expanded and 340 or 304,where={'below','right','left'},state=d.available and not d.stale and 'live' or 'normal'}
    if not self:dock(ctx,'stronghold-helper',round,rows,buttons,opts) then
      self:dock(ctx,'stronghold-helper',info,rows,buttons,opts)
    end
  end
  if playing(ctx.c,ctx.ui) then self:battle(ctx) end
end
function H:journal(ctx)
  local s=self.M.runCurrent
  if not s then return end
  local rows={string.format('局内记录  金币 %s  ·  藏品 %s  ·  %s',
    value(s.gold),value(s.inventory and s.inventory.relics),value(s.zone and s.zone.key))}
  if self.wanted.quickJournal then
    rows[2]=string.format('生命 %s/%s  ·  节点 %s',value(s.hp and s.hp.current),value(s.hp and s.hp.max),value(s.map and s.map.nodes))
    rows[3]=string.format('本次记录 %d 条',self.M.runLog and #self.M.runLog or 0)
  end
  local buttons={}
  if self.wanted.quickJournal or self.M.touchEnabled then buttons[1]={self.wanted.quickJournal and '收起' or '展开',function() self:toggle('quickJournal') end} end
  self:dock(ctx,'runjournal',ctx.map,rows,buttons,{w=336,where={'right-below','below','above'},state='live'})
end
-- Reuse the native category content, not a separate screen-space canvas.
function H:beginSettings(state)
  local keys=typeAt('UI.Setting.SettingCategory')
  local panel=get(state,'_settingPanel')
  local wanted=get(keys,self.M.touchEnabled and 'OTHERS' or 'PC_KEY')
  if not panel or not wanted then return false end
  local ok=pcall(function() panel:SelectCategory(wanted) end)
  if not ok then return false end
  self.settingsOpen=state; self.settingDeadline=B.clock()+1.5
  self.waitSettings=nil;self.next=0
  return true
end
function H:requestSettings(page)
  if self.settingsOpen or self.waitSettings then return false end
  local settings=self:find('UI.Setting.SettingState',true,true)
  if settings then
    if not self:beginSettings(settings) then return false end
    self.requestedPage=page
    return true
  end
  local home=self:findHome(true)
  if not home or B.context() then return false end
  local ok=pcall(function() home:EventOnSettingClick() end)
  if ok then self.requestedPage=page;self.waitSettings=B.clock()+3;self.next=0 end
  return ok
end
function H:settingsLive()
  local l=self.lease
  return l and stateLive(self.settingsOpen,true) and self.layout.live(l.host)
     and get(self.settingsOpen,l.field)==l.owner and B.alive(self.M.root)
     and get(get(self.M.root,'transform'),'parent')==l.host and get(self.M.root,'activeInHierarchy')==true
end
local function stillHidden(entry)
  local go=entry.go
  return B.alive(go) and get(go,'activeSelf')==false and get(get(go,'transform'),'parent')==entry.parent
end
function H:closeSettings()
  local old=self.lease; self.lease=nil
  if self.M.CaptureGameBindings then self.M:CaptureGameBindings(nil) end
  self.settingsOpen=nil;self.waitSettings=nil;self.settingDeadline=nil;self.requestedPage=nil
  self.next=0
  if self.M.root or self.M.visible then self.M:Unmount() end
  if old then
    for _,entry in ipairs(old.hidden) do
      if stillHidden(entry) then pcall(function() entry.go:SetActive(true) end) end
    end
  end
end
function H:settings()
  local now=B.clock()
  if self.waitSettings then
    if now>self.waitSettings then self:closeSettings();return false end
    local s=self:findSettings()
    if not s or not self:beginSettings(s) then return true end
  end
  local state=self.settingsOpen
  if not state then return false end
  if self.lease then
    for _,entry in ipairs(self.lease.hidden) do
      if not stillHidden(entry) then self:closeSettings();return true end
    end
    if not self:settingsLive() or not self.M:FitSettings(self.lease.host) then self:closeSettings() end
    return true
  end
  local field=self.M.touchEnabled and '_panelOthers' or '_panelPCKey'
  local owner=get(state,field)
  local host=self.layout.transform(owner)
  if not host or not stateLive(state,true) or not self.layout:visibility(host,true) then
    if now>self.settingDeadline or not B.alive(state) then self:closeSettings() end
    return true
  end
  local contents={}
  if self.M.touchEnabled then
    local size=num(host.childCount)
    if size>48 then self:closeSettings();return true end
    for i=0,size-1 do
      local go=host:GetChild(i).gameObject
      if go.activeSelf then contents[#contents+1]=go end
    end
  else
    local kind=typeAt('UI.Setting.PCKeySettingView')
    local view=kind and host.gameObject:GetComponentInChildren(typeof(kind),true)
    local go=get(view,'gameObject')
    if B.alive(go) and go~=host.gameObject and go.activeSelf then
      if self.M.CaptureGameBindings then self.M:CaptureGameBindings(view) end
      contents[1]=go
    end
  end
  if #contents==0 then
    if now>self.settingDeadline then self:closeSettings() end
    return true
  end
  -- Commit only after all toolkit controls were constructed in the exact tab.
  self.M:Mount(host,self.requestedPage)
  self.lease={hidden={},host=host,owner=owner,field=field}
  for _,go in ipairs(contents) do
    self.lease.hidden[#self.lease.hidden+1]={go=go,parent=go.transform.parent}
    go:SetActive(false)
  end
  return true
end
function H:update(stamp)
  if not B.alive(self.M.font) then self:restoreQuietOpenServer(); self:restoreMissionView(); return end
  if stamp<self.next then return end
  self.next=stamp+.18;self.error=nil
  self.layout:begin();self.view={};self.avoid={}
  if self:settings() then
    self:restoreQuietOpenServer()
    self:restoreMissionView()
    self.kind='settings';self.scope=nil
    if self.M.visible then self.view[self.M.selected]=true end
  else
    local ctx=self:selectContext()
    if self.scope~=(ctx and ctx.id) or self.kind~=(ctx and ctx.kind) then self:changeScope(ctx) end
    local valid=ctx and self:valid(ctx)
    self:quietOpenServer(valid and ctx.kind=='home' and ctx.home or nil)
    local taskState
    if not ctx and not self.M.visible and Context.managedMaxedDisplay and Context.managedMaxedDisplay()==true then
      taskState=self:find('UI.Mission.MissionState',true)
    end
    self:quietMissionView(taskState)
    if valid and (self.enabled or ctx.kind=='home' and self.M.touchEnabled) then
      self[ctx.kind](self,ctx)
    end
  end
  self.layout:finish()
  self.lastLayout=stamp
end
function H:destroy()
  self:closeSettings()
  self.view={};self.native={};self.avoid={}
  self:changeScope(nil)
end
function H:cancel(down) self.layout:cancel(down) end
function H:pointer(x,y,down)
  if (self.layout.press or (down and not self.layout.down)) and not self:inputReady() then
    self:cancel(down)
    return false
  end
  return self.layout:pointer(x,y,down)
end
function H:block(input)
  if not input.focused or not input.width or not input.height or input.width<=0 or input.height<=0 then return false end
  local screen=CS.UnityEngine.Screen
  return self.layout:hit(input.x*screen.width/input.width,(input.height-input.y)*screen.height/input.height)~=nil
end
DTNEXT_UI_INLINE_HUD=H
return H
