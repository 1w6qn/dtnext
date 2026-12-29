-- The detailed toolkit is built only inside a native settings content slot.
local preparing=DTNEXT_UI_RELOAD_PREPARE==true
local old=not preparing and DTNEXT_OVERLAY or nil
local TOUCH=DTNEXT_PLATFORM=='android'
local WINDOW=not TOUCH and DTNEXT_UI_WINDOW
local NAV_ROWS,OPTION_ROWS,LOG_ROWS,NETWORK_ROWS=7,5,15,5
local M={VERSION='5.0',maxLines=100,lines={},dirty=true,visible=false,alpha=0,optionPage=0,
  panelWidth=1000,panelHeight=620,fed=0,tick=0,textWrites=0,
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
  {id='daily',name='日常',pages={'task-queue','maa','friend-login-time'}},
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

local UI_FIELDS = { "root", "panel", "panelRect", "group",
  "titleText", "hintText", "bodyText", "footerText", "footerMetrics",
  "sweepTail", "sweepCore", "navPageText", "optionPageText",
  "statusBox", "statusMark", "sidebarCaption", "detailTitle", "detailDescription", "detailStatus" }
local UI_BUTTONS = { "prevNav", "nextNav", "enableButton", "resetButton", "prevOption", "nextOption" }

local function built()
  for _, key in ipairs(UI_FIELDS) do
    if not alive(M[key]) then return false end
  end
  for _, key in ipairs(UI_BUTTONS) do
    if not M[key] or not alive(M[key].go) then return false end
  end
  if #(M.categoryButtons or {})~=#CATEGORIES then return false end
  for _, b in ipairs(M.categoryButtons) do if not alive(b.go) then return false end end
  if #(M.nav or {})<NAV_ROWS then return false end
  for _,nav in ipairs(M.nav) do
    if not alive(nav.go) or not alive(nav.status) or not alive(nav.binding) or not alive(nav.marker) then return false end
  end
  if not (M.dock and alive(M.dock.go) and alive(M.dock.binding)) then return false end
  if not pages:built() then return false end
  if M.editor and (not alive(M.editor.root) or not alive(M.editor.field) or not alive(M.editor.text)) then return false end
  if M.battleEditor and (not alive(M.battleEditor.root) or not alive(M.battleEditor.field)) then return false end
  return alive(M.font) and alive(M.numberFont)
end

local function discard(root)
  pcall(M.CancelHotkey,M)
  pcall(M.CloseMaaImport,M)
  pcall(M.CloseBattleEdit,M)
  root = root or M.root
  if alive(root) then
    -- Destroy 延迟到帧末，先让嵌入页停止接收点击。
    pcall(function() root:SetActive(false) end)
    pcall(function() CS.UnityEngine.Object.Destroy(root) end)
  end
  M.editor=nil; M.battleEditor=nil; M.dock=nil
  for _, key in ipairs(UI_FIELDS) do M[key] = nil end
  for _, key in ipairs(UI_BUTTONS) do M[key] = nil end
  pages:clear()
  M.categoryButtons,M.controls,M.nav,M.rows={},{},{},{}
  M.boundCamera=nil;M.embeddedBounds=nil
  M.sweep=nil; M.descriptionColor=nil; M.paintedStatus=nil; M.paintedPage=nil
  if TOUCH then M:CancelTouch(true) else M:CancelPointer(M.pointerDown==true) end
  M.alpha = 0
end

function M:Unmount()
  M.visible=false;M.pendingRecruit=nil
  if M.ClearServerConsoleProbe then pcall(M.ClearServerConsoleProbe,M) end
  discard()
end
function M:Destroy()
  M.inline:destroy()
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
  pages:fillNavigation(map)
  local out={}
  for _,id in ipairs(categoryById[category].pages) do
    if map[id] then out[#out+1]=map[id] end
  end
  return out
end
local function automation(command,params)
  local api=DTNEXT_AUTOMATION
  if not api or type(api.dispatch)~='function' then return nil,'自动化模块尚未就绪' end
  local ok,result=pcall(api.dispatch,command,params or {},true)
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
