-- Shared read-only discovery and UI helpers. No game Update method is replaced.
local B = { nextProbe=0, private={}, panels={} }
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
function B.presentTime(panel,model,input,actions)
  if not DTNEXT_BATTLE_UI then
    B.show(panel,model.options.showTime and string.format('战斗 %s',model.time and string.format('%.3f s',model.time) or '—') or nil)
    return
  end
  local _,ui=B.context()
  panel.view=panel.view or DTNEXT_BATTLE_UI.new('time')
  panel.view:updateTime(ui,model,input,actions)
  panel.root,panel.text,panel.owner=panel.view.root,panel.view.timeText,ui
end
function B.presentInspector(panel,model,fallback)
  if not DTNEXT_BATTLE_UI then B.show(panel,fallback); return end
  local _,ui=B.context()
  panel.view=panel.view or DTNEXT_BATTLE_UI.new('card')
  panel.view:updateCard(ui,model)
  panel.root,panel.text,panel.owner=panel.view.root,panel.view.nameText,ui
end
function B.panel(id,x,y,w,h) return {id=id,x=x,y=y,w=w,h=h,nextBuild=0} end
function B.enemyCardLayout(placement,width,height)
  local right=placement~='left-top' and placement~='left-middle'
  local middle=placement=='right-middle' or placement=='left-middle'
  local scale=math.min(1,math.max(1,width-48)/430,math.max(1,height-(middle and 48 or 182))/310)
  return right and 1 or 0,middle and .5 or 1,right and -24 or 24,middle and 0 or -158,scale
end
function B.placeEnemyCard(root,placement)
  local r=root.transform
  local parent=B.get(r.parent,'rect')
  local x,y,dx,dy,scale=B.enemyCardLayout(placement,B.get(parent,'width',1024),B.get(parent,'height',576))
  local U=CS.UnityEngine
  local a=r.anchorMin
  if a.x~=x or a.y~=y then
    local position=U.Vector2(x,y)
    r.anchorMin=position;r.anchorMax=position;r.pivot=position
  end
  local d=r.anchoredPosition
  if d.x~=dx or d.y~=dy then r.anchoredPosition=U.Vector2(dx,dy) end
  if math.abs(r.localScale.x-scale)>.0001 then r.localScale=U.Vector3(scale,scale,1) end
end
function B.show(panel,value)
  local _,ui=B.context()
  if panel.owner and panel.owner~=ui then B.destroy(panel) end
  if not ui or (DTNEXT_OVERLAY and DTNEXT_OVERLAY.visible) then value=nil end
  if value==nil then
    if B.alive(panel.root) then panel.root:SetActive(false) end
    return
  end
  if not B.alive(panel.root) or not B.alive(panel.text) then
    if B.clock()<panel.nextBuild then return end
    panel.nextBuild=B.clock()+1; B.destroy(panel)
    local U=CS.UnityEngine
    local top=B.get(ui,'_topBar')
    local status=B.get(top,'m_currentBasicStatus')
    local native=B.get(status,'killCntText') or B.get(status,'monsterInfoText')
    local font=B.get(native,'font',DTNEXT_OVERLAY and DTNEXT_OVERLAY.font)
    if not B.alive(font) then
      local fonts=U.Resources.FindObjectsOfTypeAll(typeof(U.Font))
      if fonts==nil or fonts.Length==0 then return end
      font=fonts[0]
    end
    local parent=panel.id=='BattleTime' and B.get(ui,'_groupTopBar') or B.get(ui,'_groupStatic')
    if not B.alive(parent) then return end
    local root=U.GameObject('DTNext-'..panel.id); panel.root=root; panel.owner=ui
    root.layer=parent.gameObject.layer
    local rect=root:AddComponent(typeof(U.RectTransform)); rect:SetParent(parent,false)
    local anchor=panel.id=='BattleTime' and U.Vector2(.5,1) or U.Vector2(0,1)
    rect.anchorMin=anchor; rect.anchorMax=anchor; rect.pivot=anchor
    rect.anchoredPosition=U.Vector2(panel.x,panel.y); rect.sizeDelta=U.Vector2(panel.w,panel.h)
    rect.localScale=U.Vector3.one; rect.localRotation=U.Quaternion.identity
    local t=root:AddComponent(typeof(U.UI.Text)); panel.text=t; t.font=font; t.fontSize=panel.id=='BattleTime' and 18 or 16; t.color=U.Color(1,1,1,1)
    t.resizeTextForBestFit=false
    t.supportRichText=false; t.raycastTarget=false; t.alignment=U.TextAnchor.UpperLeft
    t.horizontalOverflow=U.HorizontalWrapMode.Wrap; t.verticalOverflow=U.VerticalWrapMode.Truncate
    local shadow=root:AddComponent(typeof(U.UI.Shadow)); shadow.effectColor=U.Color(0,0,0,.9); shadow.effectDistance=U.Vector2(1,-1)
  end
  if panel.placement then B.placeEnemyCard(panel.root,panel.placement) end
  if not panel.root.activeSelf then panel.root:SetActive(true) end
  value=tostring(value); if panel.text.text~=value then panel.text.text=value end
end
-- Fixed battle clock getters are static in the PC build.
function B.time(controller)
  local kind=CS.Torappu.Battle.BattleController
  return B.number(B.get(controller,'fixedPlayTime',B.get(kind,'fixedPlayTime'))),
    B.number(B.get(controller,'fixedFrameCnt',B.get(kind,'fixedFrameCnt')))
end
DTNEXT_BATTLE=B
return B
