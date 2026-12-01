-- Local hot reload: sources are supplied by the trusted checkout's reload-ui script.
local function reloadOverlay(sources)
  local old = DTNEXT_OVERLAY
  assert(old and old.root, 'DTNext overlay is not ready')
  assert(not old.importOpen and not old.capture and not old.drag, 'Finish the current overlay interaction before reloading')
  local env = setmetatable({DTNEXT_UI_RELOAD_PREPARE=true}, {__index=_G})
  local compiled = {}
  for i, source in ipairs(sources) do
    compiled[i] = assert(load(source[2], '@reload:'..source[1], 't', env))
  end
  local replacement
  local ok, err = pcall(function()
    for i, run in ipairs(compiled) do
      if i == #compiled then replacement = run() else run() end
    end
    assert(type(replacement)=='table' and replacement.root, 'Invalid overlay replacement')
    replacement.lines = {}; for i,line in ipairs(old.lines or {}) do replacement.lines[i]=line end
    replacement.fed = old.fed or 0
    replacement.windowSession = old.windowSession or {}
    replacement.runLog = {}; for i,row in ipairs(old.runLog or {}) do replacement.runLog[i]=row end
    replacement.categorySelection = {}
    for category,page in pairs(old.categorySelection or {}) do
      replacement.categorySelection[category]=page
    end
    if old.panelX and old.panelY then
      replacement.panelX, replacement.panelY = old.panelX, old.panelY
      if replacement.touchEnabled then replacement:ClampToSafeArea(true)
      else replacement.panelRect.anchoredPosition=CS.UnityEngine.Vector2(old.panelX, old.panelY) end
    end
    if replacement.SetWide then replacement:SetWide(old.wide==true) end
    replacement:SyncScene()
    replacement:SetVisible(old.visible==true)
    replacement:Select(old.selected or 'home')
    replacement:Refresh(true)
    old.root:SetActive(false)
  end)
  if not ok then
    if replacement and replacement.Destroy then pcall(replacement.Destroy, replacement) end
    error(err,0)
  end
  -- Hide before swapping; Unity may dispose of the old root at the end of the frame.
  DTNEXT_OVERLAY = replacement
  local disposed = pcall(old.Destroy, old)
  if not disposed and old.root then pcall(CS.UnityEngine.Object.Destroy,old.root) end
end
local function reportOverlayReload(sources, tag)
  local ok, err=pcall(reloadOverlay,sources)
  if ok then return 'DTNEXT_UI_RELOADED_'..tag end
  return 'DTNEXT_UI_ERROR_'..tag..': '..tostring(err)
end
