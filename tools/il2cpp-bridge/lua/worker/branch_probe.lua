-- Native branch experiment; read the real replay queues and never touch an account.
local function countUnits(c)
 local chars=c.unitManager.characters
 local n=chars.count or chars.Count
 local out={}
 for i=0,n-1 do local u=chars[i]
  if u and u.isAlive and u.playerSide==c.playerSide then
   local d=u.data
   out[#out+1]={id=d.charId,unit=u}
  end
 end
 return out
end
local startedAt=battleClock.fixedFrameCnt
local replay=assert(controller.replayController)
local queued=assert(replay:GetType():GetField('m_pendingLogs',flags):GetValue(replay))
local ready=assert(replay:GetType():GetField('m_readyLogs',flags):GetValue(replay))
local total=queued.Count
assert(total>=2 and ready.Count==0 and startedAt==0,'invalid initial replay')
local ticks=0
local function step()
 assert(controller.isPlaying and not controller.isFinished and ticks<3000)
 controller:ManualFrameTick(nil,false)
 ticks=ticks+1
 assert(battleClock.fixedFrameCnt==ticks)
end
while queued.Count==total do step() end
assert(queued.Count==total-1 and ready.Count==0 and not controller:IsAutoBattleUnsync(),'first operation must be a resolved frame')
local before=countUnits(controller)
assert(#before==1 and before[1].id=='char_124_kroos','expected Kroos in the native prefix')
local checkpoint={tick=ticks,dp=controller:GetCost(controller.playerSide),remaining=controller:GetLifePoint(controller.playerSide),
  pending=queued.Count,unit=before[1].id}
if probeBranch then
 local logger=controller.logger
 local logList=assert(logger:GetType():GetField('m_logs',flags):GetValue(logger),'native journal list missing')
 local beforeLogs=logList.Count
 controller:CancelAutoReplayIfOn()
 assert(not controller.isAutoReplayOn,'native replay remained enabled')
 assert(controller:PlayerOp_Withdraw(before[1].unit)==true,'native withdrawal queue refused alternate action')
 step()
 assert(#countUnits(controller)==0,'alternate withdrawal was not applied')
 assert(logList.Count>beforeLogs,'alternate withdrawal missing from native journal')
end
while ticks<550 do
 step()
 if ticks%120==0 then coroutine.yield('branch-probe-'..ticks) end
end
local units={}
for _,u in ipairs(countUnits(controller)) do units[#units+1]=u.id end
table.sort(units)
assert(probeBranch and #units==0 or not probeBranch and #units==2,'original suffix isolation not proven')
local quote=CS.Newtonsoft.Json.JsonConvert.SerializeObject
local function encodeUnits(list)
 local out={}
 for _,unit in ipairs(list) do out[#out+1]=quote(unit) end
 return '['..table.concat(out,',')..']'
end
local function rngFingerprint(value)
 local state=assert(workerRng.capture(value))
 local out={state.kind}
 for _,stream in ipairs({state.base,state.legacy}) do
  out[#out+1]=tostring(stream.inext);out[#out+1]=tostring(stream.inextp)
  for _,v in ipairs(stream.seed) do out[#out+1]=tostring(v) end
 end
 return table.concat(out,':')
end
local output='{"source":"native-il2cpp","branch":'..tostring(probeBranch)
 ..',"checkpoint":{"tick":'..checkpoint.tick..',"dp":'..checkpoint.dp..',"remaining":'..checkpoint.remaining
 ..',"pending":'..checkpoint.pending..',"unit":'..quote(checkpoint.unit)..'},"tick":'..ticks..',"units":'..encodeUnits(units)
 ..',"replayEnabled":'..tostring(controller.isAutoReplayOn)..',"rng":['..quote(rngFingerprint(battleClock.randomImp))
 ..','..quote(rngFingerprint(battleClock.randomTrivial))..']}'
assert((CS.Torappu.PlayerData.instance.accessToken or '')=='','unexpected account')
local f=assert(io.open(workerResultPath,'wb'));assert(f:write(output));assert(f:close())
return 'native-replay-branch-v1 tick='..ticks
