
-- UI is queried through native Transform/component state, never rendered pixels.
local uiFields={selector=true,path=true,name=true,text=true,exact=true,include_inactive=true,limit=true,max_nodes=true,max_depth=true,root=true}
local function options(p,extra)
  local allowed={}; for key in pairs(uiFields) do allowed[key]=true end; for key in pairs(extra or {}) do allowed[key]=true end
  fields(p,allowed)
  local selector=p.selector or {path=p.path,name=p.name,text=p.text,exact=p.exact}
  fields(selector,{path=true,name=true,text=true,exact=true,instance_id=true})
  if selector.instance_id~=nil then
    integer(selector.instance_id,-2147483648,2147483647,'instance_id')
    if not selector.path then fail('instance_id requires an exact path') end
  end
  for _,key in ipairs({'path','name','text'}) do if selector[key]~=nil then stringValue(selector[key],key,4096) end end
  bool(selector.exact,'exact',true)
  return {selector=selector,includeInactive=bool(p.include_inactive,'include_inactive',false),
    limit=integer(p.limit,1,200,'limit',100),maxNodes=integer(p.max_nodes,1,5000,'max_nodes',1500),
    maxDepth=integer(p.max_depth,0,24,'max_depth',24),root=stringValue(p.root,'root',4096,true)}
end
local function pathOf(transform)
  local parts,seen={},{}
  for _=1,64 do
    if not transform then return table.concat(parts,'/') end
    if seen[transform] then return nil end; seen[transform]=true
    local name=get(transform,'name',get(get(transform,'gameObject'),'name'))
    if type(name)~='string' then return nil end
    table.insert(parts,1,name); transform=get(transform,'parent')
  end
  return nil
end
local function uiKind(name)
  local ok,value=pcall(function()
    if name=='IPointerClickHandler' then return CS.UnityEngine.EventSystems.IPointerClickHandler end
    if name=='TMP_Text' then return CS.TMPro.TMP_Text end
    return CS.UnityEngine.UI[name]
  end)
  return ok and value or nil
end
local function component(go,kind)
  if not kind then return nil end
  local ok,value=pcall(function() return go:GetComponent(typeof(kind)) end)
  return ok and alive(value) and value or nil
end
local function textOf(go)
  for _,kind in ipairs({'Text','TMP_Text','InputField'}) do
    local value=component(go,uiKind(kind)); local text=value and get(value,'text')
    if type(text)=='string' then return text end
  end
end
local function sceneObject(go)
  local scene=get(go,'scene')
  if not scene then return false end
  local ok,valid=pcall(function() return scene:IsValid() end)
  return ok and valid==true and get(scene,'isLoaded',true)==true
end
local function matches(text,wanted,exact)
  if wanted==nil then return true end
  if type(text)~='string' then return false end
  return exact~=false and text==wanted or exact==false and text:find(wanted,1,true)~=nil
end
local function matchesObject(go,path,selector)
  return matches(path,selector.path,true) and matches(get(go,'name'),selector.name,selector.exact)
    and (selector.instance_id==nil or go:GetInstanceID()==selector.instance_id)
