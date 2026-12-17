local M={}
local roots={'AIRLBridge','AIRLDriver','AIRLBattleLoader','AIRLFakerManager','FakeNetMessageOpt'}
local tString='System.String'
local bridgeMethods={
  {'RestartGame','System.Void',{tString,tString,tString,tString,'System.Int32'}},
  {'ManualFrameTick','System.Void',{'System.Object'}},
  {'GetGameFixFrameCount','System.UInt32',{}},
  {'GetGameDataSample','System.Object',{}},
  {'GetLog',tString,{}},
}
local slots={'Start','RestartGame','ManualFrameTick','ManualFrameTickImp','GetGameDataSample','OnGameOver'}
local function method_matches(method,spec)
  if method.Name~=spec[1] or method.ReturnType.FullName~=spec[2] then return false end
  local p=method:GetParameters()
  if p.Length~=#spec[3] then return false end
  for i,name in ipairs(spec[3]) do
    if p[i-1].ParameterType.FullName~=name then return false end
  end
  return true
end
local function scene_reader()
  local direct=pcall(function() return CS.UnityEngine.Application.CanStreamedLevelBeLoaded('splash') end)
  if direct then return CS.UnityEngine.Application.CanStreamedLevelBeLoaded end
  local ok,reader=pcall(function()
    local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),24)
    local methods=typeof(CS.UnityEngine.Application):GetMethods(flags)
    for i=0,methods.Length-1 do
      local method=methods[i]
      if method_matches(method,{'CanStreamedLevelBeLoaded','System.Boolean',{tString}}) then
        return function(name)
          local args=CS.System.Array.CreateInstance(typeof(CS.System.Object),1)
          args:SetValue(name,0)
          return method:Invoke(nil,flags,nil,args,nil)
        end
      end
    end
  end)
  return ok and reader or nil
end
local function scene(reader,name)
  if not reader then return 'unknown (API unavailable)' end
  local ok,found=pcall(reader,name)
  if not ok or type(found)~='boolean' then return 'unknown (API unavailable)' end
  return found and 'loadable by Unity' or 'not loadable by Unity'
end
local operationFields={
  actionType='System.Int32', uniqueId='System.UInt32', charId=tString,
  direction='Torappu.SharedConsts+Direction', row='System.Int32', col='System.Int32',
}
function M.run()
  local lines={}
  local function add(line) lines[#lines+1]=line end
  local versionOk,version=pcall(function() return CS.UnityEngine.Application.version end)
  if not versionOk or type(version)~='string' or not version:match('^[%w%.%-_]+$') or #version>40 then version='unknown' end
  add('Build: '..version..'; one-shot read-only probe')
  local reader=scene_reader()
  local control=scene(reader,'splash')
  local load=scene(reader,'airl_battle_loader')
  local battle=scene(reader,'airl_battle_scene')
  local bridgeOk,bridge=pcall(function() return typeof(CS.Torappu.AIRL.AIRLBridge) end)
  local types={}
  local missing={}
  if bridgeOk and bridge then
    local assembly=bridge.Assembly
    for _,name in ipairs(roots) do
      types[name]=assembly:GetType('Torappu.AIRL.'..name)
      if not types[name] then missing[#missing+1]=name end
    end
    add('Core types: '..(#roots-#missing)..'/'..#roots..(#missing>0 and ('; missing '..table.concat(missing,', ')) or ''))
  else
    bridge=nil
    add('Core types: AIRLBridge unavailable')
  end
  if bridge then
    local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),62)
    local methods=bridge:GetMethods(flags)
    local absent={}
    for _,spec in ipairs(bridgeMethods) do
      local found=false
      for i=0,methods.Length-1 do
        if method_matches(methods[i],spec) then found=true; break end
      end
      if not found then absent[#absent+1]=spec[1] end
    end
    add('Bridge signatures: '..(#bridgeMethods-#absent)..'/'..#bridgeMethods..
      (#absent>0 and ('; missing '..table.concat(absent,', ')) or ''))
    local state={}
    for _,name in ipairs(slots) do
      local field=bridge:GetField('__Hotfix0_'..name,flags)
      local label='missing'
      if field then
        local ok,value=pcall(function() return field:GetValue(nil) end)
        label=(not ok and 'unknown') or (value~=nil and 'bound' or 'unbound')
      end
      state[#state+1]=name..'='..label
    end
    add('Hotfix: '..table.concat(state,', ',1,3))
    add('Hotfix: '..table.concat(state,', ',4,6))
    local operation=types.FakeNetMessageOpt
    local matched=0
    for name,want in pairs(operationFields) do
      local field=operation and operation:GetField(name,flags)
      if field and field.FieldType.FullName==want then matched=matched+1 end
    end
    add('FakeNetMessageOpt field types: '..matched..'/6')
  end
  add('Scene control (splash): '..control)
  add('airl_battle_loader: '..load)
  add('airl_battle_scene: '..battle)
  if load=='not loadable by Unity' or battle=='not loadable by Unity' then
    add('AIRL launch not verified; at least one required Unity scene is unavailable.')
  else
    add('AIRL launch not verified; no battle or hotfix code was invoked.')
  end
  return lines
end
return M
