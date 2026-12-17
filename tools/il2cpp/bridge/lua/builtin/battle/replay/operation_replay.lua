-- Re-run the last observed win in a fresh native scene. Never simulate a tick.
local B,S=DTNEXT_BATTLE,DTNEXT_CLIENT_SOLVER_SPEED
local V={}
local function get(o,k) return B.get(o,k) end
local function number(v) return B.number(v) or B.enum(v) end
local function same(a,b)
  return a~=nil and b~=nil and (a==b or CS.System.Object.ReferenceEquals(a,b))
end
local function required(o,k)
  return assert(number(get(o,k)),'native replay field unavailable: '..k)
end
function V.outcome(c)
  local scheduler=get(c,'scheduler')
  return {result=required(c,'gameResult'),rank=required(c,'battleRank'),
    life=assert(number(c:GetLifePoint(c.playerSide)),'native result life unavailable'),
    kills=required(scheduler,'killedEnemiesCnt'),leaks=required(scheduler,'validMissedEnemiesCnt')}
end
function V.canVerify(j)
  if j.status~='observed_finish' or j.nativeResult~=1 or j.firstDivergence then return false end
  if j.plan then return j.goalMet==true and #j.operations==#j.plan.actions end
  return #j.operations>0
end
function V.operation(row)
  local sign,pos=get(row,'signiture'),get(row,'pos')
  local op=required(row,'op')
  return {op=op,timestamp=required(row,'timestamp'),uid=required(sign,'uniqueId'),charId=get(sign,'charId'),
    row=required(pos,'row'),col=required(pos,'col'),facing=op==0 and required(row,'direction') or nil}
end
function V.matches(actual,old)
  return actual.op==old.op and (old.timestamp==nil or actual.timestamp==old.timestamp)
    and actual.uid==old.uid and actual.charId==old.charId and actual.row==old.row and actual.col==old.col
    and (old.op~=0 or actual.facing==old.facing)
