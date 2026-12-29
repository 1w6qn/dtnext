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
    if entry and not plugins[entry.id] and M.QuickStatus then
      status,statusColor=M:QuickStatus(entry.id,plugins)
    end
    text(nav.status,status)
    local key=M:PageBinding(nav.id)
    text(nav.binding,key)
    local subline=(status~=nil and status~='') or key~=''
    if nav.subline~=subline then
      place(nav.label.rectTransform,0,1,12,subline and -1 or 0,192,subline and 25 or 44)
      nav.subline=subline
    end
    if selected then statusColor=statusColor=='red' and 'black' or 'ink' end
    if nav.statusColor~=statusColor then
      nav.status.color=tint(statusColor); nav.statusColor=statusColor
    end
    if nav.keySelected~=selected then
      nav.binding.color=tint(selected and 'ink' or 'yellow'); nav.keySelected=selected
    end
  end
  for _,b in ipairs(M.categoryButtons) do
    local selected=b.category==M.category
    if b.selected~=selected then restyle(b,selected and 'tabOn' or 'nav'); b.selected=selected end
  end
  active(M.prevNav.go,M.navPages>1); active(M.nextNav.go,M.navPages>1)
  restyle(M.prevNav,M.navPage>0 and 'normal' or 'off')
  restyle(M.nextNav,M.navPage+1<M.navPages and 'normal' or 'off')
  text(M.sidebarCaption,string.format('%s    /    %02d',categoryById[M.category].name,#entries))
  active(M.dock.go,M.navPages==1 and M.category~='system')
  text(M.dock.binding,M:PageBinding('hotkeys'))
  text(M.navPageText,M.navPages>1 and string.format('%d / %d',M.navPage+1,M.navPages) or '')
  text(M.detailTitle,page and (page.title or page.name) or (plugin and plugin.name or '插件管理'))
  active(M.detailDescription.gameObject,not homePage)
  local description=page and page.description
  if page and page.descriptionFor then description=page.descriptionFor() or description end
  if (custom or fullPage) and page.modeDescription then description=page.modeDescription end
  local feedback=not homePage and M.feedback or nil
  if feedback and clock()>(M.feedbackUntil or 0) then feedback=nil end
  text(M.detailDescription,feedback or description or (plugin and plugin.description or '等待插件管理器加载…'))
  local descriptionColor=feedback and (M.feedbackKind=='error' and 'red' or M.feedbackKind=='warn' and 'yellow' or 'blue') or 'muted'
  if M.descriptionColor~=descriptionColor then M.detailDescription.color=tint(descriptionColor); M.descriptionColor=descriptionColor end
  text(M.hintText,TOUCH and '返回设置' or ('返回  '..bindingLabel('overlayToggle')))
  active(M.enableButton.go,plugin~=nil and not fullPage)
  for _,go in ipairs({M.detailStatus.gameObject,M.statusBox.gameObject,M.statusMark.gameObject}) do active(go,not fullPage) end
  if windowPage then text(M.detailStatus,WINDOW.status(M.windowSession))
  elseif keyPage and not (dtnext and dtnext.hotkeys) then text(M.detailStatus,'当前桥不支持快捷键录制，请退出游戏并更新桥。')
  elseif keyPage then text(M.detailStatus,M.capture and '按下新快捷键，可带 Ctrl / Alt / Shift；Esc 取消' or M.hotkeyFeedback or
    (M.optionPage>=(M.nativeKeyPage or math.huge) and '仅显示本次可识别的游戏键位，未识别不代表没有冲突。' or nil) or
    (M.optionPage>=(M.directKeyPage or math.huge) and '直达键只展开或收起工具，不执行任务、录像或读档。' or '战斗快捷键需要先开启对应功能。'))
  elseif uiPage then text(M.detailStatus,'设置即时生效。缩放受原生设置区大小和最小可读尺寸限制。')
  elseif not custom and not fullPage then text(M.detailStatus,plugin and plugin.status or '') end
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
      if setting.type=='reference' then value=setting.binding
      elseif setting.type=='hotkey' then value=M.capture and M.capture.key==setting.key and '正在录制…' or (value=='None' and '未绑定' or value or setting.default)
      elseif setting.type=='action' then value=setting.button or '执行一次'
      elseif setting.type=='bool' then value=value and '开启' or '关闭'
      elseif setting.type=='enum' then for _,o in ipairs(setting.options) do if o.value==value then value=o.label; break end end
      else value=tostring(value)..(setting.unit or '') end
      text(row.value.label,value)
    end
  end
  active(M.resetButton.go,not fullPage and not custom and (plugin~=nil or uiPage or keyPage)
    and (not page or not page.allowReset or page.allowReset()))
  pages:paint(M.selected,cfg,plugins)
  if snapshot then
    M:ApplyOpacity(snapshot.ui)
    M.maxLines=snapshot.ui.logLimit
    while #M.lines>M.maxLines do table.remove(M.lines,1) end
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
  M.paintedPage=M.selected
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
