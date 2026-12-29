local function dictPairs(dict,limit,fn)
  if dict==nil then return end
  if type(dict)=='table' and get(dict,'GetEnumerator')==nil then
    local count=0
    for k,v in pairs(dict) do
      count=count+1; if count>limit then return end; fn(k,v)
    end
    return
  end
  local iteratorOk,iterator=pcall(function() return dict:GetEnumerator() end)
  if not iteratorOk or iterator==nil then return end
  local ok,err=pcall(function()
    local count=0
    while iterator:MoveNext() do
      count=count+1
      if count>limit then break end
      local pair=iterator.Current
      fn(pair.Key,pair.Value)
    end
  end)
  pcall(function() iterator:Dispose() end)
  if not ok then error(err,0) end
end
local function enumNumber(value)
  if type(value)=='number' then return value end
  local n=tonumber(value); if n then return n end
  local ok,result=pcall(function() return CS.System.Convert.ToInt32(value) end)
  return ok and tonumber(result) or nil
end
local function itemName(id)
  local ok,name=pcall(function() return CS.Torappu.UI.ItemUtil.GetItemName(id, CS.Torappu.ItemType.NONE) end)
  if not ok or type(name)~='string' or name=='' then
    ok,name=pcall(function() return CS.Torappu.UI.ItemUtil.GetItemName(id) end)
  end
  return ok and type(name)=='string' and name~='' and name or id
end
local function playerRoot()
  local ok,root=pcall(function() return CS.Torappu.PlayerData.instance.data end)
  if not ok then return nil,'玩家数据读取失败：'..tostring(root) end
  if not root then return nil,'玩家数据尚未就绪' end
  return root
end
-- Local-only object identity binds a reviewed task to its current player.
-- This context is never returned by an automation command.
function A.taskContext(id)
  local root,why=playerRoot()
  if not root then fail(why) end
  local status=get(root,'status')
  local uid=get(status,'uid') or get(get(get(get(CS.Torappu,'Network'),'Networker'),'instance'),'uid')
  if not status or uid==nil or tostring(uid)=='' then fail('当前档案身份不可确认') end
  local context={root=root,uid=uid}
  if id=='mail' or id=='checkin' then
    local state=activeState(id=='mail' and CS.Torappu.UI.Home.HomeMailState or CS.Torappu.UI.Home.HomeCheckInState)
    if state and get(state,'isResumed')==true then context.page=state
    else
      context.handoff=id=='mail' and '打开原生邮箱，核对附件后手动点「全部领取」'
        or '打开原生签到界面，核对当天奖励后手动签到'
    end
  elseif id=='recruit' then
    local slot=recruitContext()
    if not slot then
      context.handoff='打开原生公招槽位，设为 9 小时，在费用旁点击公招预演'
      return context
    end
    local preview=recruitAuto({dryRun=true,durationSeconds=32400,minRarity=4},slot)
    if not slot.owner or not slot.bean or not preview.minRarity or #preview.offeredSpecialTagIds~=0
      or slot.slotId~=preview.slotId then fail('特殊标签、无可用组合或公招槽已变化，请手动选择') end
    context.owner=slot.owner;context.bean=slot.bean;context.slotId=slot.slotId
    context.offered=table.concat(preview.offeredTagIds,',')
    table.sort(preview.targetTagIds)
    context.tags=table.concat(preview.targetTagIds,',')
    context.labels=table.concat(preview.targetTagNames,' / ')
    context.selection=table.concat(preview.selectedTagIds,',')
    context.duration=preview.currentDurationSeconds
    context.balance=get(status,'gold')
    if type(slot.slotId)~='number' or context.duration~=32400 then fail('请先将原生公招时长设为 9 小时，核对费用再试') end
    if #preview.targetTagNames~=#preview.targetTagIds or not utf8.len(context.labels)
      or utf8.len(context.labels)>32 or context.labels:find('[%c<>]') then fail('无法完整显示标签，请手动核对') end
    context.licenses=get(status,'recruitLicense')
    if type(context.licenses)~='number' or context.licenses<1 then fail('招聘许可不足或不可确认') end
    if #context.labels==0 then context.labels='无标签' end
  end
  return context
end
