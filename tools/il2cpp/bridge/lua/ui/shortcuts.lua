-- Named shortcuts are contextual. No independent window or persistent launcher.
function DTNEXT_UI_SHORTCUTS(M,U,C)
  local mgr=C.manager()
  local routes=mgr and mgr.quickPages or {}
  local byKey,byPage={},{}
  for _,route in ipairs(routes) do
    byKey[route.key],byPage[route.id]=route,route
  end
  M.landingPage='home'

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
