-- Read-only opening snapshot. All values come from the running battle, not a simulator.
local B=DTNEXT_BATTLE
local M={name='battle-buffs',enabled=false,intervalMs=100}
local get,num=B.get,B.number
local MAX_SCAN,MAX_ROWS=512,768
local function str(v) return type(v)=='string' and v~='' and v or nil end
local function finite(v) return v and v==v and v<math.huge and v>-math.huge and v or nil end
local function name(o)
  local d=get(o,'data')
  return str(get(d,'nameCn')) or str(get(d,'nameEn')) or str(get(d,'charId')) or str(get(d,'id'))
end
local function prepare()
  local battle=CS.Torappu.Battle
  for _,key in ipairs({'Card','DeckBuffContainer','BuffContainer','CardBuff','UnitManager','Entity'}) do
    B.privateAccess(battle[key])
  end
end
local function snapshot(c)
  local seconds,tick=B.time(c)
  local s={rows=B.array(),issues=B.array(),counts={global=0,card=0,unit=0},
    stageId=str(get(c,'levelId')),seconds=finite(seconds),tick=finite(tick)}
  -- At high speeds the first Lua update can already be several game seconds late.
  s.late=not s.seconds or s.seconds>2
  local issues={}
  local function issue(code)
    if not issues[code] then issues[code]=true;s.issues[#s.issues+1]=code end
  end
  local function scan(code,list,fn,enumerate)
    if not list then issue(code);return end
    local ok=pcall(function()
      if enumerate then
        local e=list:GetEnumerator()
        for i=1,MAX_SCAN+1 do
          if not e:MoveNext() then return end
          if i>MAX_SCAN then issue('limit');return end
          fn(e.Current)
        end
      else
        local n=num(get(list,'Count',get(list,'count',get(list,'Length'))))
        assert(n and n>=0)
        if n>MAX_SCAN then issue('limit') end
        for i=0,math.min(n,MAX_SCAN)-1 do
          local v=list[i]; if v~=nil then fn(v) end
        end
      end
    end)
    if not ok then issue(code) end
  end
  local function row(group,kind,key,target,stacks,source,remaining)
    if #s.rows>=MAX_ROWS then issue('limit');return end
    s.counts[group]=s.counts[group]+1
    s.rows[#s.rows+1]={group=group,kind=kind,key=str(key),target=target,stacks=finite(stacks),
      source=source,remaining=finite(remaining)}
  end
  scan('global',get(c,'m_globalBuffs'),function(v)
    row('global','global',str(get(v,'key')) or str(get(v,'name')))
  end)
  scan('runes',get(get(c,'m_runeManager'),'runes'),function(v)
    local valid=get(v,'valid')
    if valid==nil then issue('runes');return end
    if valid then row('global','rune',get(get(v,'rData'),'key')) end
  end,true)

  local ok,deck=pcall(function() return c:GetDeck(c.playerSide) end)
  scan('cards',ok and get(deck,'cards'),function(card)
    local target=name(card) or str(get(card,'key')) or '未知干员'
    scan('deckBuffs',get(get(card,'m_deckBuffContainer'),'m_deckBuffs'),function(v)
      local data=get(get(v,'data'),'buff')
      row('card','deck',str(get(v,'overrideBuffKey')) or str(get(data,'buffKey')) or
        str(get(data,'templateKey')),target,num(get(v,'stackCnt')))
    end)
    -- Timed card entries are kept separately; the same object can be in both lists.
    local seen={}
    local function cardBuff(v)
      if seen[v] then return end
      seen[v]=true
      local t=num(get(v,'m_remainingTime'))
      row('card','card',get(v,'key'),target,nil,nil,t and t>0 and t or nil)
    end
    scan('cardBuffs',get(card,'m_cardBuffs'),cardBuff)
    local timed=get(card,'m_timeLimitedCardBuffs')
    if timed then scan('cardBuffs',timed,cardBuff) end
  end)
  local side=get(c,'playerSide')
  local infinity=finite(num(get(CS.Torappu.Battle.Buff,'INFINITY_TIME')))
  if side==nil then issue('units')
  else
    scan('units',get(get(c,'unitManager'),'characters'),function(unit)
      local owner=get(unit,'playerSide')
      if owner==nil then issue('units');return end
      if owner~=side or get(unit,'isAlive')~=true then return end
      local target=name(unit) or '未知干员'
      scan('unitBuffs',get(get(unit,'buffContainer'),'m_buffUidMap'),function(pair)
        local buff=pair.Value
        local inactive=get(buff,'isFinishedOrDisabled')
        if inactive==nil then issue('unitBuffs');return end
        if not inactive and get(buff,'needRemove')~=true then
          local t=num(get(buff,'remainingTime'))
          row('unit','unit',str(get(buff,'key')) or str(get(buff,'templateKey')),target,
            num(get(buff,'validStackCnt')) or num(get(buff,'stackCnt')),name(get(buff,'source')),
            t and t>=0 and infinity and t<infinity and t or nil)
        end
      end,true)
    end)
  end
  local order={global=1,rune=2,deck=3,card=4,unit=5}
  table.sort(s.rows,function(a,b)
    if a.kind~=b.kind then return order[a.kind]<order[b.kind] end
    if a.target~=b.target then return (a.target or '')<(b.target or '') end
    if a.key~=b.key then return (a.key or '')<(b.key or '') end
    if a.source~=b.source then return (a.source or '')<(b.source or '') end
    return (a.stacks or -1)<(b.stacks or -1)
  end)
  local brief={}
  for _,r in ipairs(s.rows) do
    if r.key then
      local stop=utf8 and utf8.offset and utf8.offset(r.key,18)
      brief[#brief+1]=stop and r.key:sub(1,stop-1)..'…' or r.key
      if #brief>=2 then break end
    end
  end
  if #brief>0 then s.preview=table.concat(brief,'  ·  ') end
  return s
end
local function clearStronghold(self)
  self.activeRound=nil;self.activeSeat=nil;self.nextLive=nil;self.data=nil;self.error=nil
end
function M:enable() self.enabled=true;self.error=nil end
function M:disable()
  self.enabled=false;self.controller=nil;self.untilTime=nil;self.captured=false
  clearStronghold(self)
end
function M:update()
  local c=B.context()
  if self.controller~=c then
    self.controller=c;self.untilTime=nil;self.captured=false
    clearStronghold(self)
  end
  if get(c,'isAutoChessMode')==true then
    local source=DTNEXT_STRONGHOLD_SOURCE
    local round,seat
    if source then round,seat=source.ownBattleRound(c) end
    self.untilTime=nil
    if not round then clearStronghold(self);return end
    if round~=self.activeRound or seat~=self.activeSeat then
      clearStronghold(self);self.activeRound=round;self.activeSeat=seat
    end
    if get(c,'isPlaying')~=true then return end
    local now=B.clock()
    if now<(self.nextLive or 0) then return end
    self.nextLive=now+.35
    local ok,value=pcall(function() prepare();return snapshot(c) end)
    if not ok then
      self.data=nil;self.error='未能读取本回合的原生增益';return
    end
    value.live=true;value.round=round;value.seat=seat
    self.data=value;self.error=nil
    return
  end
  local finished=c and get(c,'isFinished')==true
  if finished then self.captured=false;self.data=nil end
  if not c or finished or get(c,'isPlaying')~=true then
    self.untilTime=nil
    return
  end
  if not self.captured then
    self.captured=true;self.data=nil;self.error=nil
    local ok,value=pcall(function() prepare();return snapshot(c) end)
    if not ok then self.error='未能读取当前客户端的原生增益';return end
    self.data=value
    self.untilTime=B.clock()+7
  end
end
return M
