-- Shared read-only discovery and UI helpers. No game Update method is replaced.
local B = { nextProbe=0, private={} }
function B.clock()
  local ok,n=pcall(function() return CS.UnityEngine.Time.realtimeSinceStartup end)
  return ok and n or os.clock()
end
function B.alive(o)
  if o==nil then return false end
  local ok,v=pcall(function() return CS.UnityEngine.Object.op_Implicit(o) end)
  if ok then return v==true end
  return pcall(function() return o.name end)
end
function B.get(o,k,default)
  local ok,v=pcall(function() return o[k] end)
  if ok and v~=nil then return v end
  return default
end
function B.number(v)
  if v==nil then return nil end
  local n=tonumber(v); if n then return n end
  local ok,value=pcall(function() return v:AsFloat() end)
  if ok then return tonumber(value) end
  return nil
end
function B.enum(v)
  if v==nil then return nil end
  local n=tonumber(v); if n then return n end
  local ok,result=pcall(function() return CS.System.Convert.ToInt32(v) end)
  return ok and tonumber(result) or nil
end
function B.array(value) return setmetatable(value or {},{__jsonArray=true}) end
function B.json(value,depth)
  depth=depth or 0; if depth>32 then error('JSON nesting limit') end
  local kind=type(value)
  if value==nil then return 'null' end
  if kind=='boolean' then return value and 'true' or 'false' end
  if kind=='number' then
    if value~=value or value==math.huge or value==-math.huge then return 'null' end
    return tostring(value)
  end
  if kind=='string' then
    return string.char(34)..value:gsub('[%z\1-\31\\"]',function(c) return string.format('\\u%04x',c:byte()) end)..string.char(34)
  end
  if kind~='table' then error('JSON supports plain data only') end
  local items,keys={},{}
  local array=(getmetatable(value) or {}).__jsonArray or #value>0
  if array then
    for i=1,#value do items[#items+1]=B.json(value[i],depth+1) end
    return '['..table.concat(items,',')..']'
  end
  for k in pairs(value) do if type(k)=='string' then keys[#keys+1]=k end end
  table.sort(keys)
  for _,k in ipairs(keys) do items[#items+1]=B.json(k,depth+1)..':'..B.json(value[k],depth+1) end
  return '{'..table.concat(items,',')..'}'
end
function B.privateAccess(t)
  if t and not B.private[t] then
    local ok=pcall(function() xlua.private_accessible(t) end)
    if ok then B.private[t]=true end
  end
end
function B.find(t)
  local ok,result=pcall(function() return CS.UnityEngine.Object.FindObjectOfType(typeof(t)) end)
  if ok and B.alive(result) then return result end
end
function B.context()
  local now=B.clock()
  if now>=B.nextProbe then
    B.nextProbe=now+.5
    local ok=pcall(function()
      local battle=CS.Torappu.Battle
      B.privateAccess(battle.BattleController); B.privateAccess(battle.Scheduler)
      B.privateAccess(battle.BattleLogger); B.privateAccess(battle.Route)
      B.privateAccess(battle.UI.UIController); B.privateAccess(battle.UI.UITopBar)
      if not B.alive(B.controller) then B.controller=B.find(battle.BattleController) end
      if not B.alive(B.ui) then B.ui=B.find(battle.UI.UIController) end
    end)
    if not ok then B.controller,B.ui=nil,nil end
  end
  if not B.alive(B.controller) then return nil,nil end
  return B.controller,B.alive(B.ui) and B.ui or nil
end
function B.each(list,limit,fn)
  if list==nil then return end
  local count=math.min(B.number(B.get(list,'Count',B.get(list,'Length',0))) or 0,limit or 256)
  for i=0,count-1 do local ok,item=pcall(function() return list[i] end); if ok and item~=nil then fn(item,i) end end
end
function B.enemies(controller,limit,fn)
  local scheduler=B.get(controller,'scheduler'); if not scheduler then return end
  local seen,count={},0
  for _,key in ipairs({'m_managedFinalEnemies','m_managedWaveEnemies'}) do
    B.each(B.get(scheduler,key),limit,function(enemy)
      local uid=B.get(enemy,'instanceUid',enemy)
      if not seen[uid] and count<limit then seen[uid]=true; count=count+1; fn(enemy) end
    end)
  end
end
function B.hook(namespace,class,method,argc,callback)
  local code,err=dtnext.trace_hook(namespace,class,method,argc,true,callback,true)
  if not code then error(err or ('无法挂接 '..class..'.'..method),0) end
  return code
end
function B.register(plugin)
  DTNEXT_PLUGINS=DTNEXT_PLUGINS or {}
  local old=DTNEXT_PLUGINS[plugin.name]
  if old and old.disable then old:disable() end
  DTNEXT_PLUGINS[plugin.name]=plugin
  if DTNEXT_MANAGER then DTNEXT_MANAGER:Apply(plugin.name) end
  return plugin
end
function B.destroy(panel)
  if panel and panel.view then
    panel.view:destroy(); panel.view=nil; panel.root,panel.text,panel.owner=nil,nil,nil
  end
  if panel and panel.root then
    pcall(function() panel.root:SetActive(false); CS.UnityEngine.Object.Destroy(panel.root) end)
    panel.root,panel.text,panel.owner=nil,nil,nil
  end
end
function B.presentTime(panel,model)
  if not DTNEXT_BATTLE_UI then return end
  local _,ui=B.context()
  panel.view=panel.view or DTNEXT_BATTLE_UI.new()
  panel.view:updateTime(ui,model)
  panel.root,panel.text,panel.owner=panel.view.root,panel.view.timeText,ui
end
-- Fixed battle clock getters are static in the PC build.
function B.time(controller)
  local kind=CS.Torappu.Battle.BattleController
  return B.number(B.get(controller,'fixedPlayTime',B.get(kind,'fixedPlayTime'))),
    B.number(B.get(controller,'fixedFrameCnt',B.get(kind,'fixedFrameCnt')))
end
DTNEXT_BATTLE=B
return B
