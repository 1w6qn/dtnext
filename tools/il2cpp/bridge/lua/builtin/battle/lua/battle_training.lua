local B,T=DTNEXT_BATTLE,DTNEXT_TRAINER
local M={name='battle-training',enabled=false,intervalMs=200,options={}}
local function summarize(errors)
  local lines={}; for key,value in pairs(errors) do if value then lines[#lines+1]=key..': '..tostring(value) end end
  table.sort(lines); return #lines>0 and table.concat(lines,'; '):sub(1,1400) or nil
end
function M:configure(options)
  self.options=options; T.options=options
  if self.cleanupPending then self:disable() end
  if self.enabled then self:update() end
end
function M:enable()
  if self.cleanupPending then self:disable() end
  self.enabled=true; self.installed=true; self.error=nil; self:update()
end
function M:disable()
  self.enabled=false
  local ok,err=pcall(T.clear,T)
  self.cleanupPending=not ok; self.installed=not ok
  if not ok then self.error='训练修改尚未完全还原：'..tostring(err); error(self.error,0) end
  self.error=nil; self.syncError=nil
end
function M:wantsFrame() return self.options.noSp or self.options.infiniteAmmo or self.options.autoSkill end
function M:update()
  if not self.enabled then return end
  local errors={}; local formation=T.adapters.formation
  if formation and formation.menuSync then
    local ok,err=pcall(formation.menuSync,formation,T,self.options); if not ok then errors.formation=err end
  end
  local c=B.context()
  if c~=T.controller then
    local ok,err=pcall(T.clearBattle,T)
    if not ok then
      errors.restore=err; self.installed=true; self.syncError=summarize(errors); self.error=self.syncError; return
    end
    T.controller=c
  end
  if c and not B.get(c,'isFinished',false) and B.get(c,'isPlaying',false) then
    for _,name in ipairs({'deploy','combat'}) do
      local adapter=T.adapters[name]
      if adapter and adapter.sync then
        local ok,err=pcall(adapter.sync,adapter,T,c,self.options); if not ok then errors[name]=err end
        for key,value in pairs(adapter.errors or {}) do errors[key]=value end
      end
    end
  elseif T.controller then
    local ok,err=pcall(T.clearBattle,T); if not ok then errors.restore=err end
  end
  T:prune(); self.syncError=summarize(errors); self.error=self.syncError
end
function M:frame()
  if not self.enabled then return end
  local c=B.context()
  if c~=T.controller then return end
  local adapter=T.adapters.combat
  if c and adapter and adapter.frame then
    adapter:frame(T,c,self.options)
    local frameError=summarize(adapter.errors or {})
    self.error=self.syncError and (self.syncError..(frameError and '; '..frameError or '')) or frameError
  end
end
local battleEdits={buffUnit=true,spawnEnemy=true,convertEnemy=true}
local function localTraining(c)
  local s=(DTNEXT_PLUGINS or {})['local-service']
  return s and s.enabled==true and s.ready==true and s.synced==true and s.localLicense==true
    and type(s.endpoint)=='string' and s.endpoint:match('^http://127%.0%.0%.1:%d+$')
    and B.get(B.get(s.owner,'networkConfig'),'gameServerUrl')==s.endpoint
    and c and B.get(c,'isPlaying')==true and B.get(c,'isFinished')==false
    and B.get(c,'isOnline')==false and B.get(c,'isMultiActivePlayers')==false
    and B.get(c,'isAutoReplayOn')==false and B.enum(B.get(B.get(c,'gameMode'),'gameModeType'))==0
end
local function uid(unit)
  return B.number(B.get(unit,'uniqueId')) or B.number(B.get(unit,'instanceUid'))
end
local function idToken(s)
  return type(s)=='string' and #s<=128 and s:match('^[%w_%.:%-%/]+$')
end
local function pick(each,selector,label)
  local id=selector:match('^#(%d+)$')
  id=id and tonumber(id)
  local found,count,list=nil,0,{}
  each(function(unit,key)
    local n=uid(unit)
    if #list<8 and n then list[#list+1]=tostring(key or '?')..' #'..n end
    if n and ((id and id>0 and n==id) or (not id and key==selector)) then found=unit; count=count+1 end
  end)
  if count==1 then return found end
  if count>1 then return nil,label..'有多个同 ID 实例，请用 #'..tostring(uid(found))..' 这样的实例编号。' end
  return nil,'未找到'..label..'。场上：'..(#list>0 and table.concat(list,'、') or '无')
end
local function spawn(c,key,positions,motionName)
  local battle=CS.Torappu.Battle
  local scheduler=B.get(c,'scheduler'); local map=B.get(c,'map')
  if not scheduler or not map or type(B.get(scheduler,'SpawnEnemyNpc'))~='function' then return nil,'原生敌人调度器不可用' end
  B.privateAccess(battle.Scheduler)
  local loaded=B.get(scheduler,'m_enemyMap')
  if not loaded or not loaded:ContainsKey(key) then return nil,'该敌人未在本关加载，请用当前关卡的出怪 ID' end
  local grid=CS.Torappu.GridPosition
  local start,finish=grid(positions[1],positions[2]),grid(positions[3],positions[4])
  local motion=CS.Torappu.MotionMode[motionName=='fly' and 'FLY' or 'WALK']
  if not map:CheckPassable(motion,start) or not map:CheckPassable(motion,finish)
    or not map:CheckReachable(motion,start,finish,false) then return nil,'起点或终点不可通行，或原生地图找不到路径' end
  -- Spawn as a native NPC on a training route; do not enqueue a scripted wave.
  local enemy=scheduler:SpawnEnemyNpc(key,start,finish,motion,true,false,'',false)
  if not enemy then return nil,'原生调度器拒绝召唤' end
  return '已召唤 '..key..' #'..tostring(uid(enemy) or '?')
end
function M:editBattle(c,id,payload)
  if not localTraining(c) then return nil,'仅已同步的本机私服普通单人战斗可用；联机、代理及其他模式关闭。' end
  if type(payload)~='string' or #payload>288 then return nil,'请输入有效的训练参数' end
  local args={}; for token in payload:gmatch('%S+') do args[#args+1]=token end
  if self.editController~=c then self.editController=c; self.editCount=0 end
  if (self.editCount or 0)>=32 then return nil,'本局已达 32 次训练操作上限' end
  if id=='buffUnit' then
    if #args~=2 or not idToken(args[2]) then return nil,'格式：干员 ID 或 #实例编号 空格 Buff ID' end
    local unit,err=pick(function(visit)
      T:allies(c,function(u) visit(u,B.get(B.get(u,'data'),'charId')) end)
    end,args[1],'在场干员')
    if not unit then return nil,err end
    local buff=unit:AddBuffById(args[2],unit,nil,nil)
    if not buff then return nil,'原生引擎未附加 Buff：请确认 ID、适用目标及原生叠层限制' end
    self.editCount=self.editCount+1
    return '已附加 '..args[2]..' → #'..uid(unit)
  elseif id=='spawnEnemy' then
    if (#args~=5 and #args~=6) or not idToken(args[1])
      or (args[6] and args[6]~='walk' and args[6]~='fly') then
      return nil,'格式：敌人ID 起点行 起点列 终点行 终点列 [walk 或 fly]'
    end
    local positions={}
    for i=2,5 do
      local n=args[i]:match('^%d+$') and tonumber(args[i])
      if not n or n>255 then return nil,'行列使用 0–255 的整数（从 0 开始）' end
      positions[#positions+1]=n
    end
    if positions[1]==positions[3] and positions[2]==positions[4] then return nil,'请选择不同的起点和终点' end
    local result,err=spawn(c,args[1],positions,args[6])
    if result then self.editCount=self.editCount+1 end
    return result,err
  elseif id=='convertEnemy' then
    if #args~=1 or not args[1]:match('^#%d+$') then return nil,'输入 #实例编号；输入 #0 可查看当前可选敌人。' end
    local side=CS.Torappu.Battle.SideType
    local unit,err=pick(function(visit)
      local list=B.get(B.get(c,'unitManager'),'enemies')
      local count=B.number(B.get(list,'count',B.get(list,'Count',0))) or 0
      for i=0,math.min(count,1024)-1 do
        local u=B.get(list,i)
        if B.get(u,'isAlive')==true and B.get(u,'side')==side.ENEMY then
          visit(u,B.get(B.get(u,'data'),'key'))
        end
      end
    end,args[1],'在场敌人')
    if not unit then return nil,err end
    local scheduler=B.get(c,'scheduler')
    local n=uid(unit)
    -- A native SwitchSide action may also settle the enemy for the wave.
    -- Only do that for actors still tracked by this scheduler.
    local tracked=false
    for _,key in ipairs({'managedWaveEnemies','m_managedWaveEnemies','m_managedFinalEnemies'}) do
      B.each(B.get(scheduler,key),1024,function(e) if e==unit then tracked=true end end)
    end
    if tracked and type(B.get(scheduler,'MarkEnemyKilled'))~='function' then return nil,'当前版本无法将策反目标从敌方波次移除' end
    unit:SwitchSide(side.ALLY)
    if B.get(unit,'side')~=side.ALLY then return nil,'原生引擎未切换阵营' end
    self.editCount=self.editCount+1
    if tracked then scheduler:MarkEnemyKilled(unit,true) end
    return '已策反 #'..n..'；实际索敌以该敌人的原生能力为准'
  end
end
function M:action(id,payload)
  if not self.enabled then return nil,'请先启用战斗训练功能' end
  local c=B.context()
  if battleEdits[id] then return self:editBattle(c,id,payload) end
  local adapter=T.adapters.combat
  if id=='formationCopy' then adapter=T.adapters.formation end
  if not adapter or not adapter.action then return nil,'当前操作尚不可用' end
  return adapter:action(T,c,id)
end
return B.register(M)
