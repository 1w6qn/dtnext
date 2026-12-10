-- Native UGUI plugin manager, styled after the game's PRTS terminal. Input runs on the Unity main thread.
local preparing=DTNEXT_UI_RELOAD_PREPARE==true
local old=not preparing and DTNEXT_OVERLAY or nil
if old then
  pcall(function() if old.CancelHotkey then old:CancelHotkey() end end)
  pcall(function() if old.CloseMaaImport then old:CloseMaaImport() end end)
  pcall(function() if old.CloseBattleEdit then old:CloseBattleEdit() end end)
end
if old and old.root then
  pcall(function() old.root:SetActive(false); CS.UnityEngine.Object.Destroy(old.root) end)
end
local TOUCH=DTNEXT_PLATFORM=='android'
local WINDOW=not TOUCH and DTNEXT_UI_WINDOW
local NAV_ROWS,OPTION_ROWS,LOG_ROWS,NETWORK_ROWS=7,5,15,5
local M={VERSION='3.5',wide=false,maxLines=100,lines={},dirty=true,visible=false,alpha=0,optionPage=0,
  panelWidth=1000,panelHeight=620,panelX=24,panelY=-160,fed=0,tick=0,textWrites=0,
  selected='home',windowSession={},logOffset=0,navPage=0,nextProbe=0,nextRefresh=0,nextStatus=0,
  touchEnabled=TOUCH,
  category='home',feedback=nil,feedbackKind='status',feedbackUntil=0,nextHome=0,storyQuick=false,
  homeButtons={},categoryButtons={},categorySelection={},accountButtons={},blackstreamButtons={},runButtons={},pendingRecruit=nil,recruitPreview=nil,
  nextAccount=0,nextBlackstream=0,runLog={},runCurrent=nil,runFingerprint=nil,runReason=nil,nextRunRecord=0,runText=''}
local function hotkeyAPI(action,payload)
  if TOUCH then
    if action=='editing' then return {active=payload and payload.active==true} end
    return nil,'Android 使用触屏入口，不支持 Windows 快捷键录制'
  end
  if not dtnext or not dtnext.hotkeys then return nil,'请正常退出游戏更新桥 DLL 后使用快捷键录制与代码编辑' end
  local encoded='{}'
  if DTNEXT_BATTLE and DTNEXT_BATTLE.json then encoded=DTNEXT_BATTLE.json(payload or {})
  elseif payload and payload.key then encoded=string.format('{"key":%q}',payload.key)
  elseif payload and payload.id then encoded=string.format('{"id":%d}',payload.id)
  elseif payload and payload.active~=nil then encoded='{"active":'..tostring(payload.active)..'}' end
  local ok,result,err=pcall(dtnext.hotkeys,action,encoded)
  if not ok then return nil,tostring(result) end
  return result,err
end
local U=assert(DTNEXT_UI_WIDGETS)(M)
local pages=assert(DTNEXT_UI_PAGES).new(M,U.alive)
local alive=U.alive
local make_go,place,make_image,make_text=U.make_go,U.place,U.make_image,U.make_text
local clock,text,active,tint,restyle,box,label,button=U.clock,U.text,U.active,U.tint,U.restyle,U.box,U.label,U.button

local CATEGORIES={
  {id='home',name='总览',pages={'home','player'}},
  {id='daily',name='日常',pages={'maa','friend-login-time'}},
  {id='combat',name='战斗',pages={'battle','combat-stats','combat-buffs','combat-timeline','combat-video'}},
  {id='tools',name='工具',pages={'stronghold-helper','blackstream','runjournal','local-panels'}},
  {id='diagnostics',name='连接与诊断',extraWidth=48,pages={'local-service','network-monitor','unity-log','logs','server-console'}},
  {id='system',name='设置',pages={'ui','hotkeys','window','frame-rate','postprocess'}},
}
local categoryById,categoryForPage={},{}
for _,category in ipairs(CATEGORIES) do
  categoryById[category.id]=category
  for _,id in ipairs(category.pages) do categoryForPage[id]=category.id end
end

local UI_FIELDS = { "root", "canvas", "scaler", "panel", "panelRect", "group",
  "titleRect", "titleText", "hintText", "bodyText", "footerText", "footerMetrics",
  "statusBox", "statusMark", "sidebarCaption", "detailTitle", "detailDescription", "detailStatus" }

local function built()
  for _, key in ipairs(UI_FIELDS) do
    if not alive(M[key]) then return false end
  end
  if #(M.categoryButtons or {})~=#CATEGORIES then return false end
  for _, b in ipairs(M.categoryButtons) do if not alive(b.go) then return false end end
  if #(M.nav or {})<NAV_ROWS then return false end
  for _, nav in ipairs(M.nav) do if not alive(nav.go) or not alive(nav.status) then return false end end
  if not pages:built() then return false end
  if M.editor and (not alive(M.editor.root) or not alive(M.editor.field) or not alive(M.editor.text)) then return false end
  if TOUCH and (not alive(M.launcher) or not alive(M.launcherRect)) then return false end
  if not TOUCH and not (M.widthButton and alive(M.widthButton.go)) then return false end
  if not (M.sweepTail and alive(M.sweepTail.gameObject) and M.sweepCore and alive(M.sweepCore.gameObject)) then return false end
  return alive(M.font) and alive(M.numberFont)
end

local function discard(root,checked)
  local function cleanup(action,...)
    if checked then action(...) else pcall(action,...) end
  end
  if M.CancelHotkey then cleanup(M.CancelHotkey,M) end
  if M.CloseMaaImport then cleanup(M.CloseMaaImport,M) end
  if M.CloseBattleEdit then cleanup(M.CloseBattleEdit,M) end
  root = root or M.root
  if alive(root) then
    -- Destroy 延迟到帧末，先隐藏并停止根画布接收点击。
    cleanup(function() root:SetActive(false) end)
    cleanup(function() CS.UnityEngine.Object.Destroy(root) end)
  end
  M.editor=nil; M.battleEditor=nil
  for _, key in ipairs(UI_FIELDS) do M[key] = nil end
  pages:clear()
  M.categoryButtons={}
  M.desktopBounds=nil; M.desktopMultiplier=nil
  M.widthButton=nil; M.sweepTail=nil; M.sweepCore=nil; M.sweep=nil
  M.descriptionColor=nil; M.paintedStatus=nil
  M.drag = nil
  M.launcher=nil; M.launcherRect=nil; M.touchFinger=nil; M.touchGesture=nil; M.touchWait=true; M.touchBounds=nil; M.touchScale=nil
  M.alpha = 0
end

function M:Destroy()
  if M.ClearServerConsoleProbe then M:ClearServerConsoleProbe() end
  discard(nil,true)
  M.visible=false
end

local function find_font(fonts, prefer)
  for _, key in ipairs(prefer) do
    for i = 0, fonts.Length - 1 do
      local name = alive(fonts[i]) and tostring(fonts[i]) or ""
      if name:find(key, 1, true) ~= nil then
        return fonts[i]
      end
    end
  end
  return nil
end

