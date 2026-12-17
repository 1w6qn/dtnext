-- Deployment controls operate only on the local deck; native occupancy checks stay intact.
local B=DTNEXT_BATTLE
local D={cloneCards={},flags={},conditions={},conditionCount=0}
local groups={'deploy.cost','deploy.costReturn','deploy.count','deploy.maxCount','deploy.respawn',
  'deploy.anywhere','deploy.cooldown','deploy.unlock','deploy.duplicate','deploy.clone'}
local function flag(options,key) return options[key]==true end
local function property(object,key,default) return B.get(object,key,default) end
local function cardType()
  local deck=CS.Torappu.Battle.Deck
  B.privateAccess(deck); B.privateAccess(deck.Card); B.privateAccess(deck.CharacterCard)
  B.privateAccess(CS.Torappu.Battle.BattleCharacterData); B.privateAccess(CS.Torappu.Battle.BuildCondition)
  B.privateAccess(CS.Torappu.PeriodicTimer)
  return deck.Card
end
local function getState()
  return cardType().State
end
local function isCharacter(card)
  local data=property(card,'data')
  return data~=nil and not property(data,'isToken',false) and not property(data,'isPredefined',false)
end
local function uid(card)
  return property(card,'uniqueId',property(property(card,'data'),'uniqueId'))
end
local function markLayout(controller)
  pcall(function() controller.buildableHighLightUpdaterDirty=true end)
end
local function same(T,a,b)
  if T.same then return T.same(a,b) end
  return a==b
end
-- BuildCondition is a struct: mutate a fresh copy and reassign its owner field.
-- Never save/restore the whole struct, because unrelated stage/buff fields can change.
local function condition(T,owner,key,fields)
  local value=property(owner,key)
  if value==nil then return end
  local row=D.conditions[owner]
  if not row then row={}; D.conditions[owner]=row end
  local edits=row[key]
  if not edits then
    if D.conditionCount>=4096 then error('部署条件记录达到本场上限，未继续修改',0) end
    edits={}; row[key]=edits; D.conditionCount=D.conditionCount+1
  end
  local changed=false
  for _,field in ipairs(fields) do
    local name,target=field[1],field[2]
    local current=value[name]
    if not edits[name] then edits[name]={before=current,applied=target} end
    if not same(T,current,target) then value[name]=target; changed=true end
    edits[name].applied=target
  end
  if changed then owner[key]=value end
