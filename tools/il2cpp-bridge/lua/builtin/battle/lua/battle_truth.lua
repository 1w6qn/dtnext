-- Read-only observations. Value structs are copied at native interception time;
-- observedTick is sampled when the bounded main-thread callback is drained.
local B=DTNEXT_BATTLE
local M={name='battle-truth',enabled=false,options={},hooks={},pending={},seq=0,lost=0,intervalMs=500}
local function id(data) return B.get(data,'charId',B.get(data,'prefabKey',B.get(data,'key',B.get(data,'id')))) end
local function ref(entity,side)
  if not entity then return {side='none'} end
  local data=B.get(entity,'data',entity)
  return {side=side or (B.get(data,'charId') and 'ally' or (B.get(data,'prefabKey',B.get(data,'key')) and 'enemy' or 'other')),
    inst=B.number(B.get(entity,'instanceUid',B.get(data,'uniqueId'))),id=id(data)}
end
local function position(pos) return {row=B.number(B.get(pos,'row')),col=B.number(B.get(pos,'col'))} end
function M:write(record,captured)
  if not self.session then return end
  self.seq=self.seq+1
  record.schemaVersion=2; record.seq=self.seq; record.capturedAtMs=captured
  record.observedTime,record.observedTick=B.time(self.controller)
  local ok,err=dtnext.record('line',self.session.id,B.json(record))
  if not ok then self.lost=self.lost+1; self.error=tostring(err) end
end
function M:close(reason)
  if not self.session then return end
  local metrics=dtnext.metrics()
  self:write({type='end',reason=reason,lost=self.lost,callbackDrops=math.max(0,(metrics.dropped or 0)-(self.startDrops or 0))})
  local ok,err=dtnext.record('close',self.session.id)
  if not ok then self.error=tostring(err); self.closePending=reason; return end
  self.lastPath=self.session.path; self.session=nil; self.closePending=nil; self.endedAt=nil
end
function M:start(controller,partial,captured)
  if not self.enabled or self.fault then return end
  if self.session and self.controller==controller and not self.endedAt then
    if partial~=true and self.partial then self.partial=false; self:write({type='meta_update',partial=false,startObserved=true},captured) end
    return
  end
  self:close('next_battle')
  if self.session then return end
  local session,err=dtnext.record('open')
  if not session then self.error=tostring(err); self.fault=true; return end
  self.session,self.controller,self.seq,self.lost=session,controller,0,0
  self.partial=partial==true
  self.startDrops=dtnext.metrics().dropped or 0; self.lastSnapshot=nil; self.endedAt=nil
  local U=CS.UnityEngine
  self:write({type='meta',partial=partial==true,app={version=B.get(U.Application,'version'),unity=B.get(U.Application,'unityVersion'),platform='Windows IL2CPP x64'},
    stageId=B.get(controller,'levelId',self.pending.stageId),seed=B.get(controller,'randomSeed',self.pending.seed),
    squad=self.pending.squad or B.array(),practice=self.pending.practice,replay=self.pending.replay,startTs=self.pending.startTs,
    clock='capturedAtMs: native entry wall clock; observedTick/Time: deferred callback observation'},captured)
  self.pending={}
end
function M:event(logger,kind,fields,captured)
  if not self.enabled or self.fault then return end
  local controller=B.get(logger,'m_controller')
  if controller and (not self.session or controller~=self.controller) then self:start(controller,true,captured) end
  if not self.session or self.endedAt then return end
  fields=fields or {}; fields.type='event'; fields.kind=kind; self:write(fields,captured)
end
function M:network(url,body,captured)
  if not self.enabled or type(url)~='string' or type(body)~='string' then return end
  local path=url:match('^[^?]+')
  local start=path:sub(-18)=='/quest/battleStart'
  local finish=path:sub(-19)=='/quest/battleFinish'
  -- Exact endpoint matching; never retain headers, URL, credentials or arbitrary bodies.
  if not start and not finish then return end
  local data=dtnext.json_decode(body); if type(data)~='table' then return end
  if start then
    self.pending={stageId=type(data.stageId)=='string' and data.stageId or nil,
      practice=data.usePracticeTicket==true or data.usePracticeTicket==1,replay=data.isReplay==true or data.isReplay==1,
      startTs=type(data.startTs)=='number' and data.startTs or nil}
  elseif self.session then
    local battle=type(data.battleData)=='table' and data.battleData or {}
    self:write({type='aggregate',completeTime=battle.completeTime,isCheat=battle.isCheat,
      stats=type(battle.stats)=='table' and battle.stats or {},hasEncryptedData=type(data.data)=='string'},captured)
    if self.endedAt then self:close('battle_finish') end
  end
