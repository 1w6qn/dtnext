-- Named shortcuts are contextual. No independent window or persistent launcher.
-- Only read labels in the game's currently visible PC key settings view. Do not
-- guess stock shortcuts, poll the keyboard, scan other pages or retain a profile.
local aliases={['空格']='SPACE',['空格键']='SPACE',['回车']='ENTER',['退格']='BACKSPACE',
  ['↑']='UP',['↓']='DOWN',['←']='LEFT',['→']='RIGHT',
  [';']='SEMICOLON',['=']='EQUALS',[',']='COMMA',['-']='MINUS',['.']='PERIOD',['/']='SLASH',
  ['[']='LEFTBRACKET',[']']='RIGHTBRACKET',['\\']='BACKSLASH',["'"]='QUOTE'}
local names={}
for token in ('HOME END INSERT DELETE PAGEUP PAGEDOWN BACKSPACE TAB ENTER SPACE LEFT RIGHT UP DOWN ESC SEMICOLON EQUALS COMMA MINUS PERIOD SLASH BACKQUOTE LEFTBRACKET RIGHTBRACKET BACKSLASH QUOTE'):gmatch('%S+') do names[token]=true end
local function canonical(raw)
  if type(raw)~='string' or #raw>40 or raw:find('[%c<>]') then return end
  local s=raw:upper():gsub('%s+',''):gsub('CONTROL','CTRL'):gsub('NUMPAD','NUM')
  if s=='' or s:find('++',1,true) or s:sub(1,1)=='+' or s:sub(-1)=='+' then return end
  local mods,main={}
  for part in s:gmatch('[^+]+') do
    local key=aliases[part] or part
    if key=='CTRL' or key=='ALT' or key=='SHIFT' then
      if mods[key] or main then return end
      mods[key]=true
    elseif not main and (names[key] or key:match('^[A-Z0-9]$') or key:match('^F[1-9]$')
      or key:match('^F1[0-2]$') or key:match('^NUM[0-9]$')) then main=key
    else return end
  end
  if not main then return end
  return (mods.CTRL and 'Ctrl+' or '')..(mods.ALT and 'Alt+' or '')..(mods.SHIFT and 'Shift+' or '')..main
