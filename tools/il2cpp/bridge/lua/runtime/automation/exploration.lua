local function recruitSlotCounts(recruit)
  local normal=recruit and get(recruit,'normal')
  local total,locked,idle,busy,ready=0,0,0,0,0
  dictPairs(normal and get(normal,'slots'),16,function(_,slot)
    total=total+1
    local state=enumNumber(get(slot,'state'))
    if state==0 then locked=locked+1
    elseif state==1 then idle=idle+1
    elseif state==2 then busy=busy+1
    elseif state==3 then ready=ready+1 end
  end)
  return total,locked,idle,busy,ready
end
local function countDict(value,limit)
  local count=0
  dictPairs(value,limit or 64,function() count=count+1 end)
  return count
end
local BLACKSTREAM_BITS={battleNormal=1,battleElite=2,battleBoss=4,shop=8,rest=16,incident=32,
  treasure=64,entertainment=128,unknown=256,wish=512,sacrifice=1024,expedition=2048,battleShop=4096,
  portal=8192,mission=16384,story=32768,storyHidden=65536,alchemy=131072,duel=262144,stashedRecruit=524288,
  specialZone=1048576,scrapShop=2097152,door=4194304,final=8388608,evacuate=16777216,employ=33554432,
  light=67108864,battleSavage=134217728,empty=268435456}
local function bit(value,flag) return value>=flag and math.floor(value/flag)%2==1 end
local function blackstreamType(value)
  if bit(value,BLACKSTREAM_BITS.empty) then return '起点','S' end
  if bit(value,BLACKSTREAM_BITS.final) or bit(value,BLACKSTREAM_BITS.battleBoss) then return '终点/首领','F' end
  if bit(value,BLACKSTREAM_BITS.battleSavage) then return '野蛮作战','Q' end
  if bit(value,BLACKSTREAM_BITS.battleElite) then return '紧急作战','E' end
  if bit(value,BLACKSTREAM_BITS.battleNormal) then return '作战','B' end
  if bit(value,BLACKSTREAM_BITS.battleShop) or bit(value,BLACKSTREAM_BITS.shop) then return '商店','$' end
  if bit(value,BLACKSTREAM_BITS.rest) then return '休整','R' end
  if bit(value,BLACKSTREAM_BITS.incident) then return '不期而遇','?' end
  if bit(value,BLACKSTREAM_BITS.treasure) then return '宝箱','T' end
  if bit(value,BLACKSTREAM_BITS.wish) then return '得偿所愿','W' end
  if bit(value,BLACKSTREAM_BITS.sacrifice) then return '失与得','G' end
  if bit(value,BLACKSTREAM_BITS.expedition) then return '远征','X' end
  if bit(value,BLACKSTREAM_BITS.portal) then return '通道','P' end
  if bit(value,BLACKSTREAM_BITS.mission) then return '任务','M' end
  if bit(value,BLACKSTREAM_BITS.story) or bit(value,BLACKSTREAM_BITS.storyHidden) then return '剧情','Y' end
  if bit(value,BLACKSTREAM_BITS.alchemy) then return '炼金','A' end
  if bit(value,BLACKSTREAM_BITS.duel) then return '对决','D' end
  if bit(value,BLACKSTREAM_BITS.stashedRecruit) then return '暂存招募','K' end
  if bit(value,BLACKSTREAM_BITS.specialZone) then return '特殊区域','Z' end
  if bit(value,BLACKSTREAM_BITS.scrapShop) then return '废品商店','C' end
  if bit(value,BLACKSTREAM_BITS.door) then return '门','O' end
  if bit(value,BLACKSTREAM_BITS.evacuate) then return '撤离','V' end
  if bit(value,BLACKSTREAM_BITS.employ) then return '雇佣','H' end
  if bit(value,BLACKSTREAM_BITS.light) then return '光明','I' end
  if bit(value,BLACKSTREAM_BITS.unknown) then return '未知','U' end
  return '空地','·'