end
-- Resolve explicit paths from scene roots, including the persistent UI scene.
-- Unrelated Transform counts must not make a small addressed panel unwritable.
local function rootInventory(opts,shared)
  if shared.inventoryAttempted then return shared.inventory end
  shared.inventoryAttempted=true
  local U=CS.UnityEngine
  local ok,inventory=pcall(function()
    local S=U.SceneManagement.SceneManager
    local sceneCount=tonumber(S.sceneCount)
    if not sceneCount or sceneCount<0 or sceneCount>64 or sceneCount~=math.floor(sceneCount) then return nil end
    local out={roots={},seen={},scenes={}}
    local function addScene(scene)
      if not scene then return end
      local valid=scene:IsValid()
      if not valid or scene.isLoaded~=true then return end
      local key=tostring(get(scene,'handle',scene.name))
      if out.scenes[key] then return end; out.scenes[key]=true
      local roots=scene:GetRootGameObjects(); local n=tonumber(roots.Length)
      if not n or n<0 or n>5000 then fail('scene root enumeration exceeds the node budget') end
      for index=0,n-1 do
        local go=roots[index]; local transform=get(go,'transform')
        if alive(go) and alive(transform) and not out.seen[transform] then
          out.seen[transform]=true; out.roots[#out.roots+1]=transform
          if #out.roots>5000 then fail('scene root enumeration exceeds the node budget') end
        end
      end
    end
    for index=0,sceneCount-1 do addScene(S.GetSceneAt(index)) end
    local overlay=DTNEXT_OVERLAY
    if overlay and alive(overlay.root) then addScene(get(overlay.root,'scene')) end
    -- Canvas discovery is bounded and only needed once for this command/batch.
    -- It finds DontDestroyOnLoad without enumerating every game Transform.
    local canvases
    if opts.includeInactive then canvases=U.Resources.FindObjectsOfTypeAll(typeof(U.Canvas))
    else canvases=U.Object.FindObjectsOfType(typeof(U.Canvas)) end
    local n=tonumber(canvases.Length)
    if not n or n<0 or n>256 then return nil end
    for index=0,n-1 do addScene(get(get(canvases[index],'gameObject'),'scene')) end
    return out
  end)
  if ok then shared.inventory=inventory end
  return shared.inventory
end
local function scopedScan(opts,onlyText,shared,inventory)
  shared.seen=shared.seen or {}; shared.scanned=shared.scanned or 0
  local result={nodes={},scanned=0,truncated=false,depthTruncated=false,scope='scene-roots'}
  local function visit(transform)
    if shared.seen[transform] then return true end
    if shared.scanned>=opts.maxNodes then shared.truncated=true; return false end
    shared.seen[transform]=true; shared.scanned=shared.scanned+1; return true
  end
  local function eachChild(transform,fn)
    local count=tonumber(get(transform,'childCount'))
    if not count or count<0 or count~=math.floor(count) then fail('native Transform children are unavailable') end
    for index=0,count-1 do
      local child=safeCall('read UI child',function() return transform:GetChild(index) end)
      if alive(child) and not visit(child) then break end
      if alive(child) then fn(child) end
    end
  end
  local function resolve(path)
    path=path:gsub('^/+',''):gsub('/+$','')
    if path=='' or path:find('//',1,true) then fail('path must contain exact hierarchy segments') end
    local segments={}; for part in path:gmatch('[^/]+') do segments[#segments+1]=part end
    if #segments>64 then fail('path depth exceeds 64') end
    local parents={}
    for _,root in ipairs(inventory.roots) do
      if not visit(root) then break end
      if get(root,'name')==segments[1] then parents[#parents+1]=root end
    end
    for index=2,#segments do
      local children={}
      for _,parent in ipairs(parents) do
        eachChild(parent,function(child) if get(child,'name')==segments[index] then children[#children+1]=child end end)
      end
      parents=children
      if #parents==0 or shared.truncated then break end
    end
    return parents
  end
  local selector=opts.selector
  local rootPath=opts.root and opts.root:gsub('^/+',''):gsub('/+$','')
  local function emit(transform,depth)
    local go=get(transform,'gameObject')
    if not alive(go) then return end
    local active=get(go,'activeInHierarchy')==true
    if not opts.includeInactive and not active then return end
    local path=pathOf(transform)
    if not path or rootPath and path~=rootPath and path:sub(1,#rootPath+1)~=rootPath..'/' then return end
    local text
    if selector.text~=nil or onlyText then text=textOf(go) end
    if matchesObject(go,path,selector)
      and matches(text,selector.text,selector.exact) and (not onlyText or type(text)=='string' and text~='') then
      result.nodes[#result.nodes+1]={go=go,transform=transform,path=path,text=text,depth=depth,active=active}
    end
  end
  if selector.path~=nil then
    local path=selector.path:gsub('^/+',''):gsub('/+$','')
    for _,transform in ipairs(resolve(path)) do emit(transform,0) end
  else
    local roots=resolve(rootPath)
    local pending={}
    for index=#roots,1,-1 do pending[#pending+1]={transform=roots[index],depth=0} end
    while #pending>0 and not shared.truncated do
      local item=table.remove(pending)
      if visit(item.transform) then
        emit(item.transform,item.depth)
        if item.depth<opts.maxDepth then
          local children={}; eachChild(item.transform,function(child) children[#children+1]=child end)
          for index=#children,1,-1 do pending[#pending+1]={transform=children[index],depth=item.depth+1} end
        elseif tonumber(get(item.transform,'childCount',0))>0 then
          result.depthTruncated=true; result.truncated=true
        end
      end
    end
  end
  result.scanned=shared.scanned; result.truncated=result.truncated or shared.truncated==true
  return result
end
local function scan(opts,onlyText,shared)
  shared=shared or {}
  if opts.root~=nil or opts.selector.path~=nil then
    local inventory=rootInventory(opts,shared)
    if inventory then return scopedScan(opts,onlyText,shared,inventory) end
  end
  local U=CS.UnityEngine
  local all=safeCall('enumerate UI',function()
    if opts.includeInactive then return U.Resources.FindObjectsOfTypeAll(typeof(U.Transform)) end
    return U.Object.FindObjectsOfType(typeof(U.Transform))
  end)
  local length=tonumber(get(all,'Length'))
  if not length or length<0 or length~=math.floor(length) then fail('UI enumeration did not return a native array') end
  local result={nodes={},scanned=0,truncated=length>opts.maxNodes,depthTruncated=false}
  local root=opts.root and opts.root:gsub('^/+',''):gsub('/+$','')
  for index=0,math.min(length,opts.maxNodes)-1 do
    result.scanned=result.scanned+1
    local transform=get(all,index); local go=transform and get(transform,'gameObject')
    if alive(transform) and alive(go) and (not opts.includeInactive or sceneObject(go)) then
      local active=get(go,'activeInHierarchy')==true
      if opts.includeInactive or active then
        local path=pathOf(transform)
        local inRoot=path and (not root or path==root or path:sub(1,#root+1)==root..'/')
        if inRoot then
          local relative=root and path:sub(#root+1):gsub('^/','') or path
          local _,depth=relative:gsub('/',''); if root and relative~='' then depth=depth+1 end
          if depth>opts.maxDepth then result.depthTruncated=true; result.truncated=true
          else
            local selector=opts.selector; local text
            if selector.text~=nil or onlyText then text=textOf(go) end
            if matchesObject(go,path,selector)
              and matches(text,selector.text,selector.exact) and (not onlyText or type(text)=='string' and text~='') then
              result.nodes[#result.nodes+1]={go=go,transform=transform,path=path,text=text,depth=depth,active=active}
            end
          end
        end
      end
    end
  end
  return result
end
local function centerHit(node,expectedReceiver)
  if not node.active then return {hittable=false,reason='inactive'} end
  local u=CS.UnityEngine
  local events=u.EventSystems
  local system=events.EventSystem.current
  if not alive(system) or not system.isActiveAndEnabled then return {reason='no_event_system'} end
  local rect=node.go:GetComponent(typeof(u.RectTransform))
  if not alive(rect) then return {reason='no_rect_transform'} end
  local raycaster=rect:GetComponentInParent(typeof(u.UI.GraphicRaycaster))
  if not alive(raycaster) then return {reason='no_graphic_raycaster'} end
  local center=rect.rect.center
  local world=rect:TransformPoint(u.Vector3(center.x,center.y,0))
  local pos=u.RectTransformUtility.WorldToScreenPoint(raycaster.eventCamera,world)
  if pos.x<0 or pos.x>=u.Screen.width or pos.y<0 or pos.y>=u.Screen.height then
    return {hittable=false,reason='off_screen'}
  end
  local pointer=events.PointerEventData(system)
  pointer.position=pos
  local hits=CS.System.Collections.Generic.List(events.RaycastResult)()
  system:RaycastAll(pointer,hits)
  local top=hits.Count>0 and hits[0].gameObject or nil
  if not alive(top) then return {hittable=false,reason='no_hit'} end
  local clickType=typeof(events.IPointerClickHandler)
  local receiver=top:GetComponentInParent(clickType)
  local expected=expectedReceiver or node.go:GetComponentInParent(clickType)
  local result={path=pathOf(top.transform)}
  if alive(receiver) then
    result.receiver=pathOf(receiver.transform)
    result.receiverId=receiver.gameObject:GetInstanceID()
  end
  if alive(expected) then
    result.hittable=result.receiverId==expected.gameObject:GetInstanceID()
  else
    result.hittable=top.transform:IsChildOf(rect)
  end
  if not result.hittable then result.reason='occluded' end
  return result,pointer
end
local function describe(node,hitTest)
  local result={path=node.path,instanceId=node.go:GetInstanceID(),name=get(node.go,'name'),activeInHierarchy=node.active,activeSelf=get(node.go,'activeSelf'),depth=node.depth}
  local text=node.text or textOf(node.go)
  if text then result.text=text:sub(1,4096); if #text>4096 then result.textTruncated=true end end
  for _,kind in ipairs({'Button','Toggle','InputField','ScrollRect','Slider','Text','TMP_Text'}) do
    local item=component(node.go,uiKind(kind))
    if item then
      result.type=result.type or kind
      if get(item,'interactable')~=nil then result.interactable=get(item,'interactable')==true end
      if kind=='InputField' then result.value=get(item,'text')
      elseif kind=='Toggle' then result.value=get(item,'isOn')
      elseif kind=='Slider' then result.value=get(item,'value')
      elseif kind=='ScrollRect' then result.vertical=get(item,'verticalNormalizedPosition'); result.horizontal=get(item,'horizontalNormalizedPosition') end
    end
  end
  result.type=result.type or 'Transform'
  if hitTest then result.hit=safeCall('UI center hit test',centerHit,node) end
  return result
end
local function scanResult(p,onlyText,key)
  local opts=options(p,{hit_test=true}); local hitTest=bool(p.hit_test,'hit_test',false)
  local found=scan(opts,onlyText); local rows=array()
  for index=1,math.min(#found.nodes,opts.limit) do rows[#rows+1]=describe(found.nodes[index],hitTest) end
  local out={count=#found.nodes,scanned=found.scanned,truncated=found.truncated or #found.nodes>opts.limit,depthTruncated=found.depthTruncated}
  out[key]=rows; return out
end
handlers.ui_find=function(p) return scanResult(p,false,'matches') end
handlers.ui_find_text=function(p)
  local selector=p.selector or p
  if selector.text==nil then fail('text selector is required') end
  return scanResult(p,true,'matches')
end
handlers.ui_texts=function(p) return scanResult(p,true,'items') end
handlers.ui_tree=function(p) return scanResult(p,false,'items') end
local function uniqueNode(p,extra)
  local opts=options(p,extra); local selector=opts.selector
  if selector.path==nil and selector.name==nil and selector.text==nil then fail('an explicit UI selector is required') end
  local found=scan(opts,false)
  if found.truncated then fail('UI scan was truncated; narrow root or increase bounded scan budget before writing') end
  if #found.nodes~=1 then fail('UI selector must match exactly one object; matched '..#found.nodes) end
  local node=found.nodes[1]; if not node.active then fail('UI target is inactive') end
  return node
end
local function target(p,extra,kinds)
  local node=uniqueNode(p,extra)
  local go=node.go
  local overlay=DTNEXT_OVERLAY
  if overlay and ((overlay.visible and (overlay.selected=='task-queue' or overlay.selected=='local-panels'))
    or (overlay.inline and overlay.inline.view and overlay.inline.view['task-recruit'])) then
    fail('请由玩家本人在工具箱核对，自动化不能操作授权与任务确认页')
  end
  for _=1,25 do
    for _,kind in ipairs(kinds) do
      local item=component(go,uiKind(kind))
      if item then
        if get(item,'enabled',true)==false or get(item,'interactable',true)==false then fail('UI target is not interactable') end
        local ok,value=pcall(function() return item:IsInteractable() end)
        if ok and value==false then fail('UI target is blocked by its parent group') end
        return item,kind,go,node
      end
    end
    local parent=get(get(go,'transform'),'parent'); go=parent and get(parent,'gameObject')
    if not go then break end
  end
  fail('UI target has no supported native control')
end
handlers.ui_click=function(p)
  local hitTest=bool(p.hit_test,'hit_test',false)
  if p.hit_from~=nil and (not hitTest or type(p.hit_from)~='table') then
    fail('hit_from requires a selector and hit_test=true')
  end
  local kinds={'Button','Toggle'}
  if hitTest then kinds[3]='IPointerClickHandler' end
  local item,kind,go,node=target(p,{hit_test=true,hit_from=true},kinds)
  local pointer
  if hitTest then
    local point=p.hit_from and uniqueNode({selector=p.hit_from,root=p.root,max_nodes=p.max_nodes,max_depth=p.max_depth}) or node
    local hit
    hit,pointer=safeCall('UI center hit test',centerHit,point,item)
    if not hit.hittable or hit.receiverId~=go:GetInstanceID() then
      fail('UI center click rejected: '..(hit.reason or 'different_receiver')..' '..(hit.receiver or hit.path or ''))
    end
  end
  local result={clicked=true,type=kind,path=pathOf(go.transform),selectedPath=node.path}
  safeCall('native UI click',function()
    if kind=='Button' then item.onClick:Invoke()
    elseif kind=='Toggle' then item.isOn=not item.isOn
    else item:OnPointerClick(pointer) end
  end)
  if kind=='Toggle' then result.value=get(item,'isOn') end
  return result
end
handlers.ui_set_text=function(p)
  stringValue(p.value,'value',65536,true); if p.value==nil then fail('value is required') end
  bool(p.submit,'submit',false)
  local item,_,go=target(p,{value=true,submit=true},{'InputField'})
  if get(item,'readOnly',false) then fail('input field is read-only') end
  safeCall('set native UI text',function()
    item.text=p.value
    if p.submit then item.onEndEdit:Invoke(item.text); item:DeactivateInputField() end
  end)
  return {changed=true,path=pathOf(go.transform),value=get(item,'text'),submitted=p.submit==true}
end
handlers.ui_scroll=function(p)
  local function position(value,label)
    if value~=nil and (type(value)~='number' or value~=value or value<0 or value>1) then fail(label..' must be in 0..1') end
  end
  position(p.vertical,'vertical'); position(p.horizontal,'horizontal')
  if p.vertical==nil and p.horizontal==nil then fail('vertical or horizontal is required') end
  local item,_,go=target(p,{vertical=true,horizontal=true},{'ScrollRect'})
  if p.vertical~=nil and get(item,'vertical')==false then fail('vertical scrolling is disabled') end
  if p.horizontal~=nil and get(item,'horizontal')==false then fail('horizontal scrolling is disabled') end
  safeCall('scroll native UI',function()
    item:StopMovement()
    if p.vertical~=nil then item.verticalNormalizedPosition=p.vertical end
    if p.horizontal~=nil then item.horizontalNormalizedPosition=p.horizontal end
  end)
  return {scrolled=true,path=pathOf(go.transform),vertical=get(item,'verticalNormalizedPosition'),horizontal=get(item,'horizontalNormalizedPosition')}
end
handlers.ui_check=function(p)
  fields(p,{items=true,max_nodes=true,max_depth=true,root=true})
  if type(p.items)~='table' or #p.items<1 or #p.items>50 then fail('items must contain 1..50 checks') end
  local count=0; for key in pairs(p.items) do count=count+1; if type(key)~='number' or key~=math.floor(key) or key<1 or key>#p.items then fail('items must be a dense array') end end
  if count~=#p.items then fail('items must be a dense array') end
  local out={pass=true,items=array()}
  -- One bounded scene enumeration serves the whole batch.
  local opts=options({include_inactive=true,max_nodes=p.max_nodes,max_depth=p.max_depth,root=p.root})
  local shared={}; local allPaths=true
  for _,check in ipairs(p.items) do
    if type(check)~='table' or type(check.selector)~='table' or type(check.selector.path)~='string' then allPaths=false end
  end
  local pathBased=allPaths and rootInventory(opts,shared)~=nil
  local found=not pathBased and scan(opts,false,shared) or nil
  out.scanned=found and found.scanned or 0; out.truncated=found and found.truncated or false
  for _,check in ipairs(p.items) do
    fields(check,{selector=true,exists=true,active=true,text=true,text_contains=true,interactable=true,hittable=true,value=true})
    if type(check.selector)~='table' then fail('each check requires a selector') end
    local selector=options({selector=check.selector}).selector
    if selector.path==nil and selector.name==nil and selector.text==nil then fail('each check requires an explicit selector') end
    bool(check.exists,'exists'); bool(check.active,'active'); bool(check.interactable,'interactable'); bool(check.hittable,'hittable')
    stringValue(check.text,'text',4096,true); stringValue(check.text_contains,'text_contains',4096,true)
    local nodes={}; local truncated=found and found.truncated
    if pathBased then
      local query=options({selector=selector,include_inactive=true,max_nodes=p.max_nodes,max_depth=p.max_depth,root=p.root})
      local result=scan(query,false,shared); nodes=result.nodes; truncated=result.truncated
      out.scanned=result.scanned; out.truncated=out.truncated or truncated
    else
      for _,node in ipairs(found.nodes) do
        local text=(selector.text~=nil) and (node.text or textOf(node.go)) or nil
        if matchesObject(node.go,node.path,selector) and matches(text,selector.text,selector.exact) then nodes[#nodes+1]=node end
      end
    end
    local row={pass=true,count=#nodes,selector=selector}
    local function reject(reason) row.pass=false; row.reason=reason end
    if truncated then reject('scan_truncated')
    elseif #nodes>1 then reject('ambiguous_selector')
    elseif #nodes==0 then
      if check.exists~=false then reject('not_found') end
      if check.active~=nil or check.text~=nil or check.text_contains~=nil or check.interactable~=nil or check.hittable~=nil or check.value~=nil then reject('not_found') end
    elseif check.exists==false then reject('still_exists')
    else
      row.actual=describe(nodes[1],check.hittable~=nil)
      if check.active~=nil and row.actual.activeInHierarchy~=check.active then reject('active_mismatch')
      elseif check.text~=nil and row.actual.text~=check.text then reject('text_mismatch')
      elseif check.text_contains~=nil and (type(row.actual.text)~='string' or not row.actual.text:find(check.text_contains,1,true)) then reject('text_mismatch')
      elseif check.interactable~=nil and row.actual.interactable~=check.interactable then reject('interactable_mismatch')
      elseif check.hittable~=nil and row.actual.hit.hittable~=check.hittable then reject(row.actual.hit.reason or 'hittable_mismatch')
      elseif check.value~=nil and row.actual.value~=check.value then reject('value_mismatch') end
    end
    if not row.pass then out.pass=false end
    out.items[#out.items+1]=row
  end
  if out.truncated then
    out.pass=false
    for _,row in ipairs(out.items) do if row.pass then row.pass=false; row.reason='scan_truncated' end end
  end
  return out
end
