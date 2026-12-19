-- Local, read-only combat meter. Attribution is based on native modifier sources.
local B,F=DTNEXT_BATTLE,DTNEXT_COMBAT_FEED
local M={name='battle-stats',enabled=false,headEnabled=true,intervalMs=250,lost=0}
local get,number=B.get,B.number
local MAX_ROWS,MAX_WINDOW=256,1024
local function finite(v) return type(v)=='number' and v==v and v~=math.huge and v~=-math.huge end
local function clock(v) return finite(v) and v>=0 and v<86400 and v or nil end
local function drops()
  local m=dtnext.metrics()
  return m and tonumber(m.dropped) or 0
end
local function meter() return {total=0,peak=0,window=0,queue={},head=1,size=0} end
local function record(m,n,at)
  m.total=m.total+n
  if at==nil or (m.last and at<m.last) then return false end
  m.last=at
  local q=m.queue
  while m.size>0 and q[m.head].at<=at-1 do
    m.window=m.window-q[m.head].amount
    q[m.head]=nil
    m.head=m.head%MAX_WINDOW+1
    m.size=m.size-1
  end
  local tail=(m.head+m.size-2)%MAX_WINDOW+1
  if m.size>0 and q[tail].at==at then
    q[tail].amount=q[tail].amount+n
  elseif m.size==MAX_WINDOW then return false
  else
    q[(m.head+m.size-1)%MAX_WINDOW+1]={at=at,amount=n}
    m.size=m.size+1
  end
  m.window=m.window+n
  m.peak=math.max(m.peak,m.window)
  return true
end

local function controllerId(c)
  local ok,id=pcall(function() return c:GetInstanceID() end)
  return ok and finite(id) and id or nil
end
local function sameController(s,c)
  if s.controller then return s.controller==c end
  -- A completed summary must not revive on a late callback when identity is unavailable.
  return s.done and (s.controllerId==nil or s.controllerId==controllerId(c))
end
local function freezeMeter(m)
  m.queue,m.head,m.size,m.window,m.last=nil,nil,nil,nil,nil
end
local closeCast
function M:refreshQuality(s)
  s.callbackDrops=math.max(s.callbackDrops or 0,drops()-s.startDrops)
  s.decodeErrors=math.max(s.decodeErrors or 0,self.lost-s.startLost)
end
function M:finish(reason)
  if not self.battle or self.battle.done then return end
  self:refreshQuality(self.battle)
  local s=self.battle
  for key in pairs(s.activeSkills) do closeCast(s,key,s.time,'battle_end') end
  for _,row in pairs(s.rows) do freezeMeter(row.damage);freezeMeter(row.heal) end
  for _,row in ipairs(s.skillRows) do freezeMeter(row.damage);freezeMeter(row.heal) end
  s.controllerId=controllerId(s.controller)
  s.controller,s.skillKilled,s.finishSeen,s.headMeters=nil,nil,nil,nil
  s.done,s.reason=true,reason
end
function M:begin(c,partial,at)
  if not self.enabled or not c then return end
  local s=self.battle
  if s and s.controller==c and not s.done then
    if not partial and s.partial and next(s.rows)==nil then
      s.partial=false
      s.start=clock(at) or clock(B.time(c)) or 0
      s.time=s.start
    end
    return
  end
  self:finish('next_battle')
  local now=clock(at) or clock(B.time(c)) or 0
  self.battle={controller=c,stageId=get(c,'levelId'),start=partial and now or (clock(at) or 0),time=now,
    headMeters={},headCount=0,rows={},count=0,damage=0,heal=0,partial=partial==true,startDrops=drops(),startLost=self.lost,
    missingTiming=0,omitted=0,activeSkills={},skillRows={},skillKilled={},skillKills=0,skillMissing=0,skillOmitted=0}
