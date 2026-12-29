handlers.player_state=function(p)
  fields(p,{limit=true})
  local limit=integer(p.limit,0,24,'limit',8)
  local root,reason=playerRoot()
  if not root then fail(reason) end
  local status=get(root,'status') or {}
  local unique,total,items=0,0,{}
  dictPairs(get(root,'inventory'),4096,function(id,count)
    local n=tonumber(count) or 0
    if n>0 then
      unique=unique+1; total=total+n
      if limit>0 then items[#items+1]={id=tostring(id),count=n} end
    end
  end)
  if limit>0 then
    table.sort(items,function(a,b)
      if a.count~=b.count then return a.count>b.count end
      return a.id<b.id
    end)
    while #items>limit do table.remove(items) end
    for _,item in ipairs(items) do item.name=itemName(item.id) end
  end
  local troop=get(root,'troop') or {}
  local recruit=get(root,'recruit')
  local slotCount,slotLocked,slotIdle,slotBusy,slotReady=recruitSlotCounts(recruit)
  local building=get(root,'building')
  local rooms,assigned=0,0
  dictPairs(building and get(building,'roomSlots'),256,function(_,room)
    rooms=rooms+1
    local count=tonumber(get(get(room,'charInstIds'),'Length')) or 0
    if count>0 then assigned=assigned+count end
  end)
  local roomData=building and get(building,'rooms')
  local buildingRooms={manufacture=countDict(roomData and get(roomData,'manufact')),
    trading=countDict(roomData and get(roomData,'trading')),
    power=countDict(roomData and get(roomData,'power')),
    dorm=countDict(roomData and get(roomData,'dorm'))}
  local sixStars=0
  local charactersOk,characters=pcall(function() return CS.Torappu.CharacterDB.instance.data end)
  if charactersOk and characters then
    local rarity={}
    dictPairs(characters,4096,function(id,value) rarity[tostring(id)]=tonumber(get(value,'rarity')) end)
    dictPairs(get(troop,'chars'),1024,function(id)
      if rarity[tostring(id)]==5 then sixStars=sixStars+1 end
    end)
  end
  local skins=0
  local skin=get(root,'skin')
  dictPairs(skin and get(skin,'characterSkins'),1024,function() skins=skins+1 end)
  local stages,passed,completed=0,0,0
  local dungeon=get(root,'dungeon')
  dictPairs(dungeon and get(dungeon,'stages'),4096,function(_,stage)
    local state=enumNumber(get(stage,'state'))
    stages=stages+1
    if state and state>=2 then passed=passed+1 end
    if state==3 then completed=completed+1 end
  end)
  local checkIn=get(root,'checkIn') or {}
  return {
    available=true,
    status={nickName=get(status,'nickName'),serverName=get(status,'serverName'),
      level=tonumber(get(status,'level')),exp=tonumber(get(status,'exp')),
      ap=tonumber(get(status,'ap')),maxAp=tonumber(get(status,'maxAp')),
      gold=tonumber(get(status,'gold')),diamondShard=tonumber(get(status,'diamondShard')),
      diamond=tonumber(get(status,'diamond')),recruitLicense=tonumber(get(status,'recruitLicense')),
      gachaTicket=tonumber(get(status,'gachaTicket')),tenGachaTicket=tonumber(get(status,'tenGachaTicket')),
      instantFinishTicket=tonumber(get(status,'instantFinishTicket')),practiceTicket=tonumber(get(status,'practiceTicket')),
      hggShard=tonumber(get(status,'hggShard')),lggShard=tonumber(get(status,'lggShard')),
      classicShard=tonumber(get(status,'classicShard')),socialPoint=tonumber(get(status,'socialPoint'))},
    inventory={unique=unique,total=total,top=array(items)},
    troop={characters=tonumber(get(troop,'curCharInstCount')),squads=tonumber(get(troop,'curSquadCount')),
      capacity=tonumber(get(troop,'troopCapacity')),sixStars=sixStars},
    recruit={slots=slotCount,locked=slotLocked,idle=slotIdle,busy=slotBusy,ready=slotReady},
    building={rooms=rooms,assigned=assigned,manufacture=buildingRooms.manufacture,
      trading=buildingRooms.trading,power=buildingRooms.power,dorm=buildingRooms.dorm},
    skins={count=skins},
    dungeon={stages=stages,passed=passed,completed=completed},
    checkIn={canCheckIn=get(checkIn,'canCheckIn')==true,rewardIndex=tonumber(get(checkIn,'checkInRewardIndex'))},
  }
end
handlers.alert_state=function(p)
  fields(p,{})
  local root,reason=playerRoot()
  if not root then return {available=false,reason=reason} end
  local status=get(root,'status') or {}
  local ap=tonumber(get(status,'ap')) or 0
  local maxAp=tonumber(get(status,'maxAp')) or 0
  local checkIn=get(root,'checkIn') or {}
  local total,locked,idle,busy,ready=recruitSlotCounts(get(root,'recruit'))
  return {available=true,ap=ap,maxAp=maxAp,apFull=maxAp>0 and ap>=maxAp,
    canCheckIn=get(checkIn,'canCheckIn')==true,
    recruit={slots=total,locked=locked,idle=idle,busy=busy,ready=ready}}
end
handlers.sync_player_save=function(p)
  fields(p,{uid=true,port=true})
  local uid=stringValue(p.uid,'uid',64)
  local endpoint='http://127.0.0.1:'..integer(p.port,1024,65535,'port')
  local service=manager():Instance('local-service')
  return {requested=service and service:requestSaveSync(uid,endpoint) or false}
end
handlers.game_state=function(p)
  fields(p,{})
  local result={battle=handlers.battle_state({}),overlay=handlers.overlay_state({}),pluginsReady=DTNEXT_MANAGER~=nil}
  local ok,scene=pcall(function() return CS.UnityEngine.SceneManagement.SceneManager.GetActiveScene() end)
  if ok and scene then result.scene={name=get(scene,'name'),buildIndex=get(scene,'buildIndex'),isLoaded=get(scene,'isLoaded')} end
  local okTime,time=pcall(function() return CS.UnityEngine.Time.realtimeSinceStartup end)
  if okTime then result.realtime=time end
  local service=manager():Instance('local-service')
  if service and type(service.state)=='function' then result.localService=service:state() end
  return result
end
