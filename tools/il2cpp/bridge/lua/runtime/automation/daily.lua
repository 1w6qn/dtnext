local storyPrevious,storyOwner=nil,nil
local function storyController()
  local ok,value=pcall(function() return CS.Torappu.AVG.AVGController.instanceOrNull end)
  if ok and alive(value) then return value end
  ok,value=pcall(function() return CS.Torappu.AVG.AVGController.instance end)
  if ok and alive(value) then return value end
  local list=CS.UnityEngine.Object.FindObjectsOfType(typeof(CS.Torappu.AVG.AVGController))
  local count=tonumber(get(list,'Length')) or 0
  for index=0,math.min(count,8)-1 do
    local item=get(list,index)
    if alive(item) then return item end
  end
end
local function storyModeName(value)
  local enum=CS.Torappu.AVG.AVGStoryCache.AVGAutoMode
  if value==enum.QUICK_PLAY then return 'QUICK_PLAY' end
  if value==enum.BUTTON_AUTO then return 'BUTTON_AUTO' end
  return 'DEFAULT'
end
handlers.story_state=function(p)
  fields(p,{})
  local controller=storyController()
  if not controller then return {available=false,running=false,mode='NONE'} end
  return {available=true,running=get(controller,'isRunning')==true,mode=storyModeName(controller.autoPlayMode)}
end
handlers.story_skip=function(p)
  fields(p,{enabled=true})
  if p.enabled==nil then fail('enabled is required') end
  local enabled=bool(p.enabled,'enabled')
  local controller=storyController()
  if not controller then
    if not enabled then return {enabled=false,changed=false} end
    fail('no active story controller')
  end
  if get(controller,'isRunning')~=true then fail('story playback is not running') end
  local enum=CS.Torappu.AVG.AVGStoryCache.AVGAutoMode
  if storyOwner~=controller then storyPrevious=nil; storyOwner=controller end
  if enabled then
    if controller.autoPlayMode==enum.QUICK_PLAY then
      return {enabled=true,changed=false,mode='QUICK_PLAY'}
    end
    storyPrevious=controller.autoPlayMode
    controller.autoPlayMode=enum.QUICK_PLAY
    if controller.autoPlayMode~=enum.QUICK_PLAY then error('native story mode did not accept QUICK_PLAY',0) end
    return {enabled=true,changed=true,mode='QUICK_PLAY'}
  end
  controller.autoPlayMode=storyPrevious or enum.DEFAULT
  storyPrevious=nil
  return {enabled=false,changed=true,mode=storyModeName(controller.autoPlayMode)}
end
local function activeState(kind)
  local list=CS.UnityEngine.Object.FindObjectsOfType(typeof(kind))
  local count=tonumber(get(list,'Length')) or 0
  for index=0,math.min(count,16)-1 do
    local item=get(list,index)
    if alive(item) and get(get(item,'gameObject'),'activeInHierarchy',false)==true then return item end
  end
end
handlers.mission_claim=function(p)
  fields(p,{kind=true})
  local kinds={daily='DAILY',weekly='WEEKLY',main='MAIN'}
  if not kinds[p.kind] then fail('kind must be daily, weekly or main') end
  local enum=CS.Torappu.MissionType
  local kind=enum[kinds[p.kind]]
  if kind==nil then fail('the client has no MissionType enum') end
  if type(CS.Torappu.UI.Mission.MissionState.SendAutoConfirmMissionsRequest)~='function' then
    fail('the client has no native auto-confirm mission request')
  end
  safeCall('claim mission rewards',CS.Torappu.UI.Mission.MissionState.SendAutoConfirmMissionsRequest,kind)
  return {accepted=true,kind=p.kind,note='The native auto-confirm request was submitted; verify rewards in-game.'}
end
handlers.mail_action=function(p)
  fields(p,{action=true})
  local actions={receive_all='EventOnReceiveAllClick',remove_all='EventOnRemoveAllClick'}
  local method=actions[p.action]
  if not method then fail('action must be receive_all or remove_all') end
  local state=activeState(CS.Torappu.UI.Home.HomeMailState)
  if not state then fail('the mail screen is not open') end
  if type(get(state,method))~='function' then fail('the client has no native mail action entry') end
  safeCall('mail action',get(state,method),state)
  return {accepted=true,action=p.action,note='The native mail action was invoked; verify the mailbox in-game.'}
end
handlers.checkin_claim=function(p)
  fields(p,{})
  local state=activeState(CS.Torappu.UI.Home.HomeCheckInState)
  if not state then fail('the check-in screen is not open') end
  local battle=DTNEXT_BATTLE
  if battle and type(battle.privateAccess)=='function' then
    battle.privateAccess(CS.Torappu.UI.Home.HomeCheckInState)
  end
  local method=get(state,'_SendCheckInRequest')
  if type(method)=='function' then
    safeCall('claim check-in',method,state)
  else
    local reflected
    local ok,result=pcall(function()
      local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
      reflected=typeof(CS.Torappu.UI.Home.HomeCheckInState):GetMethod('_SendCheckInRequest',flags)
      if not reflected then error('未找到签到方法',0) end
      return reflected:Invoke(state,nil)
    end)
    if not ok then fail('the client has no native check-in request entry: '..tostring(result)) end
  end
  return {accepted=true,note='The native check-in request was submitted; verify rewards in-game.'}
end