end
function V.checkJournal(j,logs)
  local n=number(get(logs,'Count') or get(logs,'Length'))
  assert(n==#j.operations,'native journal length differs from captured operations')
  for i,old in ipairs(j.operations) do
    j.journalIndex=i
    local actual=V.operation(logs[i-1])
    j.observedOperation=actual
    assert(V.matches(actual,old),'native journal differs at action '..i)
    j.journalIndex,j.observedOperation=nil,nil
  end
end
local function ownsInput(v,input)
  return get(input,'battleId')==v.id and get(input,'isAutoBattle')==true
    and same(get(get(input,'autoBattleJournal'),'logs'),v.logs)
end
local function restore(v)
  if not v.leased then return end
  local input=v.host.input
  if ownsInput(v,input) then
    input.autoBattleJournal=v.original
    input.isAutoBattle=false
    v.host.input=input
    assert(not v.host.input.isAutoBattle,'could not restore original practice input')
  else
    assert(get(input,'battleId')~=v.id or get(input,'isAutoBattle')==false,
      'another replay replaced the practice input')
  end
  v.leased=false
end
function V.cancel(v)
  -- The new scene can already be live before the plugin sees its first
  -- frame. Claim it only while the input still proves this lease owns it.
  local found,c=pcall(function()
    if v.controller then return v.controller end
    local current=B.context()
    if ownsInput(v,v.host.input) and current and not same(current,v.old)
      and same(get(current,'levelData') or get(current,'m_levelData'),v.level)
      and get(current,'isAutoReplayOn')==true and required(current,'randomSeed')==v.seed then
      return current
    end
  end)
  local restored,err=pcall(restore,v)
  local stopped,stopErr=pcall(function()
    if found and c and B.alive(c) and get(c,'isAutoReplayOn')==true
      and get(c,'isFinished')==false then c:CancelAutoReplayIfOn() end
  end)
  if not restored then return tostring(err) end
  if not stopped then return tostring(stopErr) end
end
function V.prepare(j,c,ui,level,id,host)
  assert(V.canVerify(j),'no confirmed native win eligible for replay')
  assert(get(c,'isFinished')==true and id==j.id and required(c,'randomSeed')==j.seed,
    'original practice is no longer open')
  local expected=V.outcome(c)
  assert(expected.result==j.nativeResult and expected.rank==j.nativeRank and expected.life==j.life
    and expected.kills==j.kills and expected.leaks==j.leaks,'original practice result changed')
  local journal=c.logger:AchieveJournal(c)
  local logs=assert(journal.logs,'native solution journal unavailable')
  assert(required(journal,'randomSeed')==j.seed,'original journal seed changed')
  V.checkJournal(j,logs)
  local copy=CS.System.Activator.CreateInstance(logs:GetType())
  for i=1,#j.operations do copy:Add(logs[i-1]) end
  journal.logs=copy
  local meta=journal.metadata
  -- Disable time-driven native replay finish; require real engine settlement.
  meta.standardPlayTime=86400
  journal.metadata=meta
  local entry=host.input
  local v={host=host,id=id,level=level,old=c,oldUi=ui,logs=copy,
    journal=journal,original=entry.autoBattleJournal,expected=expected,
    deadline=B.clock()+45,leased=false,seenFull=false,count=#j.operations,seed=j.seed}
  return v
end
function V.restart(v)
  local input=v.host.input
  assert(input.battleId==v.id and input.isAutoBattle==false,'practice input changed before replay')
  input.autoBattleJournal=v.journal
  input.isAutoBattle=true
  v.leased=true
  v.host.input=input
  assert(ownsInput(v,v.host.input),'native replay did not take ownership of practice input')
  v.oldUi:PrepareThenRestartGame()
end
local function queues(v,c)
  if not v.waiting or not v.retry then
    local replay=assert(get(c,'replayController'),'native replay controller unavailable')
    local flags=CS.System.Enum.ToObject(typeof(CS.System.Reflection.BindingFlags),60)
    local t=replay:GetType()
    v.waiting=assert(t:GetField('m_pendingLogs',flags)):GetValue(replay)
    v.retry=assert(t:GetField('m_readyLogs',flags)):GetValue(replay)
  end
  return required(v.waiting,'Count'),required(v.retry,'Count')
end
function V.advance(j,c,ui,level,id,host,tick,presentation)
  local v=j.verification
  local now=B.clock()
  assert(now<v.deadline,'native recheck timed out')
  assert(same(host,v.host) and id==v.id and same(level,v.level),'practice changed during recheck')
  if same(c,v.old) or same(ui,v.oldUi) then return end
  if get(c,'haveGameLoaded')~=true then return end
  if not v.controller then
    assert(ownsInput(v,host.input) and get(c,'isAutoReplayOn')==true
      and required(c,'randomSeed')==j.seed,'native replay did not use the intended journal and seed')
    if j.plan then
      assert(tick<=30 and get(c,'isFinished')==false and number(c:GetLifePoint(c.playerSide))==j.plan.maxLife,
        'replay did not start from the planned initial state')
      DTNEXT_CLIENT_SOLVER_PLAN.verify(j.plan,c,host,j.operations)
    end
    v.controller=c
    restore(v)
    v.deadline=now+600
  else
    assert(same(c,v.controller),'recheck controller was replaced')
  end
  j.replayTick=tick
  assert(get(c,'isAutoReplayOn')==true and c:IsAutoBattleUnsync()==false,'native replay desynchronized')
  if v.count==0 then
    assert(required(get(get(c,'logger'),'m_logs'),'Count')==0,'unexpected operation in empty replay')
  end
  local pending,retry=queues(v,c)
  assert(retry==0 and pending>=0 and pending<=(v.remaining or v.count),
    'native replay has unresolved or foreign operations')
  if v.remaining and pending<v.remaining then
    assert(S.owns(v,c),'native replay consumed actions outside the requested speed')
  end
  v.remaining=pending
  if not v.seenFull then
    assert(pending==v.count,'could not observe the full native replay queue before consumption')
    V.checkJournal(j,v.waiting:ToArray())
    v.seenFull=true
  end
  if get(c,'isFinished')==false then
    local story=presentation and presentation()
    if story or get(ui,'isPaused')~=false or get(c,'isPlaying')~=true then
      local speedError=S.release(v)
      assert(not speedError,speedError)
    elseif get(c,'isPlaying')==true and get(ui,'isPaused')==false then
      j.replaySpeed=S.ensure(v,c,j.requestedSpeed)
    end
  end
  if get(c,'isFinished')==true then
    assert(pending==0 and j.replaySpeed==j.requestedSpeed,'native replay did not prove execution at the requested speed')
    local actual=V.outcome(c)
    j.replayOutcome=actual
    for _,key in ipairs({'result','rank','life','kills','leaks'}) do
      assert(actual[key]==v.expected[key],'native recheck result differs: '..key)
    end
    return true
  end
end
DTNEXT_CLIENT_SOLVER_REPLAY=V
return V
