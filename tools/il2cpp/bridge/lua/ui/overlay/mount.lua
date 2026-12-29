function M:Prepare()
  if not (alive(M.font) and alive(M.numberFont)) then M.font,M.numberFont=resolve_fonts() end
  if not alive(M.font) then error('找不到可用中文字体',0) end
end
function M:Mount(host,page)
  discard()
  M:Prepare()
  M.visible=true
  M.nextRefresh=0;M.nextNetwork=0;M.nextRng=0;M.nextMaa=0;M.nextHome=0;M.nextBlackstream=0
  local A=CS.UnityEngine.TextAnchor
  local W,H=M.panelWidth,M.panelHeight
  local root
  local ok,err=pcall(function()
    local rootRect;root,rootRect=make_go('DTNext-SettingsPage',nil)
    root:SetActive(false)
    root:AddComponent(typeof(CS.UnityEngine.UI.LayoutElement)).ignoreLayout=true
    rootRect:SetParent(host,false);root.layer=host.gameObject.layer
    M.root=root
    M.panel,M.panelRect=make_go('PluginSettings',rootRect)
    place(M.panelRect,0,1,0,0,W,H)
    M.group=M.panel:AddComponent(typeof(CS.UnityEngine.CanvasGroup))
    M.group.blocksRaycasts=true; M.group.interactable=true; M.group.alpha=1
    local bg=box('Background',0,0,W,H,'bg'); bg.raycastTarget=true
    box('Header',0,0,W,72,'header')
    box('Spine',20,20,6,32,'ember')
    box('Notch',29,20,6,14,'mint')
    box('Bead',29,37,6,6,'white')
    M.titleText=label('Title',48,8,175,35,23,'white',A.MiddleLeft)
    text(M.titleText,'插件工具箱')
    local signature=label('TerminalSeries',49,42,166,18,12,'muted',A.MiddleLeft,M.numberFont)
    text(signature,'DTNEXT   /   TOOLKIT')
    local hide=button('Hide',W-118,16,102,40,'收起',function() M:Toggle() end,{size=15,pad=4})
    M.hintText=hide.label
    M.hintText.resizeTextForBestFit=true; M.hintText.resizeTextMinSize=10; M.hintText.resizeTextMaxSize=15
    box('HeaderRule',0,72,W,1,'line')
    M.sweepTail=box('HeaderSweepTail',0,71,1,2,'clear')
    M.sweepCore=box('HeaderSweepCore',0,71,1,2,'clear')
    M:StopSweep()
    M.categoryButtons={}
    local tabX,tabGap=240,4
    local tabEnd=W-134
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
    box('SidebarRail',218,99,6,6,'mint')
    for i=1,NAV_ROWS do
      local nav=button('Nav'..i,12,128+(i-1)*50,216,44,'',
        function() local id=M.nav[i].id; if id and id~=M.selected then M:Select(id) end end,
        {style='nav',align=A.MiddleLeft,pad=12,size=16})
      nav.label.resizeTextForBestFit=true; nav.label.resizeTextMinSize=11; nav.label.resizeTextMaxSize=16
      nav.status=make_text('Nav'..i..'Status',nav.go.transform,0,1,12,-23,80,19,12,tint('muted'),A.MiddleLeft)
      nav.binding=make_text('Nav'..i..'Key',nav.go.transform,0,1,92,-22,112,20,13,tint('yellow'),A.MiddleRight)
      nav.binding.resizeTextForBestFit=true; nav.binding.resizeTextMinSize=9; nav.binding.resizeTextMaxSize=13
      nav.marker=make_image('Nav'..i..'Marker',nav.go.transform,0,1,0,0,4,44,tint('ember'))
      active(nav.marker.gameObject,false); M.nav[i]=nav
    end
    M.dock=button('BindingsDock',12,522,216,48,TOUCH and '界面设置' or '快捷键设置',
      function() if TOUCH then M:Select('ui') else M:ShowBindings() end end,{style='tab',align=A.MiddleLeft,size=15})
    place(M.dock.label.rectTransform,0,1,12,0,86,48)
    M.dock.binding=make_text('BindingsDockKey',M.dock.go.transform,0,1,100,0,104,48,14,tint('yellow'),A.MiddleRight)
    M.dock.binding.resizeTextForBestFit=true; M.dock.binding.resizeTextMinSize=9; M.dock.binding.resizeTextMaxSize=14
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
        if (not ok or M.selected=='local-service') and message then M:Notify(message,ok and 'status' or 'error') end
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
    M.resetButton=button('Reset',X,532,168,38,'恢复默认配置',function()
      M:CancelHotkey()
      if manager() then
        local ok,err=manager():Reset(M.selected)
        if not ok then M:Notify(err,'error') end
        M.dirty=true
      end
    end,{size=15})
    M.prevOption=button('PreviousOptions',X+CW-342,532,86,38,'上一页',function() M:CancelHotkey(); M.optionPage=math.max(0,M.optionPage-1); M.dirty=true; M.nextRefresh=0 end,{size=15})
    M.optionPageText=label('OptionPage',X+CW-252,532,162,38,14,'muted',A.MiddleCenter)
    M.nextOption=button('NextOptions',X+CW-86,532,86,38,'下一页',function() M:CancelHotkey(); M.optionPage=math.min((M.optionPages or 1)-1,M.optionPage+1); M.dirty=true; M.nextRefresh=0 end,{size=15})
    pages:build(X,CW,W,A)
    box('Footer',0,H-36,W,36,'header'); box('FooterRule',0,H-36,W,1,'line')
    M.footerText=label('Footer',24,H-36,W-250,36,13,'muted',A.MiddleLeft)
    M.footerText.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    M.footerMetrics=label('FooterMetrics',W-216,H-36,192,36,13,'muted',A.MiddleRight)
    local mgr=manager()
    local landing=not mgr or not mgr.config or not mgr.config.ui or mgr.config.ui.openHome~=false
    M:Select(page or (landing and M.landingPage or M.selected))
    if M.selected=='hotkeys' then M.optionPage=M.directKeyPage or 0 end
    M.error=nil;M:Refresh(true)
    assert(M:FitSettings(host),'原生设置区域不足')
    active(root,true)
    M:StartSweep(true)
  end)
  if not ok then M.visible=false;discard(root);error(err,0) end
