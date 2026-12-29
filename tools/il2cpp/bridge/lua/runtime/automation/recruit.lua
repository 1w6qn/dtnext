local function recruitContext()
  local source=DTNEXT_RECRUIT_SOURCE
  if not source or type(source.context)~='function' then fail('recruitment source is not available') end
  return safeCall('recruitment context',source.context,source)
end
handlers.recruit_state=function(p)
  fields(p,{summary=true})
  local summary=bool(p.summary,'summary',false)
  local context,reason=recruitContext(); local hub=Context.plugin('maa')
  local item=hub and hub:recruitView()
  local output={available=context~=nil,reason=reason,enabled=item and item.enabled==true or false,
    tagIds=context and array(context.tagIds),selectedTagIds=context and array(context.selectedTagIds),
    durationSeconds=context and context.durationSeconds,slotId=context and context.slotId,
    unsupportedReason=context and context.unsupportedReason,error=item and item.error}
  if not summary then output.result=item and item.result end
  return output
end
handlers.recruit_calculate=function(p)
  fields(p,{tagIds=true,selectedTagIds=true,durationSeconds=true})
  local source=DTNEXT_RECRUIT_SOURCE; local calculator=DTNEXT_RECRUIT_CALCULATOR
  if not source or type(source.load)~='function' or not calculator or type(calculator.calculate)~='function' then fail('recruitment calculator is not available') end
  local context,reason
  if p.tagIds~=nil or p.durationSeconds~=nil then
    if type(p.tagIds)~='table' then fail('tagIds must be an array') end
    integer(p.durationSeconds,0,86400,'durationSeconds'); if p.durationSeconds==nil then fail('durationSeconds is required with tagIds') end
    context={tagIds=p.tagIds,selectedTagIds=p.selectedTagIds or {},durationSeconds=p.durationSeconds}
  else
    context,reason=recruitContext(); if not context then fail(reason or 'recruitment screen is not open') end
    if context.unsupportedReason then fail(context.unsupportedReason) end
    if p.selectedTagIds~=nil then context={tagIds=context.tagIds,selectedTagIds=p.selectedTagIds,durationSeconds=context.durationSeconds} end
  end
  if context.unsupportedReason then fail(context.unsupportedReason) end
  local pool,poolError=safeCall('recruitment data',source.load,source)
  if not pool then fail(poolError or 'recruitment pool is not ready') end
  return safeCall('recruitment calculation',calculator.calculate,pool,context)
end
local function recruitTagSet(ids)
  local set={}
  for _,id in ipairs(ids or {}) do set[tostring(id)]=true end
  return set
