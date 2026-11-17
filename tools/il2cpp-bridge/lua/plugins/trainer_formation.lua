-- Repeat squad members through an explicit edit, never from a polling callback.
local B=DTNEXT_BATTLE
local F={enabled=false,sourceSlot=1}
local function get(object,key,default) return B.get(object,key,default) end
local function typeName(object)
  local ok,name=pcall(function() return object:GetType().FullName end)
  return ok and tostring(name) or ''
end
local function empty(member)
  return member==nil or get(member,'isEmpty',false) or (B.number(get(member,'charInstId')) or 0)<=0
end
local function prepare()
  local U=CS.Torappu.UI
  for _,class in ipairs({U.CommonSquadHomeState,U.CommonSquadSingleSquadViewModel,
    U.CommonSquadGroupViewModel,U.CommonSquadGroupConstrainPolicy,U.CommonCharCardViewModel,
    U.DefaultCommonCharCardViewModel}) do B.privateAccess(class) end
end
function F:menuSync(_,options)
  self.enabled=options and options.allowDuplicates==true or false
  local slot=options and tonumber(options.formationSourceSlot) or 1
  self.sourceSlot=math.max(1,math.min(12,math.floor(slot or 1)))
end
function F:clearMenu()
  self.enabled=false
  -- Explicit squad edits belong to the user and remain in the native save model.
end
function F:context()
  prepare()
  local home=B.find(CS.Torappu.UI.CommonSquadHomeState)
  if not home or get(home,'isResumed')~=true
    or not get(get(home,'gameObject'),'activeInHierarchy',false) then
    return nil,'请先打开普通编队界面'
  end
  local group=get(home,'commonSquadGroupViewModel')
  local squad=get(group,'curSelectSquad')
  local plugin=get(home,'squadPlugin')
  local policy=get(group,'constrainPolicy')
  -- Event-specific, predefined, read-only and borrowed-assist squads have other contracts.
  if typeName(squad)~='Torappu.UI.DefaultCommonSquadSingleSquadViewModel'
    or typeName(plugin)~='Torappu.UI.DefaultCommonSquadPlugin'
    or typeName(policy)~='Torappu.UI.DefaultCommonSquadGroupConstrainPolicy' then
    return nil,'当前编队类型不支持复制；请使用普通可编辑编队'
  end
  local members=get(squad,'members')
  local length=B.number(get(members,'Length')) or 0
  if length<1 or length>24 then return nil,'编队槽位不可读取' end
  local ok,maximum=pcall(function() return plugin:GetSquadMaxCharCount() end)
  maximum=ok and tonumber(maximum)
  if not maximum or maximum<1 then return nil,'原生编队上限不可读取' end
  return {home=home,squad=squad,plugin=plugin,policy=policy,members=members,length=length,maximum=math.min(length,maximum)}
end
local function legacyParts(member)
  return get(member,'cardModel',get(member,'m_cardModel')),
    get(member,'editModel',get(member,'m_editModel'))
end
local function sameLegacyMember(left,right)
  local leftCard,leftEdit=legacyParts(left); local rightCard,rightEdit=legacyParts(right)
  return leftCard==rightCard and leftEdit==rightEdit
end
function F:legacyContext()
  local S=CS.Torappu.UI.Squad
  if not S or not S.SquadHomeState then return nil,nil,false end
  for _,class in ipairs({S.SquadHomeState,S.SquadHomeStateBean,S.SquadGroupViewModel,
    S.SquadViewModel,S.SquadItemStruct}) do B.privateAccess(class) end
  local home=B.find(S.SquadHomeState)
  if not home or get(home,'isResumed')~=true
    or not get(get(home,'gameObject'),'activeInHierarchy',false) then return nil,nil,false end
  local bean=get(home,'_stateBean')
  local ok,group=pcall(function() return home:GetSquadGroupViewModel() end)
  if not ok or not group or typeName(group)~='Torappu.UI.Squad.SquadGroupViewModel' then
    return nil,'普通编队模型不可读取',true
  end
  if not bean or get(bean,'isSquadImmutable')~=false or get(bean,'squadMode')~=S.SquadMode.NORMAL
    or get(group,'squadMode',get(group,'mode'))~=S.SquadMode.NORMAL then
    return nil,'只能复制普通可编辑编队，不能修改预设或代理编队',true
  end
  local property=get(bean,'squadGroupProperty')
  if not property or get(property,'Value')~=group then return nil,'普通编队绑定模型不一致',true end
  local squads=get(group,'squads'); local selected=B.number(get(group,'selectedIndex'))
  local squadCount=B.number(get(squads,'Length')) or 0
  if not selected or selected<0 or selected>=squadCount then return nil,'当前编队索引不可读取',true end
  local squad=squads[selected]
  if typeName(squad)~='Torappu.UI.Squad.SquadViewModel' then return nil,'当前编队类型不支持复制',true end
  local members=get(squad,'members'); local length=B.number(get(members,'Length')) or 0
  local cached=B.number(get(squad,'cachedMemberCount'))
  if length<1 or length>24 or not cached then return nil,'原生编队槽位不可读取',true end
  -- Ordinary squads own their fixed array. Stage-specific limits may lower it;
  -- every candidate is additionally checked through the native group policy.
  local maximum=math.min(length,12)
  local limit=B.number(get(get(bean,'m_squadMaxNumInfo'),'squadMaxMemberCount'))
  if limit and limit>0 then maximum=math.min(maximum,limit) end
  return {group=group,property=property,squad=squad,members=members,length=length,maximum=maximum,cached=cached},nil,true