end
function M:install()
  local function hook(class,method,argc,callback,namespace)
    self.hooks[#self.hooks+1]=B.hook(namespace or 'Torappu.Battle',class,method,argc,function(...)
      if not self.enabled then return end
      local ok,err=pcall(callback,...)
      if not ok then self.lost=self.lost+1; self.error=tostring(err) end
    end)
  end
  hook('BattleController','StartGame',0,function(c,_,_,_,at) self:start(c,false,at) end)
  hook('BattleController','OnDestroy',0,function(c,_,_,_,at)
    if self.session and c==self.controller then self.endedAt=B.clock(); self:write({type='battle_end'},at) end
  end)
  hook('BattleLogger','LogModifier',1,function(logger,m,_,_,at)
    if not m then return end
    self:event(logger,B.get(m,'isHeal',false) and 'heal' or 'damage',{src=ref(B.get(m,'source')),dst=ref(B.get(m,'target')),
      damageType=tostring(B.get(m,'damageType','')),elementType=tostring(B.get(m,'elementType','')),
      delta=B.number(B.get(m,'finalDelta')),originValue=B.number(B.get(m,'originValue')),
      critical=B.get(m,'isCritical',false),element=B.get(m,'isElementDamage',false)},at)
  end)
  hook('BattleLogger','OnEnemyBorn',1,function(l,d,_,_,at) self:event(l,'spawn',{enemyId=id(d),name=B.get(d,'name'),levelType=B.number(B.get(d,'levelType'))},at) end)
  hook('BattleLogger','OnEnemyFinish',3,function(l,d,o,reason,at)
    local names=CS.Torappu.Battle.Entity.FinishReason
    local kind=(reason==B.enum(B.get(names,'REACH_EXIT'))) and 'leak' or
      ((reason==B.enum(B.get(names,'HP_ZERO')) or reason==B.enum(B.get(names,'HP_ZERO_WITH_NO_SOURCE'))) and 'kill' or 'enemy_finish')
    self:event(l,kind,{enemyId=id(d),reason=reason,options={isSummon=B.get(o,'isSummon'),unharmful=B.get(o,'unharmful')}},at)
  end)
  hook('BattleLogger','OnSkillTrig',1,function(l,d,_,_,at) self:event(l,'skill_cast',{src=ref(d,'ally')},at) end)
  hook('BattleLogger','OnCharacterFinish',2,function(l,d,reason,_,at) self:event(l,'char_finish',{src=ref(d,'ally'),reason=reason},at) end)
  hook('BattleLogger','LogManualSpawn',4,function(l,d,direction,pos,at) self:event(l,'deploy',{src=ref(d,'ally'),position=position(pos),direction=direction},at) end)
  hook('BattleLogger','LogManualWithdraw',2,function(l,d,pos,_,at) self:event(l,'withdraw',{src=ref(d,'ally'),position=position(pos)},at) end)
  hook('BattleLogger','LogManualSkill',4,function(l,d,pos,hidden,at) self:event(l,'skill_manual',{src=ref(d,'ally'),position=position(pos),hidden=hidden~=0},at) end)
  hook('BattleLogger','LogSquadAndRandomSeed',3,function(_,data,seed,_,at)
    local squad=B.array()
    if seed>=2147483648 then seed=seed-4294967296 end
    B.each(B.get(data,'characters'),256,function(char) squad[#squad+1]={id=id(char),level=B.number(B.get(char,'level')),skillIndex=B.number(B.get(char,'skillIndex')),elitePhase=B.number(B.get(char,'evolvePhase'))} end)
    self.pending.seed,self.pending.squad=seed,squad
    if self.session then self:write({type='meta_update',seed=seed,squad=squad},at) end
  end)
  hook('Networker','_PostWithProperNetworkUtil',7,function(_,url,body,_,at) self:network(url,body,at) end,'Torappu.Network')
end
function M:configure(options) self.options=options end
function M:wantsFrame() return self.options.snapshots==true end
function M:frame()
  if not self.enabled or not self.session or self.endedAt then return end
  local c=self.controller; local _,tick=B.time(c); local interval=self.options.tickInterval or 30
  if tick and (not self.lastSnapshot or tick-self.lastSnapshot>=interval) then self.lastSnapshot=tick; self:snapshot(c) end
end
function M:enable()
  if self.enabled then return end
  self.enabled=true; self.error=nil; self.fault=false; self.pending={}; self.lastSnapshot=nil
  local ok,err=pcall(self.install,self)
  if not ok then self:disable(); error(err,0) end
  self:update()
end
function M:disable()
  self.enabled=false
  for _,code in ipairs(self.hooks) do dtnext.trace_unhook(code) end
  self.hooks={}; self:close('disabled'); self.pending={}
end
function M:snapshot(c)
  local units=B.array(); local limit=self.options.maxUnits or 256; local seen={}
  local function add(unit)
    if #units>=limit then return end
    local r=ref(unit); if r.inst and not seen[r.inst] then
      seen[r.inst]=true; r.hp=B.number(B.get(unit,'hp')); r.maxHp=B.number(B.get(unit,'maxHp'));
      r.position=position(B.get(unit,'pos',B.get(unit,'gridPosition')))
      local map=B.get(unit,'footMapPosition'); if map then r.mapPosition={x=B.number(B.get(map,'x')),y=B.number(B.get(map,'y'))} end
      local world=B.get(B.get(unit,'transform'),'position')
      if world then r.worldPosition={x=B.number(B.get(world,'x')),y=B.number(B.get(world,'y')),z=B.number(B.get(world,'z'))} end
      r.alive=B.get(unit,'isAlive'); units[#units+1]=r
    end
  end
  B.enemies(c,limit,add)
  B.each(B.get(c,'m_physicObjects'),limit,function(unit) if B.get(B.get(unit,'data'),'charId') then add(unit) end end)
  self:write({type='tick',units=units,truncated=#units>=limit})
end
function M:update()
  if self.closePending then self:close(self.closePending) end
  if not self.enabled then return end
  local status=dtnext.record('status')
  if self.session and status.id==self.session.id and status.error then
    self.error=tostring(status.error); self.fault=true; self:close('io_error'); return
  end
  local c=B.context()
  if self.session and (c~=self.controller or B.get(c,'isFinished',false)) and not self.endedAt then self.endedAt=B.clock() end
  if self.endedAt and B.clock()-self.endedAt>=10 then self:close('scene_exit') end
  if not self.session and c and B.get(c,'isPlaying',false) and not B.get(c,'isFinished',false) then self:start(c,true) end
end
return B.register(M)
