-- Opt-in prebattle compatibility for the original PC tutorial on a local-service session.
-- Run from the native main-thread bridge with a chosen loopback endpoint. This only
-- fills absent identity fields and reloads a stale native view from its own model;
-- it never writes unlocks, choices or battle results.
local endpoint=__ENDPOINT__
local B,S=DTNEXT_BATTLE,DTNEXT_STRONGHOLD_SOURCE
local function repair()
  assert(B and S and type(endpoint)=='string' and endpoint:match('^http://127%.0%.0%.1:%d+$'),
    'explicit loopback game endpoint required')
  local service=(DTNEXT_PLUGINS or {})['local-service']
  assert(service and service.endpoint==endpoint and S.localSession() and not S.context(),
    'no active local prebattle session')
  local U,T=CS.UnityEngine,CS.Torappu
  assert(U.SceneManagement.SceneManager.GetActiveScene().name=='home','not in prebattle scene')
  local AC=T.UI.AutoChess
  local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
  local function storage(o,key)
    return assert(o:GetType():GetField(key,flags),'native field unavailable: '..key)
  end
  local function value(o,key) return storage(o,key):GetValue(o) end
  local srvType=typeof(AC.Server.AutoChessService)
  local srvField=assert(srvType.BaseType.BaseType:GetField('<s_instance>k__BackingField',flags))
  local native=assert(srvField:GetValue(nil),'no active native tutorial')
  assert(native.param.activityId=='act3autochess','wrong activity')
  local mode=assert(value(native,'m_mode'))
  assert(tostring(mode:GetType().Name)=='AutoChessTrainingServiceMode','not native tutorial')
  local data=assert(value(mode,'m_teamData'))
  local team=value(data,'m_teamStatus')
  local phase=tostring(team.state)
  assert(team.modeId=='mode_training_2','wrong tutorial mode')
  local preparing=phase:match('^STRATEGY_CHOOSE:')~=nil
  if not preparing and not phase:match('^INFO_SHOW:') then
    return {status='not-in-supported-preparation-phase'}
  end
  local controllers=U.Object.FindObjectsOfType(typeof(AC.AutoChessPrepareController))
  assert(controllers.Length==1,'no unique prepare controller')
  local model=value(controllers[0],'m_model')
  assert(model.actId==native.param.activityId and model.isLocalMode and B.enum(model.modeType)==0,
    'mismatched native prepare model')
  local uid=B.get(T.Network.Networker.instance,'uid')
  assert(type(uid)=='string' and uid~='' and not uid:match('^npc_'),'missing local game UID')
  local own=assert(value(data,'m_selfStatus'))
  local players=assert(team.players)
  assert(players.Count==4,'unexpected tutorial seats')
  local uidSeen,ownSeen={},0
  for i=0,players.Count-1 do
    local p=players[i]
    if p==own then ownSeen=ownSeen+1
    else
      assert(type(p.uid)=='string' and p.uid:match('^npc_%d+$') and not uidSeen[p.uid],
        'unexpected or duplicate tutorial NPC')
      uidSeen[p.uid]=true
    end
  end
  assert(ownSeen==1,'local seat not found')
  local function compatible(id) return id==nil or id=='' or id==uid end
  local coreUID=value(data,'m_selfUID')
  assert(compatible(model.selfUid) and compatible(own.uid) and compatible(coreUID) and
    compatible(team.ownerUid),'existing identity does not match local account')
  local brief=team.strategyDecisionBrief
  local fixTurn=false
  if preparing and compatible(brief.currUID) and brief.currUID~=uid then
    local choices=brief.choices
    local seen={}
    if choices and choices.Count==3 then
      fixTurn=true
      for i=0,choices.Count-1 do
        local id=choices[i].uid
        if not id or not uidSeen[id] or seen[id] then fixTurn=false;break end
        seen[id]=true
      end
    end
  end
  local changed=model.selfUid~=uid or own.uid~=uid or coreUID~=uid or team.ownerUid~=uid or fixTurn
  if changed then
    B.privateAccess(AC.AutoChessPrepareModel)
    B.privateAccess(AC.Server.AutoChessTrainingServiceMode)
    if model.selfUid~=uid then model.selfUid=uid end
    if own.uid~=uid then own.uid=uid end
    if coreUID~=uid then storage(data,'m_selfUID'):SetValue(data,uid) end
    if fixTurn then brief.currUID=uid;team.strategyDecisionBrief=brief end
    if team.ownerUid~=uid or fixTurn then
      team.ownerUid=uid
      storage(data,'m_teamStatus'):SetValue(data,team)
    end
    mode:_OnTeamStatusChanged()
  end

  -- An early native route can construct the band view before the authenticated
  -- seat has been attached. OnDataChanged alone does not fill its cached UID.
  local refreshed=false
  if preparing and brief.currUID==uid then
    local views=U.Object.FindObjectsOfType(typeof(AC.AutoChessBandChooseState))
    if views.Length==1 and views[0].gameObject.activeInHierarchy then
      local pane=views[0]
      local bean=value(pane,'m_stateBean')
      local view=B.get(B.get(bean,'property'),'Value')
      if view and view.modeId=='mode_training_2' then
        local viewUID=value(view,'m_selfUid')
        assert(compatible(viewUID),'strategy view identity does not match local account')
        local waiting=tostring(view.currStatus):match('^WAIT_CHOOSE:')~=nil
        local unselected=view.selectedBand==nil or view.selectedBand==''
        if unselected and (viewUID~=uid or waiting) then
          view:LoadData(model)
          pane:OnDataChanged(model)
          refreshed=value(view,'m_selfUid')==uid and
            tostring(view.currStatus):match('^CHOOSING:')~=nil
        end
      end
    end
  end
  return {status=changed and 'bound-local-tutorial-identity' or 'already-bound',
    filledTurnOwner=fixTurn,refreshedBandView=refreshed}
end
local ok,result=pcall(repair)
dtnext.emit('stronghold-lab','native-tutorial-identity',
  B and B.json(ok and result or {status='refused',reason=tostring(result):sub(1,250)})
    or '{"status":"bridge-runtime-unavailable"}')