end
local function recruitSelected(context)
  local ids={}
  for _,view in ipairs(context.tagViews or {}) do
    if view.selected then ids[#ids+1]=view.tagId end
  end
  table.sort(ids)
  return ids
end
local function recruitRefresh()
  local context,reason=recruitContext()
  if not context then fail(reason or 'recruitment screen is closed or unreadable') end
  return context
end
local function recruitToggle(context,view)
  local owner,bean=context.owner,context.bean
  if owner and type(get(owner,'EventOnTagClick'))=='function' then
    return safeCall('toggle recruitment tag',owner.EventOnTagClick,owner,view.index)
  end
  if bean and type(get(bean,'TryToggleTag'))=='function' then
    return safeCall('toggle recruitment tag',bean.TryToggleTag,bean,view.index)
  end
  fail('the client has no native recruitment tag toggle entry')
end
local function recruitRequest(context,expectedSeconds)
  local bean=context.bean
  if not bean or type(get(bean,'ParseNormalGachaRequest'))~='function' then return nil end
  local ok,request=pcall(function() return bean:ParseNormalGachaRequest() end)
  if not ok or not request then return nil end
  local tags={}
  local list=get(request,'tagList')
  local count=tonumber(get(list,'Length',get(list,'Count',0))) or 0
  for index=0,math.min(count,8)-1 do
    local value=tonumber(get(list,index))
    if value~=nil then tags[#tags+1]=value end
  end
  local raw=tonumber(get(request,'duration'))
  -- The native config uses milliseconds; the server contract uses seconds.
  local seconds=raw==expectedSeconds and raw or (raw and raw/1000)
  return {slotId=get(request,'slotId'),durationSeconds=seconds,
    tagIds=array(tags),specialTagId=get(request,'specialTagId')}
end
local function recruitAuto(p,expected)
  fields(p,{dryRun=true,durationSeconds=true,minRarity=true})
  local dryRun=bool(p.dryRun,'dryRun',true)
  local duration=integer(p.durationSeconds,3600,32400,'durationSeconds',32400)
  local minRarity=integer(p.minRarity,3,6,'minRarity',4)
  local function current()
    local c=recruitRefresh()
    if expected and (c.owner~=expected.owner or c.bean~=expected.bean or c.slotId~=expected.slotId
      or #c.tagIds~=#expected.tagIds) then fail('recruitment slot changed before submission') end
    if expected then
      for i,id in ipairs(expected.tagIds) do
        if c.tagIds[i]~=id then fail('recruitment tags changed before submission') end
      end
    end
    return c
  end
  local context=current()
  if context.unsupportedReason then fail(context.unsupportedReason) end
  local source=DTNEXT_RECRUIT_SOURCE; local calculator=DTNEXT_RECRUIT_CALCULATOR
  if not source or type(source.load)~='function' or not calculator or type(calculator.calculate)~='function' then
    fail('recruitment data or calculator is not available')
  end
  local pool,poolError=safeCall('recruitment data',source.load,source)
  if not pool then fail(poolError or 'recruitment pool is not ready') end
  local calculation=safeCall('recruitment calculation',calculator.calculate,pool,
    {tagIds=context.tagIds,selectedTagIds=context.selectedTagIds,durationSeconds=duration})
  if type(calculation)~='table' or calculation.available~=true then
    fail(calculation and calculation.reason or 'recruitment calculation is unavailable')
  end
  local special={}
  for id in pairs(pool.specialRules or {}) do special[tostring(id)]=true end
  local plan=nil
  for _,row in ipairs(calculation.rows or {}) do
    local blocked=false
    for _,id in ipairs(row.tagIds or {}) do
      if special[tostring(id)] then blocked=true; break end
    end
    if not blocked and (row.minRarity or 0)>=minRarity then plan=row; break end
  end
  local targetIds,targetNames={},{}
  if plan then
    for _,id in ipairs(plan.tagIds) do targetIds[#targetIds+1]=tonumber(id) or id end
    for _,name in ipairs(plan.tagNames or {}) do targetNames[#targetNames+1]=name end
  end
  local offeredSpecial={}
  for _,id in ipairs(context.tagIds) do if special[tostring(id)] then offeredSpecial[#offeredSpecial+1]=id end end
  local sample={}
  if plan then
    for index=1,math.min(#plan.candidates,8) do sample[#sample+1]=plan.candidates[index] end
  end
  local output={dryRun=dryRun,slotId=context.slotId,currentDurationSeconds=context.durationSeconds,
    durationSeconds=duration,offeredTagIds=array(context.tagIds),selectedTagIds=array(recruitSelected(context)),
    targetTagIds=array(targetIds),targetTagNames=array(targetNames),
    minRarity=plan and plan.minRarity,maxRarity=plan and plan.maxRarity,
    candidateCount=plan and plan.count,candidateSample=array(sample),
    offeredSpecialTagIds=array(offeredSpecial),
    condition=calculation.condition,poolCount=calculation.poolCount}
  if dryRun then return output end
  if #offeredSpecial>0 then fail('special recruitment tag present; slot left untouched') end
  if not plan then fail('no tag combination meets the requested minimum rarity; slot left untouched') end
  if not context.owner or not context.bean then fail('recruitment screen model is not ready') end
  if duration~=context.durationSeconds then
    local bean=context.bean
    if type(get(bean,'ModifyTime'))~='function' then fail('the client has no native recruitment duration entry') end
    safeCall('adjust recruitment duration',bean.ModifyTime,bean,(duration-context.durationSeconds)*1000)
    context=current()
    if context.durationSeconds~=duration then
      fail('recruitment duration was not accepted: current '..tostring(context.durationSeconds)..' seconds')
    end
  end
  local target=recruitTagSet(targetIds)
  for _,view in ipairs(context.tagViews or {}) do
    if view.selected and not target[tostring(view.tagId)] then recruitToggle(context,view) end
  end
  context=current()
  for _,view in ipairs(context.tagViews or {}) do
    if not view.selected and target[tostring(view.tagId)] then recruitToggle(context,view) end
  end
  context=current()
  local actual=recruitSelected(context); local actualSet=recruitTagSet(actual)
  if #actual~=#targetIds then fail('recruitment tag count did not match; nothing was submitted') end
  for _,id in ipairs(targetIds) do
    if not actualSet[tostring(id)] then fail('recruitment tag selection did not apply; nothing was submitted') end
  end
  local bean=context.bean
  local check=get(bean,'CheckResourceToBuild')
  if type(check)~='function' then fail('the client has no native recruitment resource check') end
  local reason=safeCall('verify recruitment resources',check,bean)
  if type(reason)~='string' then fail('native recruitment resource check returned an unexpected value') end
  if reason~='' then fail('recruitment resources are insufficient: '..reason) end
  output.request=recruitRequest(context,duration)
  local request=output.request
  local specialTag=request and tonumber(request.specialTagId)
  if not request or request.slotId~=context.slotId or request.durationSeconds~=duration
    or (specialTag~=0 and specialTag~=-1) or #request.tagIds~=#targetIds then
    fail('native recruitment request does not match the plan; nothing was submitted')
  end
  local requestTags=recruitTagSet(request.tagIds)
  for _,id in ipairs(targetIds) do
    if not requestTags[tostring(id)] then fail('native recruitment request has unexpected tags') end
  end
  local confirm=get(context.owner,'EventOnConfirmClick')
  if type(confirm)~='function' then fail('the client has no native recruitment start entry') end
  safeCall('start recruitment',context.owner.EventOnConfirmClick,context.owner)
  output.started=true
  output.confirmed=get(bean,'isConfirmed')==true
  output.note='The native start entry was invoked; verify the slot state.'
  return output
end
handlers.recruit_auto=function(p)
  local hub=Context.plugin('maa')
  if p.dryRun==false and hub and hub:recruitBusy() then fail('a native recruitment queue is running') end
  return recruitAuto(p)
end
function A.recruitPlan(p,expected) return recruitAuto(p,expected) end
