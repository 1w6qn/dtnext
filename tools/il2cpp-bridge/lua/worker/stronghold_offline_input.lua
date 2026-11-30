
local U=CS.UnityEngine
assert(U.Application.isBatchMode and U.Application.productName=='DTWorker_','not an isolated worker')
assert(U.Application.persistentDataPath:gsub('\\','/'):match('/DTNextLab_/DTWorker_/?$'),
       'persistent path is not isolated')
assert(U.SystemInfo.graphicsDeviceType==U.Rendering.GraphicsDeviceType.Null,'graphics active')

local level=assert(CS.Newtonsoft.Json.JsonConvert.DeserializeObject(waveJson,typeof(CS.Torappu.LevelData)))
assert(level.waves.Length==1 and level.waves[0].fragments.Length==1,'unexpected fixed wave')
local actions=level.waves[0].fragments[0].actions
assert(actions.Length>=1 and actions.Length<=32 and level.routes.Length<=32,'invalid fixed wave size')

local T=CS.Torappu.Battle.AutoChess
local manager=T.AutoChessLevelEnemyManager()
local enemies=CS.System.Collections.Generic.List(T.SelfEnemyInfo)()
local rows={}
local instance=0
for i=0,actions.Length-1 do
 local a=actions[i]
 assert(a.key:match('^enemy_[%w_]+$') and a.count>=1 and a.count<=32,'unexpected native spawn action')
 rows[#rows+1]=table.concat({i,a.key,a.count,a.routeIndex,a.preDelay,a.interval},',')
 for n=1,a.count do
  instance=instance+1
  local e=T.SelfEnemyInfo()
  e.enemyId=a.key;e.actionIndex=i;e.instId=instance
  enemies:Add(e)
 end
end

-- The native phase needs a real BattleController-hosted DataCenter. Never
-- install a dummy singleton or treat this call as a simulated battle.
local ok,reason=pcall(function() manager:GenerateSelfBattleEnemyData(level,enemies) end)
local phase='no-battle-outcome'
if not ok then
 local message=tostring(reason)
 if message:find('AutoChessDataCenter.get_instanceOrNull',1,true) then phase='autochess-data-center-uninitialized'
 else phase='native-enemy-plan-failed' end
 reason=message:sub(1,500)
else reason='' end
return 'dtnext-offline-stronghold-input-v1', phase, reason,
       tostring(level.routes.Length), table.concat(rows,';')