end
function M:Select(id)
  if (TOUCH and id=='hotkeys') or (not WINDOW and id=='window') then id='ui' end
  if not categoryForPage[id] then id=M.landingPage end
  local changed=M.selected~=id
  if changed and M.selected=='stronghold-helper' then M:ResetStrongholdView() end
  M:CancelHotkey(); M:CloseMaaImport(); M:CloseBattleEdit()
  if changed and id=='hotkeys' then M.hotkeyFeedback=nil end
  M.category=categoryForPage[id]
  M.categorySelection[M.category]=id
  M.navPage=0
  for i,entry in ipairs(entriesFor(M.category)) do
    if entry.id==id then M.navPage=math.floor((i-1)/NAV_ROWS); break end
  end
  M.selected=id; M.logOffset=0; M.optionPage=0; M.dirty=true; M.nextRefresh=0; M.nextHome=0; M.nextBlackstream=0; M.nextRunRecord=0
  M.pendingRecruit=nil
  pages:resetSelection()
  if changed then M.paintedPage=nil; M.drag=nil; M:StartSweep(false) end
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
  if category=='home' then M:Select(M.landingPage); return end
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
  if M.capture then
    hotkeyAPI('cancel',{id=M.capture.id}); M.capture=nil; M.dirty=true
  end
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
    local ok,value,message=pcall(M.SaveBinding,M,mgr,key,result.binding)
    M.hotkeyFeedback=ok and value and ('已保存快捷键：'..tostring(result.binding)) or tostring(not ok and value or message or mgr.message or '保存失败')
    M:CancelHotkey(); M.nextRefresh=0
  elseif result.status=='cancelled' then
    M.hotkeyFeedback=result.message or '已取消快捷键录制'; M:CancelHotkey(); M.nextRefresh=0
  end
end