end
local fixed={
  {'F10','自由相机开关'},{'Home','相机复位'},
  {'Numpad8','前进'},{'Numpad2','后退'},{'Numpad4','向左'},{'Numpad6','向右'},
  {'Numpad9','升高'},{'Numpad3','降低'},{'Numpad7','左旋'},{'Numpad1','右旋'},
  {'Up','抬头'},{'Down','低头'},{'Left','左转'},{'Right','右转'},
  {'数字键盘＋ / −','缩放'},
}
local function visibleKeys(view)
  local rows,seen={},{}
  local function collect(kind)
    local labels=view.gameObject:GetComponentsInChildren(typeof(kind),false)
    if not labels or labels.Length>256 then return end
    local groups={}
    for i=0,labels.Length-1 do
      local field=labels[i]
      local text=field.text
      if field.enabled~=false and field.gameObject.activeInHierarchy and type(text)=='string'
        and #text<=96 and not text:find('[%c<>]') then
        local parent=field.transform.parent
        if parent then
          local row=groups[parent] or {bindings={}}
          local key=canonical(text)
          if key then row.bindings[#row.bindings+1]=key
          elseif text:find('%S') then row.label=row.label and '' or text end
          groups[parent]=row
        end
      end
    end
    for _,group in pairs(groups) do
      for _,key in ipairs(group.bindings) do
        if not seen[key] and #rows<128 then
          rows[#rows+1]={key,group.label and group.label~='' and group.label or '游戏按键'}
          seen[key]=true
        end
      end
    end
  end
  pcall(function() collect(CS.UnityEngine.UI.Text) end)
  pcall(function() collect(CS.TMPro.TMP_Text) end)
  table.sort(rows,function(a,b)return a[1]<b[1] end)
  return rows
end

function DTNEXT_UI_SHORTCUTS(M,U,C)
  local mgr=C.manager()
  local routes=mgr and mgr.quickPages or {}
  local byKey,byPage={},{}
  for _,route in ipairs(routes) do
    byKey[route.key],byPage[route.id]=route,route
  end
  M.landingPage='home'
  M.nativeKeys={}
  function M:CaptureGameBindings(view)
    M.nativeKeys=view and visibleKeys(view) or {}
    M.hotkeyFeedback=nil
  end
  function M:ReservedBinding(binding)
    local key=canonical(binding)
    if not key then return end
    for _,row in ipairs(M.nativeKeys) do if key==row[1] then return '游戏：'..row[2] end end
    for i,row in ipairs(fixed) do
      local k=canonical(row[1])
      if k and (key==k or (i>2 and key=='Ctrl+'..k)) then return '相机：'..row[2] end
    end
  end
  function M:SaveBinding(manager,key,binding)
    local conflict=M:ReservedBinding(binding)
    if conflict then return false,'与'..conflict..'冲突，原绑定未改' end
    return manager:SetOption('hotkeys',key,binding)
  end
  function M:BindingRows(settings)
    local rows,keys={},{}
    local manager=C.manager()
    local current=manager and manager:Get('hotkeys') or {}
    for _,setting in ipairs(settings) do
      local binding=current[setting.key] or setting.default
      local conflict=M:ReservedBinding(binding)
      local row={}
      for k,v in pairs(setting) do row[k]=v end
      if conflict then row.label='冲突 · '..setting.label..' / '..conflict end
      rows[#rows+1]=row
      local key=canonical(binding)
      if key then keys[key]=setting.label end
    end
    M.nativeKeyPage=math.floor(#rows/C.optionRows)
    local function reference(label,binding)
      local key=canonical(binding)
      local owner=key and keys[key]
      rows[#rows+1]={key='ref'..#rows,type='reference',label=owner and ('冲突 · '..label..' / '..owner) or label,binding=binding}
    end
    for _,v in ipairs(M.nativeKeys) do reference('游戏 · '..v[2],v[1]) end
    if #M.nativeKeys==0 then reference('未识别游戏键位，请对照原生按键页','未读取') end
    for _,v in ipairs(fixed) do reference('相机 · '..v[2],v[1]) end
    return rows
  end

  local function binding(route)
    if M.touchEnabled or not route then return '' end
    local manager=C.manager()
    return manager and manager:HotkeyLabel(route.key,true) or '未绑定'
  end
  function M:PageBinding(id) return binding(byPage[id]) end
  function M:IsQuickPage(id)
    return byPage[id]~=nil and not (M.touchEnabled and id=='hotkeys')
  end
  local bindingPage={}
  for i,setting in ipairs(mgr and mgr.hotkeySettings or {}) do
    local route=byKey[setting.key]
    if route then
      bindingPage[route.id]=math.floor((i-1)/C.optionRows)
      M.directKeyPage=M.directKeyPage or bindingPage[route.id]
    end
  end
  function M:ShowBindings()
    if M.touchEnabled then return false end
    local page=bindingPage[M.selected] or M.directKeyPage
    M:Select('hotkeys')
    M.optionPage=page or 0
  end

  local function typing()
    if M.capture or M.importOpen or M.battleEdit or M.drag then return true end
    if M.visible and M.selected=='server-console' and M.consoleInput then
      local ok,focused=pcall(function() return M.consoleInput.isFocused end)
      if not ok or focused then return true end
    end
    -- Native game chat and name inputs don't use the overlay's editing lock.
    local ok,focused=pcall(function()
      local u=CS.UnityEngine
      local event=u.EventSystems.EventSystem.current
      local go=event and event.currentSelectedGameObject
      if not U.alive(go) then return false end
      local field=go:GetComponent(typeof(u.UI.InputField))
      if U.alive(field) and field.isFocused then return true end
      local tmp=go:GetComponent('TMP_InputField')
      return U.alive(tmp) and tmp.isFocused
    end)
    return ok and focused
  end
  function M:OpenQuick(key)
    if M.touchEnabled and key=='quickBindings' then return false end
    local route=byKey[key]
    if M.visible and key~='overlayToggle' and route then
      if M.selected==route.id then M:SetVisible(false)
      elseif route.id=='hotkeys' then M:ShowBindings()
      else M:Select(route.id) end
      return true
    end
    return M.inline:open(key)
  end
  function M:Shortcut(key)
    if M.touchEnabled or typing() then return false end
    return M:OpenQuick(key)
  end
end
