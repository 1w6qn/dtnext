handlers.plugin_list=function(p)
  fields(p,{})
  local mgr=manager(); local result=snapshot(); result.runtime=array()
  for _,name in ipairs(mgr:Ids()) do
    local item=mgr:Instance(name)
    local row=mgr:RuntimeState(name)
    row.enabled,row.config=row.running,mgr:Get(name)
    row.hasView,row.hasAction=type(item.view)=='function',type(item.action)=='function'
    result.runtime[#result.runtime+1]=row
  end
  result.hotkeySettings=mgr.hotkeySettings; result.uiSettings=mgr.uiSettings
  return result
end
handlers.plugin_set_enabled=function(p)
  fields(p,{id=true,enabled=true}); stringValue(p.id,'id',128); bool(p.enabled,'enabled')
  if p.enabled==nil then fail('enabled is required') end
  local mgr=manager(); local ok,reason=safeCall('set enabled',mgr.SetEnabled,mgr,p.id,p.enabled)
  if not ok then fail(reason or mgr.message or 'configuration was not saved') end
  return {id=p.id,config=mgr:Get(p.id),message=mgr.message}
end
handlers.plugin_set_option=function(p)
  fields(p,{id=true,key=true,value=true}); stringValue(p.id,'id',128); stringValue(p.key,'key',128)
  local kind=type(p.value)
  if kind~='boolean' and kind~='number' and kind~='string' then fail('value must be a scalar configuration value') end
  local mgr=manager(); local ok,reason=safeCall('set option',mgr.SetOption,mgr,p.id,p.key,p.value)
  if not ok then fail(reason or mgr.message or 'configuration was not saved') end
  return {id=p.id,key=p.key,config=mgr:Get(p.id),message=mgr.message}
end
handlers.plugin_reset=function(p)
  fields(p,{id=true}); stringValue(p.id,'id',128)
  local mgr=manager(); local ok,reason=safeCall('reset configuration',mgr.Reset,mgr,p.id)
  if not ok then fail(reason or mgr.message or 'configuration was not saved') end
  return {id=p.id,config=mgr:Get(p.id),message=mgr.message}
end
handlers.plugin_action=function(p)
  fields(p,{id=true,key=true,payload=true}); stringValue(p.id,'id',128); stringValue(p.key,'key',128)
  if not manager():HasAction(p.id,p.key) then fail('unsupported plugin action') end
  return managedAction(p.key,p.payload,p.id)
end
handlers.hotkey_list=function(p)
  fields(p,{})
  local mgr=manager(); return {bindings=mgr:Get('hotkeys'),settings=mgr.hotkeySettings}
end
handlers.hotkey_set=function(p)
  fields(p,{key=true,binding=true}); stringValue(p.key,'key',128); stringValue(p.binding,'binding',64)
  return handlers.plugin_set_option({id='hotkeys',key=p.key,value=p.binding})
end
handlers.hotkey_reset=function(p)
  fields(p,{key=true})
  if p.key==nil then return handlers.plugin_reset({id='hotkeys'}) end
  stringValue(p.key,'key',128)
  for _,setting in ipairs(manager().hotkeySettings or {}) do
    if setting.key==p.key then return handlers.hotkey_set({key=p.key,binding=setting.default}) end
  end
  fail('unknown hotkey action')
end
handlers.overlay_state=function(p)
  fields(p,{})
  local overlay=DTNEXT_OVERLAY
  return {available=overlay~=nil,visible=overlay and overlay.visible==true or false,
    built=overlay and (alive(overlay.root) or (overlay.inline~=nil and alive(overlay.font))) or false,page=overlay and overlay.selected,
    importOpen=overlay and overlay.importOpen==true or false,error=overlay and overlay.error,
    hud=overlay and overlay.inline and overlay.inline:status() or nil}
end
handlers.overlay_set=function(p)
  fields(p,{visible=true,page=true}); bool(p.visible,'visible')
  local overlay=DTNEXT_OVERLAY
  if not overlay or type(overlay.SetVisible)~='function' then fail('overlay is not available') end
  if p.page~=nil then
    stringValue(p.page,'page',128)
    local allowed=p.page=='ui' or p.page=='logs' or p.page=='home'
      or (p.page=='hotkeys' and not overlay.touchEnabled)
      or (overlay.IsQuickPage and overlay:IsQuickPage(p.page))
    for _,entry in ipairs(manager().catalog or {}) do if entry.id==p.page then allowed=true end end
    if not allowed then fail('unknown overlay page') end
  end
  -- Validate first, then let an explicit page override the open-on-home preference.
  if p.visible~=nil then
    local accepted=safeCall('set overlay visibility',overlay.SetVisible,overlay,p.visible)
    if p.visible and accepted==false then fail('Open the game home or settings page first') end
  end
  if overlay.inline and p.page and not overlay.visible and (overlay.inline.waitSettings or overlay.inline.settingsOpen) then
    overlay.inline.requestedPage=p.page
  end
  if p.page~=nil and overlay.selected~=p.page then
    safeCall('select overlay page',overlay.Select,overlay,p.page)
  end
  return handlers.overlay_state({})
end
