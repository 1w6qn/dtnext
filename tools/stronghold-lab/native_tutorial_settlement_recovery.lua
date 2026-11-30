-- Recover a local PC training settlement that aborted before it became visible.
-- Only amend the native view model. Never submit or modify a battle record.
local function recover()
  local endpoint=__ENDPOINT__
  local svc=(DTNEXT_PLUGINS or {})['local-service']
  assert(type(endpoint)=='string' and endpoint:match('^http://127%.0%.0%.1:%d+$')
    and svc and svc.synced and svc.endpoint==endpoint,'active loopback session required')
  local U,T=CS.UnityEngine,CS.Torappu;local A=T.UI.AutoChess
  local F=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
  local function get(o,n) return assert(o:GetType():GetField(n,F),'missing field '..n):GetValue(o) end
  local B=assert(DTNEXT_BATTLE)
  assert(U.SceneManagement.SceneManager.GetActiveScene().name=='home')
  local x=U.Object.FindObjectsOfType(typeof(A.AutoChessPrepareController));assert(x.Length==1)
  local m=get(x[0],'m_model');assert(m.isLocalMode and m.actId=='act3autochess')
  local eng=get(x[0],'_stateEngine');local p=eng:GetFrontState()
  if not p or tostring(p:GetType().Name)~='AutoChessSettleGameState' then return 'not-in-settlement' end
  if p.gameObject.activeInHierarchy then return 'settlement-already-visible' end
  assert(eng:IsTransitting() and not p.gameObject.activeSelf and p.transform.parent.gameObject.activeInHierarchy,
    'no stranded settlement entry')
  local serviceType=typeof(A.Server.AutoChessService)
  local s=assert(serviceType.BaseType.BaseType:GetField('<s_instance>k__BackingField',F):GetValue(nil))
  local mode=get(s,'m_mode');assert(tostring(mode:GetType().Name)=='AutoChessTrainingServiceMode' and s.param.activityId==m.actId)
  local training=get(mode,'m_teamData');local team=get(training,'m_teamStatus');local own=get(training,'m_selfStatus')
  local uid=B.get(T.Network.Networker.instance,'uid')
  assert(type(uid)=='string' and uid~='' and own.uid==uid and (not m.selfUid or m.selfUid=='' or m.selfUid==uid))
  assert(team.modeId=='mode_training_2' and team.players.Count==4)
  local npcs={}
  local ownSeats=0
  for i=0,team.players.Count-1 do
   local q=team.players[i]
   if q==own then ownSeats=ownSeats+1
   else assert(q.uid and q.uid:match('^npc_%d+$') and not npcs[q.uid]);npcs[q.uid]=true end
  end
  assert(ownSeats==1,'invalid native local seat')
  B.privateAccess(A.AutoChessSettleGameState)
  local result=p:_LoadSettleDataFromTrainingBattle(m.actId)
  assert(result and result.gameFinished and result.modeId==team.modeId and result.teamInfo.Count==4)
  local found
  for i=0,result.teamInfo.Count-1 do
   local row=result.teamInfo[i]
   if not row.uid or row.uid=='' then assert(not found and row.uidIndex==0);found=i
   else assert(npcs[row.uid],'unexpected result identity');npcs[row.uid]=nil end
  end
  assert(found and next(npcs)==nil,'missing row not unique')
  local row=result.teamInfo[found]
  row.uid=uid
  assert(result.teamInfo[found].uid==uid,'settle view uid did not bind')
  B.privateAccess(A.AutoChessPrepareModel)
  m.selfUid=uid
  p:_LoadFromSettleData(result)
  local impl=get(eng,'m_engineImpl')
  assert(eng:GetFrontState()==p and eng:IsTransitting())
  B.privateAccess(T.UI.StateEngineImpl)
  impl:_UnlockTransition()
  assert(not eng:IsTransitting(),'native settlement lock did not clear')
  p.gameObject:SetActive(true)
  assert(p.gameObject.activeInHierarchy,'settlement panel did not become visible')
  return 'native-settlement-restored'
end

local ok,status=pcall(recover)
dtnext.emit('stronghold-lab','tutorial-settlement-recovery',tostring(status):sub(1,400))
if not ok then error(status,0) end