end
function D:restoreAnywhere(T)
  local failures={}
  local ok,err=pcall(T.restore,T,'deploy.anywhere')
  if not ok then failures[#failures+1]=tostring(err) end
  for owner,row in pairs(self.conditions) do
    local dead=B.alive and not B.alive(owner)
    for key,edits in pairs(row) do
      local restored,failure=pcall(function()
        if dead then return end
        local current=owner[key]
        if not current then error('无法读取原生部署条件，将重试清理') end
        local changed=false
        for name,edit in pairs(edits) do
          if same(T,current[name],edit.applied) and not same(T,current[name],edit.before) then
            current[name]=edit.before; changed=true
          end
        end
        if changed then owner[key]=current end
      end)
      if restored then row[key]=nil; self.conditionCount=self.conditionCount-1
      else failures[#failures+1]=tostring(failure) end
    end
    if not next(row) then self.conditions[owner]=nil end
  end
  if #failures>0 then error(table.concat(failures,'; '),0) end
end
local function applyAnywhere(T,card)
  local all=property(property(CS.Torappu,'BuildableType'),'ALL')
  if all==nil then error('当前客户端没有 BuildableType.ALL，未放宽部署条件',0) end
  local fields={{'buildableType',all},{'manuallyBuildableType',all},{'checkManuallyBuildableType',false},
    {'limitByHostAttackRange',false},{'limitByHostAbilityRange',false},{'canNotBuildInHostAttackRange',false},
    {'extraLocateRange',nil}}
  condition(T,card,'m_originBuildableCondition',fields)
  condition(T,card,'m_buildCondition',fields)
  condition(T,card,'m_additionalBuildCondition',{{'additionalBuildableType',all},{'manuallyBuildableType',all},{'checkManuallyBuildableType',false}})
  local data=property(card,'data')
  if data then
    condition(T,data,'buildCondition',fields)
    -- Tile.CheckBuildable uses this local battle-data deployment mask as well.
    if property(data,'deployPositionFromData')~=nil then T:set('deploy.anywhere',data,'deployPositionFromData',all) end
  end
end
function D:restoreClones(T,controller)
  local failures={}
  local groupOk,groupError=pcall(T.restore,T,'deploy.clone')
  if not groupOk then failures[#failures+1]=tostring(groupError) end
  local alive,active,state={},false,nil
  local scanOk,scanError=true,nil
  if next(self.cloneCards) then
    scanOk,scanError=pcall(function()
      if controller and (not B.alive or B.alive(controller)) then
        local finished=controller.isFinished
        if finished==nil then error('无法读取战斗状态，保留克隆清理记录') end
        active=not finished
      end
      if active then
        T:allies(controller,function(unit)
          if property(unit,'isAlive',false) then
            local key=property(property(unit,'data'),'uniqueId')
            if key~=nil then alive[key]=true end
          end
        end)
        state=getState()
        if not state or state.USING==nil or state.RESPAWNING==nil then error('无法读取原生卡牌状态，保留克隆清理记录') end
      end
    end)
    if not scanOk then failures[#failures+1]=tostring(scanError) end
  end
  for card,key in pairs(self.cloneCards) do
    local dead=B.alive and not B.alive(card)
    if dead then self.cloneCards[card]=nil
    elseif scanOk then
      local restored,failure=pcall(function()
        if active then
          -- A still-deployed original must not leave a free ready card after disabling.
          local timer=property(card,'m_respawnTimer')
          local remaining=0
          if timer then
            remaining=B.number(property(timer,'m_remainingTime'))
            if remaining==nil then error('无法读取再部署计时，保留克隆清理记录') end
          end
          if alive[key] or remaining>0 then
            local desired=alive[key] and state.USING or state.RESPAWNING
            card.m_remainingCnt=0
            card:ChangeStateManually(desired)
            if B.number(property(card,'m_remainingCnt'))~=0 or not same(T,property(card,'state'),desired) then
              error('原生卡牌未接受克隆状态还原，将重试')
            end
          end
        end
      end)
      if restored and groupOk then self.cloneCards[card]=nil
      elseif not restored then failures[#failures+1]=tostring(failure) end
    end
  end
  if #failures>0 then error(table.concat(failures,'; '),0) end
end
function D:restoreCost()
  local saved=self.cost
  if not saved then return end
  local restored,failure=pcall(function()
    if not saved.controller or (B.alive and not B.alive(saved.controller)) then return end
    local current=B.number(saved.controller:GetCost(saved.side))
    if current==nil then error('无法读取当前费用，保留费用还原记录') end
    if current==saved.applied then
      saved.controller:SetCost(saved.before,saved.side)
      if B.number(saved.controller:GetCost(saved.side))~=saved.before then error('原生费用未接受还原，将重试') end
    end
  end)
  if not restored then error(tostring(failure),0) end
  self.cost=nil
end
function D:sync(T,controller,options)
  cardType()
  local zero=flag(options,'zeroCost')
  local count=flag(options,'zeroDeployCount')
  local anywhere=flag(options,'deployAnywhere')
  local cooldown=flag(options,'zeroCooldown')
  local unlock=flag(options,'unlockCards')
  local duplicates=flag(options,'allowDuplicates')
  local clone=flag(options,'cloneSupport')
  if self.controller and self.controller~=controller then self:clear(T) end
  self.controller=controller
  T:restore('deploy.costReturn'); T:restore('deploy.duplicate')
  self.costUnsupported=false
  if not zero then T:restore('deploy.cost') end
  if not count then T:restore('deploy.count') end
  if not cooldown then T:restore('deploy.cooldown') end
  if not cooldown and not unlock then T:restore('deploy.respawn') end
  if not unlock then T:restore('deploy.unlock') end
  if not clone then self:restoreClones(T,controller) end
  if count~=self.flags.count or duplicates~=self.flags.duplicates or clone~=self.flags.clone then
    T:restore('deploy.maxCount')
  end
  if not anywhere then self:restoreAnywhere(T) end
  if anywhere~=self.flags.anywhere then markLayout(controller) end
  if unlock then
    T:set('deploy.unlock',controller,'disableDragCard',false)
    T:set('deploy.unlock',controller,'disableDragCardForced',false)
    T:set('deploy.unlock',controller,'disableToggleCard',false)
  end
  local state=clone and getState()
  T:cards(controller,function(card)
    if anywhere then
      -- Keep native invalid-tile, occupied-slot and overlap guards; change no validators.
      applyAnywhere(T,card)
    end
    if zero then
      T:set('deploy.cost',card,'m_rawCostScale',T:fp(0))
      T:set('deploy.cost',card,'m_costDelta',0)
      -- A stage can override raw-cost data. Report that case instead of patching every side's getter.
      local current=B.number(property(card,'cost'))
      if current~=0 then self.costUnsupported=true end
    end
    if count then
      T:set('deploy.count',card,'m_originOccupiedRemainingCharacterCnt',false)
      T:set('deploy.count',card,'m_dontOccupyDeployCnt',true)
    end
    if count or duplicates or (clone and isCharacter(card)) then
      T:set('deploy.maxCount',card,'m_dontOccupyMaxDeployCnt',true)
    end
    if cooldown then
      T:set('deploy.cooldown',card,'ignoreRespawningState',true)
      local timer=property(card,'m_respawnTimer')
      if timer then T:set('deploy.cooldown',timer,'m_remainingTime',T:fp(0)) end
    end
    if unlock then
      T:set('deploy.unlock',card,'m_notValidToBuildByCardBuff',false)
      T:set('deploy.unlock',card,'m_isExcludedFromBattle',false)
    end
    if cooldown or unlock then T:set('deploy.respawn',card,'m_respawnDisabled',false) end
    if clone and isCharacter(card) then
      local key=uid(card)
      if key~=nil then self.cloneCards[card]=key end
      T:set('deploy.clone',card,'m_remainingCnt',math.max(1,B.number(property(card,'m_remainingCnt')) or 0))
      T:set('deploy.clone',card,'state',state.READY)
    end
  end)
  if zero and self.costUnsupported then
    T:restore('deploy.cost')
  end
  if flag(options,'infiniteCost') then
    local side=controller.playerSide
    local maximum=B.number(controller:GetMaxCost(side))
    local current=B.number(controller:GetCost(side))
    if maximum==nil or current==nil then error('无法读取当前费用或费用上限，未应用无限费用',0) end
    if not self.cost or self.cost.controller~=controller or self.cost.side~=side then
      self:restoreCost(); self.cost={controller=controller,side=side,before=current}
    end
    if current<maximum then
      -- Retain the expected write even when the following native call/read fails.
      self.cost.applied=maximum; controller:SetCost(maximum,side)
    else self.cost.applied=current end
    local applied=B.number(controller:GetCost(side))
    if applied==nil then error('无法确认费用修改，保留费用还原记录',0) end
    self.cost.applied=applied
  else self:restoreCost() end
  self.flags.anywhere=anywhere; self.flags.count=count; self.flags.duplicates=duplicates; self.flags.clone=clone
  if zero and self.costUnsupported then
    error('当前关卡的费用无法通过本地卡字段归零，未启用会影响其他玩家的共享费用覆盖',0)
  end
end
function D:action() return false end
function D:clear(T)
  local failures={}
  local function attempt(fn,...)
    local ok,err=pcall(fn,...)
    if not ok then failures[#failures+1]=tostring(err) end
  end
  attempt(self.restoreClones,self,T,self.controller)
  attempt(self.restoreAnywhere,self,T)
  for _,group in ipairs(groups) do attempt(T.restore,T,group) end
  attempt(self.restoreCost,self)
  if self.flags.anywhere and self.controller then markLayout(self.controller) end
  if #failures>0 then error(table.concat(failures,'; '),0) end
  self.controller=nil; self.flags={}; self.costUnsupported=false
end
local previous=DTNEXT_TRAINER.adapters.deploy
if previous and previous~=D then
  if type(previous.clear)~='function' then error('旧部署辅助无法清理，保留旧实例',0) end
  local ok,err=pcall(previous.clear,previous,DTNEXT_TRAINER)
  if not ok then error('旧部署辅助尚未清理，保留旧实例：'..tostring(err),0) end
end
DTNEXT_TRAINER.adapters.deploy=D
return D
