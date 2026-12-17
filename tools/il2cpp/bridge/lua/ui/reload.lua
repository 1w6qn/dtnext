-- Prepare the replacement against the live generation before switching the public overlay.
local function reloadOverlay(sources)
  local runtime=assert(DTNEXT_RUNTIME)
  local old = runtime.DTNEXT_OVERLAY
  assert(old and old.inline, 'Update the bridge before reloading the inline HUD')
  assert(not old.visible and not old.root and not old.inline.lease and not old.inline.waitSettings and not old.inline.settingsOpen,
    'Return to the game settings before reloading')
  assert(not old.importOpen and not old.battleEdit and not old.capture and not old.drag
    and old.touchFinger==nil and not old.inline.layout.press,
    'Finish the current overlay interaction before reloading')
  local env = setmetatable({DTNEXT_UI_RELOAD_PREPARE=true}, {__index=runtime})
  local compiled = {}
  for i, source in ipairs(sources) do
    compiled[i] = assert(load(source[2], '@reload:'..source[1], 't', env))
  end
  local replacement
  local ok, err = pcall(function()
    for i, run in ipairs(compiled) do
      if i == #compiled then replacement = run() else run() end
    end
    assert(type(replacement)=='table' and replacement~=old and replacement.inline and replacement.inline.layout
      and replacement.font and type(replacement.Pulse)=='function' and type(replacement.Destroy)=='function',
      'Invalid HUD replacement')
    replacement.inline.enabled=old.inline.enabled
    replacement.lines = {}; for i,line in ipairs(old.lines or {}) do replacement.lines[i]=line end
    replacement.fed = old.fed or 0
    replacement.windowSession = old.windowSession or {}
    replacement.runLog = {}; for i,row in ipairs(old.runLog or {}) do replacement.runLog[i]=row end
    replacement.categorySelection = {}
    for category,page in pairs(old.categorySelection or {}) do
      replacement.categorySelection[category]=page
    end
    replacement:Select(old.selected or 'home')
    -- No native widgets are mounted until the new HUD owns the next pulse.
    assert(not replacement.root and not replacement.visible,'HUD created an independent surface')
    old:Destroy()
  end)
  if not ok then
    if type(replacement)=='table' and replacement~=old and replacement.Destroy then pcall(replacement.Destroy, replacement) end
    error(err,0)
  end
  runtime.DTNEXT_OVERLAY = replacement
  runtime.publish()
end
local function reportOverlayReload(sources, tag)
  local ok, err=pcall(reloadOverlay,sources)
  if ok then return 'DTNEXT_UI_RELOADED_'..tag end
  return 'DTNEXT_UI_ERROR_'..tag..': '..tostring(err)
end