end
function F:copyLegacy(context)
  local sourceIndex=self.sourceSlot-1
  if sourceIndex>=context.maximum then return nil,'来源槽超过当前编队上限' end
  local source=context.members[sourceIndex]
  local sourceCard,sourceEdit=legacyParts(source)
  local checked,isEmpty=pcall(function() return source:IsEmpty() end)
  if not checked or isEmpty~=false or not sourceCard or not sourceEdit then return nil,'指定来源槽没有可复制的自有干员' end
  local inst=B.number(get(sourceEdit,'charInstId')) or 0
  if get(source,'isPredefined')~=false or inst<=0 or B.number(get(sourceCard,'chrInstId'))~=inst
    or typeName(sourceCard)~='Torappu.UI.CharacterCardViewModel'
    or typeName(sourceEdit)~='Torappu.UI.UISquadEditCharModel' then
    return nil,'只能复制普通自有干员，不能复制预设或助战成员'
  end
  local destination=nil; local count=0
  for index=0,context.length-1 do
    local card,edit=legacyParts(context.members[index])
    if card or edit then count=count+1
    elseif not destination and index<context.maximum then
      local allowed,locked=pcall(function() return context.group:CheckIfSquadSlotLocked(context.squad,index) end)
      if not allowed or type(locked)~='boolean' then return nil,'无法验证原生槽位限制，未修改编队' end
      if not locked then destination=index end
    end
  end
  if not destination then return nil,'编队已满或空槽被原生规则锁定' end
  local snapOk,snapshot=pcall(function() return context.members:Clone() end)
  if not snapOk or not snapshot then return nil,'无法备份原生编队，未修改任何成员' end
  local success,failure=pcall(function()
    -- SquadItemStruct is a native value type. Assigning it copies the slot
    -- value while retaining this owned character's card/edit configuration.
    context.members[destination]=source
    if not sameLegacyMember(context.members[destination],source) then error('原生编队未接受复制',0) end
    for index=0,context.length-1 do
      if index~=destination and not sameLegacyMember(context.members[index],snapshot[index]) then
        error('原生规则重排了其他槽位',0)
      end
    end
    local valid=context.squad:CountValidMembers()
    if valid~=count+1 or valid>context.maximum or get(context.squad,'cachedMemberCount')~=valid then
      error('原生编队人数校验失败',0)
    end
    -- The state bean is the native local cache for this older squad page.
    -- Notify its existing binding; normal Back/Start Battle owns submission.
    context.property:NotifyUpdate()
  end)
  if not success then
    local restored,restoreError=pcall(function()
      context.squad.members=snapshot
      context.squad.cachedMemberCount=context.cached
      for index=0,context.length-1 do
        if not sameLegacyMember(context.squad.members[index],snapshot[index]) then error('编队快照校验失败',0) end
      end
      if get(context.squad,'cachedMemberCount')~=context.cached then error('编队人数快照校验失败',0) end
    end)
    if not restored then return nil,'复制失败且无法确认编队已还原，请重新打开编队检查：'..tostring(restoreError) end
    local refreshed,refreshError=pcall(function() context.property:NotifyUpdate() end)
    if not refreshed then return nil,'成员已还原，但原生编队界面刷新失败：'..tostring(refreshError) end
    return nil,tostring(failure)..'；编队已还原'
  end
  return 1
