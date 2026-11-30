-- One-shot local PC recovery for a stranded native Band -> DIY UI transition.
-- Run twice, at least eight seconds apart. This changes only the local view;
-- the original native training service must have already entered DIY_CHOOSE.
local endpoint=__ENDPOINT__
local function recover()
  local svc=(DTNEXT_PLUGINS or {})['local-service']
  assert(type(endpoint)=='string' and endpoint:match('^http://127%.0%.0%.1:%d+$')
    and svc and svc.endpoint==endpoint and svc.synced,'active loopback session required')
  local U,T=CS.UnityEngine,CS.Torappu
  if U.SceneManagement.SceneManager.GetActiveScene().name~='home' then return 'not-in-preparation' end
  local go=U.GameObject.Find('PersistObjects/AVG/AVGController(Clone)')
  local ctrl=go and go:GetComponent(typeof(T.AVG.AVGController))
  local storyId='activities/autochess/Guide/mode_training_2/guide_auto_chess_mode_training_2_diy'
  if not ctrl or not ctrl.isRunningTutorial or ctrl.storyId~=storyId then return 'no-matching-guide' end

  local AC=T.UI.AutoChess
  local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
  local function get(o,name)
    return assert(o:GetType():GetField(name,flags),'missing native field: '..name):GetValue(o)
  end
  if get(ctrl,'m_executeIndex')~=1 then return 'already-past-route-wait' end
  local story=get(ctrl,'m_story')
  local command=get(story,'commands')[1]
  assert(get(command,'command')=='tutorial'
    and get(command,'param'):get_Item('waitForSignal')=='auto_chess_diy_routed','unexpected guide command')

  local serviceType=typeof(AC.Server.AutoChessService)
  local service=assert(serviceType.BaseType.BaseType:GetField('<s_instance>k__BackingField',flags):GetValue(nil))
  local mode=assert(get(service,'m_mode'))
  assert(service.param.activityId=='act3autochess'
    and tostring(mode:GetType().Name)=='AutoChessTrainingServiceMode','not native local tutorial')
  local team=get(get(mode,'m_teamData'),'m_teamStatus')
  if team.modeId~='mode_training_2' or not tostring(team.state):match('^DIY_CHOOSE:') then
    return 'native-team-not-in-diy'
  end

  local pages=U.Object.FindObjectsOfType(typeof(AC.AutoChessPrepareController))
  assert(pages.Length==1,'no unique preparation page')
  local page=pages[0]
  local model=get(page,'m_model')
  assert(page.gameObject.activeInHierarchy and model.isLocalMode and model.actId==service.param.activityId,
    'not matching the native preparation view')
  local target=get(page,'m_lastStateViewType')
  local engine=get(page,'_stateEngine')
  local front=engine:GetFrontState()
  local from=get(page,'m_stateTransRouteFrom')
  if not tostring(target):match('^DIY_CHOOSE_STATE:') or not tostring(from):match('^BAND_CHOOSE_STATE:')
    or not front or tostring(front:GetType().Name)~='AutoChessBandChooseState' or not engine:IsTransitting() then
    return 'expected-stalled-ui-route-not-present'
  end
  local anim=get(get(get(front,'_leaveAnim'),'animationWrapper'),'m_target')
  if not anim or anim.isPlaying or not tostring(get(front,'m_cachedStatus')):match('^CHOOSING:') then
    return 'current-view-is-not-stale'
  end

  local impl=get(engine,'m_engineImpl')
  local stack=get(impl,'m_stateStack')
  local top=stack:Peek()
  assert(get(top,'m_state')==front,'front state does not match native stack')
  local transition=get(page,'m_stateTransCoroutine')
  local now=U.Time.realtimeSinceStartup
  local last=DTNEXT_TUTORIAL_DIY_RECOVERY
  if not last or last.ctrl~=ctrl or last.story~=story or last.page~=page or last.front~=front
    or last.transition~=transition or last.depth~=stack.Count then
    DTNEXT_TUTORIAL_DIY_RECOVERY={
      ctrl=ctrl,story=story,page=page,front=front,transition=transition,depth=stack.Count,ts=now,
    }
    return 'observed-stale-transition'
  end
  if last.attempted then return 'already-attempted-for-this-guide' end
  if now-last.ts<8 then return 'waiting-for-native-route' end

  local B=assert(DTNEXT_BATTLE)
  B.privateAccess(AC.AutoChessPrepareController)
  B.privateAccess(T.UI.StateEngineImpl)
  local dest=page:_GetStateTypeFromViewType(target)
  assert(dest and tostring(dest.Name)=='AutoChessDiyChooseState' and engine:CheckIfStateRegistered(dest),
    'registered DIY destination unavailable')
  last.attempted=true
  page:_ClearStateTransCoroutine()
  impl:_UnlockTransition()
  assert(not engine:IsTransitting(),'native transition lock did not clear')
  -- The native state engine shows the real view and emits its own routed signal.
  assert(engine:ReplaceTop(dest,T.UI.StateReplaceTransMode.REPLACE_MODE),'native DIY route refused')
  return 'native-diy-route-accepted'
end

local ok,status=pcall(recover)
dtnext.emit('stronghold-lab','tutorial-diy-recovery',tostring(status):sub(1,400))
if not ok then error(status,0) end