local function resolve_fonts()
  local ok, fonts = pcall(function()
    return CS.UnityEngine.Resources.FindObjectsOfTypeAll(typeof(CS.UnityEngine.Font))
  end)
  if not ok or fonts == nil or fonts.Length == 0 then return nil end
  local main = find_font(fonts, { "NotoSansHans", "SourceHanSans", "PingFang", "Microsoft YaHei", "SimHei", "方正" })
  if main == nil then
    for i = 0, fonts.Length - 1 do
      if alive(fonts[i]) then main = fonts[i]; break end
    end
  end
  if main == nil then return nil end
  return main, find_font(fonts, { "JovannyLemonad-Bender", "Bender" }) or main
end

local function manager() return DTNEXT_MANAGER end
local function entriesFor(category)
  local mgr=manager()
  local map={}
  for _,plugin in ipairs(mgr and mgr.catalog or {}) do map[plugin.id]=plugin end
  for _,entry in ipairs(pages:navigation()) do map[entry.id]=entry end
  local out={}
  for _,id in ipairs(categoryById[category].pages) do
    if map[id] then out[#out+1]=map[id] end
  end
  return out
end
local function automation(command,params)
  local api=DTNEXT_AUTOMATION
  if not api or type(api.dispatch)~='function' then return nil,'自动化模块尚未就绪' end
  local ok,result=pcall(api.dispatch,command,params or {})
  if not ok then return nil,tostring(result) end
  return result
end
function M:ApplyOpacity(settings)
  local mgr=manager()
  settings=settings or (mgr and mgr.config and mgr.config.ui)
  local percent=tonumber(settings and settings.opacityPercent) or 100
  if percent~=percent or percent==math.huge or percent==-math.huge then percent=100 end
  local alpha=M.visible and math.max(20,math.min(100,percent))/100 or 0
  M.alpha=alpha
  if M.group and M.group.alpha~=alpha then M.group.alpha=alpha end
end
-- One-shot scan on the existing header; never transform the panel or its hit targets.
function M:StopSweep()
  M.sweep=nil
  if M.sweepTail then active(M.sweepTail.gameObject,false) end
  if M.sweepCore then active(M.sweepCore.gameObject,false) end
end
function M:StartSweep(opening)
  if not (M.visible and M.sweepTail and M.sweepCore) then return end
  M.sweep={stamp=clock(),duration=opening and .46 or .28,opening=opening}
  M:PaintSweep(M.sweep.stamp)
end
function M:PaintSweep(now)
  local scan=M.sweep
  if not scan then return end
  local p=math.max(0,(now-scan.stamp)/scan.duration)
  if p>=1 or not M.visible then M:StopSweep(); return end
  local ease=1-(1-p)^3
  local W=M.panelWidth
  local edge=math.min(W,math.floor(W*ease))
  local alpha=math.min(1,p*12)*(1-p)^.65
  local function streak(image,size,r,g,b,opacity)
    local x=math.max(0,edge-size)
    local rect=image.rectTransform
    rect.anchoredPosition=CS.UnityEngine.Vector2(x,-71)
    rect.sizeDelta=CS.UnityEngine.Vector2(math.max(1,edge-x),2)
    image.color=U.color(r,g,b,opacity*alpha)
    active(image.gameObject,true)
  end
  streak(M.sweepTail,scan.opening and 260 or 148,1,.75,.12,.62)
  streak(M.sweepCore,scan.opening and 64 or 38,.57,.88,1,1)
end
function M:SetWide(value)
  if TOUCH then return end
  M.wide=value==true
  if M.widthButton then
    text(M.widthButton.label,M.wide and '缩小面板' or '放大面板')
  end
  M:FitDesktopOverlay(M.appliedScale)
  M:StartSweep(false)
end
function M:Build()
  if built() then return end
  discard(); M.controls,M.nav,M.rows,M.nodes={},{},{},{}; M.appliedScale=nil; M.paintedStatus=nil
  if not (alive(M.font) and alive(M.numberFont)) then M.font,M.numberFont=resolve_fonts() end
  if not alive(M.font) then error('找不到可用中文字体') end
  local A=CS.UnityEngine.TextAnchor
  local W,H=M.panelWidth,M.panelHeight
  local root
  local ok,err=pcall(function()
    local rootRect; root,rootRect=make_go('DTNextOverlayRoot',nil)
    rootRect.anchorMin=CS.UnityEngine.Vector2(0,0); rootRect.anchorMax=CS.UnityEngine.Vector2(1,1)
    rootRect.offsetMin=CS.UnityEngine.Vector2(0,0); rootRect.offsetMax=CS.UnityEngine.Vector2(0,0)
    M.root=root; M.canvas=root:AddComponent(typeof(CS.UnityEngine.Canvas))
    M.canvas.renderMode=CS.UnityEngine.RenderMode.ScreenSpaceOverlay; M.canvas.sortingOrder=30000
    root:AddComponent(typeof(CS.UnityEngine.UI.GraphicRaycaster))
    M.scaler=root:AddComponent(typeof(CS.UnityEngine.UI.CanvasScaler))
    M.scaler.uiScaleMode=CS.UnityEngine.UI.CanvasScaler.ScaleMode.ScaleWithScreenSize
    M.scaler.referenceResolution=CS.UnityEngine.Vector2(1920,1080)
    M.scaler.screenMatchMode=CS.UnityEngine.UI.CanvasScaler.ScreenMatchMode.MatchWidthOrHeight; M.scaler.matchWidthOrHeight=.5
    if TOUCH then
      M.scaler.uiScaleMode=CS.UnityEngine.UI.CanvasScaler.ScaleMode.ConstantPixelSize or 0
      local launcher; launcher,M.launcherRect=make_image('TouchLauncher',root.transform,0,1,16,-16,72,72,tint('header'))
      M.launcher=launcher.gameObject; launcher.raycastTarget=true
      local caption=make_text('TouchLauncherText',M.launcher.transform,0,1,0,0,72,72,23,tint('yellow'),A.MiddleCenter)
      text(caption,'DT')
    end
    M.panel,M.panelRect=make_go('DTNextOverlayPanel',root.transform)
    place(M.panelRect,0,1,M.panelX,M.panelY,W,H)
    M.group=M.panel:AddComponent(typeof(CS.UnityEngine.CanvasGroup))
    M.group.blocksRaycasts=true; M.group.interactable=true; M.group.alpha=1
    local bg=box('Background',0,0,W,H,'bg'); bg.raycastTarget=true
    box('Header',0,0,W,72,'header'); box('HeaderMark',20,23,4,26,'yellow')
    local _,titleRect=box('DragArea',0,0,W,72,'clear'); M.titleRect=titleRect
    M.titleText=label('Title',36,12,178,48,24,'white',A.MiddleLeft)
    text(M.titleText,'插件面板')
    if not TOUCH then
      M.widthButton=button('WidthMode',W-210,16,84,40,M.wide and '缩小面板' or '放大面板',
        function() M:SetWide(not M.wide) end,{style='tab',size=14,pad=6})
    end
    local hide=button('Hide',W-118,16,102,40,'收起',function() M:Toggle() end,{size=15,pad=4})
    M.hintText=hide.label
    M.hintText.resizeTextForBestFit=true; M.hintText.resizeTextMinSize=10; M.hintText.resizeTextMaxSize=15
    box('HeaderRule',0,72,W,1,'line')
    M.sweepTail=box('HeaderSweepTail',0,71,1,2,'clear')
    M.sweepCore=box('HeaderSweepCore',0,71,1,2,'clear')
    M:StopSweep()
    M.categoryButtons={}
    local tabX,tabGap=240,4
    local tabEnd=W-(TOUCH and 134 or 226)
    local available=tabEnd-tabX-(#CATEGORIES-1)*tabGap
    for _,category in ipairs(CATEGORIES) do available=available-(category.extraWidth or 0) end
    local tabWidth=math.floor(available/#CATEGORIES)
    for i,category in ipairs(CATEGORIES) do
      local width=tabWidth+(category.extraWidth or 0)
      local b=button('Category'..i,tabX,14,width,44,category.name,
        function() M:SetCategory(category.id) end,{size=16,pad=4,style='nav'})
      b.category=category.id; M.categoryButtons[i]=b
      tabX=tabX+width+tabGap
    end
    box('Sidebar',0,73,240,H-109,'sidebar'); box('SidebarRule',240,73,1,H-109,'line')
    M.sidebarCaption=label('SidebarCaption',24,90,192,28,15,'muted',A.MiddleLeft)
    for i=1,NAV_ROWS do
      local nav=button('Nav'..i,12,128+(i-1)*50,216,44,'',
        function() local id=M.nav[i].id; if id and id~=M.selected then M:Select(id) end end,
        {style='nav',align=A.MiddleLeft,pad=12,size=16})
      nav.label.resizeTextForBestFit=true; nav.label.resizeTextMinSize=11; nav.label.resizeTextMaxSize=16
      nav.status=make_text('Nav'..i..'Status',nav.go.transform,0,1,146,0,60,44,13,tint('muted'),A.MiddleRight)
      nav.marker=make_image('Nav'..i..'Marker',nav.go.transform,0,1,0,-9,3,26,tint('yellow'))
      active(nav.marker.gameObject,false); M.nav[i]=nav
    end
    M.prevNav=button('PreviousPlugins',12,492,104,30,'‹  上一页',function() M.navPage=math.max(0,M.navPage-1); M.dirty=true; M.nextRefresh=0 end,{size=14})
    M.nextNav=button('NextPlugins',124,492,104,30,'下一页  ›',function() M.navPage=math.min((M.navPages or 1)-1,M.navPage+1); M.dirty=true; M.nextRefresh=0 end,{size=14})
    M.navPageText=label('PluginPage',12,528,216,22,13,'muted',A.MiddleCenter)
    local X,CW=264,W-288
    M.detailTitle=label('DetailTitle',X,102,380,50,28,'white',A.MiddleLeft)
    M.detailDescription=label('Description',X,155,CW,44,15,'muted')
    M.detailDescription.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    M.statusBox=box('StatusBox',X,208,CW,34,'surface')
    M.statusMark=box('StatusMark',X+14,221,8,8,'dim')
    M.detailStatus=label('PluginStatus',X+34,208,CW-48,34,14,'text',A.MiddleLeft)
    M.enableButton=button('Enable',W-184,112,160,40,'',function()
      local mgr=manager()
      if mgr then
        local ok,message=mgr:SetEnabled(M.selected,not mgr:Get(M.selected).enabled)
        if M.selected=='local-service' and message then M:Notify(message,ok and 'status' or 'error') end
        M.dirty=true
      end
    end,{size=17})
    for i=1,OPTION_ROWS do
      local y=256+(i-1)*54
      local strip=box('OptionRow'..i,X,y,CW,46,'surface')
      local right=X+CW-6
      local row={strip=strip,kind=false,label=make_text('OptionLabel'..i,strip.gameObject.transform,0,1,14,0,CW-296,46,16,tint('text'),A.MiddleLeft)}
      row.label.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      row.singlePosition=CS.UnityEngine.Vector2(right-168,-y-4)
      row.splitPosition=CS.UnityEngine.Vector2(right-218,-y-4)
      row.minus=button('Minus'..i,right-268,y+4,44,38,'−',function() M:Adjust(i,-1,'minus') end,{pad=0,size=20})
      row.value=button('Value'..i,right-168,y+4,168,38,'',function() M:Adjust(i,1) end,{size=15,pad=6})
      row.value.label.resizeTextForBestFit=true; row.value.label.resizeTextMinSize=9; row.value.label.resizeTextMaxSize=15
      row.plus=button('Plus'..i,right-44,y+4,44,38,'+',function() M:Adjust(i,1,'plus') end,{pad=0,size=20}); M.rows[i]=row
    end
    M.resetButton=button('Reset',X,532,168,38,'恢复默认配置',function() M:CancelHotkey(); if manager() then manager():Reset(M.selected); M.dirty=true end end,{size=15})
    M.prevOption=button('PreviousOptions',X+CW-342,532,86,38,'上一页',function() M.optionPage=math.max(0,M.optionPage-1); M.dirty=true; M.nextRefresh=0 end,{size=15})
    M.optionPageText=label('OptionPage',X+CW-252,532,162,38,14,'muted',A.MiddleCenter)
    M.nextOption=button('NextOptions',X+CW-86,532,86,38,'下一页',function() M.optionPage=math.min((M.optionPages or 1)-1,M.optionPage+1); M.dirty=true; M.nextRefresh=0 end,{size=15})
    pages:build(X,CW,W,A)
    box('Footer',0,H-36,W,36,'header'); box('FooterRule',0,H-36,W,1,'line')
    M.footerText=label('Footer',24,H-36,W-250,36,13,'muted',A.MiddleLeft)
    M.footerText.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    M.footerMetrics=label('FooterMetrics',W-216,H-36,192,36,13,'muted',A.MiddleRight)
    CS.UnityEngine.Object.DontDestroyOnLoad(root)
    M:ApplyOpacity(); active(root,M.visible or TOUCH)
    if TOUCH then M:ClampToSafeArea(); active(M.panel,M.visible); active(M.launcher,not M.visible) end
    M.dirty=true; M.error=nil; M:Refresh(true)
  end)
  if not ok then discard(root); error(err,0) end
end
function M:Select(id)
  if not categoryForPage[id] then id='home' end
  local changed=M.selected~=id
  if changed and M.selected=='stronghold-helper' then M:ResetStrongholdView() end
  M:CancelHotkey(); M:CloseMaaImport(); M:CloseBattleEdit()
  M.category=categoryForPage[id]
  M.categorySelection[M.category]=id
  M.navPage=0
  for i,entry in ipairs(entriesFor(M.category)) do
    if entry.id==id then M.navPage=math.floor((i-1)/NAV_ROWS); break end
  end
  M.selected=id; M.logOffset=0; M.optionPage=0; M.dirty=true; M.nextRefresh=0; M.nextHome=0; M.nextBlackstream=0; M.nextRunRecord=0
  M.pendingRecruit=nil
  pages:resetSelection()
  if changed then M:StartSweep(false) end
end
local function compact(value,limit)
  value=tostring(value or ''):gsub('%c',' ')
  if #value>(limit or 120) then
    local stop=limit or 120
    while stop>0 and value:byte(stop+1) and value:byte(stop+1)>=128 and value:byte(stop+1)<192 do stop=stop-1 end
    value=value:sub(1,stop)..'…'
  end
  return value
end
local function fmtNumber(value)
  local n=tonumber(value) or 0
  local negative=n<0; n=math.floor(math.abs(n))
  local reversed=tostring(n):reverse():gsub('(%d%d%d)','%1,'):reverse():gsub('^,','')
  return (negative and '-' or '')..reversed
end
function M:SetCategory(category)
  if not categoryById[category] then return end
  if category=='home' then M:Select('home'); return end
  if M.category==category then return end
  local entries=entriesFor(category)
  local recent=M.categorySelection[category]
  for _,entry in ipairs(entries) do
    if entry.id==recent then M:Select(recent); return end
  end
  if entries[1] then M:Select(entries[1].id) end
end
function M:Notify(message,kind)
  M.feedback=tostring(message or ''):gsub('<','‹'):gsub('>','›'); M.feedbackKind=kind or 'status'
  M.feedbackUntil=clock()+8; M.dirty=true; M.nextRefresh=0
end
function M:CancelHotkey()
  if M.capture then hotkeyAPI('cancel',{id=M.capture.id}); M.capture=nil; M.dirty=true end
end
function M:PollHotkey()
  if not M.capture or clock()<(M.nextCapturePoll or 0) then return end
  M.nextCapturePoll=clock()+.05
  local result,err=hotkeyAPI('status')
  if not result or result.id~=M.capture.id then
    M.hotkeyFeedback=err or '快捷键录制已被替换'; M:CancelHotkey(); return
  end
  if result.status=='captured' then
    local key=M.capture.key; local mgr=manager()
    if not mgr or type(mgr.SetOption)~='function' then
      M.hotkeyFeedback='插件管理器尚未就绪，请重新录制'; M:CancelHotkey(); M.nextRefresh=0; return
    end
    local ok,value,message=pcall(mgr.SetOption,mgr,'hotkeys',key,result.binding)
    M.hotkeyFeedback=ok and value and ('已保存快捷键：'..tostring(result.binding)) or tostring(not ok and value or message or mgr.message or '保存失败')
    M:CancelHotkey(); M.nextRefresh=0
  elseif result.status=='cancelled' then
    M.hotkeyFeedback=result.message or '已取消快捷键录制'; M:CancelHotkey(); M.nextRefresh=0
  end
end
local function bindingLabel(key)
  local mgr=manager()
  if mgr and mgr.HotkeyLabel then return mgr:HotkeyLabel(key) end
  return key=='overlayToggle' and 'F8' or key
end
function M:CloseBattleEdit()
  if not M.battleEdit then return end
  M.battleEdit=nil; M.drag=nil
  local e=M.battleEditor
  if e and alive(e.field) then pcall(function() e.field:DeactivateInputField() end) end
  if e and alive(e.root) then active(e.root,false) end
  hotkeyAPI('editing',{active=false})
end
function M:BuildBattleEditor()
  if M.battleEditor and alive(M.battleEditor.root) then return end
  local u=CS.UnityEngine
  local root,rect=make_go('BattleTrainingEditor',M.panel.transform)
  place(rect,0,1,0,0,M.panelWidth,M.panelHeight)
  local function img(name,x,y,w,h,token)
    return make_image(name,root.transform,0,1,x,-y,w,h,tint(token))
  end
  local function caption(name,x,y,w,h,size)
    local value=make_text(name,root.transform,0,1,x,-y,w,h,size,tint('text'),u.TextAnchor.UpperLeft)
    value.supportRichText=false; return value
  end
  local bg=img('TrainingModalBackground',0,73,M.panelWidth,M.panelHeight-109,'bg')
  bg.raycastTarget=true
  local e={root=root}; M.battleEditor=e
  e.title=caption('TrainingModalTitle',264,104,680,42,25)
  e.help=caption('TrainingModalHelp',264,157,680,70,15)
  e.feedback=caption('TrainingModalFeedback',264,305,680,145,15)
  local input,inputRect=img('TrainingInput',264,242,680,47,'terminal')
  input.raycastTarget=true
  local field=input.gameObject:AddComponent(typeof(u.UI.InputField))
  local value=make_text('TrainingInputText',input.gameObject.transform,0,1,10,0,660,47,16,tint('text'),u.TextAnchor.MiddleLeft)
  value.supportRichText=false
  field.textComponent=value; field.targetGraphic=input
  field.lineType=u.UI.InputField.LineType.SingleLine; field.characterLimit=256; e.field=field
  local function control(go,rect,callback)
    M.controls[#M.controls+1]={go=go,rect=rect,battleModal=true,callback=callback}
  end
  control(input.gameObject,inputRect,function() field:ActivateInputField() end)
  local function act(name,x,title,callback)
    local image,r=img(name,x,477,158,42,'control')
    local l=make_text(name..'Label',image.gameObject.transform,0,1,0,0,158,42,16,tint('text'),u.TextAnchor.MiddleCenter)
    text(l,title); control(image.gameObject,r,callback)
  end
  act('TrainingRun',264,'执行一次',function()
    local edit,mgr=M.battleEdit,manager()
    if not edit or not mgr then return end
    local c=DTNEXT_BATTLE and DTNEXT_BATTLE.context()
    if c~=edit.controller then text(e.feedback,'战斗已切换，请关闭后重开。'); return end
    local ok,success,message=pcall(mgr.Action,mgr,'battle',edit.key,field.text)
    text(e.feedback,tostring(ok and (message or mgr.message) or success))
    M.dirty=true; M.nextRefresh=0
  end)
  act('TrainingClose',438,'关闭',function() M:CloseBattleEdit() end)
  active(root,false)
end
function M:OpenBattleEdit(setting)
  if M.importOpen then return end
  M:CancelHotkey()
  local editing,reason=hotkeyAPI('editing',{active=true})
  local mgr=manager()
  if not editing then
    if mgr then mgr.message=reason or '当前无法输入参数' end
    M.dirty=true; return
  end
  local ok,err=pcall(M.BuildBattleEditor,M)
  if not ok then
    hotkeyAPI('editing',{active=false}); discard()
    if mgr then mgr.message=tostring(err) end
    M.dirty=true; return
  end
  M.battleEdit={key=setting.key,controller=DTNEXT_BATTLE and DTNEXT_BATTLE.context()}
  local e=M.battleEditor
  text(e.title,setting.label); text(e.help,setting.prompt)
  text(e.feedback,'仅本机私服的普通单人战斗。操作只影响当前战斗，关闭窗口不会撤销。')
  e.field.text=''; active(e.root,true); M.drag=nil
end
function M:Adjust(index,direction,control)
  local row=M.rows[index]; local setting=row and row.setting; local mgr=manager()
  if not setting then return end
  if M.selected=='window' and WINDOW then
    local ok,value,err=pcall(WINDOW.action,M.windowSession,setting.key,clock())
    M.windowSession.message=tostring(ok and (value or err) or value)
    M.dirty=true; M.nextRefresh=0; return
  end
  if not mgr then return end
  if setting.type=='hotkey' then
    M:CancelHotkey()
    if control=='minus' or control=='plus' then
      if control=='minus' and setting.required then M.hotkeyFeedback='插件入口快捷键不能禁用'
      else
        local ok,value,err=pcall(mgr.SetOption,mgr,'hotkeys',setting.key,control=='minus' and 'None' or setting.default)
        M.hotkeyFeedback=ok and value and '快捷键已保存' or tostring(not ok and value or err or mgr.message or '保存失败')
      end
    else
      local result,err=hotkeyAPI('capture',{key=setting.key})
      if result then M.capture={id=result.id,key=setting.key}; M.nextCapturePoll=0; M.hotkeyFeedback='按下新快捷键，可带 Ctrl / Alt / Shift；Esc 取消'
      else M.hotkeyFeedback=tostring(err or '无法开始录制') end
    end
    M.dirty=true; M.nextRefresh=0; return
  end
  if setting.type=='action' then
    if setting.prompt then M:OpenBattleEdit(setting) else mgr:Action(M.selected,setting.key) end
    M.dirty=true; return
  end
  local current=mgr:Get(M.selected)[setting.key]; local value=current
  if setting.type=='bool' then value=not current
  elseif setting.type=='int' then value=math.max(setting.min,math.min(setting.max,current+direction*setting.step))
  elseif setting.type=='enum' then
    local at=1; for i,o in ipairs(setting.options) do if o.value==current then at=i end end
    value=setting.options[((at-1+direction)%#setting.options)+1].value
  end
  mgr:SetOption(M.selected,setting.key,value); M.dirty=true
end
local context={automation=automation,compact=compact,fmtNumber=fmtNumber,logRows=LOG_ROWS,
  networkRows=NETWORK_ROWS,manager=manager,hotkeyAPI=hotkeyAPI,discard=discard}
DTNEXT_UI_OVERVIEW(M,U,context,pages)
DTNEXT_UI_NETWORK(M,U,context,pages)
DTNEXT_UI_BATTLE(M,U,context,pages)
DTNEXT_UI_COMBAT_STATS(M,U,context,pages)
DTNEXT_UI_BATTLE_BUFFS(M,U,context,pages)
DTNEXT_UI_BATTLE_TIMELINE(M,U,context,pages)
DTNEXT_UI_BATTLE_VIDEO(M,U,context,pages)
DTNEXT_UI_MAA(M,U,context,pages)
DTNEXT_UI_STRONGHOLD(M,U,context,pages)
DTNEXT_UI_LOCAL(M,U,context,pages)
DTNEXT_UI_SERVER_CONSOLE(M,U,context,pages)
pages:register('ui',{name='界面设置',
  description='调整面板的显示比例、不透明度、刷新间隔和打开时的页面。'})
if WINDOW then pages:register('window',{name='游戏窗口',
  description='仅调整当前游戏。无需重启；全屏时请先在游戏设置切换到窗口模式。'}) end
if not TOUCH then pages:register('hotkeys',{name='快捷键设置',
  description='点击中间键位录制新组合；左侧“禁用”、右侧“默认”。支持 Ctrl / Alt / Shift，Esc 取消；冲突时保留原绑定。'}) end
local function value_style(setting,value)
  if setting.type=='bool' then return value and 'primary' or 'off' end
  return 'normal'
end
local sideLabels={int={'−','+',20},enum={'‹','›',20},hotkey={'禁用','默认',13}}
local function layoutOption(row,kind)
  if row.kind==kind then return end
  row.kind=kind
  local labels=sideLabels[kind]
  active(row.minus.go,labels~=nil); active(row.plus.go,labels~=nil)
  if not kind then return end
  row.value.rect.anchoredPosition=labels and row.splitPosition or row.singlePosition
  local width=row.strip.rectTransform.sizeDelta.x-(labels and 296 or 196)
  row.label.rectTransform.sizeDelta=CS.UnityEngine.Vector2(width,46)
  if labels then
    text(row.minus.label,labels[1]); text(row.plus.label,labels[2])
    row.minus.label.fontSize=labels[3]; row.plus.label.fontSize=labels[3]
  end
end
local function navigationStatus(plugin,serverSwitch)
  if not plugin then return '','muted' end
  if plugin.error then return '异常','red' end
  if plugin.id=='local-service' and serverSwitch then
    if serverSwitch.phase=='restart-required' then return '待重启','yellow' end
    if serverSwitch.phase=='resource-update' then return '更新／登录','yellow' end
    if serverSwitch.working then return '切换中','yellow' end
    return serverSwitch.target,'muted'
  end
  if plugin.status=='等待加载' then return '等待加载','muted' end
  if plugin.status=='已停用' or not plugin.enabled then return '已停用','muted' end
  return '已启用','blue'
end
function M:Refresh(force)
  if not M.root or (not M.visible and not force) then return end
  local mgr=manager(); local snapshot=mgr and mgr:Snapshot()
  local entries=entriesFor(M.category)
  if #entries==0 then entries=entriesFor('home') end
  local found=false
  for _,entry in ipairs(entries) do if entry.id==M.selected then found=true; break end end
  if not found then M:Select(entries[1].id) end
  local page=pages:get(M.selected)
  local homePage,uiPage,keyPage=M.selected=='home',M.selected=='ui',M.selected=='hotkeys'
  local windowPage=M.selected=='window' and WINDOW
  local fullPage=page and page.full
  local custom=pages:active(M.selected) and not fullPage
  local plugins={}
  for _,item in ipairs(snapshot and snapshot.plugins or {}) do plugins[item.id]=item end
  local plugin=plugins[M.selected]
  M.navPages=math.max(1,math.ceil(#entries/NAV_ROWS)); M.navPage=math.min(M.navPage,M.navPages-1)
  for i,nav in ipairs(M.nav) do
    local at=M.navPage*NAV_ROWS+i; local entry=entries[at]; nav.id=entry and entry.id
    active(nav.go,entry~=nil)
    if entry then text(nav.label,entry.name) end
    local selected=nav.id==M.selected
    if nav.selected~=selected then
      restyle(nav,selected and 'navOn' or 'nav')
      active(nav.marker.gameObject,selected); nav.selected=selected
    end
    local status,statusColor=navigationStatus(entry and plugins[entry.id],snapshot and snapshot.serverSwitch)
    text(nav.status,status)
    local hasStatus=status~=nil and status~=''
    if nav.hasStatus~=hasStatus then
      nav.label.rectTransform.sizeDelta=CS.UnityEngine.Vector2(hasStatus and 130 or 192,44)
      nav.hasStatus=hasStatus
    end
    if nav.statusColor~=statusColor then
      nav.status.color=tint(statusColor); nav.statusColor=statusColor
    end
  end
  for _,b in ipairs(M.categoryButtons) do
    local selected=b.category==M.category
    if b.selected~=selected then restyle(b,selected and 'tabOn' or 'nav'); b.selected=selected end
  end
  active(M.prevNav.go,M.navPages>1); active(M.nextNav.go,M.navPages>1)
  restyle(M.prevNav,M.navPage>0 and 'normal' or 'off')
  restyle(M.nextNav,M.navPage+1<M.navPages and 'normal' or 'off')
  text(M.sidebarCaption,categoryById[M.category].name..'模块')
  text(M.navPageText,M.navPages>1 and string.format('%d / %d',M.navPage+1,M.navPages) or '')
  text(M.detailTitle,page and (page.title or page.name) or (plugin and plugin.name or '插件管理'))
  active(M.detailDescription.gameObject,not homePage)
  local description=page and page.description
  if page and page.descriptionFor then description=page.descriptionFor() or description end
  if custom and page.modeDescription then description=page.modeDescription end
  local feedback=not homePage and M.feedback or nil
  if feedback and clock()>(M.feedbackUntil or 0) then feedback=nil end
  text(M.detailDescription,feedback or description or (plugin and plugin.description or '等待插件管理器加载…'))
  local descriptionColor=feedback and (M.feedbackKind=='error' and 'red' or M.feedbackKind=='warn' and 'yellow' or 'blue') or 'muted'
  if M.descriptionColor~=descriptionColor then M.detailDescription.color=tint(descriptionColor); M.descriptionColor=descriptionColor end
  text(M.hintText,TOUCH and '收起' or ('收起  '..bindingLabel('overlayToggle')))
  active(M.enableButton.go,plugin~=nil and not fullPage)
  for _,go in ipairs({M.detailStatus.gameObject,M.statusBox.gameObject,M.statusMark.gameObject}) do active(go,not fullPage) end
  if windowPage then text(M.detailStatus,WINDOW.status(M.windowSession))
  elseif keyPage then text(M.detailStatus,M.hotkeyFeedback or '统一设置插件现有快捷键；战斗功能仍需分别启用')
  elseif not custom and not fullPage then text(M.detailStatus,plugin and plugin.status or (uiPage and '设置即时生效' or '')) end
  local switching=M.selected=='local-service' and snapshot and snapshot.serverSwitch
  local state=plugin and (plugin.error and 'red' or ((switching and switching.working) and 'yellow' or (plugin.enabled and 'blue' or 'dim'))) or 'yellow'
  if M.paintedStatus~=state then M.statusMark.color=tint(state); M.paintedStatus=state end
  if plugin then
    text(M.enableButton.label,M.selected=='local-service' and (plugin.enabled and '切换到官服' or '切换到私服') or (plugin.enabled and '停用插件' or '启用插件'))
    restyle(M.enableButton,plugin.enabled and 'normal' or 'primary')
  end
  local settings=windowPage and WINDOW.settings or keyPage and (mgr and mgr.hotkeySettings or {}) or (uiPage and (mgr and mgr.uiSettings or {}) or (plugin and plugin.settings or {}))
  if page and page.settingsFor then settings=page.settingsFor(settings) end
  local cfg=keyPage and (snapshot and snapshot.hotkeys or {}) or (uiPage and (snapshot and snapshot.ui or {}) or (plugin and plugin.config or {}))
  M.optionPages=math.max(1,math.ceil(#settings/OPTION_ROWS)); M.optionPage=math.min(M.optionPage,M.optionPages-1)
  local paged=not fullPage and not custom and M.optionPages>1
  active(M.optionPageText.gameObject,paged); active(M.prevOption.go,paged); active(M.nextOption.go,paged)
  local optionCaption=page and page.optionCaption and page.optionCaption()
  local pageNumber=string.format('%d / %d',M.optionPage+1,M.optionPages)
  text(M.optionPageText,optionCaption and optionCaption..'  '..pageNumber or pageNumber)
  restyle(M.prevOption,M.optionPage>0 and 'normal' or 'off')
  restyle(M.nextOption,M.optionPage+1<M.optionPages and 'normal' or 'off')
  for i,row in ipairs(M.rows) do
    local at=M.optionPage*OPTION_ROWS+i
    local setting=not fullPage and not custom and settings[at] or nil; row.setting=setting
    active(row.strip.gameObject,setting~=nil); active(row.value.go,setting~=nil)
    layoutOption(row,setting and setting.type)
    if setting then
      text(row.label,setting.label); local value=cfg[setting.key]
      restyle(row.value,value_style(setting,value))
      if setting.type=='hotkey' then value=M.capture and M.capture.key==setting.key and '正在录制…' or (value=='None' and '未绑定' or value or setting.default)
      elseif setting.type=='action' then value=setting.button or '执行一次'
      elseif setting.type=='bool' then value=value and '开启' or '关闭'
      elseif setting.type=='enum' then for _,o in ipairs(setting.options) do if o.value==value then value=o.label; break end end
      else value=tostring(value)..(setting.unit or '') end
      text(row.value.label,value)
    end
  end
  active(M.resetButton.go,not fullPage and not custom and (plugin~=nil or uiPage or keyPage)
    and (not page or not page.allowReset or page.allowReset()))
  pages:paint(M.selected,cfg)
  if snapshot then
    M:ApplyOpacity(snapshot.ui)
    M.maxLines=snapshot.ui.logLimit
    while #M.lines>M.maxLines do table.remove(M.lines,1) end
    local scale=snapshot.ui.scalePercent
    if TOUCH then M:ClampToSafeArea()
    else M:FitDesktopOverlay(scale) end
    local metrics=snapshot.metrics or {}
    local footer=windowPage and M.windowSession.message or (plugin and plugin.error and ('错误：'..plugin.error) or snapshot.message)
    if custom and page.plainFooter then footer=tostring(footer or ''):gsub('<','‹'):gsub('>','›') end
    text(M.footerText,footer)
    text(M.footerMetrics,string.format('队列 %d    ·    丢弃 %d',metrics.pending or 0,metrics.dropped or 0))
    M.revision=snapshot.revision
  else
    text(M.footerText,M.statusText or '等待插件运行时…')
    text(M.footerMetrics,'')
  end
  M.dirty=false
end
local COLORS={warning='#FFD500',error='#EB453D',status='#3FB5EE',lua='#C3B0E8',log='#D8D8D8'}
local function sanitize(value)
  value=tostring(value):gsub('%c',' '):gsub('<','‹'):gsub('>','›')
  if #value>600 then
    local stop=600
    while stop>0 and value:byte(stop+1) and value:byte(stop+1)>=128 and value:byte(stop+1)<192 do stop=stop-1 end
    value=value:sub(1,stop)..'…'
  end
  return value
end
function M:Append(kind,value)
  M.lines[#M.lines+1]=string.format('<color=#6A6A6A>%s</color>  <color=%s>%s</color>',os.date('%H:%M:%S'),COLORS[kind] or '#CCCCCC',sanitize(value))
  while #M.lines>M.maxLines do table.remove(M.lines,1) end
  M.fed=M.fed+1; if M.selected=='logs' then M.dirty=true end
end
function M:AppendBatch(lines) for _,line in ipairs(lines) do M:Append(line[1],line[2]) end end
function M:SetStatus(hooks,luaOn,fed) M.statusText=string.format('hooks=%s  lua=%s  fed=%s',tostring(hooks),luaOn and 'on' or 'off',tostring(fed)) end
function M:Clear() M.lines={}; M.logOffset=0; M.dirty=true end
function M:Recent(n)
  local result={}
  for i=math.max(1,#M.lines-(n or #M.lines)+1),#M.lines do result[#result+1]=M.lines[i] end
  return table.concat(result,string.char(10))
end
function M:CancelPointer(down) M.drag=nil; M.pointerDown=down~=false end
function M:SetVisible(value)
  if not value then
    M:CancelHotkey(); M:CloseMaaImport(); M:CloseBattleEdit(); M.pendingRecruit=nil
    if M.ClearServerConsoleProbe then M:ClearServerConsoleProbe() end
  end
  local opening=value and not M.visible
  M.visible=value; M.drag=nil; M.dirty=true; M.nextRefresh=0; M.nextNetwork=0; M.nextRng=0; M.nextMaa=0; M.nextHome=0; M.nextBlackstream=0
  if opening then
    local mgr=manager()
    if not mgr or not mgr.config or not mgr.config.ui or mgr.config.ui.openHome~=false then M:Select('home') end
  end
  if M.root then pcall(function()
    active(M.root,M.visible or TOUCH)
    if TOUCH then active(M.panel,M.visible); active(M.launcher,not M.visible) end
    M:ApplyOpacity()
    if opening then M:StartSweep(true) elseif not M.visible then M:StopSweep() end
  end) end
end
local function cursorCanvas()
  -- The PC software cursor has its own camera above the menu HUD. Reuse that
  -- render context while keeping our own canvas immediately below the cursor.
  -- Cache the manager, and retry discovery slowly while loading or after loss.
  if not alive(M.mouseManager) then
    if clock()<(M.nextMouseProbe or 0) then return end
    M.nextMouseProbe=clock()+1
    local ok,value=pcall(function()
      local kind=CS.Torappu.UI.PCMouseMgr
      if DTNEXT_BATTLE and DTNEXT_BATTLE.privateAccess then DTNEXT_BATTLE.privateAccess(kind)
      else pcall(function() xlua.private_accessible(kind) end) end
      return CS.UnityEngine.Object.FindObjectOfType(typeof(kind))
    end)
    M.mouseManager=ok and value or nil
  end
  local ok,canvas,camera=pcall(function()
    local mouse=M.mouseManager
    if not mouse or mouse.m_showSoftCursor~=true then return end
    return mouse._canvasUI,mouse._cameraUI
  end)
  if ok and alive(canvas) and alive(camera) and camera.enabled~=false then return canvas,camera end
end
function M:SyncScene()
  local c,ui
  if DTNEXT_BATTLE then c,ui=DTNEXT_BATTLE.context() end
  if c~=M.lastBattle then
    M:CloseBattleEdit(); M:ResetStrongholdView()
    if c then M:SetVisible(false) end
    M.lastBattle=c
  end
  if TOUCH then
    -- Mobile has no PC software cursor: keep the owned ScreenSpaceOverlay canvas.
    local overlay=CS.UnityEngine.RenderMode.ScreenSpaceOverlay
    if M.canvas.renderMode~=overlay then M.canvas.renderMode=overlay end
    if alive(M.canvas.worldCamera) then M.canvas.worldCamera=nil end
    if M.canvas.sortingLayerID~=0 then M.canvas.sortingLayerID=0 end
    if M.canvas.sortingOrder~=30000 then M.canvas.sortingOrder=30000 end
    M.boundCanvas=nil; M.boundCamera=nil; M.boundOrder=nil; M.boundLayer=nil
    return
  end
  -- Keep the existing battle render context. Outside battle, an Overlay would
  -- hide the native camera-rendered software cursor regardless of sort order.
  local source=DTNEXT_BATTLE and DTNEXT_BATTLE.get(ui,'_rootCanvas')
  local camera=source and alive(source) and source.worldCamera
  local order=6100
  if not alive(camera) then
    source,camera=cursorCanvas()
    if source then order=(tonumber(source.sortingOrder) or 0)-1 end
  end
  if source and alive(source) and alive(camera) then
    if M.boundCanvas~=source or M.boundCamera~=camera or M.boundOrder~=order or M.boundLayer~=source.sortingLayerID then
      M.canvas.renderMode=CS.UnityEngine.RenderMode.ScreenSpaceCamera
      M.canvas.worldCamera=camera
      -- PC strips the planeDistance getter; nil would silently set zero and clip the canvas.
      local distance=100
      pcall(function()
        local origin=camera.transform.position; local position=source.transform.position
        local forward=camera.transform.forward
        distance=(position.x-origin.x)*forward.x+(position.y-origin.y)*forward.y+(position.z-origin.z)*forward.z
      end)
      M.canvas.planeDistance=math.max(camera.nearClipPlane+1,math.min(camera.farClipPlane-1,distance))
      M.canvas.sortingLayerID=source.sortingLayerID; M.canvas.sortingOrder=order
      for _,go in ipairs(M.nodes) do go.layer=source.gameObject.layer end
      M.boundCanvas=source; M.boundCamera=camera; M.boundOrder=order; M.boundLayer=source.sortingLayerID
    end
  elseif M.boundCanvas then
    M.canvas.renderMode=CS.UnityEngine.RenderMode.ScreenSpaceOverlay
    M.canvas.worldCamera=nil; M.canvas.sortingLayerID=0; M.canvas.sortingOrder=30000
    for _,go in ipairs(M.nodes) do go.layer=0 end
    M.boundCanvas=nil; M.boundCamera=nil; M.boundOrder=nil; M.boundLayer=nil
  end
end
function M:Toggle()
  M:SyncScene(); M:SetVisible(not M.visible)
  if M.visible then pcall(function() CS.Torappu.UI.PCCursorHelper.RefreshCursor() end) end
end
function M:Pointer(sx,sy,down,cw,ch)
  local wasDown=M.pointerDown; M.pointerDown=down
  if not M.visible or not M.root then M.drag=nil; return end
  local ok=pcall(function()
    if cw and ch and cw>0 and ch>0 then sx=sx*CS.UnityEngine.Screen.width/cw; sy=(ch-sy)*CS.UnityEngine.Screen.height/ch end
    local point=CS.UnityEngine.Vector2(sx,sy)
    local function hit(rect) return CS.UnityEngine.RectTransformUtility.RectangleContainsScreenPoint(rect,point,M.boundCamera) end
    local drag=M.drag
    if down and not wasDown and not drag then
      local control
      for _,b in ipairs(M.controls) do
        if (M.importOpen==true)==(b.modal==true) and (M.battleEdit~=nil)==(b.battleModal==true)
          and b.go.activeSelf and hit(b.rect) then control=b; break end
      end
      local title=not M.importOpen and not M.battleEdit and not control and hit(M.titleRect)
      if control or title then M.drag={startX=sx,startY=sy,baseX=M.panelX,baseY=M.panelY,control=control,title=title,moved=false} end
    elseif drag then
      local dx,dy=sx-drag.startX,sy-drag.startY
      if dx*dx+dy*dy>100 then drag.moved=true end
      if down and drag.title and drag.moved then
        local scale=M.touchScale or M.canvas.scaleFactor or 1
        M.panelX=math.max(-M.panelWidth+120,math.min(CS.UnityEngine.Screen.width/scale-120,drag.baseX+dx/scale))
        M.panelY=math.max(-CS.UnityEngine.Screen.height/scale+60,math.min(0,drag.baseY+dy/scale))
        if TOUCH then M:ClampToSafeArea(true) else M.panelRect.anchoredPosition=CS.UnityEngine.Vector2(M.panelX,M.panelY) end
      elseif not down then
        M.drag=nil
        if not drag.moved and drag.control and hit(drag.control.rect) then drag.control.callback() end
      end
    end
  end)
  if not ok then M.drag=nil end
end
-- Touch coordinates already use Unity's bottom-left screen origin. Do not apply
-- the Win32 client-area/DPI conversion used by native desktop Pointer calls.
local function finite(value,fallback)
  value=tonumber(value)
  if not value or value~=value or value==math.huge or value==-math.huge then return fallback end
  return value
end
function M:CancelTouch(wait)
  M.touchFinger=nil; M.touchGesture=nil; M.touchWait=wait==true
  M:CancelPointer(false)
end
function M:FitDesktopOverlay(requested)
  if TOUCH or not M.panelRect then return end
  local screen=CS.UnityEngine.Screen
  if not screen then return end
  local w,h=tonumber(screen.width),tonumber(screen.height)
  if not w or not h or w<=0 or h<=0 then return end
  local pref=math.max(1,tonumber(requested) or 100)
  local old=M.desktopBounds
  if old and old.w==w and old.h==h and old.pref==pref and old.wide==M.wide then return end
  M.desktopBounds={w=w,h=h,pref=pref,wide=M.wide}
  M.appliedScale=pref
  -- MatchWidthOrHeight=.5 uses the geometric mean of the two axis scales.
  local native=math.sqrt(w/1920*h/1080)
  local fit=math.min(w/(M.panelWidth+32),h/(M.panelHeight+32))
  -- Keep small-window text readable. Use the full compact factor at 1080p;
  -- taper it towards 1 on screens with less vertical space.
  local density=M.wide and 1 or (1-.16*math.max(0,math.min(1,(h-540)/540)))
  local scale=math.min(native*pref/100*density,fit)
  local multiplier=native/scale
  if M.desktopMultiplier~=multiplier then
    M.scaler.referenceResolution=CS.UnityEngine.Vector2(1920*multiplier,1080*multiplier)
    M.desktopMultiplier=multiplier
  end
  if old and (old.w~=w or old.h~=h) then M:CancelPointer() end
  M.panelX=math.max(0,math.min(w/scale-M.panelWidth,M.panelX))
  M.panelY=math.min(0,math.max(M.panelHeight-h/scale,M.panelY))
  M.panelRect.anchoredPosition=CS.UnityEngine.Vector2(M.panelX,M.panelY)
end
function M:ClampToSafeArea(moving)
  if not TOUCH or not M.root then return end
  local screen=CS.UnityEngine.Screen
  local w,h=finite(screen.width,0),finite(screen.height,0)
  if w<=0 or h<=0 then return end
  local area
  pcall(function() area=screen.safeArea end)
  local x,y,sw,sh=0,0,w,h
  if area then
    x=math.max(0,math.min(w,finite(area.x,0))); y=math.max(0,math.min(h,finite(area.y,0)))
    sw=math.max(0,math.min(w-x,finite(area.width,w))); sh=math.max(0,math.min(h-y,finite(area.height,h)))
    if sw<=0 or sh<=0 then x,y,sw,sh=0,0,w,h end
  end
  local mgr=manager()
  local preference=finite(mgr and mgr.config and mgr.config.ui and mgr.config.ui.scalePercent,100)
  local fit=math.min(sw/(M.panelWidth+32),sh/(M.panelHeight+32))
  local scale=math.max(.00001,fit*math.max(.5,math.min(1,preference/100)))
  local signature=table.concat({w,h,x,y,sw,sh,scale},':')
  if not moving and signature==M.touchBounds then return end
  if signature~=M.touchBounds then
    if M.touchBounds then M:CancelTouch(true) end
    M.touchBounds=signature; M.touchScale=scale; M.scaler.scaleFactor=scale
  end
  local left,right=x/scale,(x+sw)/scale
  local bottom,top=(y-h)/scale,(y+sh-h)/scale
  M.panelX=math.max(left,math.min(right-M.panelWidth,M.panelX))
  M.panelY=math.max(bottom+M.panelHeight,math.min(top,M.panelY))
  M.panelRect.anchoredPosition=CS.UnityEngine.Vector2(M.panelX,M.panelY)
  M.launcherX=math.max(left,math.min(right-72,M.launcherX or left+16))
  M.launcherY=math.max(bottom+72,math.min(top,M.launcherY or top-16))
  M.launcherRect.anchoredPosition=CS.UnityEngine.Vector2(M.launcherX,M.launcherY)
end
local function touch_phase(t,name,number)
  local kinds=CS.UnityEngine.TouchPhase
  return t.phase==(kinds and kinds[name] or number)
end
function M:PollTouch()
  if not TOUCH or not M.root then return end
  local ok,errorText=pcall(function()
    local U=CS.UnityEngine
    if U.Application and U.Application.isFocused==false then M:CancelTouch(true); return end
    local count=math.max(0,math.min(32,finite(U.Input.touchCount,0)))
    if count==0 then M:CancelTouch(false); return end
    if M.touchWait then return end
    local touch
    for i=0,count-1 do
      local candidate=U.Input.GetTouch(i)
      if M.touchFinger~=nil then
        if candidate.fingerId==M.touchFinger then touch=candidate; break end
      elseif touch_phase(candidate,'Began',0) then touch=candidate; break end
    end
    if not touch then
      if M.touchFinger~=nil then M:CancelTouch(true) end
      return
    end
    local point=touch.position; local sx,sy=point.x,point.y
    if touch_phase(touch,'Canceled',4) then M:CancelTouch(true); return end
    local ended=touch_phase(touch,'Ended',3)
    if M.touchFinger==nil then
      if ended then return end
      M.touchFinger=touch.fingerId
      local launcher=not M.visible and U.RectTransformUtility.RectangleContainsScreenPoint(M.launcherRect,U.Vector2(sx,sy),nil)
      if launcher then
        M.touchGesture={startX=sx,startY=sy,baseX=M.launcherX,baseY=M.launcherY,moved=false}
      else M:Pointer(sx,sy,true) end
    elseif M.touchGesture then
      local drag=M.touchGesture; local dx,dy=sx-drag.startX,sy-drag.startY
      if dx*dx+dy*dy>100 then drag.moved=true end
      if drag.moved and not ended then
        M.launcherX=drag.baseX+dx/M.touchScale; M.launcherY=drag.baseY+dy/M.touchScale
        M:ClampToSafeArea(true)
      elseif ended and not drag.moved and U.RectTransformUtility.RectangleContainsScreenPoint(M.launcherRect,U.Vector2(sx,sy),nil) then
        M:Toggle()
      end
    else M:Pointer(sx,sy,not ended) end
    if ended then M:CancelTouch(true) end
  end)
  if not ok then M:CancelTouch(true); M.inputError=tostring(errorText) else M.inputError=nil end
end
function M:Pulse()
  M.tick=M.tick+1; local stamp=clock()
  local ok,err=pcall(function()
    if not M.root or stamp>=M.nextProbe then
      M.nextProbe=stamp+.5
      if not built() then M.boundCanvas=nil; M.boundCamera=nil; M:Build() end
      M:SyncScene()
    end
    if TOUCH then M:ClampToSafeArea(); M:PollTouch()
    else
      M:FitDesktopOverlay(M.appliedScale)
      if WINDOW and WINDOW.update(M.windowSession,stamp) then M.dirty=true; M.nextRefresh=0 end
    end
    M:SampleRun()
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
    if not built() then discard() end
  end
end
local ok,err=pcall(M.Build,M)
if not ok then M.error=tostring(err) end
if preparing then
  if not ok then error(M.error,0) end
  return M
end
DTNEXT_OVERLAY=M
return 'overlay v'..M.VERSION..(ok and ' ready' or (' error='..tostring(err)))