end
function F:cloneMember(source)
  -- Own the card's dictionary but keep the same character information objects.
  -- Native squad slots normally reference owned character data; duplicate slots
  -- share that character's skill/equipment selection rather than inventing data.
  local copy=CS.Torappu.UI.DefaultCommonCharCardViewModel()
  local sourceInfos=get(source,'m_charInfos'); local targetInfos=get(copy,'m_charInfos')
  if not sourceInfos or not targetInfos then error('编队成员信息不可读取',0) end
  local iterator=sourceInfos:GetEnumerator(); local count=0
  local ok,err=pcall(function()
    while iterator:MoveNext() do
      count=count+1; if count>32 then error('编队成员信息超出限制',0) end
      local pair=iterator.Current
      targetInfos:Add(pair.Key,pair.Value)
    end
  end)
  pcall(function() iterator:Dispose() end)
  if not ok then error(err,0) end
  if count==0 or get(copy,'charInstId')~=get(source,'charInstId')
    or get(copy,'skillId')~=get(source,'skillId') or get(copy,'equipId')~=get(source,'equipId') then
    error('复制模型校验失败，未修改编队',0)
  end
  return copy
end
function F:action(_,controller,id)
  if id~='formationCopy' then return nil,'未知编队操作' end
  if not self.enabled then return nil,'请先启用允许重复干员' end
  if controller and not get(controller,'isFinished',false) then return nil,'请在编队界面操作' end
  local legacy,legacyError,legacyActive=self:legacyContext()
  if legacyActive then
    if not legacy then return nil,legacyError end
    return self:copyLegacy(legacy)
  end
  local context,err=self:context(); if not context then return nil,err end
  local squad=context.squad; local sourceIndex=self.sourceSlot-1
  if sourceIndex>=context.maximum then return nil,'来源槽超过当前编队上限' end
  local source=squad:GetMember(sourceIndex)
  if empty(source) then return nil,'指定来源槽没有干员' end
  if typeName(source)~='Torappu.UI.DefaultCommonCharCardViewModel' or get(source,'isPredefined',false) then
    return nil,'只能复制普通自有干员，不能复制预设或助战成员'
  end
  local destination=squad:FindFirstEmptyMemberIndex()
  if not tonumber(destination) or destination<0 or destination>=context.maximum then return nil,'编队已满，没有可用空槽' end
  local before=squad:GetMember(destination)
  if not empty(before) then return nil,'目标槽位非空，未覆盖任何成员' end
  local checked,locked,reason=pcall(function() return context.policy:CheckIfSquadSlotLocked(destination) end)
  if not checked or type(locked)~='boolean' then return nil,'无法验证原生槽位限制，未修改编队' end
  if locked then return nil,'目标槽位被原生规则锁定'..(type(reason)=='string' and ('：'..reason) or '') end
  local copied,copy=pcall(self.cloneMember,self,source)
  if not copied then return nil,tostring(copy) end
  local snapOk,snapshot=pcall(function() return context.members:Clone() end)
  if not snapOk or not snapshot then return nil,'无法备份原生编队，未修改任何成员' end
  local saving=false
  local success,failure=pcall(function()
    squad:SetMember(destination,copy)
    for index=0,context.length-1 do
      if index~=destination and squad:GetMember(index)~=snapshot[index] then
        error('原生规则重排了其他槽位',0)
      end
    end
    if get(squad:GetMember(destination),'charInstId')~=get(source,'charInstId') then
      error('原生编队未接受复制',0)
    end
    context.home:NotifyUpdate()
    saving=true
    context.plugin:SaveSquadCache()
  end)
  if not success then
    -- A native setter can mutate before throwing, so every attempted write
    -- restores the complete snapshot, including members outside the target.
    local restored,restoreError=pcall(function()
      squad:SetMembers(snapshot)
      for index=0,context.length-1 do
        if squad:GetMember(index)~=snapshot[index] then error('编队快照校验失败',0) end
      end
    end)
    if not restored then
      return nil,'复制失败且无法确认编队已还原，请重新打开编队检查：'..tostring(restoreError)
    end
    local refreshed,refreshError=pcall(function() context.home:NotifyUpdate() end)
    -- SaveSquadCache is local native state. If its first invocation partially
    -- succeeded, write the restored model once; never submit a network request.
    local cached,cacheError=true,nil
    if saving then cached,cacheError=pcall(function() context.plugin:SaveSquadCache() end) end
    if not cached then return nil,'成员已还原，但原生编队缓存保存失败：'..tostring(cacheError) end
    if not refreshed then return nil,'成员已还原，但原生编队界面刷新失败：'..tostring(refreshError) end
    return nil,tostring(failure)..'；编队已还原'
  end
  return 1
end
local old=DTNEXT_TRAINER.adapters.formation
if old and old.clearMenu then old:clearMenu(DTNEXT_TRAINER) end
DTNEXT_TRAINER.adapters.formation=F
return F
