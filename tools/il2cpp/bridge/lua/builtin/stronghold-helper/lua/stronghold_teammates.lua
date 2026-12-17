-- Observe only the public team model and the board selected through the native spectator UI.
local B,S=DTNEXT_BATTLE,DTNEXT_STRONGHOLD_SOURCE
local get=B.get
local T={}
local states={[0]='加载中',[1]='加载完成',[2]='整备中',[3]='已准备',[4]='战斗中',[5]='战斗结束'}
local connections={[1]='在线',[2]='失联',[3]='离开'}
local function int(v)
  local n=B.number(v)
  if n and n>=0 and n%1==0 then return n end
end
local function visit(list,limit,fn)
  local count=int(get(list,'Count') or get(list,'Length'))
  if not count or count>limit then return nil end
  for i=0,count-1 do
    if not list[i] or fn(list[i])==false then return nil end
  end
  return count
end
local function board(player)
  local battle=get(player,'playerBattleData')
  local chars,equipped={},0
  local count=visit(get(battle,'charChesses'),128,function(item)
    local id,kind=int(get(item,'instId')),get(item,'chessId')
    if not id or type(kind)~='string' or kind=='' or chars[id] then return false end
    local gear={}
    local slots=visit(get(item,'equipSlots'),32,function(slot)
      local n=B.number(slot)
      if not n or n%1~=0 then return false end
      if n>0 then equipped=equipped+1; gear[#gear+1]=n else gear[#gear+1]=0 end
    end)
    if slots==nil then return false end
    chars[id]={kind=kind,gear=table.concat(gear,',')}
  end)
  if count==nil then return nil end
  local positions={}
  local valid=visit(get(battle,'chessPositionInfos'),256,function(item)
    local kind=B.enum(get(item,'chessType'))
    if kind==nil then return false end
    if kind~=0 then return end
    local id,pos=int(get(item,'instId')),B.number(get(item,'position'))
    if not id or not pos or pos%1~=0 then return false end
    if chars[id] then positions[id]={pos,B.enum(get(item,'direction'))} end
  end)
  if valid==nil then return nil end
  for id,p in pairs(positions) do chars[id].pos,chars[id].direction=p[1],p[2] end
  local bonds=0
  local bondCount=visit(get(battle,'playerBondStatus'),256,function(row)
    if get(row,'isActive')==true then bonds=bonds+1 end
  end)
  return {chars=chars,count=count,equipped=equipped,bonds=bondCount and bonds}
end
local function record(tracker,seat,key,label,count)
  local totals=tracker.totals[seat]
  totals[key]=(totals[key] or 0)+count
  local events=tracker.events[seat]
  table.insert(events,1,{round=tracker.round,label=label,count=count})
  if #events>9 then table.remove(events) end
end
local function boardChanges(tracker,seat,old,new)
  local added,removed,moved,gear=0,0,0,0
  for id,entry in pairs(new.chars) do
    local previous=old.chars[id]
    if not previous or previous.kind~=entry.kind then added=added+1
    else
      if previous.pos~=nil and entry.pos~=nil
        and (previous.pos~=entry.pos or (previous.direction~=nil and entry.direction~=nil
          and previous.direction~=entry.direction)) then moved=moved+1 end
      if previous.gear~=entry.gear then gear=gear+1 end
    end
  end
  for id,entry in pairs(old.chars) do
    if not new.chars[id] or new.chars[id].kind~=entry.kind then removed=removed+1 end
  end
  for _,change in ipairs({{'added','新增棋子',added},{'removed','移除棋子',removed},
    {'moved','位置或朝向变化',moved},{'gear','装备变化',gear}}) do
    if change[3]>0 then record(tracker,seat,change[1],change[2],change[3]) end
  end
end
local function readPlayers(center,own,viewed)
  local data=get(get(center,'playerDataModel'),'allPlayerDatas')
  if not data then return nil end
  local collection=data:GetEnumerator()
  local ok,rows=pcall(function()
    local result={}
    local seen=0
    while collection:MoveNext() do
      seen=seen+1
      if seen>16 then return nil end
      local pair=collection.Current
      local seat,player=int(get(pair,'Key')),get(pair,'Value')
      if seat and seat>0 and seat~=own and player then
        local state,connection=B.enum(get(player,'gameState')),B.enum(get(player,'connectState'))
        local visibleBoard
        if seat==viewed and (state==2 or state==3) then
          local readable,value=pcall(board,player)
          if readable then visibleBoard=value end
        end
        result[#result+1]={seat=seat,state=states[state] and state or nil,connection=connections[connection] and connection or nil,
          hp=int(get(player,'hp')),shopLevel=int(get(player,'shopLevel')),
          finished=get(player,'gameFinished')==true,board=visibleBoard}
      end
    end
    table.sort(result,function(a,b) return a.seat<b.seat end)
    return result
  end)
  pcall(function() collection:Dispose() end)
  if ok then return rows end
end
function T.sample(tracker,ctx,now,interval)
  if not S.localSession() then return nil,{reason='仅在本地服务的联机会话开放'} end
  local center=ctx and ctx.center
  local mode=get(center,'modeId')
  if type(mode)~='string' or not mode:match('^mode_multi_') then
    return nil,{reason='进入卫戍协议联机棋盘后可查看队友'}
  end
  local round,own=int(get(center,'currentRound')),int(get(center,'selfPlayerIndex'))
  if not round or round<1 or not own or own<1 then return nil,{reason='等待联机回合和席位同步'} end
  -- Only show detail while the native client is already displaying that teammate.
  local viewed=get(center,'inObMode')==true and int(get(center,'playerViewIndex')) or nil
  local same=tracker and tracker.center==center and tracker.controller==ctx.controller and tracker.mode==mode
    and tracker.own==own and tracker.round<=round
  if not same then
    tracker={center=center,controller=ctx.controller,mode=mode,own=own,round=round,totals={},events={},previous={}}
  end
  if tracker.round~=round then tracker.round=round; tracker.previous={}; tracker.sampledAt=nil end
  if tracker.viewed~=viewed then
    for _,p in pairs(tracker.previous) do p.board=nil end
    tracker.sampledAt=nil; tracker.viewed=viewed
  end
  if tracker.sampledAt and now-tracker.sampledAt<interval then return tracker,tracker.result end
  local rows=readPlayers(center,own,viewed)
  tracker.sampledAt=now
  if not rows or #rows==0 then
    tracker.previous={}
    tracker.result={reason='等待客户端同步队友状态'}
    return tracker,tracker.result
  end
  local previous,output={},{}
  for _,p in ipairs(rows) do
    local seat=p.seat
    tracker.totals[seat]=tracker.totals[seat] or {}
    tracker.events[seat]=tracker.events[seat] or {}
    local old=tracker.previous[seat]
    if old then
      if old.connection and p.connection and p.connection~=old.connection then
        record(tracker,seat,'connection',connections[p.connection],1)
      end
      if not p.finished and not old.finished and (p.state==2 or p.state==3) and (old.state==2 or old.state==3) then
        if p.state~=old.state then record(tracker,seat,'ready',p.state==3 and '准备就绪' or '取消准备',1) end
        if p.shopLevel and old.shopLevel and p.shopLevel>old.shopLevel then
          record(tracker,seat,'level','商店等级提升',p.shopLevel-old.shopLevel)
        end
        if p.board and old.board then boardChanges(tracker,seat,old.board,p.board) end
      end
    end
    previous[seat]=p
    output[#output+1]={seat=seat,state=p.finished and '已结束' or states[p.state],connection=connections[p.connection],
      hp=p.hp,shopLevel=p.shopLevel,board=p.board,totals=tracker.totals[seat],events=tracker.events[seat]}
  end
  tracker.previous=previous
  tracker.result={round=round,players=output}
  return tracker,tracker.result
end
DTNEXT_STRONGHOLD_TEAMMATES=T
return T
