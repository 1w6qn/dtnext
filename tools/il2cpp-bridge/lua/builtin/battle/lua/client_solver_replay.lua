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
local function logMatches(row,old)
  local sign,pos=get(row,'signiture'),get(row,'pos')
  return required(row,'op')==old.op and required(row,'timestamp')==old.timestamp
    and required(sign,'uniqueId')==old.uid and get(sign,'charId')==old.charId
    and required(pos,'row')==old.row and required(pos,'col')==old.col
    and (old.op~=0 or required(row,'direction')==old.facing)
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
  assert(j.status=='observed_finish' and j.nativeResult==1 and #j.operations>0,
    'only the last native win with recorded actions can be rechecked')
  assert(get(c,'isFinished')==true and id==j.id and required(c,'randomSeed')==j.seed,
    'original practice is no longer open')
  local expected=V.outcome(c)
  assert(expected.result==j.nativeResult and expected.rank==j.nativeRank and expected.life==j.life
    and expected.kills==j.kills and expected.leaks==j.leaks,'original practice result changed')
  local journal=c.logger:AchieveJournal(c)
  local logs=assert(journal.logs,'native solution journal unavailable')
  assert(required(logs,'Count')==#j.operations and required(journal,'randomSeed')==j.seed,
    'original journal does not match captured solution')
  local copy=CS.System.Activator.CreateInstance(logs:GetType())
  for i=1,#j.operations do
    assert(logMatches(logs[i-1],j.operations[i]),'source journal operation differs')
    copy:Add(logs[i-1])
  end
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
    v.controller=c
    restore(v)
    v.deadline=now+600
  else
    assert(same(c,v.controller),'recheck controller was replaced')
  end
  j.replayTick=tick
  assert(get(c,'isAutoReplayOn')==true and c:IsAutoBattleUnsync()==false,'native replay desynchronized')
  local pending,retry=queues(v,c)
  assert(retry==0 and pending>=0 and pending<=(v.remaining or v.count),
    'native replay has unresolved or foreign operations')
  if v.remaining and pending<v.remaining then
    assert(S.owns(v,c),'native replay consumed actions outside the requested speed')
  end
  v.remaining=pending
  if not v.seenFull then
    assert(pending==v.count,'could not observe the full native replay queue before consumption')
    local native=v.waiting:ToArray()
    assert(required(native,'Length')==v.count,'native queue copy has wrong length')
    for i=1,v.count do
      assert(logMatches(native[i-1],j.operations[i]),'native replay queue does not match recorded operations')
    end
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
    for key,value in pairs(v.expected) do
      assert(actual[key]==value,'native recheck result differs: '..key)
    end
    return true
  end
end
DTNEXT_CLIENT_SOLVER_REPLAY=V
return V
