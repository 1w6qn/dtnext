-- Native UGUI plugin manager, styled after the game's PRTS terminal. Input runs on the Unity main thread.
local old=DTNEXT_OVERLAY
if old then
  pcall(function() if old.CancelHotkey then old:CancelHotkey() end end)
  pcall(function() if old.CloseMaaImport then old:CloseMaaImport() end end)
end
if old and old.root then
  pcall(function() old.root:SetActive(false); CS.UnityEngine.Object.Destroy(old.root) end)
end
local TOUCH=DTNEXT_PLATFORM=='android'
local NAV_ROWS,OPTION_ROWS,LOG_ROWS,NETWORK_ROWS=7,5,15,5
local M={VERSION='3.1',maxLines=100,lines={},dirty=true,visible=false,alpha=0,optionPage=0,
  panelWidth=1000,panelHeight=620,panelX=24,panelY=-160,fed=0,tick=0,textWrites=0,
  selected='home',logOffset=0,navPage=0,nextProbe=0,nextRefresh=0,nextStatus=0,
  networkMode='records',nextNetwork=0,rngView=false,nextRng=0,maaView=false,nextMaa=0,touchEnabled=TOUCH,
  category='home',feedback=nil,feedbackKind='status',feedbackUntil=0,nextHome=0,storyQuick=false,
  homeButtons={},categoryButtons={},accountButtons={},blackstreamButtons={},runButtons={},pendingRecruit=nil,recruitPreview=nil,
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
local function color(r, g, b, a)
  return CS.UnityEngine.Color(r, g, b, a or 1)
end

local function alive(object)
  if object == nil then return false end
  local ok, value = pcall(function() return CS.UnityEngine.Object.op_Implicit(object) end)
  if ok then return value == true end
  ok, value = pcall(function() return not CS.UnityEngine.Object.op_Equality(object, nil) end)
  if ok then return value == true end
  -- 未导出 Unity 运算符时，name 仍会访问原生对象并拒绝已销毁的包装。
  ok, value = pcall(function() return object.name ~= nil end)
  return ok and value == true
end

local UI_FIELDS = { "root", "canvas", "scaler", "panel", "panelRect", "group",
  "titleRect", "titleText", "hintText", "hintRect", "bodyText", "footerText", "footerRect",
  "networkSummaryText", "networkDetailText", "networkDetailBox", "logBox", "statusBox", "statusMark",
  "rngSummaryText", "rngStateText", "rngLeftText", "rngRightText", "rngDetailBox",
  "strongholdBox", "strongholdLeft", "strongholdRight",
  "homeBox", "homeFeedback", "homeLeft", "homeRight", "homeTip",
  "accountBox", "accountLeft", "accountRight",
  "blackstreamBox", "blackstreamGrid", "blackstreamInfo",
  "runBox", "runSummary", "runHistory",
  "maaSummaryText", "maaTitleText", "maaLeftText", "maaRightText", "maaNotesText", "maaDetailBox", "maaModeRect" }

local function built()
  for _, key in ipairs(UI_FIELDS) do
    if not alive(M[key]) then return false end
  end
  if #(M.categoryButtons or {})<5 then return false end
  for _, b in ipairs(M.categoryButtons) do if not alive(b.go) then return false end end
  if #(M.nav or {})<NAV_ROWS then return false end
  for _, nav in ipairs(M.nav) do if not alive(nav.go) or not alive(nav.dot) then return false end end
  if #(M.homeButtons or {})<10 then return false end
  for _, b in ipairs(M.homeButtons) do if not alive(b.go) then return false end end
  if #(M.accountButtons or {})<2 then return false end
  for _, b in ipairs(M.accountButtons) do if not alive(b.go) then return false end end
  if #(M.blackstreamButtons or {})<2 then return false end
  for _, b in ipairs(M.blackstreamButtons) do if not alive(b.go) then return false end end
  if #(M.runButtons or {})<3 then return false end
  for _, b in ipairs(M.runButtons) do if not alive(b.go) then return false end end
  if M.editor and (not alive(M.editor.root) or not alive(M.editor.field) or not alive(M.editor.text)) then return false end
  if TOUCH and (not alive(M.launcher) or not alive(M.launcherRect)) then return false end
  return alive(M.font) and alive(M.displayFont) and alive(M.numberFont)
end

local function discard(root)
  if M.CancelHotkey then pcall(M.CancelHotkey,M) end
  if M.CloseMaaImport then pcall(M.CloseMaaImport,M) end
  M.editor=nil
  root = root or M.root
  for _, key in ipairs(UI_FIELDS) do M[key] = nil end
  M.homeButtons={}; M.categoryButtons={}; M.accountButtons={}; M.blackstreamButtons={}; M.runButtons={}
  M.descriptionColor=nil; M.homeFeedbackColor=nil; M.homeRightColor=nil
  M.drag = nil
  M.launcher=nil; M.launcherRect=nil; M.touchFinger=nil; M.touchGesture=nil; M.touchWait=true; M.touchBounds=nil; M.touchScale=nil
  M.alpha = 0
  if root ~= nil then
    -- Destroy 延迟到帧末，先隐藏，避免同一帧重建时叠两份。
    pcall(function() root:SetActive(false) end)
    pcall(function() CS.UnityEngine.Object.Destroy(root) end)
  end
end

-- 中文正文优先用游戏主 UI 字体（Noto Sans Hans）；英文标题与数字借用游戏自己的
-- Novecento wide / Bender，缺失时退回正文字体。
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
  return main, find_font(fonts, { "Novecentowide-Bold", "Novecentowide-Medium", "Novecentowide" }) or main,
    find_font(fonts, { "JovannyLemonad-Bender", "Bender" }) or main
end

local function make_go(name, parent)
  local go = CS.UnityEngine.GameObject(name)
  if M.nodes then M.nodes[#M.nodes+1]=go end
  local ok, rect = pcall(function()
    local result = go:AddComponent(typeof(CS.UnityEngine.RectTransform))
    if parent ~= nil then
      go.transform:SetParent(parent, false)
      if parent.gameObject.layer~=nil then go.layer=parent.gameObject.layer end
    end
    return result
  end)
  if not ok then
    pcall(function() go:SetActive(false) end)
    pcall(function() CS.UnityEngine.Object.Destroy(go) end)
    error(rect, 0)
  end
  return go, rect
end

local function place(rect, ax, ay, px, py, w, h, pivotx, pivoty)
  local anchor = CS.UnityEngine.Vector2(ax, ay)
  rect.anchorMin = anchor
  rect.anchorMax = anchor
  rect.pivot = CS.UnityEngine.Vector2(pivotx or 0, pivoty or 1)
  rect.anchoredPosition = CS.UnityEngine.Vector2(px, py)
  rect.sizeDelta = CS.UnityEngine.Vector2(w, h)
end

local function make_image(name, parent, ax, ay, px, py, w, h, tint)
  local go, rect = make_go(name, parent)
  place(rect, ax, ay, px, py, w, h)
  local image = go:AddComponent(typeof(CS.UnityEngine.UI.Image))
  image.color = tint
  image.raycastTarget = false
  return image, rect
end

local function make_text(name, parent, ax, ay, px, py, w, h, size, tint, align, font)
  local go, rect = make_go(name, parent)
  place(rect, ax, ay, px, py, w, h)
  local text = go:AddComponent(typeof(CS.UnityEngine.UI.Text))
  text.font = font or M.font
  text.fontSize = size
  text.color = tint
  text.supportRichText = true
  text.alignment = align or CS.UnityEngine.TextAnchor.UpperLeft
  text.horizontalOverflow = CS.UnityEngine.HorizontalWrapMode.Wrap
  text.verticalOverflow = CS.UnityEngine.VerticalWrapMode.Overflow
  text.lineSpacing = 1.18
  text.raycastTarget = false
  text.text = ""
  return text, rect
end

local function clock()
  local ok, value=pcall(function() return CS.UnityEngine.Time.realtimeSinceStartup end)
  return ok and value or M.tick/30
end
local function text(target,value)
  value=tostring(value or '')
  if target.text~=value then target.text=value; M.textWrites=M.textWrites+1 end
end
local function active(target,value) if target.activeSelf~=value then target:SetActive(value) end end
-- 罗德岛终端配色：近黑底、白字、黄色强调，蓝色为主操作，红色仅用于异常。
local PALETTE={bg={.071,.071,.071,.97},header={.035,.035,.035,1},sidebar={.094,.094,.094,1},
  surface={.11,.11,.11,1},terminal={.043,.043,.043,1},control={.165,.165,.165,1},tab={.137,.137,.137,1},
  line={.22,.22,.22,1},edge={.32,.32,.32,1},white={1,1,1,1},text={.88,.88,.88,1},muted={.60,.60,.60,1},
  dim={.38,.38,.38,1},black={.05,.05,.05,1},yellow={1,.835,0,1},blue={0,.6,.87,1},blueEdge={.5,.83,1,1},
  red={.92,.27,.24,1},watermark={1,1,1,.05},clear={0,0,0,0}}
local function tint(token)
  local c=PALETTE[token]; return color(c[1],c[2],c[3],c[4])
end
local STYLES={normal={'control','text','edge'},primary={'blue','white','blueEdge'},light={'white','black','yellow'},
  off={'control','muted','edge'},warn={'yellow','black','black'},tab={'tab','text','clear'},tabOn={'white','black','yellow'}}
local function restyle(b,style)
  if b.style==style then return end
  local s=STYLES[style]; b.style=style
  b.image.color=tint(s[1]); b.label.color=tint(s[2]); b.edge.color=tint(s[3])
end
local function box(name,x,y,w,h,token)
  return make_image(name,M.panel.transform,0,1,x,-y,w,h,tint(token))
end
local function label(name,x,y,w,h,size,token,align,font)
  return make_text(name,M.panel.transform,0,1,x,-y,w,h,size,tint(token),align,font)
end
-- 按钮底部 2px 色条是游戏按钮的标志性细节；opts: style/align/size/pad/font。
local function button(name,x,y,w,h,caption,callback,opts)
  opts=opts or {}
  local image,rect=box(name,x,y,w,h,'control')
  local edge=make_image(name..'Edge',image.gameObject.transform,0,0,0,2,w,2,tint('edge'))
  local pad=opts.pad or 12
  local labelText=make_text(name..'Label',image.gameObject.transform,0,1,pad,0,w-pad-12,h,opts.size or 16,tint('text'),
    opts.align or CS.UnityEngine.TextAnchor.MiddleCenter,opts.font)
  text(labelText,caption)
  local result={rect=rect,image=image,label=labelText,edge=edge,go=image.gameObject,callback=callback}
  restyle(result,opts.style or 'normal')
  M.controls[#M.controls+1]=result; return result
end
local function manager() return DTNEXT_MANAGER end
local CATEGORY_IDS={home={'home','player','battle','maa','network-monitor','stronghold-helper','local-service'},
  daily={'maa','local-service'},combat={'battle','stronghold-helper','blackstream','runjournal'},
  tools={'network-monitor','friend-login-time','unity-log','postprocess','frame-rate'},system={'ui','hotkeys','logs'}}
local CATEGORY_OF={}
for category,ids in pairs(CATEGORY_IDS) do
  if category~='home' then for _,id in ipairs(ids) do CATEGORY_OF[id]=category end end
end
CATEGORY_OF.home='home'; CATEGORY_OF.player='home'
local function catalogEntries()
  local mgr=manager(); local entries={}
  for _,def in ipairs(mgr and mgr.catalog or {{id='friend-login-time',name='好友登录时间'},
    {id='enemy-hp',name='敌方血量'},{id='unity-log',name='游戏日志'}}) do entries[#entries+1]=def end
  if not TOUCH then entries[#entries+1]={id='hotkeys',name='快捷键设置'} end
  entries[#entries+1]={id='ui',name='界面设置'}; entries[#entries+1]={id='logs',name='日志记录'}
  entries[#entries+1]={id='runjournal',name='局内记录'}; entries[#entries+1]={id='blackstream',name='黑流树海'};
  entries[#entries+1]={id='player',name='账户总览'}; entries[#entries+1]={id='home',name='总览首页'}
  return entries
end
local function entriesFor(category)
  local map={}; for _,entry in ipairs(catalogEntries()) do map[entry.id]=entry end
  local out={}
  for _,id in ipairs(CATEGORY_IDS[category] or {}) do if map[id] then out[#out+1]=map[id] end end
  return out
end
local function categoryOf(id) return CATEGORY_OF[id] or 'system' end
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
function M:Build()
  if built() then return end
  discard(); M.controls,M.nav,M.rows,M.nodes,M.networkRows={},{},{},{},{}; M.appliedScale=nil; M.paintedStatus=nil
  if not (alive(M.font) and alive(M.displayFont) and alive(M.numberFont)) then M.font,M.displayFont,M.numberFont=resolve_fonts() end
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
    -- 顶栏：黄色竖条 + 中文标题 + Novecento 英文副标题 + 警示斜纹。
    box('Header',0,0,W,72,'header'); box('HeaderMark',0,0,6,72,'yellow')
    local _,titleRect=box('DragArea',0,0,W-140,72,'clear'); M.titleRect=titleRect
    M.titleText=label('Title',26,8,400,36,26,'white',A.MiddleLeft)
    text(M.titleText,'DTNEXT 终端')
    text(label('Subtitle',27,44,560,18,12,'muted',A.MiddleLeft,M.displayFont),'DOCTORATE NEXT  ·  CLIENT TOOLKIT  ·  V'..M.VERSION)
    text(label('Stripes',W-280,18,130,36,24,'yellow',A.MiddleRight,M.displayFont),'//////')
    local hide=button('Hide',W-136,18,112,36,TOUCH and '收起' or '收起  F8',function() M:Toggle() end); M.hintText,M.hintRect=hide.label,hide.rect
    M.hintText.resizeTextForBestFit=true; M.hintText.resizeTextMinSize=9; M.hintText.resizeTextMaxSize=16
    box('HeaderRule',0,72,W,1,'line'); box('HeaderAccent',0,71,240,2,'yellow')
    -- 左侧模块栏：选中项反白，左缘黄标。
    box('Sidebar',0,73,240,H-109,'sidebar'); box('SidebarRule',240,73,1,H-109,'line')
    text(label('SidebarCaption',20,82,200,18,12,'muted',A.MiddleLeft,M.displayFont),'MODULES')
    M.categoryButtons={}
    local categories={{'home','首页'},{'daily','日常'},{'combat','战斗'},{'tools','工具'},{'system','设置'}}
    for i,spec in ipairs(categories) do
      local category=spec[1]
      local b=button('Category'..i,12+(i-1)*44,100,40,28,spec[2],function() M:SetCategory(category) end,{size=12,pad=0})
      b.category=category; M.categoryButtons[i]=b
    end
    for i=1,NAV_ROWS do
      local nav=button('Nav'..i,12,138+(i-1)*50,216,44,'',function() if M.nav[i].id then M:Select(M.nav[i].id) end end,
        {style='tab',align=A.MiddleLeft,pad=54,size=16})
      nav.index=make_text('Nav'..i..'Index',nav.go.transform,0,1,16,0,34,44,14,tint('dim'),A.MiddleLeft,M.numberFont)
      nav.marker=make_image('Nav'..i..'Marker',nav.go.transform,0,1,0,0,4,44,tint('yellow'))
      nav.dot=make_image('Nav'..i..'Dot',nav.go.transform,0,1,204,18,8,8,tint('dim'))
      active(nav.marker.gameObject,false); M.nav[i]=nav
    end
    M.prevNav=button('PreviousPlugins',12,492,104,30,'‹  上一页',function() M.navPage=math.max(0,M.navPage-1); M.dirty=true; M.nextRefresh=0 end,{size=14})
    M.nextNav=button('NextPlugins',124,492,104,30,'下一页  ›',function() M.navPage=math.min((M.navPages or 1)-1,M.navPage+1); M.dirty=true; M.nextRefresh=0 end,{size=14})
    M.navPageText=label('PluginPage',20,528,200,18,12,'dim',A.MiddleLeft,M.displayFont)
    text(label('SidebarNote',20,550,210,20,11,'dim',A.MiddleLeft),'配置即时生效并自动保存')
    -- 详情区：大号英文水印、黄色分区标题、状态条。
    local X,CW=264,W-288
    M.watermark=label('Watermark',X,76,CW,84,72,'watermark',A.MiddleRight,M.displayFont)
    box('SectionMark',X,92,4,14,'yellow')
    M.sectionText=label('Section',X+14,89,420,20,13,'yellow',A.MiddleLeft,M.displayFont)
    M.detailTitle=label('DetailTitle',X,110,380,42,30,'white',A.MiddleLeft)
    M.detailDescription=label('Description',X,158,CW,44,15,'muted')
    M.detailDescription.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    M.statusBox=box('StatusBox',X,208,CW,34,'surface')
    M.statusMark=box('StatusMark',X+14,221,8,8,'dim')
    M.detailStatus=label('PluginStatus',X+34,208,CW-48,34,14,'text',A.MiddleLeft)
    M.enableButton=button('Enable',W-184,112,160,40,'',function()
      local mgr=manager(); if mgr then mgr:SetEnabled(M.selected,not mgr:Get(M.selected).enabled); M.dirty=true end
    end,{size=17})
    for i=1,OPTION_ROWS do
      local y=256+(i-1)*54
      local strip=box('OptionRow'..i,X,y,CW,46,'surface')
      make_image('OptionTick'..i,strip.gameObject.transform,0,1,0,0,3,46,tint('edge'))
      local row={strip=strip,label=make_text('OptionLabel'..i,strip.gameObject.transform,0,1,48,0,CW-330,46,16,tint('text'),A.MiddleLeft)}
      row.index=make_text('OptionIndex'..i,strip.gameObject.transform,0,1,14,0,30,46,14,tint('dim'),A.MiddleLeft,M.numberFont)
      row.minus=button('Minus'..i,X+CW-276,y+5,44,36,'−',function() M:Adjust(i,-1,'minus') end,{pad=0,size=20})
      row.value=button('Value'..i,X+CW-226,y+5,176,36,'',function() M:Adjust(i,1) end,{size=15})
      row.value.label.resizeTextForBestFit=true; row.value.label.resizeTextMinSize=9; row.value.label.resizeTextMaxSize=15
      row.plus=button('Plus'..i,X+CW-44,y+5,44,36,'+',function() M:Adjust(i,1,'plus') end,{pad=0,size=20}); M.rows[i]=row
    end
    M.resetButton=button('Reset',X,532,168,38,'恢复默认配置',function() M:CancelHotkey(); if manager() then manager():Reset(M.selected); M.dirty=true end end,{size=15})
    M.strongholdBox=box('StrongholdBox',X,250,CW,270,'terminal')
    M.strongholdLeft=label('StrongholdRoster',X+12,258,CW/2-20,254,14,'text')
    M.strongholdRight=label('StrongholdForecast',X+CW/2+4,258,CW/2-16,254,14,'text')
    M.strongholdLeft.supportRichText=false; M.strongholdRight.supportRichText=false
    M.strongholdButtons={}
    local strongholdWidth=CW/4
    for i,spec in ipairs({{'predict','刷新看板'},{'copy','复制看板数据'},{'waves','出怪预览'},{'settings','插件设置'}}) do
      local key=spec[1]
      M.strongholdButtons[key]=button('Stronghold-'..key,X+(i-1)*strongholdWidth,532,strongholdWidth-8,38,spec[2],function()
        if key=='settings' then M.strongholdSettings=not M.strongholdSettings; M.optionPage=0
        elseif key=='waves' then M.strongholdWaves=true; M.strongholdWaveRound=nil
        elseif manager() then manager():Action('stronghold-helper',key) end
        M.dirty=true; M.nextRefresh=0
      end,{size=15})
    end
    M.strongholdWaveButtons={}
    local waveWidth=CW/5
    for i,spec in ipairs({{'back','返回交战估算'},{'previous','上一回合'},{'next','下一回合'},
      {'predict','刷新清单'},{'copy','复制看板数据'}}) do
      local key=spec[1]
      M.strongholdWaveButtons[key]=button('Stronghold-Waves-'..key,X+(i-1)*waveWidth,532,waveWidth-8,38,spec[2],function()
        if key=='back' then M.strongholdWaves=false
        elseif key=='previous' then M.strongholdWaveRound=M.strongholdPreviousRound
        elseif key=='next' then M.strongholdWaveRound=M.strongholdNextRound
        elseif manager() then manager():Action('stronghold-helper',key) end
        M.dirty=true; M.nextRefresh=0
      end,{size=15})
    end
    M.optionPageText=label('OptionPage',X+184,532,180,38,13,'muted',A.MiddleLeft,M.displayFont)
    M.prevOption=button('PreviousOptions',X+CW-336,532,164,38,'‹  上一组设置',function() M.optionPage=math.max(0,M.optionPage-1); M.dirty=true; M.nextRefresh=0 end,{size=15})
    M.nextOption=button('NextOptions',X+CW-164,532,164,38,'下一组设置  ›',function() M.optionPage=math.min((M.optionPages or 1)-1,M.optionPage+1); M.dirty=true; M.nextRefresh=0 end,{size=15})
    M.clearButton=button('ClearLogs',X,532,168,38,'清空日志',function() M:Clear() end,{size=15})
    M.olderButton=button('OlderLogs',X+CW-336,532,164,38,'‹  较早记录',function() M.logOffset=math.min(math.max(0,#M.lines-LOG_ROWS),M.logOffset+LOG_ROWS); M.dirty=true end,{size=15})
    M.newerButton=button('NewerLogs',X+CW-164,532,164,38,'最新记录  ›',function() M.logOffset=0; M.dirty=true end,{size=15})
    M.logBox=box('LogBox',X,208,CW,312,'terminal')
    make_image('LogBoxMark',M.logBox.gameObject.transform,0,1,0,0,CW,2,tint('yellow'))
    M.bodyText=make_text('Logs',M.logBox.gameObject.transform,0,1,16,-12,CW-32,290,14,tint('text'))
    M.bodyText.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    -- 首页：先给结论与速办入口，再让用户进入具体模块。
    M.homeBox=box('HomeBox',X,208,CW,190,'terminal')
    make_image('HomeBoxMark',M.homeBox.gameObject.transform,0,1,0,0,CW,2,tint('yellow'))
    M.homeFeedback=label('HomeFeedback',X+16,214,CW-32,34,13,'muted',A.MiddleLeft)
    M.homeFeedback.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    M.homeLeft=label('HomeStatus',X+16,252,(CW-48)/2,136,13,'text',A.UpperLeft)
    M.homeRight=label('HomeSummary',X+CW/2+8,252,(CW-48)/2,136,13,'text',A.UpperLeft)
    for _,target in ipairs({M.homeLeft,M.homeRight}) do
      target.supportRichText=false; target.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    end
    M.homeTip=label('HomeTip',X,556,CW,22,12,'dim',A.MiddleLeft)
    M.homeButtons={}
    local homeSpecs={
      {'领取任务奖励','missionAll','normal'},{'领取全部邮件','mail','normal'},
      {'公招预演','recruitPreview','primary'},{'执行公招','recruitApply','warn'},
      {'剧情快速播放','story','normal'},{'战斗辅助','openBattle','normal'},
      {'网络记录','openNetwork','normal'},{'每日签到','checkin','normal'},
      {'局内记录','openRun','normal'},{'账户总览','openAccount','normal'},
    }
    for i,spec in ipairs(homeSpecs) do
      local col=(i-1)%4; local row=math.floor((i-1)/4); local action=spec[2]
      local b=button('HomeAction'..i,X+col*181,410+row*48,169,38,spec[1],
        function() M:RunHome(action) end,{size=14,style=spec[3]})
      b.action=action; M.homeButtons[i]=b
    end
    M.accountBox=box('AccountBox',X,208,CW,312,'terminal')
    make_image('AccountBoxMark',M.accountBox.gameObject.transform,0,1,0,0,CW,2,tint('yellow'))
    M.accountLeft=label('AccountLeft',X+16,220,CW/2-24,292,13,'text',A.UpperLeft)
    M.accountRight=label('AccountRight',X+CW/2+8,220,CW/2-24,292,13,'text',A.UpperLeft)
    for _,target in ipairs({M.accountLeft,M.accountRight}) do
      target.supportRichText=false; target.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    end
    M.accountButtons={}
    M.accountButtons[1]=button('AccountRefresh',X,532,168,38,'刷新账户状态',function()
      M.nextAccount=0; M:Notify('正在刷新账户状态','status'); M.dirty=true; M.nextRefresh=0
    end,{size=14})
    M.accountButtons[2]=button('AccountCopy',X+180,532,200,38,'复制账户摘要',function()
      M:CopyAccount()
    end,{size=14,style='light'})
    M.blackstreamBox=box('BlackstreamBox',X,208,CW,312,'terminal')
    make_image('BlackstreamBoxMark',M.blackstreamBox.gameObject.transform,0,1,0,0,CW,2,tint('yellow'))
    M.blackstreamGrid=make_text('BlackstreamGrid',M.blackstreamBox.gameObject.transform,0,1,16,-12,400,288,14,tint('text'),A.UpperLeft,M.numberFont)
    M.blackstreamGrid.supportRichText=false; M.blackstreamGrid.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    M.blackstreamInfo=make_text('BlackstreamInfo',M.blackstreamBox.gameObject.transform,0,1,430,-12,CW-446,288,12,tint('text'),A.UpperLeft)
    M.blackstreamInfo.supportRichText=false; M.blackstreamInfo.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    M.blackstreamButtons={}
    M.blackstreamButtons[1]=button('BlackstreamRefresh',X,532,168,38,'刷新地图',function()
      M.nextBlackstream=0; M:Notify('正在刷新黑流树海地图','status'); M.dirty=true; M.nextRefresh=0
    end,{size=14})
    M.blackstreamButtons[2]=button('BlackstreamCopy',X+180,532,200,38,'复制地图标记',function()
      M:CopyBlackstream()
    end,{size=14,style='light'})
    M.runBox=box('RunJournalBox',X,208,CW,312,'terminal')
    make_image('RunJournalMark',M.runBox.gameObject.transform,0,1,0,0,CW,2,tint('yellow'))
    M.runSummary=make_text('RunJournalSummary',M.runBox.gameObject.transform,0,1,16,-12,300,288,12,tint('text'),A.UpperLeft)
    M.runSummary.supportRichText=false; M.runSummary.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    M.runHistory=make_text('RunJournalHistory',M.runBox.gameObject.transform,0,1,330,-12,CW-346,288,12,tint('text'),A.UpperLeft)
    M.runHistory.supportRichText=false; M.runHistory.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    M.runButtons={}
    M.runButtons[1]=button('RunCapture',X,532,168,38,'记录当前状态',function()
      M.nextRunRecord=0; local captured=M:SampleRun(true)
      M:Notify(captured and '已记录当前局内状态' or (M.runReason or '当前没有可记录的局内状态'),captured and 'status' or 'warn')
      M.dirty=true; M.nextRefresh=0
    end,{size=14})
    M.runButtons[2]=button('RunClear',X+180,532,140,38,'清空记录',function()
      M.runLog={}; M.runFingerprint=nil; M.runText=''; M:Notify('局内记录已清空','status'); M.dirty=true; M.nextRefresh=0
    end,{size=14})
    M.runButtons[3]=button('RunCopy',X+332,532,200,38,'复制局内记录',function()
      M:CopyRunJournal()
    end,{size=14,style='light'})
    M.networkToggle=button('NetworkMode',W-352,112,160,40,'网络设置',function()
      M.networkMode=M.networkMode=='settings' and 'records' or 'settings'; M.nextNetwork=0; M.dirty=true; M.nextRefresh=0
    end,{size=16})
    M.networkSummaryText=label('NetworkSummary',X,250,CW,26,13,'muted',A.MiddleLeft)
    M.networkSummaryText.supportRichText=false; M.networkSummaryText.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    for i=1,NETWORK_ROWS do
      local row=button('NetworkRequest'..i,X,282+(i-1)*44,CW,38,'',function()
        local seq=M.networkRows[i].seq
        if seq then M.networkDetailSeq=seq; M.nextNetwork=0; M.dirty=true; M.nextRefresh=0 end
      end,{style='tab',align=A.MiddleLeft,pad=16,size=13})
      row.label.supportRichText=false; row.label.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
      M.networkRows[i]=row
    end
    M.networkDetailBox=box('NetworkDetailBox',X,282,CW,238,'terminal')
    make_image('NetworkDetailMark',M.networkDetailBox.gameObject.transform,0,1,0,0,CW,2,tint('blue'))
    M.networkDetailText=label('NetworkDetail',X+16,290,CW-32,226,13,'text')
    M.networkDetailText.supportRichText=false; M.networkDetailText.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    M.networkClear=button('ClearNetwork',X,532,168,38,'清空记录',function() M:NetworkAction('clear') end,{size=15})
    M.networkHar=button('ExportHar',X+180,532,168,38,'HAR（仅 HTTP）',function() M:NetworkAction('export',{format='har'}) end,{size=15})
    M.networkJson=button('ExportNetworkJson',X+360,532,168,38,'JSON（含 TCP）',function() M:NetworkAction('export',{format='json'}) end,{size=15})
    M.networkBack=button('NetworkBack',X+CW-168,532,168,38,'刷新记录',function()
      M.networkDetailSeq=nil; M.networkDetail=nil; M.nextNetwork=0; M.dirty=true; M.nextRefresh=0
    end,{style='light',size=15})
    M.rngToggle=button('RngMode',W-352,112,160,40,'随机序列',function()
      M.rngView=not M.rngView; M.maaView=false; M.nextRng=0; M.rngFeedback=nil; M.dirty=true; M.nextRefresh=0
    end,{size=16})
    M.rngSummaryText=label('RngSummary',X,250,CW,26,13,'muted',A.MiddleLeft)
    M.rngDetailBox=box('RngDetailBox',X,282,CW,180,'terminal')
    make_image('RngDetailMark',M.rngDetailBox.gameObject.transform,0,1,0,0,CW,2,tint('blue'))
    M.rngStateText=label('RngState',X+16,290,CW-32,36,13,'muted')
    M.rngLeftText=label('RngLeft',X+16,332,(CW-48)/2,122,14,'text')
    M.rngRightText=label('RngRight',X+CW/2+8,332,(CW-48)/2,122,14,'text')
    for _,target in ipairs({M.rngSummaryText,M.rngStateText,M.rngLeftText,M.rngRightText}) do
      target.supportRichText=false; target.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    end
    M.rngButtons={}
    local function rngButton(key,caption,x,y,w,write)
      local b=button('Rng'..key,x,y,w,38,caption,function() M:RngAction(key) end,{size=14})
      b.action=key; b.write=write; M.rngButtons[#M.rngButtons+1]=b; return b
    end
    rngButton('refresh','刷新序列',X,475,169)
    rngButton('rngCheckpoint','保存检查点',X+181,475,169)
    rngButton('rngRestore','恢复检查点',X+362,475,169,true)
    rngButton('rngAdvance','推进原始抽样',X+543,475,169,true)
    rngButton('rngCopy','复制完整状态',X,532,228)
    rngButton('rngReseed','按剪贴板种子重置',X+240,532,230,true)
    rngButton('rngPaste','导入剪贴板状态',X+482,532,230,true)
    M.maaToggle=button('MaaMode',W-516,112,152,40,'MAA 作业',function()
      M.maaView=not M.maaView; M.rngView=false; M.nextMaa=0; M.maaFeedback=nil; M.dirty=true; M.nextRefresh=0
    end,{size=16}); M.maaModeRect=M.maaToggle.rect
    M.maaSummaryText=label('MaaSummary',X,250,CW-208,26,13,'muted',A.MiddleLeft)
    M.maaCodeButton=button('MaaCodeEditor',X+CW-198,248,198,30,'粘贴 / 编辑作业代码',function() M:MaaAction('maaCode') end,{size=13})
    M.maaDetailBox=box('MaaDetailBox',X,282,CW,180,'terminal')
    make_image('MaaDetailMark',M.maaDetailBox.gameObject.transform,0,1,0,0,CW,2,tint('blue'))
    M.maaTitleText=label('MaaTitle',X+16,289,CW-32,24,14,'text',A.MiddleLeft)
    M.maaLeftText=label('MaaLeft',X+16,319,(CW-48)/2,78,13,'text')
    M.maaRightText=label('MaaRight',X+CW/2+8,319,(CW-48)/2,78,13,'text')
    M.maaNotesText=label('MaaNotes',X+16,405,CW-32,50,12,'muted')
    for _,target in ipairs({M.maaSummaryText,M.maaTitleText,M.maaLeftText,M.maaRightText,M.maaNotesText}) do
      target.supportRichText=false; target.verticalOverflow=CS.UnityEngine.VerticalWrapMode.Truncate
    end
    M.maaButtons={}
    local function maaButton(key,caption,x,y,w)
      local b=button('Maa'..key,x,y,w,38,caption,function() M:MaaAction(key) end,{size=14})
      b.action=key; M.maaButtons[#M.maaButtons+1]=b; return b
    end
    maaButton('module','启用作业模块',X,475,149)
    maaButton('maaImport','导入分享码 / JSON',X+161,475,207)
    maaButton('maaFile','按剪贴板路径导入',X+380,475,195)
    maaButton('maaClear','清除作业',X+587,475,125)
    maaButton('maaStart','执行当前战斗',X,532,169)
    maaButton('maaAutoStart','自动选关开刷',X+181,532,169)
    maaButton('pause','暂停执行',X+362,532,169)
    maaButton('maaStop','停止',X+543,532,169)
    -- 底栏：运行指标与快捷键提示。
    box('Footer',0,H-36,W,36,'header'); box('FooterRule',0,H-36,W,1,'line'); box('FooterMark',0,H-36,6,36,'yellow')
    M.footerText,M.footerRect=label('Footer',24,H-36,W-200,36,13,'muted',A.MiddleLeft)
    text(label('FooterBrand',W-180,H-36,160,36,12,'dim',A.MiddleRight,M.displayFont),'DTNEXT  //  PRTS')
    CS.UnityEngine.Object.DontDestroyOnLoad(root)
    M:ApplyOpacity(); active(root,M.visible or TOUCH)
    if TOUCH then M:ClampToSafeArea(); active(M.panel,M.visible); active(M.launcher,not M.visible) end
    M.dirty=true; M.error=nil; M:Refresh(true)
  end)
  if not ok then discard(root); error(err,0) end
end
function M:Select(id)
  M:CancelHotkey(); M:CloseMaaImport()
  M.category=categoryOf(id)
  M.selected=id; M.logOffset=0; M.optionPage=0; M.dirty=true; M.nextRefresh=0; M.nextHome=0; M.nextBlackstream=0; M.nextRunRecord=0
  M.pendingRecruit=nil
  M.networkMode='records'; M.networkDetailSeq=nil; M.networkDetail=nil; M.nextNetwork=0
  M.rngView=false; M.rngCache=nil; M.rngError=nil; M.rngFeedback=nil; M.nextRng=0
  M.maaView=false; M.maaCache=nil; M.maaError=nil; M.maaFeedback=nil; M.nextMaa=0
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
  if category~='home' and not CATEGORY_IDS[category] then return end
  if category=='home' then M:Select('home'); return end
  M.category=category; M.navPage=0; M.dirty=true; M.nextRefresh=0; M.nextHome=0
  if categoryOf(M.selected)~=category then
    local entries=entriesFor(category)
    if #entries>0 then M:Select(entries[1].id) end
  end
end
function M:Notify(message,kind)
  M.feedback=tostring(message or ''):gsub('<','‹'):gsub('>','›'); M.feedbackKind=kind or 'status'
  M.feedbackUntil=clock()+8; M.dirty=true; M.nextRefresh=0
end
function M:RefreshHome()
  if not M.visible or M.selected~='home' then return end
  local now=clock(); if now<(M.nextHome or 0) then return end
  M.nextHome=now+1
  local game=automation('game_state',{})
  local recruit=automation('recruit_state',{summary=true})
  local story=automation('story_state',{})
  local alert=automation('alert_state',{})
  if story then M.storyQuick=story.running==true and story.mode=='QUICK_PLAY' end
  local snapshot=manager() and manager():Snapshot()
  local battle=(game and game.battle) or {}
  local service=game and game.localService
  local scene=game and game.scene
  local phases={preparing='准备中',['local-identity']='本地身份',['logging-in']='登录中',syncing='同步中',
    synced='已同步',ready='就绪',['waiting-for-network']='等待网络',['waiting-for-routing']='等待路由',error='异常'}
  local serviceText='未启用'
  if service then
    if service.phase=='disabled' then serviceText='未启用'
    elseif service.phase then serviceText=phases[service.phase] or service.phase
    elseif service.enabled then serviceText='已启用' end
  end
  local enabled,errors=0,0
  for _,p in ipairs(snapshot and snapshot.plugins or {}) do
    if p.enabled then enabled=enabled+1 end
    if p.error then errors=errors+1 end
  end
  local battleText='未进入'
  if battle.inBattle then
    if battle.finished then battleText='已结束'
    elseif battle.paused then battleText='已暂停'
    elseif battle.playing then battleText='进行中'
    else battleText='准备中' end
  end
  local left={
    '场景  '..compact(scene and scene.name or '读取中',60),
    '战斗  '..battleText,
    '公招  '..(recruit and recruit.available and ('界面打开 · 已选 '..#(recruit.selectedTagIds or {})..' / 时长 '..tostring(recruit.durationSeconds or '—')..' 秒') or '未打开'),
    '服务  '..compact(serviceText,30),
  }
  local run=M.runCurrent
  if run then
    left[#left+1]=string.format('局内  %s · HP %s/%s · 金币 %s · 层 %s%s',
      tostring(run.theme or '—'),tostring(run.hp and run.hp.current or '—'),
      tostring(run.hp and run.hp.max or '—'),tostring(run.gold or '—'),tostring(run.zone and run.zone.key or '—'),
      M.runStale and ' · 上次' or '')
  end
  local alertText='提醒  数据未就绪'
  local actionable=false
  if alert and alert.available then
    local parts={}; local rec=alert.recruit or {}
    if alert.canCheckIn then parts[#parts+1]='可签到'; actionable=true end
    if alert.apFull then parts[#parts+1]='理智已满'; actionable=true end
    if (rec.ready or 0)>0 then parts[#parts+1]='公招可收取 '..tostring(rec.ready); actionable=true end
    if (rec.busy or 0)>0 then parts[#parts+1]='公招进行中 '..tostring(rec.busy) end
    alertText='提醒  '..(#parts>0 and table.concat(parts,' · ') or '无')
  elseif alert then alertText='提醒  '..tostring(alert.reason or '不可用') end
  local right={
    '插件  '..string.format('%d 启用 · %d 异常',enabled,errors),
    '剧情  '..(M.storyQuick and '快速播放已开启' or '正常播放'),
    '公招  待确认  '..(M.pendingRecruit and '是' or '否'),
    alertText,
    '提示  '..compact(recruit and recruit.reason or '打开邮箱/公招界面后可直接速办',60),
  }
  text(M.homeLeft,table.concat(left,string.char(10)))
  local notice=snapshot and snapshot.serverNotices and snapshot.serverNotices[1]
  if notice then
    right[#right]='服务插件  '..compact(notice.title..' · '..(notice.lines[1] or ''),64)
  end
  text(M.homeRight,table.concat(right,string.char(10)))
  local rightColor=errors>0 and 'red' or (actionable and 'yellow' or 'text')
  if M.homeRightColor~=rightColor then M.homeRight.color=tint(rightColor); M.homeRightColor=rightColor end
  text(M.homeTip,'任务/邮件/公招/剧情/签到都通过游戏原生入口执行；邮件需先打开邮箱，公招需打开招募配置，签到需打开签到界面。')
  local feedback=M.feedback
  if not feedback or now>(M.feedbackUntil or 0) then feedback=nil end
  text(M.homeFeedback,feedback or '今日速办 · 常用操作与运行状态')
  local feedbackColor=feedback and (M.feedbackKind=='error' and 'red' or M.feedbackKind=='warn' and 'yellow' or 'blue') or 'muted'
  if M.homeFeedbackColor~=feedbackColor then M.homeFeedback.color=tint(feedbackColor); M.homeFeedbackColor=feedbackColor end
  local available=recruit and recruit.available==true
  for _,b in ipairs(M.homeButtons) do
    if b.action=='recruitApply' then
      local pending=M.pendingRecruit and now<M.pendingRecruit.expiresAt
      text(b.label,pending and '确认公招' or '执行公招')
      restyle(b,available and (pending and 'warn' or 'normal') or 'off')
    elseif b.action=='story' then
      text(b.label,M.storyQuick and '关闭剧情快进' or '剧情快速播放')
      restyle(b,M.storyQuick and 'primary' or 'normal')
    elseif b.action=='recruitPreview' then
      restyle(b,available and 'primary' or 'off')
    end
  end
  if not M.pendingRecruit or now>=M.pendingRecruit.expiresAt then M.pendingRecruit=nil end
end
function M:RefreshAccount()
  if not M.visible or M.selected~='player' then return end
  local now=clock(); if now<(M.nextAccount or 0) then return end
  M.nextAccount=now+2
  local result,err=automation('player_state',{limit=8})
  if not result then
    M.accountCache=nil; M.accountError=tostring(err or '无法读取账户状态')
    text(M.accountLeft,'账户状态暂不可用\n'..M.accountError)
    text(M.accountRight,'进入主界面并完成本地登录后，这里会显示博士状态、仓库与公招槽位。')
    M.accountText=''
    return
  end
  M.accountCache=result; M.accountError=nil
  local status=result.status or {}; local inventory=result.inventory or {}
  local troop=result.troop or {}; local recruit=result.recruit or {}
  local building=result.building or {}; local checkIn=result.checkIn or {}; local skins=result.skins or {}
  local dungeon=result.dungeon or {}
  local left={
    '博士  '..compact(status.nickName or '—',30)..'  ·  '..compact(status.serverName or '—',20),
    '等级  Lv '..tostring(status.level or '—')..'  ·  经验 '..fmtNumber(status.exp),
    '理智  '..fmtNumber(status.ap)..' / '..fmtNumber(status.maxAp),
    '龙门币  '..fmtNumber(status.gold),
    '合成玉  '..fmtNumber(status.diamondShard),
    '至纯源石  '..fmtNumber(status.diamond),
    '招聘许可  '..fmtNumber(status.recruitLicense)..'  ·  加急 '..fmtNumber(status.instantFinishTicket),
    '寻访凭证  '..fmtNumber(status.gachaTicket)..'  ·  十连 '..fmtNumber(status.tenGachaTicket),
    '采购凭证  高 '..fmtNumber(status.hggShard)..' · 普通 '..fmtNumber(status.lggShard)..
      ' · 中坚 '..fmtNumber(status.classicShard),
    '社交点  '..fmtNumber(status.socialPoint)..'  ·  演习券 '..fmtNumber(status.practiceTicket),
    '签到  '..(checkIn.canCheckIn==true and '今日可签到' or (checkIn.canCheckIn==false and '今日已签到' or '状态未知')),
  }
  local right={
    '仓库  '..tostring(inventory.unique or 0)..' 种  /  '..fmtNumber(inventory.total)..' 件',
    '干员  '..tostring(troop.characters or 0)..' / '..tostring(troop.capacity or 0)..
      '  ·  六星 '..tostring(troop.sixStars or 0),
    '编队  '..tostring(troop.squads or 0)..'  ·  皮肤 '..tostring(skins.count or 0),
    '基建  '..tostring(building.rooms or 0)..' 房间  ·  驻员 '..tostring(building.assigned or 0)..' 人',
    '制造 '..tostring(building.manufacture or 0)..'  ·  贸易 '..tostring(building.trading or 0)..
      '  ·  发电 '..tostring(building.power or 0)..'  ·  宿舍 '..tostring(building.dorm or 0),
    '关卡  '..tostring(dungeon.passed or 0)..' 通关 / '..tostring(dungeon.stages or 0)..
      ' 记录  ·  三星 '..tostring(dungeon.completed or 0),
    '公招  '..tostring(recruit.slots or 0)..' 槽  ·  进行中 '..tostring(recruit.busy or 0)..
      '  ·  可收取 '..tostring(recruit.ready or 0)..'  ·  空闲 '..tostring(recruit.idle or 0),
    '', '主要物品',
  }
  for _,item in ipairs(inventory.top or {}) do
    right[#right+1]='  '..compact(item.name or item.id,30)..'  '..fmtNumber(item.count)
  end
  text(M.accountLeft,table.concat(left,string.char(10)))
  text(M.accountRight,table.concat(right,string.char(10)))
  M.accountText=table.concat(left,string.char(10))..string.char(10)..string.char(10)..table.concat(right,string.char(10))
end
function M:CopyAccount()
  if not M.accountText or M.accountText=='' then M:Notify('账户摘要尚未就绪','warn'); return end
  local ok=pcall(function() CS.UnityEngine.GUIUtility.systemCopyBuffer=M.accountText end)
  M:Notify(ok and '账户摘要已复制到剪贴板' or '复制失败：剪贴板不可用',ok and 'status' or 'error')
end
function M:RefreshBlackstream()
  if not M.visible or M.selected~='blackstream' then return end
  local now=clock(); if now<(M.nextBlackstream or 0) then return end
  M.nextBlackstream=now+1
  local result,err=automation('blackstream_map',{})
  if not result then
    text(M.blackstreamGrid,'地图读取失败'..string.char(10)..tostring(err))
    text(M.blackstreamInfo,'进入黑流树海并打开地图后重试。')
    M.blackstreamText=''
    return
  end
  if not result.available then
    text(M.blackstreamGrid,tostring(result.reason or '当前不在黑流树海'))
    text(M.blackstreamInfo,'进入黑流树海并打开当前层地图后，这里会识别构造模板并标记节点。')
    M.blackstreamText=''
    return
  end
  text(M.blackstreamGrid,table.concat(result.grid or {},string.char(10)))
  local info={}; local template=result.template
  info[#info+1]='构造  '..(template and (template.id..' / '..tostring(template.source or '')..
    (template.approximate and ' （几何近似）' or '')) or '未匹配官方模板')
  if template then
    info[#info+1]=string.format('层 %d  ·  终点类型 %s',(template.layer or 0)+1,tostring(template.terminalType or '—'))
    local terminals=template.terminals or {}; local parts={}
    for _,t in ipairs(terminals) do parts[#parts+1]='('..t[1]..','..t[2]..')' end
    info[#info+1]='终点  '..(#parts>0 and table.concat(parts,' ') or '—')
    local fixed=template.fixed or {}; local fixedParts={}
    for _,f in ipairs(fixed) do fixedParts[#fixedParts+1]='('..f[1]..','..f[2]..')'..tostring(f[3]) end
    if #fixedParts>0 then info[#info+1]='固定  '..table.concat(fixedParts,' ') end
  end
  info[#info+1]='区域  '..tostring(result.zone and result.zone.key or '—')..
    '  ·  节点 '..tostring(result.nodeCount or 0)..'  ·  边 '..tostring(result.edgeCount or 0)
  if result.cursor and result.cursor.x then
    info[#info+1]='当前  ('..tostring(result.cursor.x)..','..tostring(result.cursor.y)..')'
  end
  info[#info+1]='S起点 @当前 F终点 B作战 E紧急 $商店 ?事件'
  info[#info+1]='小写=已访问 · d=距起点步数'
  info[#info+1]=''
  local rows=result.nodes or {}
  for i=1,math.min(#rows,12) do
    local row=rows[i]
    info[#info+1]=string.format('%s (%d,%d) %s%s%s',row.symbol or '?',row.x,row.y,row.typeName or '—',
      row.distance and ('  d'..tostring(row.distance)) or '',row.current and '  ←当前' or '')
  end
  text(M.blackstreamInfo,table.concat(info,string.char(10)))
  M.blackstreamText=result.text or ''
end
function M:CopyBlackstream()
  if not M.blackstreamText or M.blackstreamText=='' then M:Notify('地图标记尚未就绪','warn'); return end
  local ok=pcall(function() CS.UnityEngine.GUIUtility.systemCopyBuffer=M.blackstreamText end)
  M:Notify(ok and '地图标记已复制到剪贴板' or '复制失败：剪贴板不可用',ok and 'status' or 'error')
end
function M:SampleRun(force)
  local now=clock()
  if not force and now<(M.nextRunRecord or 0) then return end
  M.nextRunRecord=now+10
  local result=automation('run_state',{})
  if not result or not result.available then
    M.runReason=result and result.reason or '局内状态暂不可用'
    if not result or not tostring(M.runReason):find('没有进行中',1,true) then
      M.runStale=M.runCurrent~=nil
    else
      M.runCurrent=nil; M.runStale=false
    end
    if M.selected=='runjournal' then M.dirty=true; M.nextRefresh=0 end
    return nil
  end
  M.runCurrent=result; M.runReason=nil; M.runStale=false
  local state=result
  local zone=state.zone and state.zone.key or '—'
  local cursor=state.cursor or {}
  local template=state.template and state.template.id or '—'
  local function field(value) return value==nil and '—' or tostring(value) end
  local fingerprint=table.concat({field(state.theme),field(state.mode),field(state.modeGrade),field(state.start),field(zone),field(cursor.x),field(cursor.y),
    field(state.hp and state.hp.current),field(state.hp and state.hp.max),field(state.shield),field(state.gold),field(state.population and state.population.cost),
    field(state.level),field(state.inventory and state.inventory.relics),field(state.inventory and state.inventory.recruitTickets),
    field(state.module and state.module.stepRemain),field(state.module and state.module.weatherMain),
    field(state.map and state.map.nodes),field(state.map and state.map.edges),field(template)},'|')
  if force or fingerprint~=M.runFingerprint then
    M.runFingerprint=fingerprint
    local summary=string.format('%s · HP %s/%s · 金币 %s · 层 %s · 节点 %s · 藏品 %s',
      tostring(state.theme or '—'),tostring(state.hp and state.hp.current or '—'),
      tostring(state.hp and state.hp.max or '—'),tostring(state.gold or '—'),tostring(zone),
      tostring(state.map and state.map.nodes or '—'),tostring(state.inventory and state.inventory.relics or '—'))
    M.runLog[#M.runLog+1]={at=os.date('%H:%M:%S'),summary=summary,text=state.text or ''}
    while #M.runLog>100 do table.remove(M.runLog,1) end
    if M.selected=='runjournal' then M.dirty=true; M.nextRefresh=0 end
  end
  return result
end
function M:RefreshRunJournal()
  if not M.visible or M.selected~='runjournal' then return end
  if M.runCurrent then
    text(M.runSummary,(M.runStale and '（上次记录）' or '')..(M.runCurrent.text or ''))
  else
    text(M.runSummary,M.runReason or '进入集成战略后，这里会记录局内状态。')
  end
  local lines={}
  for i=#M.runLog,math.max(1,#M.runLog-5),-1 do
    local entry=M.runLog[i]
    lines[#lines+1]=entry.at..'  '..entry.summary
  end
  if #lines==0 then lines[1]='暂无记录；每 10 秒采样一次，状态变化时追加一条。' end
  text(M.runHistory,table.concat(lines,string.char(10)))
end
function M:CopyRunJournal()
  local lines={}
  if M.runCurrent and M.runCurrent.text then lines[#lines+1]=(M.runStale and '（上次记录）' or '')..M.runCurrent.text end
  if #M.runLog>0 then
    lines[#lines+1]='--- 历史 ---'
    for _,entry in ipairs(M.runLog) do lines[#lines+1]=entry.at..'  '..entry.summary end
  end
  if #lines==0 then M:Notify('局内记录尚未就绪','warn'); return end
  local value=table.concat(lines,string.char(10))
  local ok=pcall(function() CS.UnityEngine.GUIUtility.systemCopyBuffer=value end)
  M:Notify(ok and '局内记录已复制到剪贴板' or '复制失败：剪贴板不可用',ok and 'status' or 'error')
end
function M:RunHome(action)
  if action=='refresh' then
    M.nextHome=0; M.nextRefresh=0; M.dirty=true; M:Notify('正在刷新运行状态','status'); return
  end
  if action=='openBattle' then M:Select('battle'); return end
  if action=='openNetwork' then M:Select('network-monitor'); return end
  if action=='openRun' then M:Select('runjournal'); return end
  if action=='openAccount' then M:Select('player'); return end
  if action=='missionAll' then
    local results={}; local failed=false
    for _,kind in ipairs({'daily','weekly','main'}) do
      local result,err=automation('mission_claim',{kind=kind})
      if not result then failed=true end
      results[#results+1]=result and (kind..' 已提交') or (kind..' 失败：'..tostring(err))
    end
    M:Notify(table.concat(results,'；'),failed and 'warn' or 'status')
  elseif action=='mail' then
    local result,err=automation('mail_action',{action='receive_all'})
    M:Notify(result and '邮件全部领取已提交；请在邮箱确认' or ('邮件领取失败：'..tostring(err)),result and 'status' or 'error')
  elseif action=='checkin' then
    local result,err=automation('checkin_claim',{})
    M:Notify(result and '签到请求已提交；请在签到界面确认' or ('签到失败：'..tostring(err)),result and 'status' or 'error')
  elseif action=='recruitPreview' then
    local result,err=automation('recruit_auto',{dryRun=true,durationSeconds=32400,minRarity=4})
    if result then
      local tags=result.targetTagNames or {}
      local special=result.offeredSpecialTagIds or {}
      local label=#tags>0 and table.concat(tags,' + ') or '不带标签'
      local note=#special>0 and (' · '..tostring(#special)..' 个特殊标签需手动') or ''
      M.recruitPreview=result; M.pendingRecruit=nil
      M:Notify(string.format('公招预演：%s · 最低 %s 星 · 候选 %s%s',label,
        tostring(result.minRarity or '—'),tostring(result.candidateCount or 0),note),#special>0 and 'warn' or 'status')
    else M:Notify('公招预演失败：'..tostring(err),'error') end
  elseif action=='recruitApply' then
    local now=clock()
    if M.pendingRecruit and now<M.pendingRecruit.expiresAt then
      M.pendingRecruit=nil
      local result,err=automation('recruit_auto',{dryRun=false,durationSeconds=32400,minRarity=4})
      if result then
        M.recruitPreview=result
        M:Notify(result.started and '公招请求已提交；请回到游戏确认槽位' or '公招未提交，请检查提示','status')
      else M:Notify('执行公招失败：'..tostring(err),'error') end
    else
      local result,err=automation('recruit_auto',{dryRun=true,durationSeconds=32400,minRarity=4})
      if result then
        M.recruitPreview=result; M.pendingRecruit={expiresAt=now+6}
        M:Notify('预演完成；6 秒内再次点击“确认公招”才会消耗招聘许可','warn')
      else M:Notify('无法预演公招：'..tostring(err),'error') end
    end
  elseif action=='story' then
    local enabled=not M.storyQuick
    local result,err=automation('story_skip',{enabled=enabled})
    if result then
      M.storyQuick=result.enabled==true
      M:Notify(enabled and '剧情快速播放已开启' or '已恢复剧情播放模式','status')
    else M:Notify('剧情模式切换失败：'..tostring(err),'error') end
  else M:Notify('未知操作','error') end
  M.nextHome=0; M.nextRefresh=0; M.dirty=true
end
function M:NetworkCommand(action,payload)
  local plugin=(DTNEXT_PLUGINS or {})['network-monitor']
  if not plugin or type(plugin.command)~='function' then return nil,'等待网络插件加载' end
  local ok,result,err=pcall(plugin.command,plugin,action,payload or {})
  if not ok then return nil,tostring(result) end
  return result,err
end
function M:RefreshRng()
  if not M.visible or M.selected~='battle' or not M.rngView or clock()<M.nextRng then return end
  M.nextRng=clock()+1
  local plugin=(DTNEXT_PLUGINS or {})['battle-rng']
  if not plugin or type(plugin.view)~='function' then
    M.rngCache=nil; M.rngError='等待随机序列插件加载'; return
  end
  local ok,result,err=pcall(plugin.view,plugin)
  if not ok or type(result)~='table' then
    M.rngCache=nil; M.rngError=tostring(not ok and result or err or '无法读取随机序列'); return
  end
  M.rngCache=result; M.rngError=nil
end
function M:RngAction(key)
  if not M.visible or M.selected~='battle' or not M.rngView then return end
  if key=='refresh' then
    M.rngFeedback=nil; M.nextRng=0; M.dirty=true; M.nextRefresh=0; return
  end
  local cache=M.rngCache or {}
  local write=key=='rngRestore' or key=='rngAdvance' or key=='rngReseed' or key=='rngPaste'
  if not cache.available then M.rngFeedback=cache.message or M.rngError or '当前没有可用的战斗随机序列'
  elseif write and not cache.canEdit then M.rngFeedback='请先暂停战斗，并在战斗设置中允许修改随机序列'
  elseif key=='rngRestore' and not cache.checkpoint then M.rngFeedback='请先保存当前流的检查点'
  else
    local mgr=manager()
    if not mgr or type(mgr.Action)~='function' then M.rngFeedback='等待插件管理器加载'
    else
      local ok,result,err=pcall(mgr.Action,mgr,'battle',key)
      M.rngFeedback=not ok and tostring(result) or tostring(mgr.message or err or (result and '操作完成' or '操作失败'))
    end
  end
  M.nextRng=0; M.dirty=true; M.nextRefresh=0
end
function M:PaintRng(show)
  active(M.rngToggle.go,M.selected=='battle')
  text(M.rngToggle.label,show and '战斗设置' or '随机序列')
  for _,target in ipairs({M.rngSummaryText,M.rngStateText,M.rngLeftText,M.rngRightText}) do active(target.gameObject,show) end
  active(M.rngDetailBox.gameObject,show)
  local cache=M.rngCache or {}
  for _,b in ipairs(M.rngButtons) do
    active(b.go,show)
    local allowed=cache.available and (not b.write or cache.canEdit) and (b.action~='rngRestore' or cache.checkpoint)
    restyle(b,b.action=='refresh' and 'light' or (allowed and 'normal' or 'off'))
  end
  if not show then return end
  local stream=cache.stream=='trivial' and '次要流' or '重要流'
  local modes={double='NextDouble',value='Value（float）',dice='Dice',range='Range（整数）'}
  local operation=modes[cache.mode] or tostring(cache.mode or '调用')
  if cache.mode=='dice' and type(cache.probability)=='number' then operation=operation..string.format(' %.5g%%',cache.probability*100)
  elseif cache.mode=='range' then operation=operation..' ['..tostring(cache.min)..', '..tostring(cache.max)..')' end
  text(M.detailStatus,cache.available and (stream..'  ·  '..(cache.paused and '战斗已暂停' or '战斗进行中')..
    '  ·  '..(cache.canEdit and '允许修改' or '只读')) or '随机序列不可用')
  text(M.rngSummaryText,compact(M.rngError or M.rngFeedback or cache.message or
    ('连续 '..tostring(#(cache.rows or {}))..' 次 '..operation..'；推进按钮 = '..tostring(cache.advanceCount or '—')..' 次 NextDouble'),150))
  text(M.rngStateText,cache.available and compact(tostring(cache.kind or '')..'  ·  游标 '..tostring(cache.cursor or '—')..' / '..
    tostring(cache.cursorP or '—')..'  ·  状态 '..tostring(cache.fingerprint or '—'),170)..string.char(10)..
    string.format('采样时间 %s s  ·  帧 %s  ·  检查点%s',cache.time and string.format('%.3f',cache.time) or '—',
      tostring(cache.frame or '—'),cache.checkpoint and '已保存' or '未保存') or '')
  local left,right={},{}
  if cache.available then
    for i,row in ipairs(cache.rows or {}) do
      if i>12 then break end
      local value=type(row.value)=='boolean' and (row.value and '成功' or '失败') or tostring(row.value)
      local line=string.format('%02d   %s%s',row.index or i,value,row.consumed==false and '  [不消耗]' or '')
      local column=i<=6 and left or right; column[#column+1]=compact(line,95)
    end
  else left[1]=compact(M.rngError or cache.message or '请启用战斗辅助与随机序列查看。',180) end
  text(M.rngLeftText,table.concat(left,string.char(10))); text(M.rngRightText,table.concat(right,string.char(10)))
end
local function maaAllowed(key,cache)
  if key=='module' then return true end
  if cache.enabled~=true then return false,'请先启用 MAA 作业模块' end
  local running,paused=cache.status=='running',cache.status=='paused'
  local executing=running or paused
  if key=='maaImport' or key=='maaFile' or key=='maaClear' or key=='maaCode' then
    if executing then return false,'请先停止执行，再导入或清除作业' end
    if cache.busy then return false,'作业模块正忙，请稍后重试' end
    if key=='maaClear' and not cache.loaded then return false,'尚未导入作业' end
  elseif key=='maaStart' or key=='maaAutoStart' then
    if executing then return false,'已有作业在执行，请先停止' end
    if cache.busy then return false,'作业模块正忙，暂不能开始' end
    if not cache.loaded then return false,'请先导入并核对作业' end
    if cache.canStart==false then return false,cache.message or '当前战斗尚不满足开始条件' end
    if cache.status~='ready' and cache.status~='stopped' and cache.status~='completed' then return false,'当前作业状态不可开始，请检查错误或重新导入' end
  elseif key=='pause' then
    if not executing then return false,'当前没有正在执行或暂停的作业' end
  elseif key=='maaStop' then
    if not executing then return false,'当前没有正在执行的作业' end
  else return false,'未知作业操作' end
  return true
end
function M:RefreshMaa()
  if not M.visible or M.selected~='maa' or not M.maaView or clock()<M.nextMaa then return end
  M.nextMaa=clock()+1
  local plugin=(DTNEXT_PLUGINS or {}).maa
  if not plugin or type(plugin.view)~='function' then M.maaCache=nil; M.maaFeedback=nil; M.maaError='等待 MAA 作业插件加载'; return end
  local ok,result,err=pcall(plugin.view,plugin)
  if not ok or type(result)~='table' then
    M.maaCache=nil; M.maaFeedback=nil; M.maaError=tostring(not ok and result or err or '无法读取作业状态'); return
  end
  local old=M.maaCache
  if old and (old.status~=result.status or old.index~=result.index or old.loaded~=result.loaded
    or old.phase~=result.phase or old.campaignPhase~=result.campaignPhase or old.runIndex~=result.runIndex
    or old.completedRuns~=result.completedRuns or old.message~=result.message or old.error~=result.error) then M.maaFeedback=nil end
  M.maaCache=result; M.maaError=nil
end
function M:MaaAction(key)
  if not M.visible or M.selected~='maa' or not M.maaView then return end
  local cache=M.maaCache or {}
  local allowed,reason=maaAllowed(key,cache)
  if not allowed then M.maaFeedback=reason
  elseif key=='maaCode' then M:OpenMaaImport()
  else
    local mgr=manager()
    if not mgr then M.maaFeedback='等待插件管理器加载'
    else
      local ok,result,err
      if key=='module' then
        local read,cfg=pcall(function() return mgr:Get('maa') end)
        if not read then M.maaFeedback=tostring(cfg)
        elseif type(cfg)~='table' then M.maaFeedback='无法读取 MAA 配置'
        else ok,result,err=pcall(mgr.SetOption,mgr,'maa','copilotEnabled',cfg.copilotEnabled~=true) end
      else
        local action=key=='pause' and (cache.status=='paused' and 'maaResume' or 'maaPause') or key
        if type(mgr.Action)~='function' then M.maaFeedback='等待作业操作加载'
        else ok,result,err=pcall(mgr.Action,mgr,'maa',action) end
      end
      if ok~=nil then
        if not ok then M.maaFeedback=tostring(result)
        elseif result==false or result==nil then M.maaFeedback=tostring(err or '作业操作失败')
        else M.maaFeedback=tostring(err or mgr.message or '作业操作完成') end
      end
    end
  end
  M.nextMaa=0; M.dirty=true; M.nextRefresh=0
end
function M:PaintMaa(show,cfg)
  active(M.maaToggle.go,M.selected=='maa')
  text(M.maaToggle.label,show and '任务与设置' or 'MAA 作业')
  for _,target in ipairs({M.maaSummaryText,M.maaTitleText,M.maaLeftText,M.maaRightText,M.maaNotesText}) do active(target.gameObject,show) end
  active(M.maaDetailBox.gameObject,show)
  local cache=M.maaCache or {}
  active(M.maaCodeButton.go,show)
  restyle(M.maaCodeButton,maaAllowed('maaCode',cache) and 'normal' or 'off')
  for _,b in ipairs(M.maaButtons) do
    active(b.go,show)
    local allowed=maaAllowed(b.action,cache)
    restyle(b,allowed and ((b.action=='maaStart' or b.action=='maaAutoStart') and 'primary' or 'normal') or 'off')
    if b.action=='module' then
      local configured=cache.enabled==true
      if type(cfg and cfg.copilotEnabled)=='boolean' then configured=cfg.copilotEnabled end
      text(b.label,configured and '停用作业模块' or '启用作业模块')
    elseif b.action=='pause' then text(b.label,cache.status=='paused' and '继续执行' or '暂停执行') end
  end
  if not show then return end
  local names={empty='尚未导入',ready='就绪',running='执行中',paused='已暂停',completed='已完成',stopped='已停止',error='执行异常'}
  local index=math.max(0,math.floor(tonumber(cache.index) or 0))
  local total=math.max(0,math.floor(tonumber(cache.total) or 0))
  local phases={navigate='选关',formation='编队',start='开战',battle='战斗',await_result='等待结算',settle='结算',loading='加载'}
  local currentPhase=cache.campaign and cache.campaignPhase or cache.phase
  local phase=compact(phases[currentPhase] or currentPhase or '',48):gsub('<','‹'):gsub('>','›')
  local progress=string.format('  ·  %d / %d',index,total)
  if cache.campaign then
    local runIndex=math.max(0,math.floor(tonumber(cache.runIndex) or 0))
    local runCount=math.max(0,math.floor(tonumber(cache.runCount) or 0))
    local completed=math.max(0,math.floor(tonumber(cache.completedRuns) or 0))
    progress=string.format('  ·  第 %d / %d 次 · 已完成 %d 次',runIndex,runCount,completed)..progress
  end
  text(M.detailStatus,(names[cache.status] or '等待作业插件')..progress..(phase~='' and '  ·  '..phase or ''))
  text(M.maaSummaryText,compact(M.maaFeedback or M.maaError or cache.error or cache.message or
    (cache.loaded and '可执行当前战斗，或按设置自动选关、编队并连续开刷' or '将分享码 / JSON 或文件路径复制到剪贴板后导入'),150))
  local title=cache.loaded and ((cache.title and cache.title~='' and cache.title or 'MAA 作业')..'  ·  关卡 '..tostring(cache.stageName or '—')) or '尚未导入 MAA 作业'
  text(M.maaTitleText,compact(title,100))
  local left,right={},{}
  local rows=type(cache.rows)=='table' and cache.rows or {}
  for i=1,math.min(8,#rows) do
    local column=i<=4 and left or right
    column[#column+1]=compact(rows[i],48)
  end
  text(M.maaLeftText,table.concat(left,string.char(10))); text(M.maaRightText,table.concat(right,string.char(10)))
  local notes={}
  local requirements=type(cache.requirements)=='table' and cache.requirements or {}
  local warnings=type(cache.warnings)=='table' and cache.warnings or {}
  local logs=type(cache.logs)=='table' and cache.logs or {}
  if #requirements>0 then notes[#notes+1]=compact('编队：'..tostring(requirements[1])..(#requirements>1 and ('；另 '..(#requirements-1)..' 项') or ''),96) end
  if #warnings>0 then notes[#notes+1]=compact('提示：'..tostring(warnings[1]),96) end
  if #logs>0 then notes[#notes+1]=compact('最近：'..tostring(logs[#logs]),96) end
  text(M.maaNotesText,table.concat(notes,string.char(10)))
end
function M:CloseMaaImport()
  if not M.importOpen then return end
  if M.editor and alive(M.editor.field) then
    M.importDraft=M.editor.field.text
    pcall(function() M.editor.field:DeactivateInputField() end)
  end
  M.importOpen=false; hotkeyAPI('editing',{active=false})
  if M.editor and alive(M.editor.root) then active(M.editor.root,false) end
  M.drag=nil
end
function M:PasteMaaCode()
  local value=CS.UnityEngine.GUIUtility.systemCopyBuffer
  if type(value)~='string' or #value>512*1024 then
    text(M.editor.feedback,'剪贴板为空或超过 512 KiB，请缩短后重试'); return
  end
  M.editor.field.text=value; M.importDraft=value
  text(M.editor.feedback,'已粘贴；核对后点击“导入代码”，不会自动开始作业')
end
function M:SubmitMaaCode()
  if not M.importOpen or not M.editor then return end
  local value=M.editor.field.text
  if type(value)~='string' or value:match('^%s*$') or #value>512*1024 then
    text(M.editor.feedback,'请输入作业 JSON、分享码或官方链接（最大 512 KiB）'); return
  end
  local mgr=manager()
  if not mgr or not mgr.Action then text(M.editor.feedback,'等待作业管理器加载'); return end
  local ok,result,err=pcall(mgr.Action,mgr,'maa','maaImportText',value)
  if not ok or not result then text(M.editor.feedback,tostring(not ok and result or err or mgr.message or '导入失败')); return end
  self:CloseMaaImport(); M.maaFeedback=err or mgr.message or '正在导入作业代码'
  M.nextMaa=0; M.nextRefresh=0; M.dirty=true
end
function M:BuildMaaImport()
  if M.editor and alive(M.editor.root) then return end
  local U=CS.UnityEngine
  local root,rect=make_go('MaaCodeEditor',M.panel.transform)
  place(rect,0,1,0,0,M.panelWidth,M.panelHeight)
  local function image(name,x,y,w,h,token)
    return make_image(name,root.transform,0,1,x,-y,w,h,tint(token))
  end
  local function labelText(name,x,y,w,h,size,value)
    local target=make_text(name,root.transform,0,1,x,-y,w,h,size,tint('text'),U.TextAnchor.UpperLeft)
    target.supportRichText=false; text(target,value); return target
  end
  local background=image('CodeEditorBackground',0,73,M.panelWidth,M.panelHeight-109,'bg'); background.raycastTarget=true
  labelText('CodeEditorTitle',264,95,680,40,25,'粘贴 / 编辑 MAA 作业代码')
  labelText('CodeEditorHelp',264,142,688,44,14,'支持完整 JSON、分享码、官方链接或分享文案。可直接粘贴后编辑；点击导入只加载数据，不会开始战斗。')
  local fieldImage,fieldRect=image('CodeInput',264,197,712,247,'terminal')
  fieldImage.raycastTarget=true
  local field=fieldImage.gameObject:AddComponent(typeof(U.UI.InputField))
  local inputText=make_text('CodeInputText',fieldImage.gameObject.transform,0,1,12,-10,688,227,14,tint('text'),U.TextAnchor.UpperLeft)
  inputText.supportRichText=false; inputText.lineSpacing=1; inputText.verticalOverflow=U.VerticalWrapMode.Truncate
  field.textComponent=inputText; field.targetGraphic=fieldImage
  field.lineType=U.UI.InputField.LineType.MultiLineNewline; field.characterLimit=512*1024
  field.customCaretColor=true; field.caretColor=tint('white'); field.text=M.importDraft or ''
  M.controls[#M.controls+1]={go=fieldImage.gameObject,rect=fieldRect,modal=true,callback=function()
    field:ActivateInputField()
  end}
  local feedback=labelText('CodeEditorFeedback',264,456,712,53,13,'粘贴后核对代码，选择“导入代码”')
  local function action(name,x,w,caption,fn,style)
    local image,rect=image(name,x,527,w,38,'control')
    local edge=make_image(name..'Edge',image.gameObject.transform,0,0,0,2,w,2,tint('edge'))
    local label=make_text(name..'Label',image.gameObject.transform,0,1,4,0,w-8,38,15,tint('text'),U.TextAnchor.MiddleCenter)
    label.supportRichText=false; text(label,caption)
    local b={go=image.gameObject,rect=rect,image=image,edge=edge,label=label,modal=true,callback=fn}
    restyle(b,style or 'normal'); M.controls[#M.controls+1]=b; return b
  end
  M.editor={root=root,field=field,text=inputText,feedback=feedback}
  M.editor.paste=action('CodePaste',264,176,'粘贴剪贴板',function() M:PasteMaaCode() end)
  M.editor.clear=action('CodeClear',452,112,'清空',function() field.text=''; M.importDraft='' end)
  M.editor.submit=action('CodeSubmit',576,216,'导入代码',function() M:SubmitMaaCode() end,'primary')
  M.editor.cancel=action('CodeCancel',804,172,'取消',function() M:CloseMaaImport() end)
  active(root,false)
end
function M:OpenMaaImport()
  M:CancelHotkey()
  local ok,err=hotkeyAPI('editing',{active=true})
  if not ok then M.maaFeedback=err or '代码编辑暂不可用'; M.dirty=true; return end
  local built,buildError=pcall(M.BuildMaaImport,M)
  if not built then
    hotkeyAPI('editing',{active=false}); discard()
    M.maaFeedback='无法创建作业代码窗口：'..tostring(buildError); M.dirty=true; M.nextRefresh=0; return
  end
  M.importOpen=true; active(M.editor.root,true); M.drag=nil
end
function M:NetworkAction(action,payload)
  local result,err=M:NetworkCommand(action,payload)
  M.networkError=not result and tostring(err or '网络操作失败') or nil
  if action=='clear' and result then M.networkDetailSeq=nil; M.networkDetail=nil end
  M.nextNetwork=0; M.dirty=true; M.nextRefresh=0
end
function M:RefreshNetwork()
  if not M.visible or M.networkMode=='settings' or clock()<M.nextNetwork then return end
  M.nextNetwork=clock()+1
  local result,err=M:NetworkCommand('list',{limit=5})
  if not result then M.networkError=tostring(err or '无法读取网络记录'); return end
  M.networkCache=result; M.networkError=nil
  if M.networkDetailSeq then
    local detail,detailError=M:NetworkCommand('detail',{seq=M.networkDetailSeq})
    M.networkDetail=detail
    if not detail then M.networkError=tostring(detailError or '该记录已被淘汰，请返回列表') end
  end
end
function M:PaintNetwork(records)
  active(M.networkToggle.go,M.selected=='network-monitor')
  text(M.networkToggle.label,records and '网络设置' or '查看记录')
  active(M.networkSummaryText.gameObject,records)
  active(M.networkDetailText.gameObject,records and M.networkDetailSeq~=nil)
  for _,b in ipairs({M.networkClear,M.networkHar,M.networkJson,M.networkBack}) do active(b.go,records) end
  local cache=M.networkCache or {}; local entries=cache.entries or {}
  local export=cache.export or {}
  local tcpCapture=cache.tcpCapture or {}; local warnings=tcpCapture.warnings or {}
  local partial=cache.installErrors and #cache.installErrors>0 and ('部分采集不可用：'..table.concat(cache.installErrors,'; ')) or nil
  local associationNote=#warnings>0 and ('TCP 关联提示：'..tostring(warnings[1])) or nil
  local note=M.networkError and ('错误：'..M.networkError) or (export.busy and '正在后台导出…'
    or (export.error and ('导出失败：'..export.error) or (export.path and ('已导出：'..export.path)
    or partial or associationNote or 'JSON 包含 TCP；HAR 仅 HTTP；点击一行查看详情')))
  local sdk=cache.hgsdkCapture
  if sdk and sdk.enabled then note='HGSDK '..(sdk.installed and '就绪' or (sdk.waitingForModules and '等待模块加载' or '入口不可用'))..'  ·  '..note end
  text(M.networkSummaryText,compact(note,150))
  text(M.networkBack.label,M.networkDetailSeq and '返回列表' or '刷新记录')
  for i,row in ipairs(M.networkRows) do
    local entry=records and not M.networkDetailSeq and entries[i] or nil
    row.seq=entry and entry.seq
    active(row.go,entry~=nil)
    if entry then
      if entry.kind=='tcp' then
        local packet=entry.tcp or {}
        local direction=packet.direction=='send' and '发送（序列化观测）' or (packet.direction=='receive' and '接收' or tostring(packet.event or '事件'))
        local endpoint=packet.remoteEndpoint and packet.remoteEndpoint~='' and ('目标 '..packet.remoteEndpoint) or ('连接 '..tostring(packet.connectionId or '—'))
        text(row.label,compact(string.format('TCP %s  %s B  ID %s  %s',direction,
          tostring(packet.byteLength or 0),tostring(packet.messageType or '—'),endpoint),170))
      else
        local status=entry.state=='pending' and '等待' or tostring(entry.status or entry.state or '—')
        local duration=entry.durationMs and (tostring(entry.durationMs)..'ms') or '…'
        local method=(entry.transport=='hgsdk-qt' and 'HGSDK ' or '')..(entry.method or 'POST')
        text(row.label,compact(string.format('%s  %s  %s  %s',method,status,duration,entry.url or ''),170))
      end
    end
  end
  if records then
    local status=string.format('%s  ·  HTTP %d  TCP %d  等待 %d  失败 %d  淘汰 %d',
      cache.enabled and '监控中' or '已停止',cache.httpTotal or cache.total or 0,cache.tcpTotal or 0,
      cache.pending or 0,cache.failed or 0,cache.dropped or 0)
    if cache.tcpCapture then
      status=status..string.char(10)..string.format('TCP 原生观测 %s  ·  丢弃 %s  无效 %s  待转存 %s  关联提示 %d',
        tostring(tcpCapture.observed or 0),tostring(tcpCapture.dropped or 0),tostring(tcpCapture.invalid or 0),
        tostring(tcpCapture.pending or 0),#warnings)
    end
    text(M.detailStatus,status)
    if not M.networkDetailSeq and #entries==0 then
      active(M.networkDetailText.gameObject,true)
      text(M.networkDetailText,cache.enabled and '等待客户端的 HTTP 请求或 TCP 消息…'
        or '启用网络插件后开始监控。默认只记录元数据；HTTP 正文与不脱敏的 TCP 原始正文分别按需开启。')
    elseif M.networkDetailSeq then
      local e=M.networkDetail
      if e then
        local newline=string.char(10)
        if e.kind=='tcp' then
          local packet=e.tcp or {}
          local direction=packet.direction=='send' and '发送（序列化观测）' or (packet.direction=='receive' and '接收' or '事件')
          local stage=packet.stage=='stream' and 'TCP 流片段' or '应用层消息'
          local payload=packet.payloadCaptured and ('HEX '..compact(packet.payloadHex or '',160)) or '未采集原始正文'
          if packet.payloadTruncated then payload=payload..'（已截断，仅前缀）' end
          local localEndpoint=packet.localEndpoint and packet.localEndpoint~='' and packet.localEndpoint or '未知本地端点'
          local remoteEndpoint=packet.remoteEndpoint and packet.remoteEndpoint~='' and packet.remoteEndpoint or '未知'
          local detail={
            compact(string.format('TCP %s  ·  %s  ·  消息 ID %s',direction,stage,tostring(packet.messageType or '—')),150),
            compact('连接 '..tostring(packet.connectionId or '—')..'  ·  '..tostring(packet.source or ''),150),
            compact('本地 '..localEndpoint..'  ·  配置目标 '..remoteEndpoint,150),
            string.format('事件 %s  ·  %s B  ·  发送累计 %s B / 接收累计 %s B',tostring(packet.event or 'data'),
              tostring(packet.byteLength or 0),tostring(cache.tcpSentBytes or 0),tostring(cache.tcpReceivedBytes or 0)),
            payload,'发送为序列化观测，不代表送达；配置目标不代表已连接。',
            'TCP 原始正文不自动脱敏；完整记录请导出 JSON，HAR 不含 TCP。'
          }
          if #warnings>0 then detail[#detail+1]=compact('关联提示：'..tostring(warnings[1]),180) end
          text(M.networkDetailText,table.concat(detail,newline))
        else
          local request,response=e.request or {},e.response or {}
          local function body(message)
            if message.bodyScope=='qt-unread-buffer' and message.bodyCaptured then return '完成时未读缓冲区：'..compact(message.body or '',160) end
            local bytes=message.bodyBytesKnown==false and '未知' or tostring(message.bodyBytes or 0)
            if message.bodyTruncated then return '超限已省略（'..bytes..' B）' end
            if not message.bodyCaptured then return '未采集正文（'..bytes..' B）' end
            return compact(message.body or '',140)
          end
          text(M.networkDetailText,table.concat({
            compact((e.method or 'POST')..'  '..(e.url or ''),120),
            string.format('状态 %s  ·  %s ms  ·  %s',tostring(e.status or '—'),tostring(e.durationMs or '—'),
              e.error=='response_unavailable' and '响应已释放' or (e.timing=='observed-poll' and 'Unity 轮询' or (e.state or ''))),
            '请求  '..body(request),'响应  '..body(response),'完整请求与响应可从 CLI 详情或导出文件查看。'
          },newline))
        end
      else text(M.networkDetailText,'该记录暂不可用，请返回列表。') end
    end
  end
  active(M.networkDetailBox.gameObject,M.networkDetailText.gameObject.activeSelf)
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
function M:Adjust(index,direction,control)
  local row=M.rows[index]; local setting=row and row.setting; local mgr=manager()
  if not setting or not mgr then return end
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
  if setting.type=='action' then mgr:Action(M.selected,setting.key); M.dirty=true; return end
  local current=mgr:Get(M.selected)[setting.key]; local value=current
  if setting.type=='bool' then value=not current
  elseif setting.type=='int' then value=math.max(setting.min,math.min(setting.max,current+direction*setting.step))
  elseif setting.type=='enum' then
    local at=1; for i,o in ipairs(setting.options) do if o.value==current then at=i end end
    value=setting.options[((at-1+direction)%#setting.options)+1].value
  end
  mgr:SetOption(M.selected,setting.key,value); M.dirty=true
end
local SECTIONS={logs={'LOG','SYSTEM LOG  ·  日志'},ui={'SYSTEM','INTERFACE  ·  界面'},hotkeys={'KEYS','KEYBOARD  ·  快捷键'},
  player={'ACCOUNT','OVERVIEW  ·  账户'},blackstream={'ROGUE','BLACKSTREAM  ·  黑流树海'},
  runjournal={'RUN','JOURNAL  ·  局内记录'},
  ['network-monitor']={'NETWORK','MODULE  ·  网络'},battle={'COMBAT','MODULE  ·  作战'}}
local function value_style(setting,value)
  if setting.type=='action' then return 'warn' end
  if setting.type=='bool' then return value and 'light' or 'off' end
  return 'normal'
end
function M:Refresh(force)
  if not M.root or (not M.visible and not force) then return end
  local mgr=manager(); local snapshot=mgr and mgr:Snapshot()
  local homePage=M.selected=='home'
  local accountPage=M.selected=='player'
  local blackstreamPage=M.selected=='blackstream'
  local runPage=M.selected=='runjournal'
  local logPage,uiPage,keyPage=M.selected=='logs',M.selected=='ui',M.selected=='hotkeys'; local plugin
  local networkRecords=M.selected=='network-monitor' and M.networkMode~='settings'
  local rngRecords=M.selected=='battle' and M.rngView
  local maaRecords=M.selected=='maa' and M.maaView
  local strongholdPage=M.selected=='stronghold-helper'
  local strongholdRecords=strongholdPage and not M.strongholdSettings
  for _,p in ipairs(snapshot and snapshot.plugins or {}) do if p.id==M.selected then plugin=p end end
  local entries=entriesFor(M.category)
  if #entries==0 then entries=entriesFor('home'); M.category='home'; M.selected='home'; homePage=true end
  M.navPages=math.max(1,math.ceil(#entries/NAV_ROWS)); M.navPage=math.min(M.navPage,M.navPages-1)
  for i,nav in ipairs(M.nav) do
    local at=M.navPage*NAV_ROWS+i; local entry=entries[at]; nav.id=entry and entry.id
    active(nav.go,entry~=nil)
    if entry then text(nav.label,entry.name); text(nav.index,string.format('%02d',at)) end
    local selected=nav.id==M.selected
    if nav.selected~=selected then
      restyle(nav,selected and 'tabOn' or 'tab'); nav.index.color=tint(selected and 'black' or 'dim')
      active(nav.marker.gameObject,selected); nav.selected=selected
    end
    local dotState='dim'
    if entry then
      if entry.id=='home' then dotState='yellow'
      else
        local item
        for _,p in ipairs(snapshot and snapshot.plugins or {}) do if p.id==entry.id then item=p end end
        if item then dotState=item.error and 'red' or (item.enabled and 'blue' or 'dim') end
      end
    end
    if nav.dotState~=dotState then nav.dot.color=tint(dotState); nav.dotState=dotState end
  end
  for _,b in ipairs(M.categoryButtons) do
    local selected=b.category==M.category
    if b.selected~=selected then restyle(b,selected and 'tabOn' or 'tab'); b.selected=selected end
  end
  active(M.prevNav.go,M.navPages>1); active(M.nextNav.go,M.navPages>1)
  text(M.navPageText,string.format('PAGE  %02d / %02d',M.navPage+1,M.navPages))
  local section=homePage and {'HOME','DASHBOARD  ·  今日'} or (SECTIONS[M.selected] or {'PLUGIN','MODULE  ·  插件'})
  text(M.watermark,section[1]); text(M.sectionText,section[2])
  text(M.detailTitle,homePage and '今日速办' or (accountPage and '账户总览' or (blackstreamPage and '黑流树海' or (runPage and '局内记录' or (keyPage and '快捷键设置' or (logPage and '日志记录' or (uiPage and '界面设置' or (plugin and plugin.name or '插件管理'))))))))
  if homePage then text(M.detailDescription,'常用操作与运行状态；任务、邮件、公招和剧情都走游戏原生入口。')
  elseif accountPage then text(M.detailDescription,'只读账户仪表盘：博士状态、仓库摘要、干员/编队、公招槽位与签到状态；每 2 秒刷新。')
  elseif blackstreamPage then text(M.detailDescription,'只读地图助手：识别当前层构造模板，标记节点类型、当前坐标与距起点步数；不自动移动或开局。')
  elseif runPage then text(M.detailDescription,'局内状态每 10 秒采样，状态变化时追加历史；进入战斗后仍可按 F8 打开本页查看。')
  elseif keyPage then text(M.detailDescription,'点击中间键位录制新组合；左侧“禁用”、右侧“默认”。支持 Ctrl / Alt / Shift，Esc 取消；冲突时保留原绑定。')
  else text(M.detailDescription,maaRecords and '点击自动选关开刷后，按设置改写指定队伍并连续执行，不补理智。支持子弹时间、移动镜头；关卡不符停止。导入不会自行开战。' or (rngRecords and '假定后续使用同一流、同一方法；PRD 与具体技能不适用。恢复只回退 RNG，不回退战场；修改需暂停并允许修改。' or (logPage and '默认收集警告与错误。完整日志可在「游戏日志」配置中临时开启。' or (uiPage and '交互与文本刷新分开调度。隐藏面板会停止界面渲染，插件按各自间隔运行。' or (plugin and plugin.description or '等待插件管理器加载…'))))) end
  local feedback=M.feedback
  if feedback and clock()>(M.feedbackUntil or 0) then feedback=nil end
  if feedback and not homePage then text(M.detailDescription,feedback) end
  local descriptionColor=feedback and (M.feedbackKind=='error' and 'red' or M.feedbackKind=='warn' and 'yellow' or 'blue') or 'muted'
  if M.descriptionColor~=descriptionColor then M.detailDescription.color=tint(descriptionColor); M.descriptionColor=descriptionColor end
  text(M.hintText,TOUCH and '收起' or ('收起  '..bindingLabel('overlayToggle')))
  active(M.enableButton.go,plugin~=nil and not homePage and not accountPage and not blackstreamPage and not runPage)
  for _,go in ipairs({M.detailStatus.gameObject,M.statusBox.gameObject,M.statusMark.gameObject}) do active(go,not logPage and not homePage and not accountPage and not blackstreamPage and not runPage) end
  if not networkRecords and not rngRecords and not maaRecords and not keyPage and not homePage and not accountPage and not blackstreamPage and not runPage then text(M.detailStatus,plugin and (plugin.status..string.format('  ·  最近扫描 %.2f ms',plugin.costMs)) or (uiPage and '设置即时生效' or '')) end
  if keyPage then text(M.detailStatus,M.hotkeyFeedback or '统一设置插件现有快捷键；战斗功能仍需分别启用') end
  if M.selected=='maa' and not maaRecords then
    local maa=(DTNEXT_PLUGINS or {}).maa
    local job=maa and maa:fightView()
    local recruit=maa and maa:recruitStatus()
    local mall=maa and maa:mallStatus()
    local infrast=maa and maa:infrastStatus()
    if infrast and infrast.status~='idle' and ((not mall or mall.status~='running')
      and (not job or job.status~='running') and (not recruit or recruit.status~='running')) then
      local names={running='运行中',completed='已完成',error='已停止',stopped='已停止'}
      text(M.detailStatus,'基建 '..(names[infrast.status] or infrast.status)..'  ·  '..compact(infrast.message or infrast.kind or infrast.slotId or '',80))
    elseif mall and mall.status~='idle' and (not job or job.status~='running') and (not recruit or recruit.status~='running') then
      local names={running='运行中',completed='已完成',error='已停止',stopped='已停止'}
      text(M.detailStatus,string.format('%s %s  ·  %d/%d  %s',mall.mode=='visit' and '好友访问' or (mall.mode=='claim' and '信用领取' or '信用采购'),names[mall.status] or mall.status,
        mall.processed or 0,mall.total or 0,compact(mall.message or '',80)))
    elseif recruit and recruit.status~='idle' and (not job or job.status~='running') then
      local names={running='运行中',completed='已完成',error='已停止',stopped='已停止'}
      text(M.detailStatus,string.format('公招 %s  ·  %d/%d  %s',names[recruit.status] or recruit.status,
        recruit.processed or 0,recruit.total or 0,compact(recruit.message or '',80)))
    elseif job and job.status~='idle' then
      local names={running='运行中',completed='已完成',error='已停止',stopped='已停止'}
      local target=job.dropTargets and job.dropTargets[1]
      text(M.detailStatus,string.format('原生代理 %s  ·  %d/%d  %s',names[job.status] or job.status,
        job.completed or 0,job.total or 0,compact((target and ('掉落目标 '..(#job.dropTargets==1 and (target.obtained..'/'..target.count) or (#job.dropTargets..' 项'))..'  ') or '')
          ..(job.message or job.stageId or ''),80)))
    end
  end
  local state=plugin and (plugin.error and 'red' or (plugin.enabled and 'blue' or 'dim')) or 'yellow'
  if M.paintedStatus~=state then M.statusMark.color=tint(state); M.paintedStatus=state end
  if plugin then
    text(M.enableButton.label,M.selected=='local-service' and (plugin.enabled and '切换到官服' or '切换到私服') or (plugin.enabled and '停用插件' or '启用插件'))
    restyle(M.enableButton,plugin.enabled and 'normal' or 'primary')
  end
  local settings=keyPage and (mgr and mgr.hotkeySettings or {}) or (uiPage and (mgr and mgr.uiSettings or {}) or (plugin and plugin.settings or {}))
  if strongholdRecords then settings={} end
  local cfg=keyPage and (snapshot and snapshot.hotkeys or {}) or (uiPage and (snapshot and snapshot.ui or {}) or (plugin and plugin.config or {}))
  M.optionPages=math.max(1,math.ceil(#settings/OPTION_ROWS)); M.optionPage=math.min(M.optionPage,M.optionPages-1)
  local paged=not logPage and not homePage and not accountPage and not blackstreamPage and not runPage and not networkRecords and not rngRecords and not maaRecords and M.optionPages>1
  active(M.optionPageText.gameObject,paged); active(M.prevOption.go,paged); active(M.nextOption.go,paged)
  text(M.optionPageText,string.format('SETTINGS  %02d / %02d',M.optionPage+1,M.optionPages))
  for i,row in ipairs(M.rows) do
    local at=M.optionPage*OPTION_ROWS+i
    local setting=not logPage and not homePage and not accountPage and not blackstreamPage and not runPage and not networkRecords and not rngRecords and not maaRecords and settings[at] or nil; row.setting=setting
    active(row.strip.gameObject,setting~=nil); active(row.value.go,setting~=nil)
    active(row.minus.go,setting~=nil and (setting.type=='int' or setting.type=='hotkey')); active(row.plus.go,setting~=nil and (setting.type=='int' or setting.type=='hotkey'))
    text(row.minus.label,setting and setting.type=='hotkey' and '禁用' or '−')
    text(row.plus.label,setting and setting.type=='hotkey' and '默认' or '+')
    local sideSize=setting and setting.type=='hotkey' and 12 or 20
    if row.minus.label.fontSize~=sideSize then row.minus.label.fontSize=sideSize end
    if row.plus.label.fontSize~=sideSize then row.plus.label.fontSize=sideSize end
    if setting then
      text(row.label,setting.label); text(row.index,string.format('%02d',at)); local value=cfg[setting.key]
      restyle(row.value,value_style(setting,value))
      if setting.type=='hotkey' then value=M.capture and M.capture.key==setting.key and '正在录制…' or (value=='None' and '未绑定' or value or setting.default)
      elseif setting.type=='action' then value='执行一次'
      elseif setting.type=='bool' then value=value and '开启' or '关闭'
      elseif setting.type=='enum' then for _,o in ipairs(setting.options) do if o.value==value then value='‹  '..o.label..'  ›'; break end end
      else value=tostring(value)..(setting.unit or '') end
      text(row.value.label,value)
    end
  end
  active(M.resetButton.go,not logPage and not homePage and not accountPage and not blackstreamPage and not runPage and not networkRecords and not rngRecords and not maaRecords and (plugin~=nil or uiPage or keyPage))
  if strongholdPage then active(M.resetButton.go,M.strongholdSettings==true) end
  for _,b in ipairs(M.homeButtons) do active(b.go,homePage) end
  for _,target in ipairs({M.homeBox.gameObject,M.homeFeedback.gameObject,M.homeLeft.gameObject,
    M.homeRight.gameObject,M.homeTip.gameObject}) do active(target,homePage) end
  if homePage then M:RefreshHome() end
  for _,b in ipairs(M.accountButtons) do active(b.go,accountPage) end
  for _,target in ipairs({M.accountBox.gameObject,M.accountLeft.gameObject,M.accountRight.gameObject}) do
    active(target,accountPage)
  end
  if accountPage then M:RefreshAccount() end
  for _,b in ipairs(M.blackstreamButtons) do active(b.go,blackstreamPage) end
  for _,target in ipairs({M.blackstreamBox.gameObject,M.blackstreamGrid.gameObject,M.blackstreamInfo.gameObject}) do
    active(target,blackstreamPage)
  end
  if blackstreamPage then M:RefreshBlackstream() end
  for _,b in ipairs(M.runButtons) do active(b.go,runPage) end
  for _,target in ipairs({M.runBox.gameObject,M.runSummary.gameObject,M.runHistory.gameObject}) do
    active(target,runPage)
  end
  if runPage then M:RefreshRunJournal() end
  active(M.strongholdBox.gameObject,strongholdRecords)
  active(M.strongholdLeft.gameObject,strongholdRecords); active(M.strongholdRight.gameObject,strongholdRecords)
  local strongholdWaves=strongholdRecords and M.strongholdWaves==true
  for key,b in pairs(M.strongholdButtons) do
    active(b.go,(strongholdRecords and not strongholdWaves) or (strongholdPage and key=='settings' and M.strongholdSettings==true))
  end
  text(M.strongholdButtons.settings.label,M.strongholdSettings and '返回辅助看板' or '插件设置')
  if strongholdRecords then
    local helper=(DTNEXT_PLUGINS or {})['stronghold-helper']
    local ok,view=pcall(function() return helper and helper:view() end)
    if not ok then view={reason=tostring(view)} end
    local left,right,status
    if strongholdWaves then
      if not (view and view.waves and view.waves.available) then M.strongholdWaveRound=nil end
      left,right,status,M.strongholdPreviousRound,M.strongholdNextRound=
        DTNEXT_STRONGHOLD_DASHBOARD.formatWaves(view,M.strongholdWaveRound)
    else
      left,right,status=DTNEXT_STRONGHOLD_DASHBOARD.format(view)
    end
    text(M.strongholdLeft,left); text(M.strongholdRight,right)
    text(M.detailStatus,status)
  end
  for key,b in pairs(M.strongholdWaveButtons) do
    active(b.go,strongholdWaves and (key~='previous' or M.strongholdPreviousRound~=nil)
      and (key~='next' or M.strongholdNextRound~=nil))
  end
  for _,b in ipairs({M.clearButton,M.olderButton,M.newerButton}) do active(b.go,logPage) end
  active(M.logBox.gameObject,logPage)
  if logPage then
    local logs={}; local last=math.max(0,#M.lines-M.logOffset)
    for i=math.max(1,last-LOG_ROWS+1),last do logs[#logs+1]=M.lines[i] end
    text(M.bodyText,#logs>0 and table.concat(logs,string.char(10)) or '<color=#5F5F5F>// 暂无日志</color>')
  end
  if networkRecords then M:RefreshNetwork() end
  M:PaintNetwork(networkRecords)
  if rngRecords then M:RefreshRng() end
  M:PaintRng(rngRecords)
  if maaRecords then M:RefreshMaa() end
  M:PaintMaa(maaRecords,cfg)
  if snapshot then
    M:ApplyOpacity(snapshot.ui)
    M.maxLines=snapshot.ui.logLimit
    while #M.lines>M.maxLines do table.remove(M.lines,1) end
    local scale=snapshot.ui.scalePercent
    if TOUCH then M:ClampToSafeArea()
    elseif M.appliedScale~=scale then M.scaler.referenceResolution=CS.UnityEngine.Vector2(1920*100/scale,1080*100/scale); M.appliedScale=scale end
    local metrics=snapshot.metrics or {}
    local footer=plugin and plugin.error and ('错误：'..plugin.error) or snapshot.message
    if maaRecords then footer=tostring(footer or ''):gsub('<','‹'):gsub('>','›') end
    text(M.footerText,footer..string.format('  ·  队列 %d  丢弃 %d  ·  %s 显隐',metrics.pending or 0,metrics.dropped or 0,bindingLabel('overlayToggle')))
    M.revision=snapshot.revision
  else text(M.footerText,M.statusText or '等待插件运行时…') end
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
  if not value then M:CancelHotkey(); M:CloseMaaImport(); M.pendingRecruit=nil end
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
  if c~=M.lastBattle then if c then M:SetVisible(false) end; M.lastBattle=c end
  if TOUCH then
    -- Mobile has no PC software cursor: keep the owned ScreenSpaceOverlay canvas.
    M.canvas.renderMode=CS.UnityEngine.RenderMode.ScreenSpaceOverlay
    M.canvas.worldCamera=nil; M.canvas.sortingLayerID=0; M.canvas.sortingOrder=30000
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
        if (M.importOpen==true)==(b.modal==true) and b.go.activeSelf and hit(b.rect) then control=b; break end
      end
      local title=not M.importOpen and not control and hit(M.titleRect)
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
    if TOUCH then M:ClampToSafeArea(); M:PollTouch() end
    M:SampleRun()
    if not M.visible then return end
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
DTNEXT_OVERLAY=M
return 'overlay v'..M.VERSION..(ok and ' ready' or (' error='..tostring(err)))