end
local function actor(source)
  local data=get(source,'data')
  local id=get(data,'charId')
  if type(id)~='string' or id=='' or #id>128 then return end
  local isToken=get(source,'isToken',get(data,'isToken'))
  if isToken==nil then return end
  local name=get(data,'nameCn',get(data,'name',id))
  if type(name)~='string' or name=='' or #name>128 then name=id end
  local player=B.enum(get(source,'playerSide'))
  -- Group redeployments by character and player; tokens remain separately labelled.
  local key=tostring(player or '')..':'..(isToken and 'token:' or 'operator:')..id
  return key,id,name,isToken,player
end
-- Windows native trace callbacks are queued in entry order. Use their battle clock, not Lua dispatch time.
local MAX_CASTS,MAX_KILLS=512,4096
local function uid(actor)
  local id=number(get(actor,'instanceUid'))
  return finite(id) and id>0 and id or nil
end
-- A native controller and owner must be positively identified; this never
-- participates in the battle rules or uses aggregate career totals.
function M:headScope(c)
  local context=DTNEXT_CONTEXT
  if not c or not context or not context.localSession or not context.localSession()
    or get(c,'isPlaying')~=true or get(c,'isFinished')~=false
    or get(c,'isMultiActivePlayers')~=false or get(c,'isAutoReplayOn')~=false then return false end
  if get(c,'isAutoChessMode')==true then
    local source=DTNEXT_STRONGHOLD_SOURCE
    local ok,current=pcall(function() return source and source.context() end)
    if not ok or not current or current.controller~=c then return false end
    local center=current.center
    local own=number(get(center,'selfPlayerIndex'))
    local mode=get(center,'modeId')
    -- Even a native Regulation solo battle uses the loopback game transport.
    return type(mode)=='string' and mode:match('^mode_single_[%w_]+$')~=nil
      and own~=nil and own==number(get(center,'playerViewIndex'))
      and get(center,'inObMode')==false and get(center,'isMultiPlayerHelp')==false
      and get(current.phase,'inSelfBattleState')==true
  end
  return get(c,'isAutoChessMode')==false and get(c,'isOnline')==false
end
function M:headDps(c,unit,now)
  local s=self.battle
  local id=uid(unit)
  local row=s and s.headMeters and s.headMeters[id]
  local at=clock(now)
  if not self.enabled or not s or s.controller~=c or not row or row.unit~=unit
    or not at or not row.rate.last or at<row.rate.last
    or (s.callbackDrops or 0)>0 or (s.decodeErrors or 0)>0 then return end
  local rate=row.rate
  if row.incomplete or at-rate.last>=1 then return end
  local n=0
  for i=0,rate.size-1 do
    local sample=rate.queue[(rate.head+i-1)%MAX_WINDOW+1]
    if sample and sample.at>at-1 and sample.at<=at then n=n+sample.amount end
  end
  return n>0 and n or nil
end
closeCast=function(s,key,at,reason)
  local row=s.activeSkills[key]
  if not row then return end
  s.activeSkills[key]=nil
  row.finish=math.max(row.start,at or row.last)
  row.finishReason=reason
  row.damage.queue=nil;row.heal.queue=nil
  if not at or at<row.last or reason=='battle_end' or reason=='restart' then row.partial=true end