end
local function nodeKey(x,y) return tostring(x)..':'..tostring(y) end
handlers.blackstream_map=function(p)
  fields(p,{})
  local root,reason=playerRoot()
  if not root then return {available=false,reason=reason} end
  local rlv2=get(root,'rlv2')
  local current=rlv2 and get(rlv2,'current')
  if not current then return {available=false,reason='当前没有进行中的集成战略'} end
  local theme=get(get(current,'game'),'theme') or ''
  if theme~='rogue_6' then return {available=false,theme=theme,reason='当前主题不是黑流树海'} end
  local player=get(current,'player') or {}
  local cursor=get(player,'cursor') or {}
  local cursorPos=get(cursor,'position') or {}
  local cx=tonumber(get(cursorPos,'x'))
  local cy=tonumber(get(cursorPos,'y'))
  local cursorZone=tonumber(get(cursor,'zone'))
  local zones={}
  dictPairs(get(get(current,'map'),'zones'),32,function(key,value)
    local n=tonumber(key); if n then zones[n]=value end
  end)
  local zone,zoneKey
  local candidates={cursorZone,cursorZone and cursorZone+999,cursorZone and cursorZone+1000,
    cursorZone and cursorZone-999,cursorZone and cursorZone-1000}
  for _,key in ipairs(candidates) do
    if key and zones[key] then zone=zones[key]; zoneKey=key; break end
  end
  if not zone and cx and cy then
    for key,value in pairs(zones) do
      local found=false
      dictPairs(get(value,'nodes'),256,function(_,node)
        local pos=get(node,'pos') or {}
        if tonumber(get(pos,'x'))==cx and tonumber(get(pos,'y'))==cy then found=true end
      end)
      if found then zone=value; zoneKey=key; break end
    end
  end
  if not zone then
    for key,value in pairs(zones) do if not zoneKey or key>zoneKey then zone=value; zoneKey=key end end
  end
  if not zone then return {available=false,reason='当前层没有可读地图'} end
  local nodes={}; local nodeMap={}; local missingVisibility=0
  dictPairs(get(zone,'nodes'),256,function(index,node)
    local pos=get(node,'pos') or {}
    local x=tonumber(get(pos,'x')); local y=tonumber(get(pos,'y'))
    if x and y then
      local value=enumNumber(get(node,'type')) or 0
      local name,symbol=blackstreamType(value)
      local nextLines={}
      local list=get(node,'next')
      local count=tonumber(get(list,'Count',get(list,'Length',0))) or 0
      for i=0,math.min(count,16)-1 do
        local line=get(list,i)
        if line then
          local lx=tonumber(get(line,'x')); local ly=tonumber(get(line,'y'))
          if lx and ly then nextLines[#nextLines+1]={x=lx,y=ly} end
        end
      end
      -- 旧模型可能没有 visibility。保留“未知”，不能让空值被枚举转换成 0。
      local rawVisibility=get(node,'visibility')
      local visibility=rawVisibility~=nil and enumNumber(rawVisibility) or nil
      if visibility==nil then missingVisibility=missingVisibility+1 end
      local row={index=tonumber(index) or x*100+y,x=x,y=y,type=value,typeName=name,symbol=symbol,
        fts=tonumber(get(node,'fts')) or 0,visibility=visibility,
        stage=tostring(get(node,'stage') or ''),next=nextLines}
      nodes[#nodes+1]=row; nodeMap[nodeKey(x,y)]=row
    end
  end)
  if #nodes==0 then return {available=false,reason='当前层没有地图节点'} end
  table.sort(nodes,function(a,b) if a.x~=b.x then return a.x<b.x end return a.y<b.y end)
  local edgeSet={}; local adjacency={}
  for _,node in ipairs(nodes) do
    local from=nodeKey(node.x,node.y)
    for _,line in ipairs(node.next) do
      local to=nodeKey(line.x,line.y)
      if nodeMap[to] and to~=from then
        local pair=from<to and (from..'>'..to) or (to..'>'..from)
        edgeSet[pair]=true
        adjacency[from]=adjacency[from] or {}; adjacency[from][to]=true
        adjacency[to]=adjacency[to] or {}; adjacency[to][from]=true
      end
    end
  end
  local slots={}; for _,node in ipairs(nodes) do slots[#slots+1]=nodeKey(node.x,node.y) end
  local edges={}; for pair in pairs(edgeSet) do edges[#edges+1]=pair end; table.sort(edges)
  local slotText=table.concat(slots,';'); local edgeText=table.concat(edges,';')
  local signature=slotText..'|'..edgeText
  local template=nil; local approximate=false
  if DTNEXT_BLACKSTREAM then
    template=DTNEXT_BLACKSTREAM.signatures[signature]
    if not template and DTNEXT_BLACKSTREAM.bySlots then
      local best,bestRatio; local actualCount=#edges
      for _,candidate in ipairs(DTNEXT_BLACKSTREAM.bySlots[slotText] or {}) do
        local matched=0; local total=#(candidate.edges or {})
        for _,edge in ipairs(candidate.edges or {}) do if edgeSet[edge] then matched=matched+1 end end
        local union=total+actualCount-matched
        local ratio=union>0 and matched/union or 0
        if not bestRatio or ratio>bestRatio then best=candidate; bestRatio=ratio end
      end
      if best and bestRatio>=0.75 then template=best; approximate=true end
    end
  end
  local startKey
  if template and nodeMap[nodeKey(template.start[1],template.start[2])] then
    startKey=nodeKey(template.start[1],template.start[2])
  else
    for _,node in ipairs(nodes) do if bit(node.type,BLACKSTREAM_BITS.empty) then startKey=nodeKey(node.x,node.y); break end end
  end
  local distance={}
  if startKey and adjacency[startKey] then
    local queue={startKey}; distance[startKey]=0; local head=1
    while head<=#queue do
      local cur=queue[head]; head=head+1
      for nextKey in pairs(adjacency[cur] or {}) do
        if distance[nextKey]==nil then distance[nextKey]=distance[cur]+1; queue[#queue+1]=nextKey end
      end
    end
  end
  local maxX,maxY=0,0
  for _,node in ipairs(nodes) do if node.x>maxX then maxX=node.x end; if node.y>maxY then maxY=node.y end end
  maxX=math.min(maxX,16); maxY=math.min(maxY,10)
  local grid={}; local header={'   '}
  for x=0,maxX do header[#header+1]=string.format('%d ',x%10) end
  grid[#grid+1]=table.concat(header)
  for y=0,maxY do
    local cells={}
    for x=0,maxX do
      local node=nodeMap[nodeKey(x,y)]; local ch=' '
      if node then ch=node.symbol; if node.fts>0 then ch=ch:lower() end
        if cx==x and cy==y then ch='@' end end
      cells[#cells+1]=ch..' '
    end
    grid[#grid+1]=string.format('%d ',y%10)..table.concat(cells)
  end
  local rows={}
  for _,node in ipairs(nodes) do
    local key=nodeKey(node.x,node.y)
    rows[#rows+1]={x=node.x,y=node.y,index=node.index,type=node.type,typeName=node.typeName,symbol=node.symbol,
      distance=distance[key],visited=node.fts>0,current=cx==node.x and cy==node.y,
      stage=node.stage,visibility=node.visibility}
  end
  table.sort(rows,function(a,b)
    local da,db=a.distance or 999,b.distance or 999
    if da~=db then return da<db end
    if a.x~=b.x then return a.x<b.x end
    return a.y<b.y
  end)
  local title=string.format('黑流树海 · 第 %s 层 · %s',tostring(template and (template.layer+1) or '?'),
    template and template.id or '未匹配构造模板')
  local legend='S起点 @当前 F终点/首领 B作战 E紧急 $商店 R休整 ?不期而遇 T宝箱 W得偿 P通道 M任务 O门；小写=已访问'
  local lines={title,table.concat(grid,string.char(10)),legend}
  if missingVisibility>0 then lines[#lines+1]='可见性未知的节点数 '..missingVisibility end
  for i=1,math.min(#rows,16) do
    local row=rows[i]
    lines[#lines+1]=string.format('%s (%d,%d) %s%s',row.symbol,row.x,row.y,row.typeName,
      row.distance and ('  d'..tostring(row.distance)) or '')
  end
  local text=table.concat(lines,string.char(10))
  return {available=true,theme=theme,zone={key=zoneKey,id=get(zone,'id'),nodes=#nodes,edges=#edges},
    cursor={x=cx,y=cy},template=template and {id=template.id,source=template.source,layer=template.layer,
      terminals=template.terminals,terminalType=template.terminalType,fixed=template.fixed,approximate=approximate} or nil,
    grid=array(grid),legend=legend,nodes=array(rows),nodeCount=#nodes,edgeCount=#edges,
    missingVisibility=missingVisibility,text=text}
end
local function listCount(value)
  if not value then return 0 end
  local n=tonumber(get(value,'Count',get(value,'Length',0)))
  return n or 0
end
handlers.run_state=function(p)
  fields(p,{})
  local root,reason=playerRoot()
  if not root then return {available=false,reason=reason} end
  local rlv2=get(root,'rlv2')
  local current=rlv2 and get(rlv2,'current')
  if not current then return {available=false,reason='当前没有进行中的集成战略'} end
  local game=get(current,'game') or {}
  local player=get(current,'player') or {}
  local property=get(player,'property') or {}
  local hp=get(property,'hp') or {}
  local population=get(property,'population') or {}
  local cursor=get(player,'cursor') or {}
  local cursorPos=get(cursor,'position') or {}
  local cx=tonumber(get(cursorPos,'x')); local cy=tonumber(get(cursorPos,'y'))
  local cursorZone=tonumber(get(cursor,'zone'))
  local map=get(current,'map')
  local zones={}
  dictPairs(map and get(map,'zones'),32,function(key,value)
    local n=tonumber(key); if n then zones[n]=value end
  end)
  local zoneCount=0; for _ in pairs(zones) do zoneCount=zoneCount+1 end
  local zone,zoneKey
  local candidates={cursorZone,cursorZone and cursorZone+999,cursorZone and cursorZone+1000,
    cursorZone and cursorZone-999,cursorZone and cursorZone-1000}
  for _,key in ipairs(candidates) do if key and zones[key] then zone=zones[key]; zoneKey=key; break end end
  if not zone then for key,value in pairs(zones) do if not zoneKey or key>zoneKey then zone=value; zoneKey=key end end end
  local inventory=get(current,'inventory') or {}
  local troop=get(current,'troop') or {}
  local module=get(current,'module') or {}
  local gridZone=get(module,'gridZone') or {}
  local scrap=get(module,'scrap') or {}
  local vehicle=get(scrap,'activeVehicle') or {}
  local weather=get(module,'weather') or {}
  local theme=tostring(get(game,'theme') or '')
  local template=nil
  local nodeCount=zone and countDict(get(zone,'nodes')) or 0
  local edgeCount=0
  if theme=='rogue_6' then
    local mapState=handlers.blackstream_map({})
    if mapState and mapState.available then
      nodeCount=mapState.nodeCount or nodeCount; edgeCount=mapState.edgeCount or 0
      template=mapState.template
    end
  end
  local stateNumber=enumNumber(get(player,'state'))
  local stateNames={[0]='NONE',[1]='INIT',[2]='PENDING',[3]='WAIT_MOVE'}
  local result={available=true,theme=theme,mode=tostring(get(game,'mode') or ''),
    modeGrade=tonumber(get(game,'modeGrade')),difficult=tonumber(get(game,'difficult')),
    start=tonumber(get(game,'start')),state=stateNumber,stateName=stateNames[stateNumber] or tostring(stateNumber),
    hp={current=tonumber(get(hp,'current')),max=tonumber(get(hp,'max'))},
    shield=tonumber(get(property,'shield')),gold=tonumber(get(property,'gold')),
    capacity=tonumber(get(property,'capacity')),
    population={cost=tonumber(get(population,'cost')),max=tonumber(get(population,'max'))},
    level=tonumber(get(property,'level')),exp=tonumber(get(property,'exp')),
    cursor={x=cx,y=cy,zone=cursorZone},
    zone={key=zoneKey,id=zone and get(zone,'id') or nil},
    trace=listCount(get(player,'trace')),pending=listCount(get(player,'pending')),
    map={zones=zoneCount,nodes=nodeCount,edges=edgeCount},
    inventory={relics=countDict(get(inventory,'relic')),recruitTickets=countDict(get(inventory,'recruit')),
      consumables=countDict(get(inventory,'consumable')),exploreTools=countDict(get(inventory,'exploreTool'))},
    troop={chars=countDict(get(troop,'chars')),expedition=listCount(get(troop,'expedition'))},
    module={stepRemain=tonumber(get(gridZone,'stepRemain')),
      needConfirmStepZero=get(gridZone,'needConfirmStepZero')==true,
      scrapLimit=tonumber(get(scrap,'limit')),scrapItems=countDict(get(scrap,'inventory')),
      vehicleId=get(vehicle,'instId'),vehicleWalk=get(vehicle,'isWalk')==true,
      weatherMain=get(weather,'currentMain'),weatherSub=get(weather,'currentSub'),
      weatherStep=tonumber(get(weather,'weatherStep'))},
    template=template and {id=template.id,source=template.source,layer=template.layer,approximate=template.approximate} or nil}
  local hpCurrent,hpMax=result.hp.current,result.hp.max
  local lines={
    theme..' · '..result.mode..' · 难度 '..tostring(result.modeGrade or '—')..' · '..result.stateName,
    string.format('HP %s/%s · 护盾 %s · 金币 %s',tostring(hpCurrent or '—'),tostring(hpMax or '—'),
      tostring(result.shield or '—'),tostring(result.gold or '—')),
    string.format('等级 %s · 经验 %s · 人口 %s/%s',tostring(result.level or '—'),tostring(result.exp or '—'),
      tostring(result.population.cost or '—'),tostring(result.population.max or '—')),
    string.format('层 %s · 位置 (%s,%s) · 节点 %s/%s',tostring(zoneKey or '—'),tostring(cx or '—'),tostring(cy or '—'),
      tostring(nodeCount),tostring(edgeCount)),
    string.format('藏品 %s · 招募券 %s · 消耗品 %s',tostring(result.inventory.relics),
      tostring(result.inventory.recruitTickets),tostring(result.inventory.consumables)),
    string.format('步数 %s · 天气 %s/%s',tostring(result.module.stepRemain or '—'),
      tostring(result.module.weatherMain or '—'),tostring(result.module.weatherSub or '—')),
  }
  if template then lines[#lines+1]='构造 '..template.id..(template.approximate and '（近似）' or '') end
  result.text=table.concat(lines,string.char(10))
  return result
end
