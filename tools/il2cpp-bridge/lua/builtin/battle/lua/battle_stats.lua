-- Local, read-only combat meter. Attribution is based on native modifier sources.
local B,F=DTNEXT_BATTLE,DTNEXT_COMBAT_FEED
local M={name='battle-stats',enabled=false,intervalMs=250,lost=0}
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

function M:refreshQuality(s)
  s.callbackDrops=math.max(s.callbackDrops or 0,drops()-s.startDrops)
  s.decodeErrors=math.max(s.decodeErrors or 0,self.lost-s.startLost)
end
function M:finish(reason)
  if not self.battle or self.battle.done then return end
  self:refreshQuality(self.battle)
  self.battle.done=true
  self.battle.reason=reason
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
    rows={},count=0,damage=0,heal=0,partial=partial==true,startDrops=drops(),startLost=self.lost,
    missingTiming=0,omitted=0}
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
  if not s or s.controller~=c then self:begin(c,true,at); s=self.battle end
  if not s or s.done then return end
  at=clock(at)
  if at then s.time=math.max(s.time,at) end
  local row=s.rows[key]
  if not row then
    if s.count>=MAX_ROWS then s.omitted=s.omitted+1;return end
    row={id=id,name=name,token=token,playerSide=player,damage=meter(),heal=meter(),key=key}
    s.count=s.count+1;s.rows[key]=row
  end
  local n=math.abs(delta)
  local field=heal and 'heal' or 'damage'
  s[field]=s[field]+n
  if not record(row[field],n,at) then s.missingTiming=s.missingTiming+1 end
end
function M:configure() end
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
    and (not s or s.controller~=c or (s.done and s.reason=='disabled')) then self:begin(c,true); s=self.battle end
  if not s or s.done then return end
  self:refreshQuality(s)
  if c==s.controller then
    local now=clock(B.time(c))
    if now then s.time=math.max(s.time,now) end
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
return B.register(M)
