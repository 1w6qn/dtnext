-- Resume a missed UI-ready notification in the existing local PC guide.
-- Main-thread, explicit invocation only. Never starts/restarts a guide or records progress.
local endpoint=__ENDPOINT__
local function resume()
  local svc=(DTNEXT_PLUGINS or {})['local-service']
  assert(type(endpoint)=='string' and endpoint:match('^http://127%.0%.0%.1:%d+$')
    and svc and svc.endpoint==endpoint and svc.synced,'active loopback session required')
  local U,T=CS.UnityEngine,CS.Torappu
  assert(U.SceneManagement.SceneManager.GetActiveScene().name=='home','expected preparation scene')
  local go=U.GameObject.Find('PersistObjects/AVG/AVGController(Clone)')
  local controller=go and go:GetComponent(typeof(T.AVG.AVGController))
  local id='activities/autochess/Guide/mode_training_2/guide_auto_chess_mode_training_2_band'
  if not controller or not controller.isRunningTutorial or controller.storyId~=id then
    return 'no-matching-guide'
  end

  local AC=T.UI.AutoChess
  local panels=U.Object.FindObjectsOfType(typeof(AC.AutoChessBandChooseState))
  assert(panels.Length==1 and panels[0].gameObject.activeInHierarchy,'band UI has not routed')
  local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
  local function get(obj,key)
    return assert(obj:GetType():GetField(key,flags),'native field unavailable: '..key):GetValue(obj)
  end
  local commandIndex=get(controller,'m_executeIndex')
  if commandIndex~=1 then return 'already-past-route-wait' end
  local story=get(controller,'m_story')
  local cmd=get(story,'commands')[commandIndex]
  local signal='auto_chess_band_routed'
  assert(get(cmd,'command')=='tutorial' and get(cmd,'param'):get_Item('waitForSignal')==signal,
    'unexpected tutorial command')
  local receipt=DTNEXT_TUTORIAL_ROUTE_RECEIPT
  if receipt and receipt.controller==controller and receipt.story==story and receipt.index==commandIndex then
    return 'already-notified'
  end
  local prepares=U.Object.FindObjectsOfType(typeof(AC.AutoChessPrepareController))
  assert(prepares.Length==1 and prepares[0].gameObject.activeInHierarchy,'no active preparation page')
  local model=assert(get(prepares[0],'m_model'))
  assert(model.isLocalMode and model.actId=='act3autochess','not the local tutorial page')
  local B=assert(DTNEXT_BATTLE)
  local bean=get(panels[0],'m_stateBean')
  local view=B.get(B.get(bean,'property'),'Value')
  assert(view and view.modeId=='mode_training_2','not the expected tutorial view')
  if not tostring(view.currStatus):match('^CHOOSING:') then return 'band-choices-not-ready' end
  local buttons=panels[0].gameObject:GetComponentsInChildren(typeof(U.UI.Button),false)
  local ready=false
  for i=0,buttons.Length-1 do
    local button=buttons[i]; local parent=button.transform.parent
    if parent and parent.name=='prefab_auto_chess_band_item(Clone)' and button:IsInteractable() then
      ready=true;break
    end
  end
  if not ready then return 'band-target-not-ready' end
  -- Retain a receipt for this one native instance, not a global skip flag.
  -- Store it before the call because native progress may advance immediately.
  DTNEXT_TUTORIAL_ROUTE_RECEIPT={controller=controller,story=story,index=commandIndex}
  controller:RaiseSignal('tutorial',signal)
  return 'reported-already-routed'
end
local ok,status=pcall(resume)
dtnext.emit('stronghold-lab','tutorial-route-resume',tostring(status))
if not ok then error(status,0) end