end
function M:skillBoundary(kind,source,at)
  local ally=B.enum(get(CS.Torappu.Battle.SideType,'ALLY'))
  if ally==nil or B.enum(get(source,'side'))~=ally then return end
  local key,id,name,token,player=actor(source)
  if not key then return end
  local c=B.context()
  if not c then return end
  local s=self.battle
  if s and s.done and sameController(s,c) then return end
  if not s or not sameController(s,c) then
    if kind=='end' or kind=='withdraw' then return end
    self:begin(c,true,at);s=self.battle
  end
  if not s or s.done then return end
  local unitId=uid(source)
  at=clock(at)
  if not unitId or not at then s.skillMissing=s.skillMissing+1;return end
  s.time=math.max(s.time,at)
  if kind=='end' or kind=='withdraw' then
    local head=s.headMeters and s.headMeters[unitId]
    if kind=='withdraw' and head and head.unit==source then
      s.headMeters[unitId]=nil;s.headCount=s.headCount-1
    end
    closeCast(s,unitId,at,kind)
    return
  end
  local prior=s.activeSkills[unitId]
  -- Toggle and ordinary entry may wrap each other in the same tick.
  if prior and prior.start==at then return end
  if prior then
    if kind=='toggle' then return end -- a toggle notification inside the active skill
    closeCast(s,unitId,at,kind=='retrigger' and 'retrigger' or 'restart')
  end
  if #s.skillRows>=MAX_CASTS then s.skillOmitted=s.skillOmitted+1;return end
  local data=get(get(source,'skill'),'data')
  local skillId,skillName=get(data,'skillId'),get(data,'name')
  if type(skillId)~='string' then skillId=nil end
  if type(skillName)~='string' or skillName=='' then skillName=skillId or '技能' end
  local row={seq=#s.skillRows+1,key=key,id=id,name=name,token=token,playerSide=player,
    skillId=skillId,skillName=skillName,start=at,last=at,damage=meter(),heal=meter(),kills=0}
  s.skillRows[#s.skillRows+1]=row
  s.activeSkills[unitId]=row
end
function M:skillKill(source,target,at)
  local s=self.battle
  if not s or s.done then return end
  local row=s.activeSkills[uid(source)]
  if not row then return end
  local enemy=B.enum(get(CS.Torappu.Battle.SideType,'ENEMY'))
  local side=B.enum(get(target,'side'))
  if enemy==nil or side==nil then s.skillMissing=s.skillMissing+1;return end
  if side~=enemy then return end
  at=clock(at)
  local targetId=uid(target)
  if not at or not targetId then s.skillMissing=s.skillMissing+1;return end
  if at<row.start or s.skillKilled[targetId] then return end
  if s.skillKills>=MAX_KILLS then s.skillMissing=s.skillMissing+1;return end
  s.skillKilled[targetId]=true
  s.skillKills=s.skillKills+1;row.kills=row.kills+1;row.last=math.max(row.last,at)
end
function M:skillModifier(s,source,field,n,at)
  if not self.skillEnabled then return end
  local id=uid(source)
  if not id then s.skillMissing=s.skillMissing+1;return end
  local row=s.activeSkills[id]
  if not row then return end
  if not at or at<row.start then row.partial=true;return end
  row.last=math.max(row.last,at)
  if not record(row[field],n,at) then row.partial=true end
end
function M:attachSkills()
  self.skillEnabled=false;self.killEnabled=false;self.skillError=nil;self.skillLimited=false
  local hooks={skillStart='start',skillStop='end',skillToggle='toggle',skillRetrigger='retrigger',skillLeave='withdraw'}
  local function attach(event)
    local kind=hooks[event]
    return pcall(F.on,self,event,function(a,_,_,_,_,at) self:skillBoundary(kind,a,at) end)
  end
  if not attach('skillStart') or not attach('skillStop') then
    for event in pairs(hooks) do F.off(self,event) end
    self.skillError='当前客户端无法读取技能起止事件；整场统计仍可用'
    return
  end
  self.skillEnabled=true
  for _,event in ipairs({'skillToggle','skillRetrigger','skillLeave'}) do
    if not attach(event) then self.skillLimited=true end
  end
  self.killEnabled=pcall(F.on,self,'skillKill',function(a,t,_,_,_,at) self:skillKill(a,t,at) end)
end
function M:skillView(offset,limit)
  local s=self.battle
  local rows=B.array()
  local result={enabled=self.enabled,skillEnabled=self.skillEnabled,killsAvailable=self.killEnabled,rows=rows,
    message=self.error or self.skillError,casts=s and #s.skillRows or 0,status=s and (s.done and 'finished' or 'running') or 'idle'}
  if not s then return result end
  result.stageId=s.stageId
  local partial=s.partial or self.skillLimited or (s.callbackDrops or 0)>0 or (s.decodeErrors or 0)>0 or
    s.skillMissing>0 or s.skillOmitted>0
  result.partial=partial
  result.omitted=s.skillOmitted
  result.missingEvents=s.skillMissing
  offset,limit=offset or 0,limit or 32
  for i=offset+1,math.min(#s.skillRows,offset+limit) do
    local r=s.skillRows[#s.skillRows-i+1]
    local seconds=math.max(0,(r.finish or s.time)-r.start)
    rows[#rows+1]={cast=r.seq,id=r.id,name=r.name,playerSide=r.playerSide,token=r.token,
      skillId=r.skillId,skillName=r.skillName,start=r.start,seconds=seconds,active=not r.finish,finishReason=r.finishReason,
      partial=partial or r.partial or false,damage=r.damage.total,healing=r.heal.total,
      kills=self.killEnabled and r.kills or nil,
      avgDps=seconds>0 and r.damage.total/seconds or nil,avgHps=seconds>0 and r.heal.total/seconds or nil,
      peakDps=not r.partial and r.damage.peak or nil,peakHps=not r.partial and r.heal.peak or nil}
  end
  result.nextOffset=#s.skillRows>offset+limit and offset+limit or nil
  return result
end
function M:modifier(logger,m,at)
  if not self.enabled or not logger or not m then return end
  local T=CS.Torappu.Battle
  local hp,ally,enemy=B.enum(get(T.Modifier.TargetType,'HP')),B.enum(get(T.SideType,'ALLY')),B.enum(get(T.SideType,'ENEMY'))
  if hp==nil or ally==nil or enemy==nil then error('无法解析原生生命值和阵营枚举') end
  if get(m,'isCancelled')~=false or B.enum(get(m,'targetType'))~=hp or get(m,'isElementDamage')==true then return end
  local heal=get(m,'isHeal')==true
  if not heal and get(m,'isDamage')~=true then return end
  local source,target=get(m,'source'),get(m,'target')
  if not source or not target or B.enum(get(source,'side'))~=ally
      or B.enum(get(target,'side'))~=(heal and ally or enemy) then return end
  local key,id,name,token,player=actor(source)
  if not key then return end
  local delta=number(get(m,'finalDelta'))
  if not finite(delta) or delta==0 then return end
  local c=get(logger,'m_controller')
  if not c then error('无法读取原生战斗会话') end
  local s=self.battle
  if s and s.done and sameController(s,c) then return end
  if not s or not sameController(s,c) then self:begin(c,true,at); s=self.battle end
  if not s or s.done then return end
  at=clock(at)
  if at then s.time=math.max(s.time,at) end
  local n=math.abs(delta)
  local field=heal and 'heal' or 'damage'
  if not heal and token==false and self.headEnabled==true and self:headScope(c) then
    local id=uid(source)
    local localSide=B.enum(get(c,'playerSide'))
    if id and localSide~=nil and localSide==player then
      local row=s.headMeters[id]
      if row and row.unit~=source then s.headMeters[id]=nil; s.headCount=s.headCount-1; row=nil end
      if not row and s.headCount<MAX_ROWS then
        row={unit=source,rate=meter()};s.headMeters[id]=row;s.headCount=s.headCount+1
      end
      if row and not record(row.rate,n,at) then row.incomplete=true end
    end
  end
  self:skillModifier(s,source,field,n,at)
  local row=s.rows[key]
  if not row then
    if s.count>=MAX_ROWS then s.omitted=s.omitted+1;return end
    row={id=id,name=name,token=token,playerSide=player,damage=meter(),heal=meter(),key=key}
    s.count=s.count+1;s.rows[key]=row
  end
  s[field]=s[field]+n
  if not record(row[field],n,at) then s.missingTiming=s.missingTiming+1 end
end
function M:configure(options)
  self.headEnabled=not options or options.statsHeadDps~=false
  local s=self.battle
  if not self.headEnabled and s and s.headMeters then
    s.headMeters={};s.headCount=0
  end
end
function M:enable()
  if self.enabled then return end
  self.enabled=true;self.error=nil
  local ok,err=pcall(function()
    local U=CS.UnityEngine
    local platform,android=B.enum(get(U.Application,'platform')),B.enum(get(U.RuntimePlatform,'Android'))
    if platform~=nil and android~=nil and platform==android then
      error('Android 暂无原生战斗事件统计')
    end
    F.on(self,'start',function(c,_,_,_,_,at)
      self:begin(c,false,at)
    end)
    F.on(self,'finish',function(c,_,_,_,_,at)
      local s=self.battle
      if s and s.controller==c then
        local t=clock(at); if t then s.time=math.max(s.time,t) end
        self:finish('scene_exit')
      end
    end)
    F.on(self,'modifier',function(l,m,_,_,_,at) self:modifier(l,m,at) end)
    self:attachSkills()
  end)
  if not ok then self:disable(); self.error=tostring(err); error(err,0) end
  self:update()
end
function M:disable()
  self.enabled=false
  F.off(self)
  self:finish('disabled')
end
function M:update()
  local c=B.context()
  local s=self.battle
  if c and get(c,'isPlaying')==true and not get(c,'isFinished',false)
    and (not s or not sameController(s,c) or (s.done and s.reason=='disabled')) then self:begin(c,true); s=self.battle end
  if not s or s.done then return end
  self:refreshQuality(s)
  if c==s.controller then
    local now=clock(B.time(c))
    if now then
      s.time=math.max(s.time,now)
      for id,row in pairs(s.headMeters) do
        if get(row.unit,'isAlive')~=true or not row.rate.last or now-row.rate.last>=1 then
          s.headMeters[id]=nil;s.headCount=s.headCount-1
        end
      end
    end
    if get(c,'isFinished')==true then
      s.finishSeen=s.finishSeen or B.clock()
    else s.finishSeen=nil end
  else s.finishSeen=s.finishSeen or B.clock() end
  -- Drain final callbacks after the game flags the battle finished.
  if s.finishSeen and B.clock()-s.finishSeen>=2 then self:finish('battle_end') end
end
function M:view(order,offset,limit)
  local s=self.battle
  if not s then return {enabled=self.enabled,status=self.error and 'error' or 'idle',message=self.error,rows=B.array()} end
  local length=math.max(0,s.time-s.start)
  local timingComplete=s.missingTiming==0
  local rows=B.array()
  for _,r in pairs(s.rows) do
    rows[#rows+1]={id=r.id,name=r.name,token=r.token,playerSide=r.playerSide,key=r.key,
      damage=r.damage.total,healing=r.heal.total,
      avgDps=length>0 and r.damage.total/length or nil,avgHps=length>0 and r.heal.total/length or nil,
      peakDps=timingComplete and r.damage.peak or nil,peakHps=timingComplete and r.heal.peak or nil,
      damageShare=s.damage>0 and r.damage.total/s.damage or 0,
      healingShare=s.heal>0 and r.heal.total/s.heal or 0}
  end
  local field=order=='healing' and 'healing' or 'damage'
  table.sort(rows,function(a,b)
    if a[field]~=b[field] then return a[field]>b[field] end
    return a.key<b.key
  end)
  local page=B.array()
  offset,limit=offset or 0,limit or 32
  for i=offset+1,math.min(#rows,offset+limit) do page[#page+1]=rows[i] end
  return {enabled=self.enabled,status=s.done and 'finished' or 'running',stageId=s.stageId,seconds=length,rows=page,
    partial=s.partial or (s.callbackDrops or 0)>0 or (s.decodeErrors or 0)>0 or s.omitted>0 or not timingComplete,
    callbackDrops=s.callbackDrops or 0,decodeErrors=s.decodeErrors or 0,missingTiming=s.missingTiming,omitted=s.omitted,
    timingComplete=timingComplete,damage=s.damage,healing=s.heal,operators=#rows,
    nextOffset=#rows>offset+limit and offset+limit or nil,message=self.error}
end
return M
